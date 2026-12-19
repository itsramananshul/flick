import AppKit
import ApplicationServices
import Foundation
import FlickCore

/// What happened when one command ran.
public struct ExecOutcome: Sendable {
    public var ok: Bool
    public var error: String?
    /// How it was done: "ax-press", "ax-focus", "ax-insert", "ax-value", "ax-confirm", "pid-events",
    /// "hid-events", "dry-run", "virtual", "noop".
    public var via: String
    /// Session-clock time when the OS event (or AX call) was issued.
    public var postedAt: Double?
    /// AX read-back and other facts for `computer.command.results.observed`.
    public var observed: [String: String]
    /// The OS events this command maps to (always filled, also in dry-run).
    public var planned: [OSEvent]
    /// Global point the companion should fly to, if any.
    public var cursor: CGPoint?
    /// For the user only (client log, pill), never sent to the brain: may
    /// name other apps, e.g. "Blocked by Slack".
    public var localNote: String?
    /// `point #N`: the element's frame now (global points), for the overlay.
    /// Local only, never sent.
    public var area: CGRect?

    public init(ok: Bool, error: String? = nil, via: String, postedAt: Double? = nil, observed: [String: String] = [:],
                planned: [OSEvent] = [], cursor: CGPoint? = nil)
    {
        self.ok = ok
        self.error = error
        self.via = via
        self.postedAt = postedAt
        self.observed = observed
        self.planned = planned
        self.cursor = cursor
    }

    public var observedJSON: JSONValue {
        var o: [String: JSONValue] = ["via": .string(via)]
        for (k, v) in observed { o[k] = .string(v) }
        return .object(o)
    }
}

/// Runs parsed commands. Drive is the one acting mode.
///
/// * dry-run and guide: plan OS events, post nothing.
/// * drive: real `CGEventPost` to the HID stream: the pointer moves, the app
///   comes forward, keys go to the app in front. Element lines (`press #N`,
///   `type #N`) use accessibility where it is reliable.
///
/// Tracks held keys and buttons and releases them on stop, NACK or crash.
/// Every posted event carries `Flick.eventTag`.
public final class Executor {
    public var mode: InputMode
    /// App name or bundle id of the shared app (Private mode); nil = any app.
    public var targetApp: String?
    public let poster: EventPoster
    public let clock: SessionClock
    public private(set) var held = HeldState()
    /// Where the last posted pointer event went, and where the held mouse
    /// button went down (global points). A stop lets go there, not over
    /// whatever the pointer was dragged onto.
    var lastPoint: CGPoint?
    public private(set) var pressedAt: CGPoint?
    /// Our own pid, never targeted.
    let ownPID = ProcessInfo.processInfo.processIdentifier
    /// OS events actually posted (not planned), for proofs and tests.
    public private(set) var postedCount = 0
    /// Element focused by the last element line, used by `type`.
    var lastFocused: AXNode?
    /// Drive mode with a target app refuses clicks that would land on another
    /// app's window. Sessions set this from the capture mode: on in Private
    /// mode, off when the whole screen is shared (the agent may act on any window).
    public var restrictClicksToTarget = true
    /// Drive mode with a target app: every on-screen window that can take the
    /// click now, front to back, marked when the target owns it; nil when the
    /// target is not running. Replaceable in tests.
    public lazy var windowStack: () -> [StackedWindow]? = { [unowned self] in
        guard let name = self.targetApp, let pid = Apps.find(name)?.processIdentifier else { return nil }
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return []
        }
        let own = OwnWindows.snapshot()
        let primary = NSScreen.screens.first?.frame.height ?? 0
        let dock = Self.dockArea(screens: NSScreen.screens.map { ($0.frame, $0.visibleFrame) }, primaryHeight: primary)
        return Self.clickStack(info, target: pid, own: self.ownPID, ownClickThrough: own.clickThrough, dock: dock)
    }

    /// Where the Dock really is, in Quartz global points: on each display the
    /// strip between its frame and its visible frame on the left, right or
    /// bottom edge (the menu bar is the top one). `screens` are AppKit frames
    /// (bottom-left origin). An auto-hidden Dock leaves a strip of a few
    /// points, where it would pop up.
    static func dockArea(screens: [(frame: CGRect, visible: CGRect)], primaryHeight: CGFloat) -> [CGRect] {
        var out: [CGRect] = []
        func quartz(_ r: CGRect) -> CGRect { CGRect(x: r.minX, y: primaryHeight - r.maxY, width: r.width, height: r.height) }
        for (f, v) in screens {
            if v.minY > f.minY { out.append(quartz(CGRect(x: f.minX, y: f.minY, width: f.width, height: v.minY - f.minY))) }
            if v.minX > f.minX { out.append(quartz(CGRect(x: f.minX, y: f.minY, width: v.minX - f.minX, height: f.height))) }
            if v.maxX < f.maxX { out.append(quartz(CGRect(x: v.maxX, y: f.minY, width: f.maxX - v.maxX, height: f.height))) }
        }
        return out
    }

    /// The windows a HID click can land on, front to back, from
    /// CGWindowListCopyWindowInfo rows (already front to back, all layers):
    /// floating panels, banners, the Dock, menus and popovers count like any
    /// window, so another app's on top of the target blocks the point. Rows
    /// with alpha 0 are dropped. Flick's own windows are dropped only when
    /// they ignore mouse events (`ownClickThrough`, by window number). The
    /// parts of those that take clicks (the pill) are not a cover either:
    /// while Flick posts input they let it through (`ownWindowClear`).
    ///
    /// The Dock's window covers the whole display on recent macOS, clear
    /// outside the Dock itself, and blocked every click as "the Dock".
    /// `dock` (dockArea): the Dock's rows count only where the Dock is.
    static func clickStack(_ info: [[String: Any]], target pid: pid_t, own: pid_t,
                           ownClickThrough: Set<Int>, dock: [CGRect]? = nil) -> [StackedWindow] {
        var out: [StackedWindow] = []
        for w in info {
            guard let b = w[kCGWindowBounds as String] as? [String: CGFloat] else { continue }
            if let a = (w[kCGWindowAlpha as String] as? NSNumber)?.doubleValue, a <= 0 { continue }
            let owner = (w[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value
            if owner == own, let n = (w[kCGWindowNumber as String] as? NSNumber)?.intValue, ownClickThrough.contains(n) { continue }
            let name = w[kCGWindowOwnerName as String] as? String
            // The pointer itself: recent macOS draws it as a Window Server
            // window on the top layer. It never takes a click, but where the
            // last action left the pointer it covered the next one.
            if name == "Window Server", (w[kCGWindowName as String] as? String) == "Cursor" { continue }
            if name == "Dock", owner != pid, let dock {
                let row = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
                for r in dock {
                    let part = row.intersection(r)
                    if !part.isNull, !part.isEmpty {
                        out.append(StackedWindow(x: Double(part.minX), y: Double(part.minY), w: Double(part.width), h: Double(part.height),
                                                 isTarget: false, owner: name))
                    }
                }
                continue
            }
            out.append(StackedWindow(x: Double(b["X"] ?? 0), y: Double(b["Y"] ?? 0), w: Double(b["Width"] ?? 0), h: Double(b["Height"] ?? 0),
                                     isTarget: owner == pid && owner != own, owner: w[kCGWindowOwnerName as String] as? String))
        }
        return out
    }
    /// The `off_target_window` error line for the brain, plus a note for the
    /// user only. Another app's name never goes to the brain or a model: the
    /// error says just "blocked by another app's window", and the owner's name
    /// (kCGWindowOwnerName; "Window Server" for the menu bar) goes into the
    /// local note for the client log and the pill.
    static func offTarget(app: String, blocker: StackedWindow?) -> (error: String, localNote: String?) {
        guard let blocker else {
            return ("off_target_window: that point is not on a visible part of \(app)'s windows (a gap or the border "
                + "around them); aim inside a visible part of the app", nil)
        }
        let name = blocker.owner.flatMap { $0.isEmpty ? nil : $0 }
        return ("off_target_window: blocked by another app's window", name.map { "Blocked by \($0)" } ?? "Blocked by another window")
    }

    /// Drive glides the pointer to a click (EventPlanner.driven). Off: it jumps.
    public var glide = true
    /// The whole screen is shared: an element command acts on the app the
    /// table listed the element from (the app in front, its menu bar, the
    /// Dock). Off: no element command runs without a target app. Sessions
    /// set this from the capture mode.
    public var screenElements = false
    /// Whole-screen Drive: would a click at this point land in this app's
    /// own window? Tests replace it; nil asks the window server (`pointBelongs`).
    public var hitCheck: ((pid_t, CGPoint) -> Bool)?
    /// The real pointer (Quartz points), where a press without a point lands.
    public var pointerLocation: () -> (x: Double, y: Double) = {
        let p = CGEvent(source: nil)?.location ?? .zero
        return (Double(p.x), Double(p.y))
    }

    /// The frontmost app's pid: where drive-mode key events land.
    public var frontmostPID: () -> pid_t? = { Apps.frontmost?.processIdentifier }
    /// Private mode: the process instance capture is bound to (the app the
    /// user shares). The session sets it; nil falls back to the target app
    /// by name, taken once per command.
    public var boundTarget: () -> ProcessIdentity? = { nil }
    /// The process instance is still the one running under its pid.
    public var targetAlive: (ProcessIdentity) -> Bool = { ProcessIdentity.stillBound($0, current: ProcessIdentity.of($0.pid)) }

    func keyTarget() -> ProcessIdentity? {
        if let bound = boundTarget() { return bound }
        return targetApp.flatMap { Apps.find($0)?.processIdentifier }.flatMap { ProcessIdentity.of($0) }
    }

    struct TargetLeftFront: Error {}
    /// Keys refused before they are posted; `message` is the outcome's error.
    struct RefusedKeys: Error { let message: String }
    // A nonactivating panel takes keyboard focus without changing the
    // frontmost app. Ask the system at the point of posting, since window
    // notifications can lag behind a change of application.
    var ownsKeyboard: () -> Bool = {
        AXNode.systemWide.node(kAXFocusedApplicationAttribute)?.pid == ProcessInfo.processInfo.processIdentifier
    }
    static let keyboardInFlick = "Flick has keyboard focus. Return focus to the target before retrying."

    /// One of Flick's own windows still took clicks at the point (`ownWindowClear`).
    struct OwnWindowInTheWay: Error {}
    static let ownWindowInTheWay = "covered_target: Flick's own window did not let the click through; nothing was clicked"
    /// Before a click or scroll at a point: none of Flick's own windows (the
    /// strip, the question at the cursor, the drawings) would take it. They
    /// let Flick's input through (`OwnWindows.passThrough`); this waits for
    /// the frame that switches one the pointer rested on. Tests replace it.
    public var ownWindowClear: (CGPoint) -> Bool = { OwnWindows.waitClear(at: $0) }
    static let sessionChordRefused = "bad_command: system chord (lock, log out or Force Quit) is never sent"
    static let appOnlyChordRefused = "bad_command: system shortcut (app search, app switcher, screenshot, Dock, "
        + "VoiceOver or a focus key) is not sent while keys go only to the shared app"
    static let modifiedTypeRefused = "bad_command: text is not typed while cmd or control is held (it would run "
        + "shortcuts); release them first"
    /// Chords loginwindow handles even when posted to one process (control+cmd+q
    /// posted to one pid locked a Mac): refused in every acting mode.
    static let sessionChords: [Set<String>] = [
        ["control", "cmd", "q"], ["cmd", "shift", "q"], ["cmd", "option", "shift", "q"],
        ["cmd", "option", "escape"], ["cmd", "option", "shift", "escape"],
    ]
    /// System shortcuts refused where keys go only to the shared app (Private
    /// Drive), whether or not posting to a process reaches the
    /// system: app search, the app switcher, screenshots, the Dock, VoiceOver
    /// and the keyboard focus keys (menu bar, Dock, status menus).
    static let appOnlyChords: [Set<String>] = [
        ["cmd", "space"], ["cmd", "option", "space"], ["cmd", "tab"], ["cmd", "shift", "tab"],
        ["cmd", "option", "d"], ["cmd", "f5"], ["cmd", "option", "f5"],
        ["control", "f2"], ["control", "f3"], ["control", "f8"],
    ] + ["3", "4", "5"].flatMap { k -> [Set<String>] in [["cmd", "shift", k], ["cmd", "shift", "control", k]] }
    /// The chord as compared: names normalized, right-hand modifiers as left,
    /// fn and globe dropped (only control, cmd, option, shift and the main key count).
    static func chordKeys(_ keys: [String]) -> Set<String> {
        Set(keys.compactMap { name in
            let k = Keys.normalize(name) ?? name.lowercased()
            let base = k.hasPrefix("right") && k != "right" ? String(k.dropFirst(5)) : k
            return base == "fn" || base == "globe" ? nil : base
        })
    }
    /// Why these keys down together are never sent, or nil.
    static func refusedChord(_ keys: [String], appOnly: Bool) -> String? {
        let set = chordKeys(keys)
        if sessionChords.contains(set) { return sessionChordRefused }
        return appOnly && appOnlyChords.contains(set) ? appOnlyChordRefused : nil
    }
    static func isSessionChord(_ keys: [String]) -> Bool { sessionChords.contains(chordKeys(keys)) }
    /// Keys go only to the shared app: Private Drive.
    var keysStayInApp: Bool { mode == .drive && targetApp != nil && restrictClicksToTarget }
    /// cmd or control is down, so typed text would run shortcuts.
    var shortcutModifierHeld: Bool { !Self.chordKeys(held.keys).isDisjoint(with: ["cmd", "control"]) }
    static let shortcutFlags = (Keys.modifierFlags["cmd"] ?? 0) | (Keys.modifierFlags["control"] ?? 0)
    /// Private Drive: the shared app's pid once keys went to it.
    private(set) var keyPID: pid_t?
    static func isKey(_ e: OSEvent) -> Bool { e.kind == .keyDown || e.kind == .keyUp || e.kind == .unicode }
    static let keysOffTarget = "target_not_front: the shared app is not in front; keys would reach another app"
    static let targetChanged = "target_changed: the shared app left the front while typing; stopped and released held keys"
    /// How long drive mode waits for the target to come forward after a click.
    public var frontmostWait: Double = 0.5
    static let addressBarMissed = "address_bar_missed: the browser's address field did not take the keyboard"
    /// How long cmd+l in a browser waits for the address field (`addressFieldReady`).
    public var addressFieldWait: Double = 1.5
    /// The app's focus is a one-line field of the browser itself, not of the
    /// page. By place, not by name: the name is in the browser's language.
    public var addressFieldFocused: (pid_t) -> Bool = { pid in
        let app = AXNode.application(pid: pid)
        AXUIElementSetMessagingTimeout(app.element, 0.1)
        guard let field = app.focused else { return false }
        return Executor.isAddressField(role: field.role, above: sequence(first: field, next: \.parent).dropFirst().lazy.map(\.role))
    }
    static func isAddressField(role: String, above: some Sequence<String>) -> Bool {
        ["AXTextField", "AXComboBox", "AXSearchField"].contains(role) && !above.prefix(40).contains("AXWebArea")
    }
    /// How long `axType` polls `AXValue` after an AX write returns success, so
    /// asynchronous AX trees (Chromium/Electron `contenteditable`) settle before
    /// falling back to key events (which would otherwise insert a duplicate copy).
    public var axTypeSettleTimeout: Double = 0.2
    var axTypeSleep: (useconds_t) -> Void = { usleep($0) }

    public init(mode: InputMode, targetApp: String? = nil, poster: EventPoster? = nil, clock: SessionClock = SessionClock()) {
        self.mode = mode
        self.targetApp = targetApp
        // Dry-run and Guide never get a poster that can reach the OS.
        self.poster = poster ?? (mode == .dryRun || mode == .guide ? RecordingPoster() : CGEventPoster())
        self.clock = clock
    }

    public var inputBackend: String {
        switch mode {
        case .dryRun, .guide: return "none"
        case .drive: return "cgevent"
        }
    }

    /// Guide mode's refusal, for every command that is not guide-safe.
    public static let guideRefusal = "guide_mode: Guide never acts; point, circle or say instead"

    // MARK: - Target resolution

    public func targetPID(at point: CGPoint?) -> pid_t? {
        if let name = targetApp {
            return Apps.find(name)?.processIdentifier
        }
        if let p = point, let pid = Apps.pidAt(p, excluding: [ownPID]) { return pid }
        if let f = Apps.frontmost?.processIdentifier, f != ownPID { return f }
        return nil
    }

    // MARK: - Execute

    /// Marks the time this executor acts, so nothing it posts can approve
    /// the confirmation pill.
    var injected = InjectedInput.shared

    public func execute(_ cmd: Command, mapping: Mapping?) -> ExecOutcome {
        injected.begin()
        defer { injected.end() }
        // Guide never acts: refused before planning, so nothing is posted or held.
        if mode == .guide && !cmd.isGuideSafe {
            return ExecOutcome(ok: false, error: Self.guideRefusal, via: "none")
        }
        // Lock, log out and Force Quit chords: never, whatever the mode or the
        // path (AX, pid or HID), including keys held earlier. Where keys go only
        // to the shared app, no system shortcut either. Text typed while cmd or
        // control is held would be shortcuts too.
        if mode != .dryRun && mode != .guide {
            if case .press(let keys) = cmd, let why = Self.refusedChord(held.keys + keys, appOnly: keysStayInApp) {
                return ExecOutcome(ok: false, error: why, via: "none")
            }
            if case .type = cmd, shortcutModifierHeld {
                return ExecOutcome(ok: false, error: Self.modifiedTypeRefused, via: "none")
            }
        }
        if cmd.element != nil {  // only executeElement acts on table ids
            return ExecOutcome(ok: false, error: "bad_command: element commands need an element table", via: "none")
        }
        if case .open(let name) = cmd { return open(name) }
        if case .quit(let name) = cmd { return quit(name) }
        if case .menu(let path) = cmd { return menu(path) }
        if case .media(let play, let any) = cmd { return media(play: play, any: any, mapping: mapping) }
        if let out = mediaKey(cmd) { return out }
        // The picture travels with the wire command; the session calls copyPicture.
        if case .copyRegion = cmd { return copyPicture(nil) }
        var planHeld = held
        let planned: [OSEvent]
        do {
            planned = try EventPlanner.plan(cmd, mapping: mapping, held: &planHeld)
        } catch {
            return ExecOutcome(ok: false, error: "no_frame_mapping", via: "none")
        }
        let cursor: CGPoint? = cmd.point.flatMap { p in
            mapping.map { m in let g = m.toGlobal(Double(p.x), Double(p.y)); return CGPoint(x: g.x, y: g.y) }
        }
        if cmd.isShow {  // points and ink: the overlay draws them, in every mode
            return ExecOutcome(ok: true, via: "overlay", postedAt: clock.now(), cursor: cursor)
        }
        switch mode {
        case .guide:
            // Only guide-safe commands get here, and they plan no input
            // (a wait plans a sleep, which the session runs off this queue).
            return ExecOutcome(ok: true, via: "noop", postedAt: clock.now(), cursor: cursor)
        case .dryRun:
            held = planHeld
            for e in planned { try? poster.post(e, to: .system) }
            return ExecOutcome(ok: true, via: cmd.isMutating || cursor != nil ? "dry-run" : "noop", postedAt: clock.now(),
                               planned: planned, cursor: cursor)
        case .drive:
            // A release without a point (`release_mouse`) always goes through.
            if targetApp != nil, restrictClicksToTarget, planned.contains(where: { $0.kind == .mouseDown || $0.kind == .scroll || ($0.kind == .mouseUp && $0.x != nil) }) {
                // HID events land on the frontmost window under the point:
                // refuse any where that is not the target app's.
                guard let stack = windowStack() else {
                    return ExecOutcome(ok: false, error: "no_target_app", via: "none", planned: planned, cursor: cursor)
                }
                // A transparent overlay can appear above the entire shared
                // window. Require a positive hit on this same live process.
                let off = CaptureSource.offTarget(planned, stack: stack, pointer: pointerLocation()) { x, y in
                    guard let target = boundTarget(), frontmostPID() == target.pid else { return false }
                    let point = CGPoint(x: x, y: y)
                    let reaches = hitCheck?(target.pid, point) ?? Self.reachesThroughCover(target.pid, at: point)
                    return reaches && targetAlive(target) && frontmostPID() == target.pid
                }
                if let off {
                    let msg = Self.offTarget(app: targetApp ?? "the target app", blocker: off.blocker)
                    var out = ExecOutcome(ok: false, error: msg.error, via: "none", planned: planned, cursor: cursor)
                    out.localNote = msg.localNote
                    return out
                }
            }
            // Private mode: HID keys go to whatever app is in front, and focus
            // can move between the chunks of one long `type`. Each key down
            // and each typed chunk first checks the bound target is still the
            // frontmost app; on a change nothing more is typed and held keys
            // are let go. (Whole-display Drive acts on any app, as before.)
            // Keys go to the shared app's process, not the HID stream, so a
            // panel that takes keyboard focus while the app stays in front
            // (Spotlight, Alfred, the emoji picker) and system shortcuts
            // (screenshots) never get them. Clicks stay HID events.
            var keyGuard: (() -> Bool)?
            var keysTo: PostTarget?
            if targetApp != nil, restrictClicksToTarget {
                if planned.contains(where: { $0.kind == .keyDown || $0.kind == .unicode }) {
                    guard let target = keyTarget() else {
                        releaseAll()  // keys an earlier `hold` line left down
                        return ExecOutcome(ok: false, error: "no_target_app", via: "none", planned: planned, cursor: cursor)
                    }
                    // A click just before may still be bringing it forward: wait
                    // for the first key only, never once anything was typed.
                    guard waitFrontmost(target.pid), targetAlive(target) else {
                        releaseAll()
                        return ExecOutcome(ok: false, error: Self.keysOffTarget, via: "none", planned: planned, cursor: cursor)
                    }
                    keyGuard = { [unowned self] in self.frontmostPID() == target.pid && self.targetAlive(target) }
                    keyPID = target.pid
                }
                // A release goes where its key went down.
                keysTo = keyPID.map { .process($0) }
            }
            let t = clock.now()
            do {
                try postAll(EventPlanner.driven(planned, from: glide ? pointerLocation() : nil), to: .system,
                            keysTo: keysTo, beforeKey: keyGuard)
            } catch is TargetLeftFront {
                // Keys stop only on the pid path, so what went out went to the pid.
                return ExecOutcome(ok: false, error: Self.targetChanged, via: keysTo != nil ? "pid-events" : "hid-events",
                                   postedAt: t, planned: planned, cursor: cursor)
            } catch let refused as RefusedKeys {
                return ExecOutcome(ok: false, error: refused.message, via: "none", planned: planned, cursor: cursor)
            } catch is OwnWindowInTheWay {
                return ExecOutcome(ok: false, error: Self.ownWindowInTheWay, via: "none", planned: planned, cursor: cursor)
            } catch {
                return ExecOutcome(ok: false, error: "\(error)", via: "hid-events", planned: planned, cursor: cursor)
            }
            // Keys posted to the shared app's process are not HID events.
            let via = planned.isEmpty ? "noop"
                : keysTo != nil && planned.allSatisfy({ Self.isKey($0) || $0.kind == .sleep }) ? "pid-events" : "hid-events"
            if case .press(let keys) = cmd, Self.chordKeys(keys) == ["cmd", "l"], !addressFieldReady() {
                // Refused, so a `type` and Return after it never reach the page.
                return ExecOutcome(ok: false, error: Self.addressBarMissed, via: via, postedAt: t, planned: planned, cursor: cursor)
            }
            return ExecOutcome(ok: true, via: via, postedAt: t, planned: planned, cursor: cursor)
        }
    }

    /// After cmd+l: false when a browser is in front and its address field did
    /// not get the keyboard within `addressFieldWait`. A browser offers cmd+l
    /// to the page first, so on a busy page what is typed next would land in
    /// the page (a form, a message). True at once in any app but a browser.
    func addressFieldReady() -> Bool {
        guard activeBrowser() != nil, let pid = frontmostPID() else { return true }
        return waitForAddressField(pid)
    }

    func waitForAddressField(_ pid: pid_t) -> Bool {
        let deadline = Date().addingTimeInterval(addressFieldWait)
        while true {
            if addressFieldFocused(pid) { return true }
            if !(Date() < deadline) { return false }  // `<` only: see #1167
            usleep(20_000)
        }
    }

    /// `beforeKey`: checked before each key down and unicode chunk; false
    /// stops the batch (held keys are released) with `TargetLeftFront`.
    /// `keysTo`: where key and unicode events go instead of `target`
    /// (Private Drive: the shared app's pid).
    func postAll(_ evs: [OSEvent], to target: PostTarget, keysTo: PostTarget? = nil, beforeKey: (() -> Bool)? = nil) throws {
        let initialCount = postedCount
        do {
            for e in evs {
                if e.kind == .keyDown || e.kind == .unicode {
                    if mode == .drive, ownsKeyboard() {
                        // Only a completely unposted command is safe to retry.
                        let prefix = postedCount == initialCount ? "no_target_app: " : ""
                        throw RefusedKeys(message: prefix + Self.keyboardInFlick)
                    }
                    if let beforeKey, !beforeKey() { throw TargetLeftFront() }
                }
                // Lock, log out and Force Quit chords reach loginwindow even when
                // posted to one process: never, in any acting mode, however the
                // keys were held. Nor system shortcuts where keys stay in the
                // app, nor text while cmd or control is down.
                if e.kind == .keyDown, let key = e.key, let why = Self.refusedChord(held.keys + [key], appOnly: keysStayInApp) {
                    throw RefusedKeys(message: why)
                }
                if e.kind == .unicode, shortcutModifierHeld || e.flags & Self.shortcutFlags != 0 {
                    throw RefusedKeys(message: Self.modifiedTypeRefused)
                }
                let at = e.x.flatMap { x in e.y.map { CGPoint(x: x, y: $0) } }
                if mode == .drive, e.kind == .mouseDown || e.kind == .scroll, let at, !ownWindowClear(at) { throw OwnWindowInTheWay() }
                try poster.post(e, to: Self.isKey(e) ? keysTo ?? target : target)
                if e.kind != .sleep { postedCount += 1 }
                // Track only events actually posted, including partial chords and drags.
                switch e.kind {
                case .keyDown:
                    if let key = e.key, !held.keys.contains(key) { held.keys.append(key) }
                case .keyUp: held.keys.removeAll { $0 == e.key }
                case .mouseDown:
                    held.button = e.button
                    pressedAt = at ?? lastPoint  // `hold mouse` goes down where the last move left the pointer
                case .mouseUp:
                    held.button = nil
                    pressedAt = nil
                default: break
                }
                if let at { lastPoint = at }
            }
        } catch {
            releaseAll()
            throw error
        }
    }

    /// Testable seam for `axType`: wraps the AX attributes of one focused text field.
    struct AXTextField {
        var isSecure: Bool
        var readValue: () -> String?
        var isSettable: (String) -> Bool
        var set: (String, String) -> Bool
        var summary: () -> [String: String]
        var readRange: () -> NSRange? = { nil }
        var setRange: (NSRange) -> Bool = { _ in false }

        init(_ node: AXNode) {
            isSecure = node.isSecure
            readValue = { node.value }
            isSettable = { node.isSettable($0) }
            set = { node.set($0, $1 as CFString) }
            summary = { node.summary }
            readRange = {
                guard let raw = node.attr(kAXSelectedTextRangeAttribute), CFGetTypeID(raw) == AXValueGetTypeID() else { return nil }
                var r = CFRange()
                guard AXValueGetValue(raw as! AXValue, .cfRange, &r) else { return nil }
                return NSRange(location: r.location, length: r.length)
            }
            setRange = { range in
                var r = CFRange(location: range.location, length: range.length)
                guard let value = AXValueCreate(.cfRange, &r) else { return false }
                return node.set(kAXSelectedTextRangeAttribute, value)
            }
        }

        init(isSecure: Bool = false, readValue: @escaping () -> String?, isSettable: @escaping (String) -> Bool,
             set: @escaping (String, String) -> Bool, summary: @escaping () -> [String: String] = { ["role": "AXTextArea"] })
        {
            self.isSecure = isSecure
            self.readValue = readValue
            self.isSettable = isSettable
            self.set = set
            self.summary = summary
        }
    }

    static func normalizeAXText(_ s: String) -> String {
        s.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
            .replacingOccurrences(of: "\u{00A0}", with: " ")
    }

    static func occurrenceCount(of needle: String, in haystack: String) -> Int {
        guard !needle.isEmpty else { return 0 }
        var count = 0
        var start = haystack.startIndex
        while let range = haystack.range(of: needle, range: start..<haystack.endIndex) {
            count += 1
            start = range.upperBound
        }
        return count
    }

    /// True when `after` reflects inserting `text` into `before`, allowing
    /// editor normalization (e.g. Electron/Chromium `contenteditable` reporting
    /// `"\n"` when empty and `text + "\n"` after insert, or NBSP spaces).
    static func didAXInsert(_ text: String, before: String, after: String, requireCountIncrease: Bool) -> Bool {
        let normText = normalizeAXText(text)
        guard !normText.isEmpty else { return false }
        let normBefore = normalizeAXText(before)
        let normAfter = normalizeAXText(after)
        guard normAfter != normBefore, normAfter.contains(normText) else { return false }
        if requireCountIncrease && normBefore.contains(normText) {
            return occurrenceCount(of: normText, in: normAfter) > occurrenceCount(of: normText, in: normBefore)
        }
        return true
    }

    func waitForAXInsert(_ text: String, before: String, field: AXTextField, requireCountIncrease: Bool) -> String? {
        waitForAXValue(field) { Self.didAXInsert(text, before: before, after: $0, requireCountIncrease: requireCountIncrease) }
    }

    func waitForAXValue(_ field: AXTextField, matching accept: (String) -> Bool) -> String? {
        let stepUs: useconds_t = 10_000  // 10 ms
        let maxPolls = max(0, Int((axTypeSettleTimeout * 1000 / 10).rounded()))
        for attempt in 0...maxPolls {
            if let after = field.readValue(), accept(after) { return after }
            if attempt < maxPolls { axTypeSleep(stepUs) }
        }
        return nil
    }

    /// Insert text into the focused text element of the app.
    func axType(_ text: String, app: AXNode, planned: [OSEvent]) -> ExecOutcome? {
        let candidates = [app.focused, lastFocused].compactMap { $0 }.filter { $0.isText && $0.pid == app.pid }
        guard let node = candidates.first else { return nil }
        return axType(text, field: AXTextField(node), planned: planned)
    }

    func axType(_ text: String, field: AXTextField, planned: [OSEvent]) -> ExecOutcome? {
        guard !text.isEmpty else { return nil }
        let before = field.isSecure ? "" : (field.readValue() ?? "")
        let t = clock.now()
        // 1) Replace the selection (inserts at the caret, like typing).
        if field.isSettable(kAXSelectedTextAttribute), field.set(kAXSelectedTextAttribute, text) {
            if field.isSecure {
                return ExecOutcome(ok: true, via: "ax-insert", postedAt: t, observed: field.summary(), planned: planned)
            }
            if let after = waitForAXInsert(text, before: before, field: field, requireCountIncrease: false) {
                var obs = field.summary()
                obs["value"] = after
                return ExecOutcome(ok: true, via: "ax-insert", postedAt: t, observed: obs, planned: planned)
            }
        }
        // 2) Set the whole value. Empty Chromium/Electron `contenteditable`
        // fields report `"\n"` as their empty-block sentinel; drop it so we do
        // not prepend a stray leading newline/space before the dictated text.
        let nextValue = (before == "\n" || before == "\r\n") && !text.hasPrefix("\n") ? text : before + text
        if field.isSettable(kAXValueAttribute), field.set(kAXValueAttribute, nextValue) {
            if field.isSecure {
                return ExecOutcome(ok: true, via: "ax-value", postedAt: clock.now(), observed: field.summary(), planned: planned)
            }
            if let after = waitForAXInsert(text, before: before, field: field, requireCountIncrease: true) {
                var obs = field.summary()
                obs["value"] = after
                return ExecOutcome(ok: true, via: "ax-value", postedAt: clock.now(), observed: obs, planned: planned)
            }
        }
        return nil
    }

    /// `press volumeup|volumedown|mute`: the system's volume, in any acting
    /// mode and with no app receiving input. It is no input to an app (the
    /// keyboard's own volume keys), so it needs no target and moves nothing.
    func mediaKey(_ cmd: Command) -> ExecOutcome? {
        guard case .press(let keys) = cmd, keys.count == 1, held.isEmpty,
              let name = Keys.normalize(keys[0]), MediaKey(name) != nil else { return nil }
        let planned = [OSEvent(.keyDown, key: name), OSEvent(.keyUp, key: name)]
        switch mode {
        case .dryRun:
            return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), planned: planned)
        case .guide:
            return nil
        case .drive:
            let t = clock.now()
            do {
                for e in planned { try poster.post(e, to: .system) }
            } catch {
                return ExecOutcome(ok: false, error: "\(error)", via: "none", planned: planned)
            }
            return ExecOutcome(ok: true, via: "media-key", postedAt: t, observed: ["key": name], planned: planned)
        }
    }

    // MARK: - open "name"

    /// Name -> app or folder on this Mac (OpenTarget), else a running app by
    /// name or bundle id. Replaceable in tests.
    public var resolveOpen: (String) -> OpenTarget? = { name in
        let fm = FileManager.default
        let isFolder: (String) -> Bool = { p in
            var dir: ObjCBool = false
            return fm.fileExists(atPath: p, isDirectory: &dir) && dir.boolValue && !NSWorkspace.shared.isFilePackage(atPath: p)
        }
        if let t = OpenTarget.resolve(name, home: fm.homeDirectoryForCurrentUser.path, isFolder: isFolder,
                                      list: { (try? fm.contentsOfDirectory(atPath: $0)) ?? [] }) {
            return t
        }
        if !name.hasPrefix("/"), !name.hasPrefix("~"), let url = Apps.find(name)?.bundleURL { return .app(path: url.path) }
        if let exact = ApplicationNames.installed(name) { return exact }
        guard !name.contains("/"), !name.hasPrefix("~") else { return nil }
        return ApplicationNames.closest(name, among: ApplicationNames.appBundles())
    }

    /// Opens the app (NSWorkspace) or the folder (in Finder). `activate`:
    /// bring it forward (drive).
    /// Returns an error string or nil. Replaceable in tests.
    /// How long an open waits for macOS to confirm it before it reports success.
    public static let openAckWait: TimeInterval = 0.25

    public var performOpen: (OpenTarget, Bool) -> String? = { target, activate in
        let ws = NSWorkspace.shared
        let cfg = NSWorkspace.OpenConfiguration()
        cfg.activates = activate
        let done = DispatchSemaphore(value: 0)
        var failed = false
        switch target {
        case .link(let url, let browser):
            if let browser {
                ws.open([url], withApplicationAt: browser, configuration: cfg) { _, e in
                    failed = e != nil
                    done.signal()
                }
            } else {
                ws.open(url, configuration: cfg) { _, e in
                    failed = e != nil
                    done.signal()
                }
            }
        case .app(let path):
            ws.openApplication(at: URL(fileURLWithPath: path), configuration: cfg) { _, e in
                failed = e != nil
                done.signal()
            }
        case .folder(let path):
            // Finder, never the folder's default handler: a folder only ever shows in Finder.
            guard let finder = ws.urlForApplication(withBundleIdentifier: "com.apple.finder") else { return "open_failed" }
            ws.open([URL(fileURLWithPath: path, isDirectory: true)], withApplicationAt: finder, configuration: cfg) { _, e in
                failed = e != nil
                done.signal()
            }
        }
        // An app that is starting up takes most of a second to finish
        // launching, and the brain waited for all of it before the next step
        // (Live: 654 ms for "open Safari"). A refused open fails at once, so
        // after a short wait the open counts as under way.
        if done.wait(timeout: .now() + Executor.openAckWait) == .timedOut { return nil }
        return failed ? "open_failed" : nil
    }

    // A bundle URL cannot distinguish two instances of the same browser.
    // Launch Services may open the link in a background instance and then
    // raise it, leaving the visible browser on the original page.
    var browserPIDs: (URL) -> [pid_t] = { browser in
        NSWorkspace.shared.runningApplications.compactMap { app in
            app.bundleURL?.standardizedFileURL == browser ? app.processIdentifier : nil
        }
    }

    // Window Server lists the frontmost on-screen window first. Ignore
    // helper processes and floating panels when choosing a browser.
    var visibleBrowserPIDs: () -> [pid_t] = {
        let regular = Set(NSWorkspace.shared.runningApplications.filter {
            $0.activationPolicy == .regular && !$0.isHidden
        }.map(\.processIdentifier))
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        return (windows as? [[String: Any]] ?? []).compactMap { row in
            guard let pid = row[kCGWindowOwnerPID as String] as? pid_t, regular.contains(pid),
                  row[kCGWindowLayer as String] as? Int == 0,
                  (row[kCGWindowAlpha as String] as? Double ?? 1) > 0 else { return nil }
            return pid
        }
    }

    var raiseBrowser: (pid_t) -> Void = { pid in
        _ = NSRunningApplication(processIdentifier: pid)?.activate(options: [])
    }

    /// The standard Get URL event, addressed to one running process. Never
    /// request Automation access or retry by bundle path on refusal.
    var sendWebLink: (URL, pid_t) -> Bool = { url, pid in
        let target = NSAppleEventDescriptor(processIdentifier: pid)
        let eventClass = AEEventClass(kInternetEventClass)
        let eventID = AEEventID(kAEGetURL)
        guard AEDeterminePermissionToAutomateTarget(target.aeDesc, eventClass, eventID, false) == noErr else {
            return false
        }
        let event = NSAppleEventDescriptor(eventClass: eventClass, eventID: eventID, targetDescriptor: target,
                                           returnID: AEReturnID(kAutoGenerateReturnID), transactionID: AETransactionID(kAnyTransactionID))
        event.setParam(NSAppleEventDescriptor(string: url.absoluteString), forKeyword: keyDirectObject)
        do {
            _ = try event.sendEvent(options: [.noReply, .neverInteract, .dontRecord], timeout: Executor.openAckWait)
            return true
        } catch { return false }
    }

    /// Set by the session. Missing capture identity must never select a default browser.
    public var targetBrowser: () -> URL? = { nil }

    /// With no target app, a web link opens in the browser the user is
    /// working in (the app input goes to), not the default browser: "open
    /// youtube.com" said in Chrome opens a Chrome tab. nil: that app is no
    /// browser (Mail, Notes), so the link goes to the default browser.
    public lazy var activeBrowser: () -> URL? = { [weak self] in
        guard let self, let pid = Apps.frontmost?.processIdentifier, pid != self.ownPID,
              let app = NSRunningApplication(processIdentifier: pid)
        else { return nil }
        return Browsers.shared.isBrowser(app.bundleIdentifier) == true ? app.bundleURL?.standardizedFileURL : nil
    }
    public var defaultHandler: (URL) -> URL? = { NSWorkspace.shared.urlForApplication(toOpen: $0) }

    /// With a target app, `open` may only bring that app forward.
    func isTargetApp(_ path: String) -> Bool {
        guard let t = targetApp?.lowercased() else { return true }
        let url = URL(fileURLWithPath: path).standardizedFileURL
        if let running = Apps.find(t)?.bundleURL?.standardizedFileURL, running == url { return true }
        if url.deletingPathExtension().lastPathComponent.lowercased() == t { return true }
        return Bundle(url: url)?.bundleIdentifier?.lowercased() == t
    }

    /// Brings an opened app in front (drive). Replaceable in tests.
    public var bringForward: (NSRunningApplication) -> Void = { app in
        _ = app.activate(options: [.activateAllWindows])
    }

    /// The running app at a bundle URL, if any. Replaceable in tests.
    public var runningApp: (URL) -> NSRunningApplication? = { url in
        let want = url.standardizedFileURL
        return NSWorkspace.shared.runningApplications.first { $0.bundleURL?.standardizedFileURL == want }
    }

    /// The app that shows an opened link or folder: the browser it was sent
    /// to, else the link's default handler; Finder for a folder.
    func shownBy(_ target: OpenTarget) -> URL? {
        switch target {
        case .link(let url, let browser): return browser ?? defaultHandler(url)
        case .folder: return NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.finder")
        case .app: return nil
        }
    }

    /// `open "name"`: no input events. Dry-run resolves and reports only;
    /// drive brings the app forward. A session with a target app opens only that app. Drive
    /// reports only the opened app's display name for verification.
    func open(_ name: String) -> ExecOutcome {
        func fail(_ why: String) -> ExecOutcome { ExecOutcome(ok: false, error: why, via: "none") }
        // execute() refuses this first in Guide; kept here too so no path opens an app.
        if mode == .guide { return fail(Self.guideRefusal) }
        let target: OpenTarget
        do {
            if let url = try OpenTarget.linkURL(name) {
                var browser: URL?
                if targetApp != nil {
                    guard url.scheme?.lowercased() != "mailto", let app = targetBrowser() else {
                        return fail("off_target_app")
                    }
                    browser = app
                } else if ["http", "https"].contains(url.scheme?.lowercased() ?? "") {
                    browser = activeBrowser()
                }
                target = .link(url: url, browser: browser)
            } else {
                guard let resolved = resolveOpen(name) else { return fail("open_not_found") }
                target = resolved
            }
        } catch let error as OpenTarget.LinkError {
            return fail(error.rawValue)
        } catch {
            return fail("open_invalid_url")
        }
        let kind: String
        switch target {
        case .link(let url, _):
            kind = url.scheme?.lowercased() == "mailto" ? "draft" : "url"
        case .app(let path):
            kind = "app"
            if !isTargetApp(path) { return fail("off_target_app") }
        case .folder:
            kind = "folder"
            if targetApp != nil { return fail("off_target_app") }
        }
        if mode == .dryRun {
            return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), observed: ["open": kind])
        }
        let t = clock.now()
        if case .link(let url, let selected) = target, ["http", "https"].contains(url.scheme?.lowercased() ?? ""),
           let browser = selected ?? defaultHandler(url) {
            let instances = browserPIDs(browser.standardizedFileURL)
            if instances.count > 1 {
                let pid: pid_t
                if targetApp != nil {
                    guard let bound = boundTarget(), targetAlive(bound) else { return fail("off_target_app") }
                    pid = bound.pid
                } else {
                    // A windowless process can be active after an app launch.
                    // Only a visible window identifies a usable browser here.
                    let visible = visibleBrowserPIDs().filter(instances.contains)
                    guard let first = visible.first else { return fail("open_failed") }
                    pid = frontmostPID().flatMap { visible.contains($0) ? $0 : nil } ?? first
                }
                guard instances.contains(pid) else { return fail("off_target_app") }
                let sent = sendWebLink(url, pid)
                if frontmostPID() != pid { raiseBrowser(pid) }
                if !sent && !openInNewTab(url, pid: pid) { return fail(Self.addressBarMissed) }
                guard waitFrontmost(pid), visibleBrowserPIDs().contains(pid) else {
                    return fail("open_failed: the browser is not visible in front")
                }
                return ExecOutcome(ok: true, via: sent ? "apple-event" : "pid-events", postedAt: t, observed: ["open": kind])
            }
        }
        if let err = performOpen(target, mode == .drive) { return fail(err) }
        var observed = ["open": kind]
        if mode == .drive, case .app(let path) = target, let pid = runningPID(path),
           let app = NSRunningApplication(processIdentifier: pid), app.bundleURL?.path == path {
            observed["opened_app"] = app.localizedName
            // An app that was already running may stay behind: macOS only
            // honours the open's activation from the app in front.
            if !app.isActive { bringForward(app) }
        } else if mode == .drive, let shown = shownBy(target), let app = runningApp(shown), !app.isActive {
            // The same for a web address or a folder: it opened in a browser
            // or Finder window behind the current app.
            bringForward(app)
        }
        return ExecOutcome(ok: true, via: "workspace", postedAt: t, observed: observed)
    }

    /// With no Automation grant, stay in the chosen process. Never type a
    /// URL into page content or send Return after focus has moved.
    func openInNewTab(_ url: URL, pid: pid_t) -> Bool {
        guard held.names.isEmpty, waitFrontmost(pid) else { return false }
        let bound = boundTarget()
        if targetApp != nil && bound?.pid != pid { return false }
        let previous = keyPID
        keyPID = pid
        defer { keyPID = previous }
        func send(_ command: Command, needsField: Bool = false) throws {
            var state = held
            let events = try EventPlanner.plan(command, mapping: nil, held: &state)
            try postAll(events, to: .process(pid)) { [self] in
                frontmostPID() == pid && (bound.map(targetAlive) ?? true) && (!needsField || addressFieldFocused(pid))
            }
        }
        do {
            try send(.press(keys: ["cmd", "t"]))
            try send(.press(keys: ["cmd", "l"]))
            guard waitForAddressField(pid) else { return false }
            try send(.type(text: url.absoluteString), needsField: true)
            try send(.press(keys: ["return"]), needsField: true)
            return true
        } catch { return false }
    }

    // MARK: - menu "A > B"

    /// Chooses a menu entry. Replaceable in tests.
    var chooseMenu: ([String], NSRunningApplication) -> MenuReader.Choice = { MenuReader.choose($0, in: $1) }

    /// `menu "Insert > Picture…"`: in the target app, or in the app in front.
    func menu(_ path: [String]) -> ExecOutcome {
        func fail(_ why: String) -> ExecOutcome { ExecOutcome(ok: false, error: why, via: "none") }
        if mode == .guide { return fail(Self.guideRefusal) }
        let found = targetApp.map { Apps.find($0) } ?? Apps.frontmost
        guard let app = found, app.processIdentifier != ownPID else { return fail("no_target_app") }
        let observed = ["menu": path.joined(separator: " > ")]
        if mode == .dryRun { return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), observed: observed) }
        if !held.isEmpty { return fail("keys_held") }
        let t = clock.now()
        switch chooseMenu(path, app) {
        case .done: return ExecOutcome(ok: true, via: "ax-menu", postedAt: t, observed: observed)
        case .notFound: return fail("menu_not_found")
        case .disabled: return fail("menu_disabled")
        case .failed: return fail("menu_failed")
        }
    }

    /// What has sound going out, and the player in front (Playback.swift). Replaceable in tests.
    var soundingApps: () -> Set<SoundingApp> = { SoundWatch.sounding() }
    var findPlayer: (() -> Player?)?

    // MARK: - copy X Y W H

    /// Largest picture accepted for the clipboard (a full 1280 px frame as PNG is well under this).
    public static let maxClipboardPNG = 12 * 1024 * 1024

    /// Puts PNG data on the general pasteboard. Replaceable in tests.
    public var writeClipboard: (Data) -> Bool = { png in
        guard NSImage(data: png) != nil else { return false }
        let pb = NSPasteboard.general
        pb.clearContents()
        return pb.setData(png, forType: .png)
    }

    /// `copy X Y W H`: the picture the brain sent with the command goes to the
    /// clipboard. No input events. Dry-run reports only; Guide refuses.
    public func copyPicture(_ png: Data?) -> ExecOutcome {
        func fail(_ why: String) -> ExecOutcome { ExecOutcome(ok: false, error: why, via: "none") }
        if mode == .guide { return fail(Self.guideRefusal) }
        guard let png, !png.isEmpty, png.count <= Self.maxClipboardPNG,
              png.starts(with: [0x89, 0x50, 0x4E, 0x47]) else { return fail("bad_command: copy came without a picture") }
        if mode == .dryRun {
            return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), observed: ["copied": "picture"])
        }
        let t = clock.now()
        guard writeClipboard(png) else { return fail("copy_failed") }
        return ExecOutcome(ok: true, via: "clipboard", postedAt: t, observed: ["copied": "picture"])
    }

    /// The running process for an app bundle path. Replaceable in tests.
    public var runningPID: (String) -> pid_t? = { path in
        // Resolved, and by bundle id as a fallback: Safari opened as
        // /Applications/Safari.app runs from the system cryptex path.
        let url = URL(fileURLWithPath: path)
        let want = url.resolvingSymlinksInPath().standardizedFileURL
        let apps = NSWorkspace.shared.runningApplications
        if let a = apps.first(where: { $0.bundleURL?.resolvingSymlinksInPath().standardizedFileURL == want }) {
            return a.processIdentifier
        }
        guard let id = Bundle(url: url)?.bundleIdentifier else { return nil }
        return apps.first(where: { $0.bundleIdentifier == id && $0.activationPolicy == .regular })?.processIdentifier
    }

    // MARK: element commands (press #N, type #N "...", focus #N)

    /// Act on an element of an `ax.elements` table. Refuses an element that
    /// is not in the target app (`off_target_element`) and one whose role,
    /// name or frame changed since the table was sent (`stale_target`).
    /// Dry-run only re-reads it. Otherwise the AX action comes first; when the
    /// element has none, the command falls back to a click or typed keys at
    /// the element (the same path, and checks, as pixel commands).
    /// `axOnly` (the brain's fast safety path): never fall back to a click or
    /// typed keys at the element's centre when AX focus or press fails;
    /// refuse with `ax_focus_failed` instead, so the brain checks the line
    /// the normal way before it is sent again.
    public func executeElement(_ cmd: Command, node: AXNode, expected: ElementSnapshot, mapping: Mapping?,
                               axOnly: Bool = false, layer: String? = nil) -> ExecOutcome {
        injected.begin()
        defer { injected.end() }
        func fail(_ why: String, _ detail: String? = nil) -> ExecOutcome {
            ExecOutcome(ok: false, error: why, via: "none", observed: detail.map { ["detail": $0] } ?? [:])
        }
        if mode == .guide && !cmd.isGuideSafe { return fail(Self.guideRefusal) }
        let pid: pid_t
        if let name = targetApp {
            guard let p = Apps.find(name)?.processIdentifier else { return fail("no_target_app") }
            guard expected.pid == p, node.pid == p else { return fail("off_target_element") }
            pid = p
        } else {
            guard screenElements else { return fail("no_target_app") }
            // The whole screen is shared: the element is in whichever app the
            // table listed it from (the app in front, its menu bar, the
            // Dock), never in Flick itself.
            guard node.pid == expected.pid, expected.pid != ownPID else { return fail("off_target_element") }
            pid = expected.pid
        }
        let now = ElementReader.snapshot(node)
        if let why = ElementCheck.changed(expected, now) {
            // On the whole screen an element that only moved (the page
            // scrolled, the window was dragged) and kept its role and name
            // is still that element: act on it where it is now.
            guard targetApp == nil, why == "frame changed", let moved = now, ElementAct.sameElementMoved(expected, moved) else {
                return fail("stale_target", why)
            }
        }
        guard let now else { return fail("stale_target", "element gone") }
        let center = now.center.map { CGPoint(x: $0.x, y: $0.y) }
        if cmd.isShow {
            // Re-read and checked like any element line; then only shown.
            var out = ExecOutcome(ok: true, via: "overlay", postedAt: clock.now(), observed: node.summary, cursor: center)
            if now.frame.count == 4 { out.area = CGRect(x: now.frame[0], y: now.frame[1], width: now.frame[2], height: now.frame[3]) }
            return out
        }
        if case .focusElement = cmd {} else if !now.enabled { return fail("element_disabled") }
        if mode == .dryRun {
            return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), observed: node.summary, cursor: center)
        }
        if !held.isEmpty, let k = keyPID, k != pid {
            releaseAll()
            return fail("target_changed")
        }
        // Whole-screen Drive acts in the foreground: the real pointer and keyboard.
        if targetApp == nil { return driveElement(cmd, node: node, now: now, layer: layer, mapping: mapping, axOnly: axOnly) }
        let app = AXNode.application(pid: pid)
        let t = clock.now()

        func focus() -> Bool {
            guard node.set(kAXFocusedAttribute, kCFBooleanTrue) else { return false }
            lastFocused = node
            return true
        }
        // The pixel path at the element's centre, for elements without the AX action.
        func atCenter(_ c: Command) -> ExecOutcome {
            if axOnly { return Self.axFocusFailed }
            guard let p = center, let m = mapping, let shot = m.toShot(Double(p.x), Double(p.y)) else {
                return fail("no_frame_mapping")
            }
            switch c {
            case .click: return execute(.click(x: shot.x, y: shot.y, button: .left, count: 1), mapping: m)
            default: return execute(c, mapping: m)
            }
        }

        switch cmd {
        case .pressElement:
            if node.isText {
                if focus() { return ExecOutcome(ok: true, via: "ax-focus", postedAt: t, observed: node.summary, cursor: center) }
            } else if node.actions.contains(kAXPressAction), node.perform(kAXPressAction) {
                return ExecOutcome(ok: true, via: "ax-press", postedAt: t, observed: node.summary, cursor: center)
            }
            return atCenter(.click(x: 0, y: 0, button: .left, count: 1))
        case .focusElement:
            if focus() { return ExecOutcome(ok: true, via: "ax-focus", postedAt: t, observed: node.summary, cursor: center) }
            return atCenter(.click(x: 0, y: 0, button: .left, count: 1))
        case .setElement(_, let value):
            return setValue(value, of: node, frame: now.frame, mapping: mapping, clicks: true)
        case .typeElement(_, let text):
            var out = typeIntoElement(text, pid: pid, mapping: mapping, focus: focus, axOnly: axOnly,
                                      axInsert: { self.axType(text, app: app, planned: []) },
                                      clickCenter: { atCenter(.click(x: 0, y: 0, button: .left, count: 1)) })
            if out.ok { out.cursor = center }
            return out
        default:
            return fail("bad_command: not an element command")
        }
    }

    /// `type #N`: focus the field (or click it), insert the text through AX,
    /// else fall back to key events. In drive mode key events go to the
    /// system, that is to the frontmost app, and AX focus does not bring the
    /// target forward, so the fallback runs only while the target is
    /// frontmost: if it is not, the element's centre is clicked (the pixel
    /// path, with its window checks) and the target must then be frontmost,
    /// otherwise nothing is typed (`off_target_element`).
    /// `axOnly`: no click at the centre; a field that refuses AX focus, or a
    /// drive-mode target that is not frontmost, refuses with `ax_focus_failed`.
    static let axFocusFailed = ExecOutcome(ok: false, error: "ax_focus_failed", via: "none",
                                           observed: ["detail": "the field refused AX focus; nothing was clicked or typed"])

    func typeIntoElement(_ text: String, pid: pid_t, mapping: Mapping?, focus: () -> Bool, axOnly: Bool = false,
                         axInsert: () -> ExecOutcome?, clickCenter: () -> ExecOutcome) -> ExecOutcome {
        var clicked = false
        if !focus() {
            if axOnly { return Self.axFocusFailed }
            let c = clickCenter()
            guard c.ok else { return c }
            clicked = true
        }
        if let out = axInsert() { return out }
        if mode == .drive && frontmostPID() != pid {
            if !clicked {
                if axOnly { return Self.axFocusFailed }
                let c = clickCenter()
                guard c.ok else { return c }
            }
            guard waitFrontmost(pid) else {
                return ExecOutcome(ok: false, error: "off_target_element", via: "none",
                                   observed: ["detail": "target app is not frontmost; keys would reach another app"])
            }
        }
        return execute(.type(text: text), mapping: mapping)  // keys to the focused field
    }

    func waitFrontmost(_ pid: pid_t) -> Bool {
        let deadline = Date().addingTimeInterval(frontmostWait)
        while true {
            if frontmostPID() == pid { return true }
            if !(Date() < deadline) { return false }  // `<` only: see #1167
            usleep(20_000)
        }
    }

    // MARK: - Stop

    /// Release every held key and button. Returns the names released
    /// (for `computer.input.nack.released`).
    @discardableResult
    public func releaseAll() -> [String] {
        let names = held.names
        guard !names.isEmpty else { return [] }
        // Esc twice, a takeover, a closed connection or a crash: the button
        // goes back to where it went down before it is let go.
        let evs = EventPlanner.releaseAll(&held, at: pressedAt.map { (x: Double($0.x), y: Double($0.y)) })
        pressedAt = nil
        switch mode {
        case .dryRun, .guide: break
        case .drive:
            // Private Drive posted keys to the shared app: release them there.
            let keys: PostTarget = keyPID.map { .process($0) } ?? .system
            for e in evs { try? poster.post(e, to: Self.isKey(e) ? keys : .system) }
        }
        return names
    }
}
