import AVFoundation
import Foundation
import Testing
@testable import FlickClient

/// Spoken replies: the on-device voice renders real audio for a `say` line.
/// Rendered to buffers with AVSpeechSynthesizer.write, never played.
/// FLICK_REPLY_WAV=<path> also writes the audio to a WAV there, so a
/// speech-to-text check can compare it with the reply text (README: Voice that stays on your Mac).
@Suite struct SpokenReplyTests {
    static let reply = "I typed hello"

    /// macOS can report completion to the delegate without sending the
    /// trailing empty PCM buffer. Finishing the stream twice is harmless.
    private final class Completion: NSObject, AVSpeechSynthesizerDelegate {
        let output: AsyncStream<AVAudioPCMBuffer>.Continuation

        init(_ output: AsyncStream<AVAudioPCMBuffer>.Continuation) { self.output = output }

        func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
            output.finish()
        }
    }

    /// Renders `u` and returns (frames, sample rate, peak 0...1).
    @MainActor static func render(_ u: AVSpeechUtterance, to path: String?) async -> (frames: Int, rate: Double, peak: Float) {
        let synth = AVSpeechSynthesizer()
        let (buffers, output) = AsyncStream<AVAudioPCMBuffer>.makeStream()
        let completion = Completion(output)
        synth.delegate = completion
        let deadline = Task {
            try await Task.sleep(for: .seconds(10))
            Issue.record("AVSpeechSynthesizer did not finish within 10 seconds")
            output.finish()
        }
        defer {
            deadline.cancel()
            withExtendedLifetime((synth, completion)) {}
        }
        synth.write(u) { buffer in
            guard let pcm = buffer as? AVAudioPCMBuffer, pcm.frameLength > 0 else {
                output.finish()
                return
            }
            output.yield(pcm)
        }
        var frames = 0, rate = 0.0
        var peak: Float = 0
        var file: AVAudioFile?
        for await pcm in buffers {
            frames += Int(pcm.frameLength)
            rate = pcm.format.sampleRate
            if let ch = pcm.floatChannelData?[0] {
                for i in 0..<Int(pcm.frameLength) { peak = max(peak, abs(ch[i])) }
            } else if let ch = pcm.int16ChannelData?[0] {
                for i in 0..<Int(pcm.frameLength) { peak = max(peak, abs(Float(ch[i]) / 32768)) }
            }
            if let path {
                if file == nil {
                    file = try? AVAudioFile(forWriting: URL(fileURLWithPath: path), settings: pcm.format.settings,
                                            commonFormat: pcm.format.commonFormat, interleaved: pcm.format.isInterleaved)
                }
                try? file?.write(from: pcm)
            }
        }
        return (frames, rate, peak)
    }

    @Test func onDeviceVoiceRendersTheReply() async throws {
        let speech = SystemSpeech()
        #expect(speech.utterance("   ") == nil)  // a blank line is never spoken
        let u = try #require(speech.utterance("  \(Self.reply)\n"))
        #expect(u.speechString == Self.reply)
        let out = ProcessInfo.processInfo.environment["FLICK_REPLY_WAV"]
        let r = await Self.render(u, to: out)
        try #require(r.rate > 0)
        let seconds = Double(r.frames) / r.rate
        // Three words at normal speed: well under a second is silence or a
        // stub, several seconds a stuck voice.
        #expect(seconds > 0.4 && seconds < 5, "rendered \(seconds) s")
        #expect(r.peak > 0.05, "peak \(r.peak): the audio is not silent")
    }
}
