import CoreGraphics

/// Which element to bring into view to scroll a web page by accessibility:
/// the nearest one past the viewport's edge in the scroll direction. Pure
/// geometry (global points, y down), so it is tested without an app.
public enum ScrollPick {
    public enum Direction: String, Sendable { case up, down, left, right }

    static let edgeSlop: CGFloat = 4
    static let partialMargin: CGFloat = 2

    /// Index of the nearest candidate fully past the edge, else of the nearest
    /// one clipped by it (never a wrapper that spans the whole viewport), or nil.
    public static func nextOffscreen(viewport v: CGRect, candidates: [CGRect], direction: Direction) -> Int? {
        var strict: (Int, CGFloat)?
        var partial: (Int, CGFloat)?
        func keep(_ best: inout (Int, CGFloat)?, _ i: Int, _ d: CGFloat) { if best == nil || d < best!.1 { best = (i, d) } }
        for (i, c) in candidates.enumerated() where c.width > 0 && c.height > 0 {
            switch direction {
            case .down:
                if c.minY >= v.maxY - edgeSlop { keep(&strict, i, c.minY - v.maxY) }
                else if c.minY > v.minY + edgeSlop && c.maxY > v.maxY + partialMargin { keep(&partial, i, c.maxY - v.maxY) }
            case .up:
                if c.maxY <= v.minY + edgeSlop { keep(&strict, i, v.minY - c.maxY) }
                else if c.maxY < v.maxY - edgeSlop && c.minY < v.minY - partialMargin { keep(&partial, i, v.minY - c.minY) }
            case .right:
                if c.minX >= v.maxX - edgeSlop { keep(&strict, i, c.minX - v.maxX) }
                else if c.minX > v.minX + edgeSlop && c.maxX > v.maxX + partialMargin { keep(&partial, i, c.maxX - v.maxX) }
            case .left:
                if c.maxX <= v.minX + edgeSlop { keep(&strict, i, v.minX - c.maxX) }
                else if c.maxX < v.maxX - edgeSlop && c.minX < v.minX - partialMargin { keep(&partial, i, v.minX - c.minX) }
            }
        }
        return strict?.0 ?? partial?.0
    }

    /// The element to bring into view to move about one page: the one past
    /// the edge in `direction` that reaches farthest while staying within
    /// `fraction` of a viewport beyond it (scrolling it into view moves the
    /// content by about that much). Else the nearest past the edge.
    public static func pageTarget(viewport v: CGRect, candidates: [CGRect], direction: Direction, fraction: CGFloat = 0.9) -> Int? {
        var best: (Int, CGFloat)?
        for (i, c) in candidates.enumerated() where c.width > 0 && c.height > 0 {
            let reach: CGFloat
            switch direction {
            case .down:
                guard c.minY >= v.maxY - edgeSlop, c.maxY <= v.maxY + fraction * v.height else { continue }
                reach = c.maxY - v.maxY
            case .up:
                guard c.maxY <= v.minY + edgeSlop, c.minY >= v.minY - fraction * v.height else { continue }
                reach = v.minY - c.minY
            case .right:
                guard c.minX >= v.maxX - edgeSlop, c.maxX <= v.maxX + fraction * v.width else { continue }
                reach = c.maxX - v.maxX
            case .left:
                guard c.maxX <= v.minX + edgeSlop, c.minX >= v.minX - fraction * v.width else { continue }
                reach = v.minX - c.minX
            }
            if best == nil || reach > best!.1 { best = (i, reach) }
        }
        return best?.0 ?? nextOffscreen(viewport: v, candidates: candidates, direction: direction)
    }

    /// Pages to scroll for a wheel amount of `points` in a viewport `extent` points tall (or wide): at least one.
    public static func pages(points: Double, extent: Double) -> Int {
        guard extent > 1 else { return 1 }
        return max(1, min(10, Int((abs(points) / extent).rounded())))
    }
}
