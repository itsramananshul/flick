import Foundation
import Testing
@testable import FlickClient

/// Always listening asks the reply voice whether it is speaking (a stricter
/// bar for barge-in while it is), and stops it the moment the user talks.
private final class CountingSink: PCMSink {
    var played = 0
    func play(_ pcm: Data) { played += pcm.count }
    func flush() {}
}

private final class Clock: @unchecked Sendable {
    var t: TimeInterval = 100
}

@Test func cloudVoiceSaysItIsSpeakingUntilItsAudioHasPlayed() async {
    let sink = CountingSink()
    let clock = Clock()
    let second = Data(repeating: 1, count: 48_000)  // 1 s of PCM16 at 24 kHz
    let tts = OpenAISpeech(key: "k", sink: sink, fetch: { _ in
        AsyncThrowingStream { c in
            c.yield(second)
            c.finish()
        }
    })
    tts.now = { clock.t }
    #expect(!tts.isSpeaking)
    tts.speak("one second of speech")
    let end = Date().addingTimeInterval(2)
    while sink.played < 48_000 && Date() < end { try? await Task.sleep(nanoseconds: 5_000_000) }
    try? await Task.sleep(nanoseconds: 50_000_000)  // the worker finishes the line
    #expect(sink.played == 48_000)
    #expect(tts.isSpeaking, "the player still has a second of audio")
    clock.t += 1.1
    #expect(!tts.isSpeaking, "the audio has played out")
    clock.t -= 1.1
    #expect(tts.isSpeaking)
    tts.stop()  // barge-in
    #expect(!tts.isSpeaking)
}

@Test func otherVoicesSayTheyAreNotSpeakingByDefault() {
    final class Silent: SpeechEngine {
        let name = "silent"
        func speak(_ text: String) {}
        func stop() {}
    }
    #expect(!Silent().isSpeaking)
}
