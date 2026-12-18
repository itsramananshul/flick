import AVFoundation
import FlickClient
import Foundation
import Testing

/// `FLICK_TEST_AUDIO`: a file heard in place of the microphone. No audio
/// device is opened; the files are written here, in a temporary folder.
private func writeTone(seconds: Double, rate: Double, channels: AVAudioChannelCount) throws -> URL {
    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("flick-recorded-\(UUID().uuidString).wav")
    let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate,
                                   AVNumberOfChannelsKey: channels, AVLinearPCMBitDepthKey: 16,
                                   AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false]
    let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
    let frames = AVAudioFrameCount(seconds * rate)
    let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: frames)!
    buf.frameLength = frames
    for ch in 0..<Int(channels) {
        for i in 0..<Int(frames) { buf.floatChannelData![ch][i] = Float(0.3 * sin(2 * Double.pi * 300 * Double(i) / rate)) }
    }
    try file.write(from: buf)
    return url
}

@Test func onlyTheVariableTurnsTheRecordingOn() {
    #expect(TestAudio.file(env: [:]) == nil)
    #expect(TestAudio.microphone(env: [:]) == nil)
    #expect(TestAudio.file(env: ["FLICK_TEST_AUDIO": ""]) == nil)
    #expect(TestAudio.file(env: ["FLICK_TEST_AUDIO": "/tmp/open.wav"])?.path == "/tmp/open.wav")
    #expect(TestAudio.file(env: ["FLICK_TEST_AUDIO": "~/x.wav"])?.path == NSHomeDirectory() + "/x.wav")
    #expect(TestAudio.microphone(env: ["FLICK_TEST_AUDIO": "/tmp/open.wav"])?.file.path == "/tmp/open.wav")
}

@Test func anyRateAndChannelCountBecomes24kHzMono() throws {
    for (rate, channels) in [(16_000.0, AVAudioChannelCount(1)), (44_100, 2), (24_000, 1)] {
        let url = try writeTone(seconds: 0.5, rate: rate, channels: channels)
        defer { try? FileManager.default.removeItem(at: url) }
        let s = try RecordedMicrophone.samples(of: url)
        #expect(abs(s.count - 12_000) <= 64, "\(rate) Hz × \(channels): \(s.count) samples")
        #expect(AudioLevel.rms(s) > 0.1, "the tone survives the conversion")
    }
}

@Test func theRecordingArrivesInMicrophoneChunksThenEnds() throws {
    let url = try writeTone(seconds: 0.3, rate: 16_000, channels: 1)
    defer { try? FileManager.default.removeItem(at: url) }
    let expected = try RecordedMicrophone.samples(of: url)
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    var chunks: [Data] = []
    let lock = NSLock()
    let done = DispatchSemaphore(value: 0)
    mic.onChunk = { d in lock.withLock { chunks.append(d) } }
    mic.onFinished = { done.signal() }
    try mic.start()
    #expect(done.wait(timeout: .now() + 5) == .success)
    mic.stop()
    let got = lock.withLock { chunks }
    #expect(got.allSatisfy { $0.count == 960 * 2 }, "40 ms of 24 kHz PCM16 each")
    let heard = got.flatMap { d in
        stride(from: 0, to: d.count, by: 2).map { Int16(bitPattern: UInt16(d[$0]) | UInt16(d[$0 + 1]) << 8) }
    }
    #expect(Array(heard.prefix(expected.count)) == expected)
    #expect(heard.dropFirst(expected.count).allSatisfy { $0 == 0 }, "then silence")
}

@Test func aMissingFileFailsLikeAMissingMicrophone() {
    let mic = RecordedMicrophone(file: URL(fileURLWithPath: "/nonexistent/flick-test.wav"))
    #expect(throws: (any Error).self) { try mic.start() }
}
