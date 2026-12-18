import AVFoundation
import FlickClient
import FlickCore
import Foundation
import Testing
@testable import FlickApp

/// `FLICK_TEST_AUDIO` in the app: the first connection listens to the
/// recording as after the shortcut. No audio device opens, no brain runs.
@MainActor
private func rig(_ mode: ListeningMode, mic: any MicrophoneStreaming) -> AppState {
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
    s.companion.listening = mode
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

@MainActor @Test func pushToTalkHearsTheRecordingThenLetsGo() async throws {
    let url = try shortRecording()
    defer { try? FileManager.default.removeItem(at: url) }
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    let s = rig(.pushToTalk, mic: mic)
    s.startRecordedSpeech(.key)
    #expect(s.listening || s.overlay.model.state == .thinking, "listening started")
    for _ in 0..<200 where s.listening { try await Task.sleep(for: .milliseconds(10)) }
    #expect(!s.listening, "the end of the recording lets go of the talk key")
    #expect(s.overlay.model.state == .thinking)
    s.startRecordedSpeech(.key)
    #expect(!s.listening, "once per launch: a reconnect does not play it again")
}

/// The mic button's path: nobody lets go of anything when the recording ends.
@MainActor @Test func theButtonPathIsNotReleasedForTheApp() async throws {
    let url = try shortRecording()
    defer { try? FileManager.default.removeItem(at: url) }
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    let s = rig(.pushToTalk, mic: mic)
    s.startRecordedSpeech(.click)
    #expect(!s.listening, "a real click starts it")
    s.recordedSpeechStarted = false
    s.startRecordedSpeech(.button)
    #expect(s.listening && s.recording?.oneRequest == true)
    try await Task.sleep(for: .milliseconds(200))
    #expect(s.listening && mic.onFinished == nil, "no silence came after it yet: still listening")
    #expect(TestAudio.talk(env: [:]) == .button && TestAudio.talk(env: ["FLICK_TEST_TALK": "click"]) == .click)
    s.cancelListening()
}

@MainActor @Test func alwaysListeningKeepsTheMicrophoneOpenAfterTheRecording() async throws {
    let url = try shortRecording()
    defer { try? FileManager.default.removeItem(at: url) }
    let mic = RecordedMicrophone(file: url)
    mic.pace = 0
    let s = rig(.always, mic: mic)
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
    let s = rig(.pushToTalk, mic: mic)
    s.startRecordedSpeech()
    #expect(mic.starts == 0 && !s.listening)
}
