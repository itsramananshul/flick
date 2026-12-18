import AVFoundation
import Testing
@testable import FlickClient
@testable import FlickCore

@Suite struct VideoTimesTests {
    @Test func spreadsEvenly() {
        #expect(VideoTimes.spread(0, 10, 5) == [1, 3, 5, 7, 9])
        #expect(VideoTimes.spread(3, 3, 5).isEmpty && VideoTimes.spread(0, 10, 0).isEmpty)
    }

    @Test func keepsTheStartOfEveryScene() {
        var change = [Double](repeating: 1, count: 100)
        change[17] = 80; change[61] = 90
        let t = VideoTimes.telling(change, 10)
        #expect(t.count == 10 && t.contains(17) && t.contains(61) && t == t.sorted())
        #expect(VideoTimes.telling([0, 5, 5], 10) == [0, 1, 2])
    }
}

@Suite struct VideoReaderTests {
    /// Ten seconds at 10 pictures a second: grey, and white from 6.2 s on.
    static func film() async throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("flick-\(UUID().uuidString).mov")
        let w = try AVAssetWriter(outputURL: url, fileType: .mov)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264, AVVideoWidthKey: 160, AVVideoHeightKey: 96,
        ])
        let pool = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA, kCVPixelBufferWidthKey as String: 160, kCVPixelBufferHeightKey as String: 96,
        ])
        w.add(input)
        #expect(w.startWriting())
        w.startSession(atSourceTime: .zero)
        for i in 0..<100 {
            while !input.isReadyForMoreMediaData { try await Task.sleep(nanoseconds: 2_000_000) }
            var b: CVPixelBuffer?
            CVPixelBufferCreate(nil, 160, 96, kCVPixelFormatType_32BGRA, nil, &b)
            let px = try #require(b)
            CVPixelBufferLockBaseAddress(px, [])
            memset(CVPixelBufferGetBaseAddress(px)!, i < 62 ? 40 : 250, CVPixelBufferGetDataSize(px))
            CVPixelBufferUnlockBaseAddress(px, [])
            #expect(pool.append(px, withPresentationTime: CMTime(value: CMTimeValue(i), timescale: 10)))
        }
        input.markAsFinished()
        await w.finishWriting()
        return url
    }

    @Test func showsWhereTheSceneChanges() async throws {
        let url = try await Self.film()
        defer { try? FileManager.default.removeItem(at: url) }
        let all = await VideoReader.answer(VideoQuery(query_id: "v", path: url.path, count: 6, edge: 64, distinct: true), known: [url.path])
        #expect(all.error == nil && abs((all.duration ?? 0) - 10) < 0.2 && all.frames.count == 6)
        #expect(all.frames.contains { $0.t > 6.2 && $0.t < 6.9 }, "\(all.frames.map(\.t))")
        let part = await VideoReader.answer(VideoQuery(query_id: "v", path: url.path, start: 6, end: 7, count: 10, edge: 64), known: [url.path])
        #expect(part.frames.count == 10 && abs(part.frames[0].t - 6.05) < 0.001)
    }

    @Test func readsOnlyAFileItNamedItself() async throws {
        let url = try await Self.film()
        defer { try? FileManager.default.removeItem(at: url) }
        #expect(await VideoReader.answer(VideoQuery(query_id: "v", path: url.path, count: 4), known: []).error == "not_the_users_file")
        let text = url.deletingPathExtension().appendingPathExtension("txt").path
        #expect(await VideoReader.answer(VideoQuery(query_id: "v", path: text, count: 4), known: [text]).error == "not_a_video")
        #expect(await VideoReader.answer(VideoQuery(query_id: "v", path: "/tmp/none.mov", count: 4), known: ["/tmp/none.mov"]).error == "cannot_read")
    }
}
