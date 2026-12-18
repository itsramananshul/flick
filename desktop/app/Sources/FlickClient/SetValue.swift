import ApplicationServices
import FlickCore

extension Executor {
    static let setWait = 0.4
    static let setClicks = 3
    static let setSteps = 40

    /// `set #N "35%"`: puts a slider, a timeline or a volume control at a
    /// value and reads it back. Its own value first; a control that does not
    /// take one is clicked at the place, corrected by what it then shows, and
    /// stepped the rest of the way.
    func setValue(_ text: String, of node: AXNode, frame: [Double], mapping: Mapping?, clicks: Bool) -> ExecOutcome {
        func fail(_ why: String) -> ExecOutcome { ExecOutcome(ok: false, error: why, via: "none") }
        guard let wanted = Position(text) else { return fail("bad_command: set needs a value") }
        guard let lo = Self.double(node.attr(kAXMinValueAttribute)), let hi = Self.double(node.attr(kAXMaxValueAttribute)), hi > lo,
              let start = Self.double(node.attr(kAXValueAttribute)) else { return fail("set_no_range") }
        guard let target = wanted.target(min: lo, max: hi) else {
            return fail("set_out_of_range: it is at \(Position.shown(start, min: lo, max: hi, says: nil))")
        }
        let near = wanted.tolerance(min: lo, max: hi)
        let t = clock.now()
        func read() -> Double { Self.double(node.attr(kAXValueAttribute)) ?? start }
        func there() -> Bool { abs(read() - target) <= near }
        /// Waits until the control is there, or has moved and stands still.
        func settle(from old: Double) -> Double {
            let deadline = Date().addingTimeInterval(Self.setWait)
            var last = read()
            while !there(), Date() < deadline {
                usleep(40_000)
                let now = read()
                if now != old, now == last { break }
                last = now
            }
            return read()
        }
        var via = "ax-set"
        if !there(), node.isSettable(kAXValueAttribute) {
            if node.set(kAXValueAttribute, NSNumber(value: target)) { _ = settle(from: start) }
        }
        if !there(), clicks, let m = mapping, frame.count == 4, frame[2] > 4, frame[3] > 4 {
            let across = frame[2] >= frame[3]
            var part = (target - lo) / (hi - lo)
            for _ in 0..<Self.setClicks {
                let old = read()
                let x = across ? frame[0] + frame[2] * part : frame[0] + frame[2] / 2
                let y = across ? frame[1] + frame[3] / 2 : frame[1] + frame[3] * (1 - part)
                guard let shot = m.toShot(min(max(x, frame[0] + 1), frame[0] + frame[2] - 1), min(max(y, frame[1] + 1), frame[1] + frame[3] - 1)) else { break }
                let out = execute(.click(x: shot.x, y: shot.y, button: .left, count: 1), mapping: m)
                guard out.ok else { return out }
                via = "click-at-value"
                let now = settle(from: old)
                if there() || now == old { break }
                part = min(max(part + (target - now) / (hi - lo), 0), 1)
            }
        }
        if !there() {
            let step = read() < target ? kAXIncrementAction : kAXDecrementAction
            for _ in 0..<Self.setSteps where !there() {
                let old = read()
                guard node.actions.contains(step), (old < target) == (step == kAXIncrementAction), node.perform(step) else { break }
                usleep(20_000)
                if read() == old { break }
                via = "ax-step"
            }
        }
        let end = read()
        guard there() || abs(end - target) < abs(start - target) else { return fail("set_failed: it is still at \(Position.shown(end, min: lo, max: hi, says: nil))") }
        var out = ExecOutcome(ok: true, via: via, postedAt: t, observed: node.summary)
        out.observed["field_value"] = Position.shown(end, min: lo, max: hi, says: node.string(kAXValueDescriptionAttribute))
        if !there() { out.observed["read_back"] = "as near as it goes" }
        return out
    }

    private static func double(_ v: CFTypeRef?) -> Double? {
        if let n = v as? NSNumber { return n.doubleValue.isFinite ? n.doubleValue : nil }
        return (v as? String).flatMap(Double.init)
    }
}
