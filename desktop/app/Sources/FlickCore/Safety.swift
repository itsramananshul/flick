import Foundation

/// Monotonic session clock in seconds; starts at 0 on `session.create`.
public final class SessionClock: @unchecked Sendable {
    private let start: UInt64
    public init() { start = DispatchTime.now().uptimeNanoseconds }
    public init(startNanos: UInt64) { start = startNanos }
    public func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds &- start) / 1e9 }
    public func ms(since t: Double) -> Double { (now() - t) * 1000 }
    /// A host-time instant (mach_absolute_time ticks, as ScreenCaptureKit's
    /// displayTime) on this clock; nil before the clock started.
    public func at(hostTicks: UInt64) -> Double? {
        var tb = mach_timebase_info_data_t()
        guard mach_timebase_info(&tb) == 0, tb.denom != 0 else { return nil }
        let nanos = UInt64((Double(hostTicks) * Double(tb.numer) / Double(tb.denom)).rounded())
        return at(uptimeNanos: nanos)
    }
    /// An uptime instant in nanoseconds (DispatchTime's) on this clock; nil before the clock started.
    public func at(uptimeNanos: UInt64) -> Double? {
        uptimeNanos >= start ? Double(uptimeNanos - start) / 1e9 : nil
    }
}

/// Esc twice within `window` seconds stops everything. Pure logic.
public struct KillSwitch: Sendable {
    public var window: Double
    public private(set) var lastEscape: Double?
    public private(set) var reason: String?
    public var stopped: Bool { reason != nil }

    public init(window: Double = 1.0) { self.window = window }

    /// Feed an Esc key-down at time `t` (seconds). True if this one triggers the stop.
    public mutating func onEscape(at t: Double) -> Bool {
        if let last = lastEscape, t - last >= 0, t - last <= window {
            trigger("Esc pressed twice")
            lastEscape = nil
            return true
        }
        lastEscape = t
        return false
    }

    public mutating func trigger(_ why: String) { if reason == nil { reason = why } }
    public mutating func reset() {
        reason = nil
        lastEscape = nil
    }
}

/// What the listen-only tap saw, reduced to what the arbiter needs.
public struct ObservedInput: Equatable, Sendable {
    public enum Kind: String, Sendable { case keyDown, keyUp, flagsChanged, mouseDown, mouseUp, mouseMove, mouseDrag, scroll }
    public var kind: Kind
    public var keyCode: UInt16?
    /// kCGEventSourceUserData of the event; Flick tags its own events.
    public var userData: Int64
    public var time: Double
    /// Pointer location (Quartz global points) for mouse events, when known.
    public var x: Double?
    public var y: Double?
    /// Modifier state after a `flagsChanged` event (device-independent
    /// modifier bits of its CGEventFlags), when known.
    public var flags: UInt64?

    public init(kind: Kind, keyCode: UInt16? = nil, userData: Int64 = 0, time: Double, x: Double? = nil, y: Double? = nil,
                flags: UInt64? = nil) {
        self.kind = kind
        self.keyCode = keyCode
        self.userData = userData
        self.time = time
        self.x = x
        self.y = y
        self.flags = flags
    }

    public var isOurs: Bool { userData == Flick.eventTag }
}

/// Decides what user input means for a running agent (user priority rules).
///
/// - Agent-tagged events are ignored.
/// - Esc twice within 1 s: `.killAll` (NACK scope "escape").
/// - Any other user key, click, drag or scroll while commands are in flight:
///   `.interrupt` (NACK scope "user-input").
/// - Modifier keys alone (`flagsChanged`) never interrupt: pressing or
///   letting go of ⌃⌘ (the talk shortcut), or a keyboard remapper such as
///   Karabiner-Elements repeating the modifier state (#371), is not the user
///   taking over. Live, letting go of the talk keys stopped "open Safari".
/// - The keys of Flick's own shortcuts (`ownShortcuts`: talk, start
///   listening, open) never interrupt.
/// - While the user speaks to Flick and for `afterSpeech` seconds after
///   (`speaking(_:at:)`), the pointer's movement does not count: a hand
///   still on the trackpad is part of talking to Flick. Keys, clicks,
///   scrolling and Esc take over as ever: the microphone is on all the time
///   and also hears a video, which must never keep the user from taking over.
/// - Plain mouse motion interrupts only past `moveThreshold` events inside
///   `moveWindow` seconds that also cover `minTravel` points in a straight
///   line (the pointer tolerance, `PointerTolerance`), so a bumped trackpad
///   does not stop a task.
public struct InputArbiter: Sendable {
    public enum Decision: Equatable, Sendable { case ignore, interrupt, killAll }

    public var killSwitch = KillSwitch()
    public var moveThreshold = 3
    public var moveWindow = 0.25
    /// Straight-line travel (points) from the oldest motion event inside the
    /// window to the newest one before motion counts; 0 = any distance.
    /// Without locations on the events the count alone decides.
    public var minTravel = PointerTolerance.standard.minTravel
    private var moves: [(time: Double, x: Double?, y: Double?)] = []
    private var pointer: (x: Double, y: Double)?
    /// Flick's own shortcuts: their keys are the user talking to Flick.
    public var ownShortcuts: Set<Shortcut> = []
    /// Input before this time (session clock) is the user talking to Flick.
    public private(set) var quietUntil = -Double.infinity
    /// How long after the user stops speaking their input still counts as talking to Flick.
    public static let afterSpeech = 0.5
    public private(set) var lastUserInput: Double?
    /// Modifier state from the last untagged `flagsChanged` event that
    /// carried one; nothing held at start.
    public private(set) var lastFlags: UInt64 = 0

    public init() {}

    public init(tolerance: PointerTolerance) {
        apply(tolerance)
    }

    /// Use the motion rule of `t`. `.standard` is the rule above with its
    /// defaults (3 events in 0.25 s, any distance).
    public mutating func apply(_ t: PointerTolerance) {
        moveThreshold = t.moveThreshold
        moveWindow = t.moveWindow
        minTravel = t.minTravel
        moves.removeAll()
    }

    /// The user started (`true`) or stopped speaking to Flick at `t`.
    public mutating func speaking(_ on: Bool, at t: Double) {
        quietUntil = on ? .infinity : t + Self.afterSpeech
        moves.removeAll()
    }

    /// A key event of one of Flick's own shortcuts (its key with its modifiers).
    func isOwnShortcut(_ e: ObservedInput) -> Bool {
        guard let code = e.keyCode else { return false }
        let held = e.flags ?? lastFlags
        return ownShortcuts.contains { $0.keyCode == code && Self.flags(of: $0.modifiers) == held & Self.shortcutBits }
    }

    /// CGEventFlags bits of shortcut modifiers (control, option, shift, command).
    static let shortcutBits: UInt64 = 0x40000 | 0x80000 | 0x20000 | 0x100000
    static func flags(of modifiers: Set<Shortcut.Modifier>) -> UInt64 {
        modifiers.reduce(0) { bits, m in
            switch m {
            case .control: return bits | 0x40000
            case .option: return bits | 0x80000
            case .shift: return bits | 0x20000
            case .cmd: return bits | 0x100000
            }
        }
    }

    public mutating func observe(_ e: ObservedInput, agentBusy: Bool) -> Decision {
        switch e.kind {
        case .mouseMove, .mouseDown, .mouseDrag, .mouseUp:
            if let x = e.x, let y = e.y {
                if e.isOurs, let before = pointer {
                    // Translate the samples by our displacement. A resting hand
                    // stays still, while real travel on either side still adds up.
                    let dx = x - before.x, dy = y - before.y
                    for i in moves.indices {
                        moves[i].x? += dx
                        moves[i].y? += dy
                    }
                }
                pointer = (x, y)
            }
        default: break
        }
        if e.isOurs { return .ignore }
        if e.kind == .flagsChanged {
            // Still activity (idleFor) when the state really changed.
            if e.flags != lastFlags { lastUserInput = e.time }
            if let f = e.flags { lastFlags = f }
            return .ignore
        }
        if e.kind == .keyDown, e.keyCode == Keys.escapeKeyCode {
            lastUserInput = e.time
            if killSwitch.onEscape(at: e.time) { return .killAll }
            return agentBusy ? .interrupt : .ignore
        }
        if (e.kind == .keyDown || e.kind == .keyUp) && isOwnShortcut(e) { return .ignore }
        if e.kind == .mouseMove, e.time < quietUntil {
            moves.removeAll()
            return .ignore
        }
        lastUserInput = e.time
        guard agentBusy else { return .ignore }
        switch e.kind {
        case .keyDown, .mouseDown, .scroll, .mouseDrag, .flagsChanged:
            return .interrupt
        case .mouseMove:
            moves = moves.filter { e.time - $0.time <= moveWindow } + [(e.time, e.x, e.y)]
            guard moves.count >= moveThreshold else { return .ignore }
            guard minTravel > 0, let a = moves.first, let ax = a.x, let ay = a.y, let bx = e.x, let by = e.y else {
                return .interrupt
            }
            return hypot(bx - ax, by - ay) >= minTravel ? .interrupt : .ignore
        case .keyUp, .mouseUp:
            return .ignore
        }
    }

    public func idleFor(now: Double) -> Double { lastUserInput.map { now - $0 } ?? .infinity }
}

/// How much pointer motion counts as "you took control" (Settings > Safety).
/// Gamepad and assistive pointers (head pointers, joysticks, eye trackers)
/// drift and jitter by themselves, which Standard can read as a takeover.
///
/// - `standard` (default): 3 motion events within 0.25 s that travel at
///   least 6 points, so a resting hand's jitter never stops a task.
/// - `sensitive`: 2 motion events within 0.25 s, any distance.
/// - `assistive`: 3 motion events within 0.5 s that also travel at least
///   48 points in a straight line, so drift and jitter in place never stop a
///   task while a deliberate move (about 100 points a second or faster) does.
///
/// Only motion changes: a click, key, scroll or drag by the user interrupts
/// in every tolerance, and Esc twice always stops everything.
public enum PointerTolerance: String, CaseIterable, Codable, Sendable {
    case sensitive, standard, assistive

    public var moveThreshold: Int { self == .sensitive ? 2 : 3 }
    public var moveWindow: Double { self == .assistive ? 0.5 : 0.25 }
    public var minTravel: Double {
        switch self {
        case .sensitive: return 0
        case .standard: return 6
        case .assistive: return 48
        }
    }

    public var title: String {
        switch self {
        case .sensitive: return "Sensitive"
        case .standard: return "Standard"
        case .assistive: return "Assistive"
        }
    }

    public var note: String {
        switch self {
        case .sensitive: return "The smallest pointer move stops a task."
        case .standard: return "A short pointer move stops a task."
        case .assistive: return "For gamepad, head and other assistive pointers: drift is ignored, a deliberate move still stops a task."
        }
    }

    /// The tolerance takeover detection uses in `mode`: the chosen one.
    public func effective(for mode: InputMode) -> PointerTolerance { self }
}

/// Where one turn's pixel lines already acted. A turn writes all its lines
/// against one frame; a second line on the spot of an earlier one (scroll
/// twice, swipe a carousel twice, click "Next" twice) expects the change
/// the first one made. Only a change there before the turn first acted on
/// the spot makes it stale (`FrameHistory.isStale(before:)`).
public struct TurnSpots: Sendable {
    public struct Spot: Equatable, Sendable {
        public var seq: UInt32
        public var x: Int, y: Int
        public var at: Double
    }

    public var capacity: Int
    public private(set) var spots: [Spot] = []

    public init(capacity: Int = 64) { self.capacity = capacity }

    /// A line written against frame `seq` acted at `point` (frame pixels) at `at`.
    public mutating func record(seq: UInt32, point: (x: Int, y: Int), at: Double) {
        spots.append(Spot(seq: seq, x: point.x, y: point.y, at: at))
        if spots.count > capacity { spots.removeFirst(spots.count - capacity) }
    }

    /// When a line of the same turn (`seq`) first acted within `radius` of `point`; nil if none did.
    public func firstActed(seq: UInt32?, near point: (x: Int, y: Int), radius: Int = 48) -> Double? {
        guard let seq else { return nil }
        return spots.filter { $0.seq == seq && abs($0.x - point.x) <= radius && abs($0.y - point.y) <= radius }.map(\.at).min()
    }
}

/// Stale-target check (PROTOCOL.md "Ordering and freshness"): drop a command
/// whose frame is older than `staleMs` when the screen changed since.
public struct FrameHistory: Sendable {
    public struct Entry: Equatable, Sendable {
        public var seq: UInt32
        public var ts: Double
        public var changedRect: [Int]?
        /// The frame's change-detection luma grid (`gridCols` x `gridRows`,
        /// FrameGate's), when the capturer had one.
        public var grid: [UInt8]?
        public var width = 0, height = 0
    }

    public var staleMs: Double
    /// A command is stale when more than this share of the grid points
    /// around its target differ between its frame and the newest one. A
    /// blinking caret, a spinner or a line of typed text near a button moves
    /// a few points; a scroll, a new page or a moved dialog moves most.
    public var staleShare = 0.3
    public var gridCols = 256, gridRows = 160
    /// A grid point "differs" past this luma step (FrameGate's threshold).
    public var gridThreshold = 6
    public var capacity: Int
    public private(set) var entries: [Entry] = []

    public init(staleMs: Double = 1500, capacity: Int = 64) {
        self.staleMs = staleMs
        self.capacity = capacity
    }

    public mutating func record(seq: UInt32, ts: Double, changedRect: [Int]?, grid: [UInt8]? = nil,
                                width: Int = 0, height: Int = 0) {
        var grid = grid
        // A heartbeat repeats the picture: it keeps the previous grid.
        if grid == nil, changedRect?.isEmpty == true, let prev = entries.last { grid = prev.grid }
        entries.append(Entry(seq: seq, ts: ts, changedRect: changedRect, grid: grid,
                             width: width > 0 ? width : entries.last?.width ?? 0,
                             height: height > 0 ? height : entries.last?.height ?? 0))
        if entries.count > capacity { entries.removeFirst(entries.count - capacity) }
    }

    public var latest: Entry? { entries.last }

    /// True when the command written against `seq` should be dropped. `point`
    /// is the command's target in frame pixels; when given, only changes that
    /// touch a small box around it count. `before`: only frames taken before
    /// this time count (the turn's own earlier line at the same spot ran
    /// then, and what it changed there is not a reason to drop the next).
    public func isStale(seq: UInt32?, now: Double, point: (x: Int, y: Int)? = nil, radius: Int = 48, before: Double? = nil) -> Bool {
        guard let seq, let base = entries.first(where: { $0.seq == seq }) else { return false }
        guard (now - base.ts) * 1000 > staleMs else { return false }
        let later = entries.filter { e in e.seq > seq && (before.map { e.ts < $0 } ?? true) }
        guard !later.isEmpty else { return false }
        guard let p = point else { return true }
        if let share = changedShare(from: base, to: later.last!, around: p, radius: radius) {
            return share > staleShare
        }
        for e in later {
            guard let r = e.changedRect else { return true }  // unknown region: assume it changed
            if r.isEmpty { continue }  // heartbeat: nothing changed since the previous frame
            guard r.count == 4 else { return true }
            let hit = p.x + radius >= r[0] && p.x - radius <= r[0] + r[2] && p.y + radius >= r[1] && p.y - radius <= r[1] + r[3]
            if hit { return true }
        }
        return false
    }

    /// The share of grid points within `radius` of `p` (frame pixels) that
    /// differ between two frames; nil when either has no grid or the frames
    /// differ in size, so the caller falls back to the changed rects.
    func changedShare(from a: Entry, to b: Entry, around p: (x: Int, y: Int), radius: Int) -> Double? {
        let n = gridCols * gridRows
        guard let ga = a.grid, let gb = b.grid, ga.count == n, gb.count == n,
              a.width > 0, a.height > 0, a.width == b.width, a.height == b.height else { return nil }
        func col(_ x: Int) -> Int { min(gridCols - 1, max(0, x * gridCols / a.width)) }
        func row(_ y: Int) -> Int { min(gridRows - 1, max(0, y * gridRows / a.height)) }
        var changed = 0, total = 0
        for r in row(p.y - radius)...row(p.y + radius) {
            for c in col(p.x - radius)...col(p.x + radius) {
                total += 1
                if abs(Int(ga[r * gridCols + c]) - Int(gb[r * gridCols + c])) > gridThreshold { changed += 1 }
            }
        }
        return total == 0 ? nil : Double(changed) / Double(total)
    }
}
