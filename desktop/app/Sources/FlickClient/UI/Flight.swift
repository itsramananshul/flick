import CoreGraphics
import Foundation

/// The cursor's flight from S to T: a quadratic Bezier that always arcs over
/// (up the screen) to the target of an action. Coordinates are
/// Quartz global points (Y down). Pure math, unit tested.
public struct Flight: Equatable, Sendable {
    public var start: CGPoint
    public var control: CGPoint
    public var end: CGPoint
    public var duration: Double
    public var startTime: Double

    public static func plan(from s: CGPoint, to t: CGPoint, at time: Double) -> Flight {
        let dx = t.x - s.x, dy = t.y - s.y
        let d = hypot(dx, dy)
        let mid = CGPoint(x: (s.x + t.x) / 2, y: (s.y + t.y) / 2)
        let c = CGPoint(x: mid.x, y: mid.y - Theme.Buddy.arcLift(d))
        return Flight(start: s, control: c, end: t, duration: Theme.Buddy.flightDuration(d), startTime: time)
    }

    public static func easeInOutCubic(_ u: Double) -> Double {
        u * u * (3 - 2 * u)
    }

    /// Linear progress 0...1 at `time`.
    public func progress(at time: Double) -> Double { min(max((time - startTime) / duration, 0), 1) }
    public func finished(at time: Double) -> Bool { time >= startTime + duration }

    public func point(_ e: Double) -> CGPoint {
        let a = (1 - e) * (1 - e), b = 2 * (1 - e) * e, c = e * e
        return CGPoint(x: a * start.x + b * control.x + c * end.x, y: a * start.y + b * control.y + c * end.y)
    }

    public func tangent(_ e: Double) -> CGPoint {
        CGPoint(x: 2 * (1 - e) * (control.x - start.x) + 2 * e * (end.x - control.x),
                y: 2 * (1 - e) * (control.y - start.y) + 2 * e * (end.y - control.y))
    }

    /// Position, tilt (degrees) and scale of the cursor at `time`.
    public func pose(at time: Double) -> (point: CGPoint, tilt: Double, scale: Double) {
        let u = progress(at: time)
        let e = Self.easeInOutCubic(u)
        let tan = tangent(e)
        // The shape is already tilted left at rest. Use the shortest turn back
        // to that angle on landing, keeping the tip pinned throughout.
        let angle = atan2(tan.y, tan.x) * 180 / .pi + 90 - Theme.Buddy.restingAngle
        let turn = angle.remainder(dividingBy: 360)
        let settle = Self.easeInOutCubic(max(0, (u - 0.82) / 0.18))
        let moving = hypot(tan.x, tan.y) > 0.01
        return (point(e), moving ? turn * (1 - settle) : 0, moving ? 1 + 0.3 * sin(.pi * u) : 1)
    }

    /// Trail samples behind the cursor: (point, diameter, opacity), newest first.
    public func trail(at time: Double) -> [(CGPoint, CGFloat, Double)] {
        guard !finished(at: time) else { return [] }
        var out: [(CGPoint, CGFloat, Double)] = []
        let n = Theme.Buddy.trailSamples
        for i in 1...n {
            let t = time - Double(i) * Theme.Buddy.trailStep
            guard t > startTime else { break }
            let k = Double(i - 1) / Double(n - 1)
            out.append((point(Self.easeInOutCubic(progress(at: t))), CGFloat(7 - 6 * k), 0.45 * (1 - k)))
        }
        return out
    }
}
