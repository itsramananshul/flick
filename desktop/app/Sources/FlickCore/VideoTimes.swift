import Foundation

/// Which moments of a video to show a model that looks for something in it.
public enum VideoTimes {
    public static let maxFrames = 64
    public static let maxSamples = 600
    /// Seconds of sound in one answer.
    public static let maxSound = 90.0
    public static let soundRate = 16_000

    /// `count` moments spread over start..end, each in the middle of its share.
    public static func spread(_ start: Double, _ end: Double, _ count: Int) -> [Double] {
        guard end > start, count > 0 else { return [] }
        let step = (end - start) / Double(count)
        return (0..<count).map { start + (Double($0) + 0.5) * step }
    }

    /// The samples (by index) that show the most of a video: the first of
    /// every scene, judged by how much each sample differs from the one
    /// before, and an even spread, so a long scene is not seen only once.
    /// `change[i]`: how much sample i differs from sample i-1 (`change[0]` is ignored).
    public static func telling(_ change: [Double], _ count: Int) -> [Int] {
        guard !change.isEmpty, count > 0 else { return [] }
        if change.count <= count { return Array(change.indices) }
        var kept = Set(spread(0, Double(change.count), max(1, count / 2)).map { min(Int($0), change.count - 1) })
        for i in change.indices.dropFirst().sorted(by: { (change[$0], -$0) > (change[$1], -$1) }) where kept.count < count { kept.insert(i) }
        return kept.sorted()
    }

    /// How much two pictures differ, 0...255: the mean over their brightness values.
    public static func difference(_ a: [UInt8], _ b: [UInt8]) -> Double {
        guard a.count == b.count, !a.isEmpty else { return 255 }
        return Double(zip(a, b).reduce(0) { $0 + abs(Int($1.0) - Int($1.1)) }) / Double(a.count)
    }
}
