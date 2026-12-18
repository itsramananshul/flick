import AVFoundation
import FlickClient
import FlickCore
import Foundation
import Testing
@testable import FlickApp

/// `FLICK_TEST_AUDIO` in the app: the first connection listens to the
/// recording as after the shortcut. No audio device opens, no brain runs.
@MainActor
private func rig(mic: any MicrophoneStreaming) -> AppState {
    KeychainStore.service = "dev.flick.desktop.recorded-speech-tests"
    let suite = "dev.flick.desktop.recorded-speech-tests"
    let store = UserDefaults(suiteName: suite)!
    store.removePersistentDomain(forName: suite)
    let s = AppState(store: store, mic: mic)
    s.keyIsSaved = { _ in false }
    s.speechModel = ""
    s.provider = "OpenAI"
    s.model = "gpt-6-luna"
    s.captureMode = .screen
    s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
    s.startAudioWatch = { _ in { } }
    s.session = ClientSession(config: SessionConfig())
    s.status = .connected
    return s
}

private func shortRecording() throws -> URL {
    let url = FileManager.default.temporaryDirectory
        .appendingPathComponent("flick-recorded-speech-\(UUID().uuidString).wav")
    let settings: [String: Any] = [AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000,
                                   AVNumberOfChannelsKey: 1, AVLinearPCMBitDepthKey: 16,
                                   AVLinearPCMIsFloatKey: false, AVLinearPCMIsBigEndianKey: false]
    let file = try AVAudioFile(forWriting: url, settings: settings, commonFormat: .pcmFormatFloat32, interleaved: false)
    let buf = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: 3_200)!
    buf.frameLength = 3_200
    for i in 0..<3_200 { buf.floatChannelData![0][i] = Float(0.3 * sin(Double(i) / 8)) }
    try file.write(from: buf)
    return url
}

/// A recording turns the microphone on once, the way a click does; with
/// `click`, only a real click does.
@MainActor @Test func theRecordingTurnsTheMicrophoneOnOnce() async throws {
    let url = try shortRecording()
    defer { try? FileManager.default.removeItem(at: url) }
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    let s = rig(mic: mic)
    s.startRecordedSpeech(.click)
    #expect(!s.handsFree, "a real click starts it")
    s.recordedSpeechStarted = false
    s.startRecordedSpeech(.button)
    #expect(s.handsFree && !s.listening && s.recording == nil, "the one mode: no request is recorded to be sent on a click")
    s.startRecordedSpeech(.button)
    #expect(s.handsFree, "once per launch: a reconnect does not turn it off again")
    #expect(TestAudio.talk(env: [:]) == .button && TestAudio.talk(env: ["FLICK_TEST_TALK": "click"]) == .click)
    s.stopHandsFree()
}

@MainActor @Test func alwaysListeningKeepsTheMicrophoneOpenAfterTheRecording() async throws {
    let url = try shortRecording()
    defer { try? FileManager.default.removeItem(at: url) }
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    let s = rig(mic: mic)
    s.startRecordedSpeech()
    #expect(s.handsFree)
    try await Task.sleep(for: .milliseconds(200))
    #expect(s.handsFree, "the utterance detector, not the file, ends the utterance")
    s.stopHandsFree()
}

@MainActor @Test func theRealMicrophoneNeverPlaysARecording() {
    final class Mic: MicrophoneStreaming {
        var onChunk: ((Data) -> Void)?
        var onLevel: ((Double) -> Void)?
        var deviceID: UInt32?
        var starts = 0
        func start() throws { starts += 1 }
        func stop() {}
    }
    let mic = Mic()
    let s = rig(mic: mic)
    s.startRecordedSpeech()
    #expect(mic.starts == 0 && !s.listening && !s.handsFree)
}
