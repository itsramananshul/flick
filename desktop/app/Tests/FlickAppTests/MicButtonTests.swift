import Foundation
@testable import FlickClient
import FlickCore
import Testing
@testable import FlickApp

/// The recorder of one request (kept inside the app, no longer on any
/// button or key: the microphone has one mode, HandsFreeListeningTests), with
/// a fake microphone fed synthetic PCM. The bug (0.2.2, live): it opened the
/// microphone and nothing ever closed it.
private extension AppState {
    /// What a click on the mic button did before the one microphone mode.
    func oneRequestClick() {
        listening ? stopListening(by: "a click on the mic") : startListening(oneRequest: true)
    }
}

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
    var mouse = false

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
        s.startAudioWatch = { _ in { } }
        s.session = ClientSession(config: SessionConfig(), overlay: s.overlay)
        s.status = .connected
        state = s
        s.wire(s.session!)
        s.audioClock = { [unowned self] in self.now }
        s.mouseIsDown = { [unowned self] in self.mouse }
        s.sendUtteranceAudio = { [unowned self] in self.sent.append($0) }
        s.endRequest = { [unowned self] in self.ends += 1 }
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

@MainActor @Test func aClickOnTheMicTakesOneRequestAndEndsItself() {
    let r = Rig()
    r.state.oneRequestClick()
    #expect(r.state.listening)
    r.mic.say(quiet(1_000))
    #expect(r.sent.isEmpty, "silence stays on the Mac")
    r.mic.say(tone(900, dbfs: -25))
    #expect(r.state.hearing && r.state.listening)
    r.mic.say(quiet(500))
    r.mic.say(tone(600, dbfs: -25))
    #expect(r.state.listening, "a short pause is not the end")
    r.mic.say(quiet(1_200))
    #expect(!r.state.listening && r.ends == 1 && r.mic.stops == 1)
    #expect(r.sentMs >= 2_000 && r.sentMs < 4_000)
    #expect(r.state.overlay.model.state == .thinking)
    r.mic.say(tone(500, dbfs: -20))
    #expect(r.ends == 1, "the microphone is closed")
    #expect(r.log.count == 2 && r.log[1].contains("end of speech") && r.log[1].contains("speech found, sent"), "\(r.log)")
}

@MainActor @Test func silenceStopsAfterEightSecondsAndSaysSo() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(7_900))
    #expect(r.state.listening)
    r.mic.say(quiet(200))
    #expect(!r.state.listening && r.ends == 0 && r.sent.isEmpty)
    #expect(r.state.overlay.model.state == .error && r.line == "I didn't hear anything")
    #expect(r.log.last!.contains("ended by silence") && r.log.last!.contains("not sent"))
}

@MainActor @Test func aSecondClickSendsWhatWasHeardSoFar() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(300))
    r.mic.say(tone(800, dbfs: -25))
    r.state.oneRequestClick()
    #expect(!r.state.listening && r.ends == 1 && r.sentMs >= 800)
    #expect(r.log.last!.contains("a click on the mic"))
    // Too quiet to count as speech: it goes too, and the brain decides.
    let q = Rig()
    q.state.oneRequestClick()
    q.mic.say(tone(1_000, dbfs: -58))
    q.state.oneRequestClick()
    #expect(q.ends == 1 && q.sentMs == 1_000 && q.log.last!.contains("no speech found, sent"))
}

@MainActor @Test func theTalkKeyStaysAsItIs() {
    let r = Rig()
    r.state.startListening()
    r.mic.say(quiet(9_000))
    r.mic.say(tone(500, dbfs: -25))
    r.mic.say(quiet(2_000))
    #expect(r.state.listening)
    r.state.stopListening()
    #expect(!r.state.listening && r.ends == 1 && r.sentMs == 11_500)
}

@MainActor @Test func aVeryLongRecordingIsSentBeforeTheBrainWouldDropIt() {
    let r = Rig()
    r.state.startListening()
    r.mic.say(quiet(116_000))
    #expect(!r.state.listening && r.ends == 1 && r.sentMs <= 120_000)
    #expect(r.log.last!.contains("its length"))
}

@MainActor @Test func onlyEscSendsNothing() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(300))
    r.mic.say(tone(800, dbfs: -25))
    r.state.cancelListening()
    #expect(!r.state.listening && r.ends == 0 && r.state.overlay.model.state == .idle)
    #expect(r.log.last!.contains("ended by Esc") && r.log.last!.contains("not sent"))
}

/// Said while the brain was away: kept, and sent whole once it is there.
@MainActor @Test func aRecordingOutlivesALostConnection() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -25))
    let before = r.sentMs
    #expect(before > 0)
    r.state.status = .connecting
    r.mic.say(tone(400, dbfs: -25))
    r.mic.say(quiet(1_200))
    #expect(!r.state.listening && r.ends == 0 && r.sentMs == before)
    #expect(r.state.overlay.model.state == .thinking)
    r.sent.removeAll()
    r.state.status = .connected
    r.state.resendRecording()
    #expect(r.ends == 1 && r.sentMs >= 1_000, "all of it, for the new connection")
}

@MainActor @Test func itNeverThinksForever() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -25))
    r.mic.say(quiet(1_200))
    #expect(r.state.waitingForWords)
    r.state.wordsOverdue()
    #expect(r.state.overlay.model.state == .error && r.line == AppState.noWords)
}

@MainActor @Test func theWordsShowAsTheyComeAndStayUntilTheNextRequest() throws {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -25))
    try r.transcript("open wiki", final: false)
    #expect(r.state.overlay.model.bubble?.text == "open wiki" && r.state.listening)
    r.mic.say(quiet(1_200))
    #expect(r.state.waitingForWords)
    try r.transcript("Open Wikipedia.org", final: true)
    #expect(r.state.overlay.model.bubble?.text == "Open Wikipedia.org" && !r.state.waitingForWords)
    r.state.oneRequestClick()
    #expect(r.state.overlay.model.bubble == nil, "a new request starts with a clean line")
    r.state.cancelListening()
}

@MainActor @Test func errorsAboutSpeechReachTheStrip() throws {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(tone(1_000, dbfs: -25))
    r.state.oneRequestClick()
    r.state.session!.handle(try Envelope(type: EventType.error, ts: 0, data: JSONValue.from(
        ErrorEvent(code: "audio", message: "I didn't catch that. Say it again"))))
    #expect(r.state.overlay.model.state == .error && r.line == "I didn't catch that. Say it again")
    #expect(!r.state.waitingForWords)
    for s in [AppState.nothingHeard, AppState.notConnected, AppState.noWords] { #expect(s.count <= 40) }
}

/// Noise whose loudness wanders, like a café: never quiet for long.
private func room(_ ms: Int, dbfs: Double, swing: Double) -> [Int16] {
    var x: UInt64 = 88_172_645_463_325_252
    func next() -> Double {
        x ^= x << 13; x ^= x >> 7; x ^= x << 17
        return Double(x % 20_001) / 10_000 - 1
    }
    var out: [Int16] = [], gain = 1.0, goal = 1.0
    let amp = pow(10, dbfs / 20) * 3.0.squareRoot() * 32768
    for i in 0..<(24 * ms) {
        if i % 4_800 == 0 { goal = pow(10, next() * swing / 20) }
        gain += (goal - gain) / 1_200
        out.append(Int16(max(-32_000, min(32_000, next() * amp * gain))))
    }
    return out
}

@MainActor @Test func aNoisyRoomStillEndsTheRequest() {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(room(1_500, dbfs: -38, swing: 7))
    #expect(r.state.listening)
    r.mic.say(zip(tone(1_200, dbfs: -18), room(1_200, dbfs: -38, swing: 7)).map { $0 &+ $1 })
    r.mic.say(room(3_000, dbfs: -38, swing: 7))
    #expect(!r.state.listening && r.ends == 1, "\(r.log)")
}

/// Music as loud as the speech: the words decide.
@MainActor @Test func noNewWordsEndsItWhenTheRoomIsAsLoudAsTheUser() throws {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(400))
    r.mic.say(tone(2_000, dbfs: -20))
    try r.transcript("Open wikipedia", final: false)
    r.mic.say(tone(2_000, dbfs: -20))
    try r.transcript("open Wikipedia.", final: false)  // the same words again
    r.mic.say(tone(2_000, dbfs: -20))
    #expect(r.state.listening)  // a slow transcript is not a silent user
    try r.transcript("Open Wikipedia", final: false)
    #expect(!r.state.listening && r.ends == 1 && r.log.last!.contains("no new words"), "\(r.log)")
}

@MainActor @Test func newWordsKeepItListening() throws {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(400))
    for words in ["open", "open the third", "open the third link", "open the third link on", "the third link on this page"] {
        r.mic.say(tone(2_500, dbfs: -20))
        try r.transcript(words, final: false)
    }
    #expect(r.state.listening && r.ends == 0)
}

@MainActor @Test func noiseWithoutWordsEndsToo() throws {
    let r = Rig()
    r.state.oneRequestClick()
    r.mic.say(quiet(400))
    for _ in 0..<12 where r.state.listening {
        r.mic.say(tone(1_000, dbfs: -20))
        try r.transcript("", final: false)
    }
    #expect(!r.state.listening && r.ends == 1 && r.log.last!.contains("no words"), "\(r.log)")
}

@MainActor @Test func theStripSaysWhatIsQueuedForAfterwards() {
    #expect(AppState.queuedLine([]) == nil)
    #expect(AppState.queuedLine(["open Notes"]) == "Next: open Notes")
    // Newest first, as the task list is: the oldest runs next.
    #expect(AppState.queuedLine(["close it", "save it", "open Notes"]) == "Next: open Notes, and 2 more")
}
