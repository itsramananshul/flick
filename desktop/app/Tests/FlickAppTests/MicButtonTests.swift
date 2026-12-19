import Foundation
@testable import FlickClient
import FlickCore
import Testing
@testable import FlickApp

/// The strip's mic button and what the strip shows while the microphone is
/// on, with a fake microphone fed synthetic PCM. The microphone has one mode
/// (HandsFreeListeningTests); the recorder of one request is gone.
private final class FakeMic: MicrophoneStreaming {
    var onChunk: ((Data) -> Void)?
    var onLevel: ((Double) -> Void)?
    var deviceID: UInt32?
    var echoCancellation = false
    private(set) var starts = 0
    private(set) var stops = 0
    func start() throws { starts += 1 }
    func stop() { stops += 1 }
    func say(_ samples: [Int16]) {
        var rest = samples[...]
        while !rest.isEmpty {
            let c = Array(rest.prefix(960))
            rest = rest.dropFirst(c.count)
            onLevel?(AudioLevel.level(c))
            onChunk?(PCMChunker.littleEndian(c))
        }
    }
}

private func tone(_ ms: Int, dbfs: Double) -> [Int16] {
    let amp = pow(10, dbfs / 20) * 2.squareRoot() * 32768
    return (0..<(24 * ms)).map { Int16(amp * sin(2 * Double.pi * 200 * Double($0) / 24_000)) }
}

private func quiet(_ ms: Int) -> [Int16] { (0..<(24 * ms)).map { Int16(($0 * 7919) % 9) - 4 } }

@MainActor
private final class Rig {
    let mic = FakeMic()
    let state: AppState
    var sent: [Data] = []
    var ends = 0
    var log: [String] = []
    var now: TimeInterval = 100

    init() {
        KeychainStore.service = "dev.flick.desktop.mic-button-tests"
        let suite = "dev.flick.desktop.mic-button-tests"
        let store = UserDefaults(suiteName: suite)!
        store.removePersistentDomain(forName: suite)
        let s = AppState(store: store, mic: mic)
        s.keyIsSaved = { _ in false }
        s.speechModel = ""
        s.provider = "OpenAI"
        s.model = "gpt-6-luna"
        s.captureMode = .screen
        s.consent = Disclosure.Consent(accepted: Set(s.recipients(includeLive: true)))
        store.set(true, forKey: "acceptedAllSpeechNotice")
        s.startAudioWatch = { _ in { } }
        s.session = ClientSession(config: SessionConfig(), overlay: s.overlay)
        s.status = .connected
        state = s
        s.wire(s.session!)
        s.audioClock = { [unowned self] in self.now }
        s.sendUtteranceAudio = { [unowned self] in self.sent.append($0) }
        s.endUtterance = { [unowned self] in self.ends += 1 }
        s.talkLog = { [unowned self] in self.log.append($0) }
    }

    var sentMs: Int { sent.reduce(0) { $0 + $1.count / 2 } / 24 }
    var line: String { state.overlay.model.labelText }
    func transcript(_ text: String, final: Bool) throws {
        state.session!.handle(try Envelope(type: EventType.liveTranscript, ts: 0,
                                           data: .object(["role": .string("user"), "text": .string(text), "final": .bool(final)])))
    }
}

@MainActor @Test func wordsNotMeantForFlickShowQuietlyAndAreNeverARequest() throws {
    let r = Rig()
    r.state.session!.handle(try Envelope(type: EventType.liveTranscript, ts: 0, data: .object([
        "role": .string("user"), "text": .string("so I told him we would be late"), "final": .bool(true),
        "decision": .string("ignore")])))
    let b = try #require(r.state.overlay.model.bubble)
    #expect(b.quiet && b.text == "so I told him we would be late")
    r.state.session!.handle(try Envelope(type: EventType.liveTranscript, ts: 0, data: .object([
        "role": .string("user"), "text": .string("open Safari"), "final": .bool(true), "decision": .string("start")])))
    #expect(r.state.overlay.model.bubble?.quiet == false && r.state.overlay.model.bubble?.text == "open Safari")
}

@MainActor @Test func theWordsShowAsTheyComeWhileTheMicrophoneIsOn() throws {
    let r = Rig()
    r.state.micButtonTapped()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -25))
    try r.transcript("open wiki", final: false)
    #expect(r.state.overlay.model.bubble?.text == "open wiki" && r.state.handsFree)
    r.mic.say(quiet(1_200))
    try r.transcript("Open Wikipedia.org", final: true)
    #expect(r.state.overlay.model.bubble?.text == "Open Wikipedia.org")
    r.state.micButtonTapped()
    #expect(!r.state.handsFree)
}

@MainActor @Test func errorsAboutSpeechReachTheStrip() throws {
    let r = Rig()
    r.state.micButtonTapped()
    r.mic.say(tone(1_000, dbfs: -25))
    r.state.session!.handle(try Envelope(type: EventType.error, ts: 0, data: JSONValue.from(
        ErrorEvent(code: "audio", message: "I didn't catch that. Say it again"))))
    #expect(r.state.overlay.model.state == .error && r.line == "I didn't catch that. Say it again")
    r.state.micButtonTapped()
}

@MainActor @Test func theStripSaysWhatIsQueuedForAfterwards() {
    #expect(AppState.queuedLine([]) == nil)
    #expect(AppState.queuedLine(["open Notes"]) == "Next: open Notes")
    // Newest first, as the task list is: the oldest runs next.
    #expect(AppState.queuedLine(["close it", "save it", "open Notes"]) == "Next: open Notes, and 2 more")
}
