import AVFoundation
import FlickCore
import Foundation
import ImageIO
import UniformTypeIdentifiers

/// `video.query`: small pictures out of a video file, so that finding a
/// moment in it does not need the app to be dragged through the whole of it.
/// Read only, on this Mac, and only a file this client itself named before as
/// the one a request is about (`context.result`: the selected file or the
/// document in front).
enum VideoReader {
    static let maxBytes = 5 * 1024 * 1024
    static let grid = 24

    static func answer(_ q: VideoQuery, known: Set<String>) async -> VideoResult {
        var out = VideoResult(query_id: q.query_id)
        func refused(_ why: String) -> VideoResult { out.error = why; return out }
        guard known.contains(q.path) else { return refused("not_the_users_file") }
        let url = URL(fileURLWithPath: (q.path as NSString).expandingTildeInPath)
        guard let type = UTType(filenameExtension: url.pathExtension), type.conforms(to: .movie) || type.conforms(to: .video) else { return refused("not_a_video") }
        let asset = AVURLAsset(url: url)
        guard let track = try? await asset.loadTracks(withMediaType: .video).first,
              let length = try? await asset.load(.duration), length.seconds.isFinite, length.seconds > 0 else { return refused("cannot_read") }
        out.duration = length.seconds
        out.fps = (try? await track.load(.nominalFrameRate)).map(Double.init)
        let start = min(max(q.start ?? 0, 0), length.seconds), end = min(max(q.end ?? length.seconds, start), length.seconds)
        let count = min(max(q.count, 1), VideoTimes.maxFrames)
        var times = VideoTimes.spread(start, end, count)
        if end == start { times = [start] }
        if q.distinct == true, end > start {
            let samples = VideoTimes.spread(start, end, min(VideoTimes.maxSamples, max(count, Int((end - start) / 0.5))))
            let slack = samples.count > 1 ? (samples[1] - samples[0]) / 2 : 0
            let looks = await pictures(of: asset, at: samples, edge: 64, slack: slack)
            var change: [Double] = [], last: [UInt8]?
            for s in samples {
                let g = looks[s].map(brightness)
                change.append(last.flatMap { l in g.map { VideoTimes.difference(l, $0) } } ?? 0)
                last = g ?? last
            }
            times = VideoTimes.telling(change, count).map { samples[$0] }
        }
        let edge = min(max(q.edge ?? 320, 64), 1280)
        let shown = await pictures(of: asset, at: times, edge: edge, slack: 0)
        var bytes = 0
        for t in times {
            guard let image = shown[t], let jpeg = jpeg(image) else { continue }
            bytes += jpeg.count
            if bytes > maxBytes { break }
            out.frames.append(VideoFrame(t: (t * 1000).rounded() / 1000, jpeg: jpeg.base64EncodedString()))
        }
        return out.frames.isEmpty ? refused("cannot_read") : out
    }

    /// By the moment asked for; one that cannot be read is left out.
    private static func pictures(of asset: AVAsset, at times: [Double], edge: Int, slack: Double) async -> [Double: CGImage] {
        let gen = AVAssetImageGenerator(asset: asset)
        gen.appliesPreferredTrackTransform = true
        gen.maximumSize = CGSize(width: edge, height: edge)
        gen.requestedTimeToleranceBefore = CMTime(seconds: slack, preferredTimescale: 600)
        gen.requestedTimeToleranceAfter = CMTime(seconds: slack, preferredTimescale: 600)
        let asked = times.map { CMTime(seconds: $0, preferredTimescale: 6000) }
        let back = Dictionary(zip(asked.map(\.value), times), uniquingKeysWith: { a, _ in a })
        var out: [Double: CGImage] = [:]
        for await r in gen.images(for: asked) {
            if Task.isCancelled { break }
            if case .success(let at, let image, _) = r, let t = back[at.value] { out[t] = image }
        }
        return out
    }

    static func brightness(_ image: CGImage) -> [UInt8] {
        var px = [UInt8](repeating: 0, count: grid * grid)
        px.withUnsafeMutableBytes { raw in
            guard let ctx = CGContext(data: raw.baseAddress, width: grid, height: grid, bitsPerComponent: 8, bytesPerRow: grid,
                                      space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return }
            ctx.interpolationQuality = .medium
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: grid, height: grid))
        }
        return px
    }

    private static func jpeg(_ image: CGImage) -> Data? {
        let data = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(data, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dest, image, [kCGImageDestinationLossyCompressionQuality: 0.7] as CFDictionary)
        return CGImageDestinationFinalize(dest) ? data as Data : nil
    }
}
