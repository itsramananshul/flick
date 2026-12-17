import CoreGraphics
import Foundation

/// The cursor's flight from S to T: a quadratic Bezier that bows gently to
/// one side of the straight line (upward for a sideways flight, to the
/// right for a straight drop from the Strip). Coordinates are Quartz global
/// points (Y down). Pure math, unit tested.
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
        var c = mid
        if d > 0.5 {
            // The normal to the path, turned so it points up the screen (or right).
            var n = CGPoint(x: -dy / d, y: dx / d)
            if n.y > 0 || (abs(n.y) < 1e-9 && n.x < 0) { n = CGPoint(x: -n.x, y: -n.y) }
            let lift = Theme.Cursor.arcLift(d)
            c = CGPoint(x: mid.x + n.x * lift, y: mid.y + n.y * lift)
        }
        return Flight(start: s, control: c, end: t, duration: Theme.Cursor.flightDuration(d), startTime: time)
    }

    /// Smooth start, longer settle: the cursor arrives and eases in.
    public static func ease(_ u: Double) -> Double {
        let x = min(max(u, 0), 1)
        return x < 0.5 ? 4 * x * x * x : 1 - pow(-2 * x + 2, 3) / 2
    }

    /// Linear progress 0...1 at `time`.
    public func progress(at time: Double) -> Double { min(max((time - startTime) / duration, 0), 1) }
    public func finished(at time: Double) -> Bool { time >= startTime + duration }

    public func point(_ e: Double) -> CGPoint {
        let a = (1 - e) * (1 - e), b = 2 * (1 - e) * e, c = e * e
        return CGPoint(x: a * start.x + b * control.x + c * end.x, y: a * start.y + b * control.y + c * end.y)
    }

    /// Position and scale of the cursor at `time`. The mark never spins: it
    /// lifts a little in flight (scale) and settles to 1 on landing.
    public func pose(at time: Double) -> (point: CGPoint, scale: Double) {
        let u = progress(at: time)
        let moving = hypot(end.x - start.x, end.y - start.y) > 0.5
        return (point(Self.ease(u)), moving ? 1 + 0.1 * sin(.pi * u) : 1)
    }
}
