import AppKit
import Combine
import FlickCore
import QuartzCore
import SwiftUI

/// What Flick shows: its state (the Strip's word), what was heard and said
/// (the Card), a pending confirmation (the Card's two buttons), ink, and its
/// own cursor, the logo. Positions are Quartz global points. Advanced at
/// 60 Hz by `OverlayController`; views read `pose` and the published fields.
///
/// The cursor lives in the Strip (`home`). It leaves only to act or point,
/// flies to the target on a gentle curve, waits there a moment, and flies
/// back. It never follows or sits next to the user's own pointer.
public final class FlickModel: ObservableObject {
    public struct Pose: Equatable {
        public var tip: CGPoint = .zero
        public var scale: Double = 1
        public var time: Double = 0
    }

    /// A line heard (the user's words, live) or said (Flick's answer).
    public struct Utterance: Equatable {
        public enum Style: Equatable { case transcript, say }
        public var text: String
        public var style: Style
        public var start: Double
        /// Heard, and not meant for Flick: shown dimmed for a moment, never
        /// as a request or as what a task was about.
        public var quiet = false
        /// Quiet, and a request Flick left alone because the computer plays
        /// sound: the strip adds that "Flick" first does it.
        public var needsName = false
        /// Characters visible at `time` (type-on 22 ms per char, capped 0.9 s).
        public func visible(at time: Double) -> Int {
            guard style == .say else { return text.count }
            let per = min(0.022, 0.9 / Double(max(1, text.count)))
            return min(text.count, max(0, Int((time - start) / per)))
        }
        public func expired(at time: Double) -> Bool {
            guard style == .say else { return false }
            let typed = min(0.9, 0.022 * Double(text.count))
            let words = Double(text.split(separator: " ").count)
            return time > start + typed + 3 + 0.04 * words + Theme.Duration.slow
        }
        public func opacity(at time: Double) -> Double {
            guard style == .say else { return 1 }
            let typed = min(0.9, 0.022 * Double(text.count))
            let words = Double(text.split(separator: " ").count)
            let fadeStart = start + typed + 3 + 0.04 * words
            return time < fadeStart ? 1 : max(0, 1 - (time - fadeStart) / Theme.Duration.slow)
        }
    }

    public struct Confirm: Equatable {
        public var id: String
        public var summary: String
        public var total: Double
        public var start: Double
        public var pausedFor: Double = 0
        public var hoverStart: Double?
        public func remaining(at time: Double) -> Double {
            let paused = pausedFor + (hoverStart.map { time - $0 } ?? 0)
            return max(0, total - (time - start - paused))
        }
    }

    /// A drawing on the overlay. Shapes: circle, rect (inspect), highlight,
    /// arrow (from `rect.origin` to `end`), label (a bubble next to `rect`),
    /// text. Fades out over its last `fade` seconds.
    public struct Ink: Identifiable, Equatable {
        public var id = UUID()
        public var shape: String
        public var rect: CGRect  // global points
        public var color: Color
        public var until: Double
        public var text: String?
        /// Arrow head, global points.
        public var end: CGPoint?
        /// Draw only inside these rects (the target app's windows, global
        /// points); nil draws anywhere.
        public var clip: [CGRect]?
        public var fade: Double = 0.8

        public func opacity(at t: Double) -> Double {
            guard fade > 0 else { return t < until ? 1 : 0 }
            return max(0, min(1, (until - t) / fade))
        }
    }

    /// How long Guide ink and points stay up (seconds), fading at the end.
    public static let guideInkSeconds = 6.0

    @Published public var state: FlickState = .idle
    @Published public var labelText: String = ""
    @Published public private(set) var pose = Pose()
    @Published public var bubble: Utterance?
    @Published public var confirm: Confirm?
    @Published public var micLevel: Double = 0
    @Published public var ink: [Ink] = []
    /// Settings > Show Flick's cursor. Off: actions still run, nothing flies.
    @Published public var visible = true
    @Published public private(set) var ripple: (point: CGPoint, time: Double)? {
        didSet {}
    }
    /// The cursor is out of the Strip (flying, pointing, or parked on a target).
    @Published public private(set) var away = false

    /// Where the cursor docks: the mark in the Strip (global points, the
    /// tip's position). Set by the Strip when it is placed.
    public var home: CGPoint = CGPoint(x: 0, y: 0) {
        didSet { if !away && flight == nil { pose.tip = home } }
    }
    public var onStop: (() -> Void)?
    public var onConfirm: ((String, Bool) -> Void)?

    var flight: Flight?
    /// The flight in the air is the way home: on landing the cursor docks.
    var goingHome = false
    /// When a parked cursor goes home (the last action's landing + linger),
    /// once no task runs.
    var returnAt: Double?
    /// A task runs, its planning and waiting included: the cursor rests where
    /// it last acted and the next flight starts there. It goes home once,
    /// `Theme.Cursor.taskEndLinger` after this turns off.
    public var taskRunning = false {
        didSet {
            if taskRunning { idleSince = nil }
            if oldValue, !taskRunning, away, flight == nil { returnAt = Self.now + Theme.Cursor.taskEndLinger }
        }
    }
    /// A running task with nothing to show for this long (no label, no line)
    /// is taken as over: the cursor is never left out.
    static let strandedAfter = 15.0
    var idleSince: Double?
    /// Where the cursor settles after an action: beside what it clicked, not on it.
    var rest: (point: CGPoint, at: Double)?
    var landing: [(Double, () -> Void)] = []
    var lastAdvance: Double = 0
    var lastStateChange: Double = 0
    var stateReset: Double?
    var rawLevel: Double = 0

    public init() {
        pose.tip = home
    }

    public static var now: Double { CACurrentMediaTime() }

    // MARK: - Commands from the session

    public func setLabel(_ label: String, detail: String? = nil) {
        let s = FlickState(label: label)
        set(state: s, text: s == .working ? String((detail ?? label).prefix(28)) : (s == .idle ? "" : label))
    }

    public func set(state s: FlickState, text: String? = nil) {
        let changed = s != state
        state = s
        labelText = text ?? s.word
        if changed {
            lastStateChange = Self.now
            Announcer.shared.announce("Flick is \(labelText.isEmpty ? "idle" : labelText)")
        }
        stateReset = (s == .error || s == .done) ? Self.now + 4 : nil
        if s != .waiting, let c = confirm {
            // Never drop a pending confirmation silently: the brain is blocked
            // on the reply. Leaving the waiting state answers no.
            confirm = nil
            cancelPreview()  // the previewed line will not run
            onConfirm?(c.id, false)
        }
    }

    /// A few plain words on the Strip: 40 characters at most, never cut mid-word.
    public func showError(_ text: String) { set(state: .error, text: CompanionNotice.fit(text)) }

    public func say(_ text: String) { bubble = Utterance(text: text, style: .say, start: Self.now) }
    public func transcript(_ text: String) { bubble = Utterance(text: text, style: .transcript, start: Self.now) }

    /// How long words that were not meant for Flick stay on the strip.
    public static let overheardFor: TimeInterval = 1.6

    /// The same for a request left alone because of sound: long enough to
    /// read what to say instead.
    public static let needsNameFor: TimeInterval = 5

    /// Words the open microphone heard that Flick does nothing with: dimmed,
    /// and gone after a moment unless something else took the line.
    /// `needsName`: they were a request, and "Flick" in front would do it.
    public func overheard(_ text: String, needsName: Bool = false) {
        let u = Utterance(text: text, style: .transcript, start: Self.now, quiet: true, needsName: needsName)
        bubble = u
        DispatchQueue.main.asyncAfter(deadline: .now() + (needsName ? Self.needsNameFor : Self.overheardFor)) { [weak self] in
            if self?.bubble == u { self?.bubble = nil }
        }
    }

    /// Who answered the confirmation pill; logged with every approval.
    public enum ConfirmSource: String, Sendable {
        case click, key
        case accessibility = "accessibility action"
        case program  // Flick itself: a time-out, a state change, a demo
    }

    /// No approval counts in the first `approveSettle` seconds of a pill: an
    /// input already on its way (a Return from the agent's typed line, a
    /// click near where the pill appears) cannot press it.
    public static let approveSettle = 0.5
    var clock: () -> Double = { FlickModel.now }
    /// Why the input being handled now cannot be the user's (it was posted
    /// by Flick, or the executor is acting), or nil.
    var injectedReason: () -> String? = { FlickModel.liveInjectedReason() }
    /// Local log lines (approvals and ignored approvals, with their source).
    public var onLog: ((String) -> Void)?

    static func liveInjectedReason() -> String? {
        if let e = (NSApp as NSApplication?)?.currentEvent, InjectedInput.isOurs(e.cgEvent) {
            return "the event was posted by Flick"
        }
        return InjectedInput.shared.posting ? "Flick was posting input" : nil
    }

    /// Why this approval does not count, or nil.
    static func approvalRefusal(sinceShown: Double, injected: String?) -> String? {
        if sinceShown < approveSettle { return "it came less than \(approveSettle) s after the pill appeared" }
        return injected
    }

    public func requestConfirm(id: String, summary: String, countdown: Double) {
        confirm = Confirm(id: id, summary: summary, total: max(1, countdown), start: clock())
        set(state: .waiting, text: "Waiting for you")
        Announcer.shared.announce("Flick wants to \(summary.lowercased()) in \(Int(countdown)) seconds", high: true)
    }

    /// A "no" always counts. A "yes" counts only from the user: never in the
    /// first `approveSettle` seconds, never from input Flick posted.
    public func answerConfirm(_ approved: Bool, source: ConfirmSource = .program) {
        guard let c = confirm else { return }
        if approved {
            if let why = Self.approvalRefusal(sinceShown: clock() - c.start, injected: injectedReason()) {
                onLog?("confirmation \(c.id): approval by \(source.rawValue) ignored: \(why)")
                return
            }
            onLog?("confirmation \(c.id) approved (\(source.rawValue))")
        }
        confirm = nil
        if !approved { cancelPreview() }  // declined or timed out: the previewed line will not run
        onConfirm?(c.id, approved)
        set(state: approved ? .working : .idle)
    }

    public func hoverConfirm(_ inside: Bool) {
        guard var c = confirm else { return }
        let t = Self.now
        if inside, c.hoverStart == nil { c.hoverStart = t }
        if !inside, let h = c.hoverStart { c.pausedFor += t - h; c.hoverStart = nil }
        confirm = c
    }

    public func setMicLevel(_ level: Double) { rawLevel = min(1, max(0, level)) }

    public func draw(_ i: Ink) {
        ink.append(i)
        if ink.count > 24 { ink.removeFirst(ink.count - 24) }
    }

    /// `clear`, and Esc: every drawing goes at once.
    public func clearInk() {
        if !ink.isEmpty { ink.removeAll() }
        holdUntil = nil
        pointingLabel = nil
        tracePath = nil
    }

    /// While set and in the future, the companion stays where it landed
    /// instead of following the pointer (a Guide point).
    public private(set) var holdUntil: Double?

    public private(set) var pointingLabel: String?
    var landedLabel: String? { flight == nil && holdUntil != nil ? pointingLabel : nil }

    /// Guide: fly to a target and stay there for `hold` seconds. The user's
    /// real pointer never moves: only the overlay does.
    public func point(to target: CGPoint, label: String? = nil, hold: Double = FlickModel.guideInkSeconds) {
        fly(to: target)
        let words = label?.split(whereSeparator: { $0.isWhitespace }).joined(separator: " ") ?? ""
        pointingLabel = words.isEmpty ? "Right here" : String(words.prefix(32))
        holdUntil = Self.now + hold + (flight?.duration ?? 0)
    }

    /// The current flight (or where it parked) is a gate preview: nothing was
    /// clicked, so it lands with no ripple and `cancelPreview` takes it back.
    public private(set) var previewing = false
    /// Whether the current flight ends with a click ripple.
    var flightRipples = true

    /// The gate is deciding a line that acts at `target`: fly there now, as
    /// feedback only. No ripple on landing; the line itself, if it comes,
    /// flies again with the normal `fly(to:)`.
    public func preview(to target: CGPoint) {
        fly(to: target)
        flightRipples = false
        previewing = true
    }

    /// The previewed line will not run (blocked, declined, timed out, stopped,
    /// or dropped by the brain). No ripple. While the task goes on the cursor
    /// rests there for the next line; otherwise it goes home to the Strip.
    public func cancelPreview(pointer: CGPoint = .zero) {
        guard previewing else { return }
        previewing = false
        holdUntil = nil
        if taskRunning {
            flightRipples = false  // still in the air: it lands as nothing
            if flight == nil { rest = (Self.beside(pose.tip), Self.now) }
        } else {
            goHome()
        }
    }

    /// Off to the lower right, so the cursor does not cover what it clicked.
    static func beside(_ p: CGPoint) -> CGPoint {
        CGPoint(x: p.x + Theme.Cursor.restOffset.width, y: p.y + Theme.Cursor.restOffset.height)
    }

    /// Back to the Strip (no ripple); docks on landing.
    public func goHome() {
        returnAt = nil
        rest = nil
        flightRipples = false
        guard away || flight != nil else { return }
        if Theme.Motion.reduce || !visible {
            flight = nil
            goingHome = false
            pose.tip = home
            pose.scale = 1
            away = false
            return
        }
        flight = Flight.plan(from: pose.tip, to: home, at: Self.now)
        goingHome = true
    }

    /// Fly the tip to a global point; `then` runs 50 ms after landing (the click).
    public func fly(to target: CGPoint, then: (() -> Void)? = nil) {
        let t = Self.now
        holdUntil = nil
        pointingLabel = nil
        previewing = false
        flightRipples = true
        goingHome = false
        returnAt = nil
        rest = nil
        away = true
        if Theme.Motion.reduce {
            pose.tip = target
            flight = nil
            if let then { landing.append((t + 0.15, then)) }
            return
        }
        flight = Flight.plan(from: pose.tip, to: target, at: t)
        if let then, let f = flight { landing.append((f.startTime + f.duration + 0.05, then)) }
    }

    /// Ink: fly to the start of `points`, then move along them for `duration`
    /// seconds, like a hand holding the pen. Returns when the ink starts
    /// (seconds from now). Reduce Motion: no flight, no trace, 0.
    @discardableResult
    public func trace(_ points: [CGPoint], duration: Double) -> Double {
        guard let first = points.first, !Theme.Motion.reduce else { return 0 }
        fly(to: first)
        let t = Self.now
        let begin = (flight.map { $0.startTime + $0.duration } ?? t) + 0.05
        tracePath = (points, begin, duration)
        holdUntil = begin + duration + 1.5
        return begin - t
    }

    var tracePath: (points: [CGPoint], start: Double, duration: Double)?

    /// Async variant for the executor: returns once the cursor has landed.
    public func flyAndLand(to target: CGPoint) async {
        await withCheckedContinuation { (c: CheckedContinuation<Void, Never>) in
            DispatchQueue.main.async { self.fly(to: target) { c.resume() } }
        }
    }

    public func clickRipple(at p: CGPoint) { ripple = (p, Self.now) }

    // MARK: - Frame step

    /// One frame. `pointer` is the user's pointer: never followed, kept for
    /// callers that pass it.
    public func advance(pointer: CGPoint = .zero, now t: Double = FlickModel.now) {
        let dt = lastAdvance == 0 ? 1.0 / 60 : min(0.05, t - lastAdvance)
        lastAdvance = t
        var p = pose
        p.time = t
        // mic level: 40 ms attack, 180 ms release
        let tau = rawLevel > micLevel ? 0.04 : 0.18
        let lv = micLevel + (rawLevel - micLevel) * (1 - exp(-dt / tau))
        if abs(lv - micLevel) > 0.002 { micLevel = lv }

        if let tr = tracePath, t >= tr.start, flight.map({ $0.finished(at: t) }) ?? true {
            flight = nil  // landed on the pen's start
            let done = t >= tr.start + tr.duration
            p.tip = (done ? tr.points.last : Polyline.point(tr.points, at: (t - tr.start) / max(tr.duration, 0.01))) ?? p.tip
            p.scale = 1
            if done { tracePath = nil }
        } else if let f = flight {
            let pz = f.pose(at: t)
            p.tip = pz.point
            p.scale = pz.scale
            if f.finished(at: t) {
                flight = nil
                p.scale = 1
                if goingHome {
                    goingHome = false
                    p.tip = home
                    away = false
                } else {
                    if flightRipples { clickRipple(at: f.end) }
                    returnAt = t + Theme.Cursor.linger
                    if !previewing, holdUntil == nil { rest = (Self.beside(f.end), t + Theme.Cursor.restDelay) }
                }
            }
        } else if let r = rest, away {
            if t >= r.at {
                let k = Theme.Motion.reduce ? 1 : 1 - exp(-dt / 0.09)
                p.tip.x += (r.point.x - p.tip.x) * k
                p.tip.y += (r.point.y - p.tip.y) * k
                if hypot(r.point.x - p.tip.x, r.point.y - p.tip.y) < 0.2 { (p.tip, rest) = (r.point, nil) }
            }
        } else if !away {
            p.tip = home  // docked: follows the Strip, never the pointer
        }
        // landing callbacks
        if !landing.isEmpty {
            let due = landing.filter { $0.0 <= t }
            landing.removeAll { $0.0 <= t }
            due.forEach { $0.1() }
        }
        if let r = stateReset, t > r { stateReset = nil; set(state: .idle, text: "") }
        if let b = bubble, b.expired(at: t) { bubble = nil }
        if let c = confirm, c.remaining(at: t) <= 0 { answerConfirm(false) }  // time-out means no
        if ink.contains(where: { $0.until < t }) { ink.removeAll { $0.until < t } }
        if let h = holdUntil, t >= h { holdUntil = nil; pointingLabel = nil; returnAt = t }
        if let r = ripple, t - r.time > 0.6 { ripple = nil }
        pose = p
        // Parked on a target: home once it has waited, unless a point is
        // held, the pen is drawing, a confirmation is up, or it is previewing.
        // While a task runs it waits where it is for the next step.
        if taskRunning, state == .idle || state == .done {
            if let since = idleSince { if t - since > Self.strandedAfter { taskRunning = false } } else { idleSince = t }
        } else {
            idleSince = nil
        }
        if away, flight == nil, tracePath == nil, holdUntil == nil, confirm == nil, !previewing, !taskRunning,
           let r = returnAt, t >= r {
            goHome()
        }
    }
}

/// VoiceOver announcements, throttled to one per 1.5 s (high priority skips the throttle).
public final class Announcer {
    public static let shared = Announcer()
    var last: Double = 0
    public func announce(_ text: String, high: Bool = false) {
        let t = CACurrentMediaTime()
        guard high || t - last > 1.5 else { return }
        last = t
        let priority: NSAccessibilityPriorityLevel = high ? .high : .medium
        NSAccessibility.post(element: NSApp as Any, notification: .announcementRequested,
                             userInfo: [.announcement: text, .priority: priority.rawValue])
    }
}
