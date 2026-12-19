import Foundation
import FlickClient
import FlickCore
import SwiftUI
import Testing
@testable import FlickApp

/// Always listening with a fake microphone fed synthetic PCM: no audio
/// device is opened, nothing is spoken, no brain runs.
private final class FakeMic: MicrophoneStreaming {
    var onChunk: ((Data) -> Void)?
    var onLevel: ((Double) -> Void)?
    var deviceID: UInt32?
    var echoCancellation = false
    private(set) var starts = 0
    private(set) var stops = 0
    private(set) var echoAtStart: [Bool] = []

    func start() throws {
        starts += 1
        echoAtStart.append(echoCancellation)
    }

    func stop() { stops += 1 }

    /// Delivers samples in 40 ms chunks, as the real microphone does.
    func say(_ samples: [Int16]) {
        var rest = samples[...]
        while !rest.isEmpty {
            let c = Array(rest.prefix(960))
            rest = rest.dropFirst(c.count)
            onChunk?(PCMChunker.littleEndian(c))
        }
    }
}

private final class FakeVoice: SpeechEngine {
    let name = "fake"
    var speaking = false
    private(set) var stops = 0
    func speak(_ text: String) { speaking = true }
    func stop() {
        stops += 1
        speaking = false
    }
    var isSpeaking: Bool { speaking }
}

private func tone(_ ms: Int, dbfs: Double) -> [Int16] {
    let amp = pow(10, dbfs / 20) * 2.squareRoot() * 32768
    return (0..<(24 * ms)).map { Int16(amp * sin(2 * Double.pi * 200 * Double($0) / 24_000)) }
}

private func quiet(_ ms: Int) -> [Int16] {
    (0..<(24 * ms)).map { Int16(($0 * 7919) % 9) - 4 }  // about -75 dBFS
}

@MainActor
private final class Rig {
    let mic = FakeMic()
    let voice = FakeVoice()
    let state: AppState
    var sent: [Data] = []
    var ends = 0

    init() {
        KeychainStore.service = "dev.flick.desktop.hands-free-tests"
        let suite = "dev.flick.desktop.hands-free-tests"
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
        s.session = ClientSession(config: SessionConfig())
        s.session?.speaker = voice
        s.status = .connected
        state = s
        s.sendUtteranceAudio = { [unowned self] in self.sent.append($0) }
        s.endUtterance = { [unowned self] in self.ends += 1 }
    }

    var sentSamples: Int { sent.reduce(0) { $0 + $1.count / 2 } }
}

@MainActor @Test func startingAlwaysListeningOpensTheMicWithEchoCancellation() {
    let r = Rig()
    r.state.toggleHandsFree()
    #expect(r.state.handsFree)
    #expect(r.mic.starts == 1)
    #expect(r.mic.echoAtStart == [true])
    #expect(r.state.microphoneOpen)
    #expect(r.state.menuBarActivity.isActive)
    // Silence between utterances never leaves the Mac.
    r.mic.say(quiet(3_000))
    #expect(r.sent.isEmpty && r.ends == 0)
    r.state.toggleHandsFree()
    #expect(!r.state.handsFree)
    #expect(r.mic.stops == 1)
    #expect(!r.mic.echoCancellation)
    #expect(r.ends == 0, "nothing was said: nothing to end")
}

@MainActor @Test func eachUtteranceIsSentAndEndedOnItsOwn() {
    let r = Rig()
    r.state.startHandsFree()
    r.mic.say(quiet(500))
    // "open Chrome"
    r.mic.say(tone(900, dbfs: -20))
    #expect(r.state.hearing)
    #expect(r.ends == 0)
    r.mic.say(quiet(1_400))
    #expect(r.ends == 1)
    #expect(!r.state.hearing)
    let first = r.sentSamples
    #expect(first >= 24 * 900, "the whole utterance, with its pre-roll")
    #expect(first < 24 * (900 + 1_400 + 500), "not the silence before it")
    // "open YouTube": no key press in between.
    r.mic.say(tone(700, dbfs: -20))
    r.mic.say(quiet(1_400))
    #expect(r.ends == 2)
    #expect(r.state.handsFree)
    #expect(r.mic.starts == 1, "the microphone stayed open")
}

@MainActor @Test func speakingOverFlickStopsItsVoiceAtOnce() {
    let r = Rig()
    r.state.startHandsFree()
    r.voice.speak("Opening YouTube now and searching for it")
    // Its own voice after echo cancellation: quiet, no barge-in.
    r.mic.say(tone(1_200, dbfs: -44))
    #expect(r.voice.stops == 0)
    #expect(r.sent.isEmpty)
    // The user talks over it.
    r.mic.say(tone(500, dbfs: -15))
    #expect(r.voice.stops == 1)
    #expect(!r.voice.speaking)
    r.mic.say(quiet(1_400))
    #expect(r.ends == 1)
}

@MainActor @Test func turningItOffMidSentenceSendsWhatWasSaid() {
    let r = Rig()
    r.state.startHandsFree()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -20))
    #expect(!r.sent.isEmpty)
    r.state.stopHandsFree()
    // Not left in the brain's buffer, where the next push to talk would pick it up.
    #expect(r.ends == 1)
    #expect(!r.state.hearing)
}

@MainActor @Test func aLockedMacClosesTheMicrophoneDropsHalfASentenceAndUnlockingOpensItAgain() {
    let r = Rig()
    var dropped = 0
    r.state.dropUtterance = { dropped += 1 }
    r.state.startHandsFree()
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -20))
    #expect(r.state.hearing)
    r.state.micPauseBegan(.locked)
    #expect(!r.state.handsFree && !r.state.microphoneOpen && !r.state.hearing)
    #expect(dropped == 1 && r.ends == 0, "half a sentence said to a locked Mac is not a request")
    r.state.micPauseBegan(.asleep)
    r.state.micPauseEnded(.asleep)
    #expect(!r.state.handsFree, "still locked")
    r.state.micPauseEnded(.locked)
    #expect(r.state.handsFree && r.mic.starts == 2)
    #expect(r.state.overlay.model.bubble?.text == "Microphone on again")
    // Off when it was locked: off afterwards.
    r.state.stopHandsFree()
    r.state.micPauseBegan(.locked)
    r.state.micPauseEnded(.locked)
    #expect(!r.state.handsFree && r.mic.starts == 2)
}

@MainActor @Test func lockAndSleepAreHeardFromACentreOfTheTestsOwn() {
    let r = Rig()
    // A centre and names of the test's own: nothing here reaches another app.
    let own = NotificationCenter()
    var source = LockWatch.Source()
    source.lock = own
    source.work = own
    source.locked = .init("test.locked")
    source.unlocked = .init("test.unlocked")
    source.sleep = .init("test.sleep")
    source.wake = .init("test.wake")
    let state = r.state
    var watch: LockWatch? = LockWatch(source, began: { state.micPauseBegan($0) }, ended: { state.micPauseEnded($0) })
    r.state.startHandsFree()
    own.post(name: source.locked, object: nil)
    #expect(!r.state.handsFree && !r.state.microphoneOpen, "locked: the microphone is closed")
    own.post(name: source.sleep, object: nil)
    own.post(name: source.unlocked, object: nil)
    #expect(!r.state.handsFree, "unlocked but asleep")
    own.post(name: source.wake, object: nil)
    #expect(r.state.handsFree && r.mic.starts == 2)
    // The system's own names mean nothing on this centre, and a watch that is gone hears nothing.
    own.post(name: Notification.Name("com.apple.screenIsLocked"), object: nil)
    #expect(r.state.handsFree)
    watch = nil
    own.post(name: source.locked, object: nil)
    #expect(r.state.handsFree)
    _ = watch
}

@MainActor @Test func theTestCopysLockNoticesHaveNamesOfTheirOwn() {
    let s = LockWatch.Source.named("dev.flick.test.abc")
    #expect(s.locked.rawValue == "dev.flick.test.abc.locked" && s.unlocked.rawValue == "dev.flick.test.abc.unlocked")
    #expect(s.sleep.rawValue == "dev.flick.test.abc.sleep" && s.wake.rawValue == "dev.flick.test.abc.wake")
    #expect(LockWatch.Source().locked.rawValue == "com.apple.screenIsLocked")
}

@MainActor @Test func theMicButtonTurnsTheMicrophoneOnAndOffAndSendsNothing() {
    let r = Rig()
    #expect(!r.state.handsFree, "off when the app starts")
    r.state.micButtonDown()
    #expect(r.state.handsFree)
    #expect(r.mic.echoAtStart == [true])
    r.mic.say(quiet(300))
    r.mic.say(tone(600, dbfs: -20))
    r.mic.say(quiet(1_400))
    #expect(r.ends == 1, "the pause ended the utterance, not a click")
    r.mic.say(quiet(5_000))
    #expect(r.state.handsFree, "it stays on after what was said")
    r.state.micButtonTapped()
    #expect(!r.state.handsFree && r.ends == 1, "the click that turns it off sends nothing")
}

@MainActor @Test func theHintNamesTheOneShortcut() {
    let r = Rig()
    #expect(r.state.listenShortcut == Shortcut.defaultStart)
    #expect(r.state.listenHint == "Press ⌃⌘ to turn the microphone on")
    r.state.startHandsFree()
    #expect(r.state.listenHint == "Press ⌃⌘ to turn the microphone off")
    #expect(r.state.finishHint == "Click to turn off")
    r.state.companion.talk = Shortcut(keyCode: 9, modifiers: [.control])  // a saved ⌃V
    #expect(r.state.listenShortcut == Shortcut.defaultStart, "the old talk shortcut is not the microphone's")
    r.state.stopHandsFree()
}

@MainActor @Test func aMicThatStopsDeliveringEndsAlwaysListening() {
    let r = Rig()
    var now: TimeInterval = 0
    r.state.audioClock = { now }
    r.state.startHandsFree()
    now = AppState.micStopAfter + 1
    r.state.checkMicrophoneAudio()  // warns
    r.state.checkMicrophoneAudio()  // and stops
    #expect(!r.state.handsFree)
    #expect(r.mic.stops == 1)
}

/// The real app, live: after "8+7+6+4+3+2+1" the island showed "Opening
/// Calculator", the line said as the task started, in place of the result.
/// A start acknowledgement ends with its task; a reply said mid-task does not.
@MainActor @Test func aStartAcknowledgementIsGoneOnceItsTaskIsOver() {
    let r = Rig()
    var now: TimeInterval = 100
    r.state.replyClock = { now }
    r.state.showReply("Opening Calculator", ack: true)
    r.state.overlay.model.set(state: .working)
    now += 1
    r.state.checkReply()
    #expect(r.state.reply == "Opening Calculator", "kept while its task runs (the island shows the step)")
    r.state.overlay.model.set(state: .done)
    r.state.checkReply()
    #expect(r.state.reply == nil, "gone once the task is over: it was not the result")
    // The brain marks it; an older brain's say has no mark.
    let marked = try? JSONDecoder().decode(SayEvent.self, from: Data(#"{"text":"Opening Calculator","ack":true}"#.utf8))
    let plain = try? JSONDecoder().decode(SayEvent.self, from: Data(#"{"text":"31"}"#.utf8))
    #expect(marked?.ack == true && plain?.text == "31" && plain?.ack == nil)

    // Before its task is seen running it is timed like any reply.
    r.state.overlay.model.set(state: .idle)
    r.state.showReply("Opening Safari", ack: true)
    r.state.checkReply()
    #expect(r.state.reply == "Opening Safari")

    // The pure rule.
    var saw = false
    #expect(AppState.replyStep(isAck: true, sawTask: &saw, busy: false) == nil && !saw)
    #expect(AppState.replyStep(isAck: true, sawTask: &saw, busy: true) == .hold && saw)
    #expect(AppState.replyStep(isAck: true, sawTask: &saw, busy: false) == .drop)
    var mid = false
    #expect(AppState.replyStep(isAck: false, sawTask: &mid, busy: true) == .hold)
    #expect(AppState.replyStep(isAck: false, sawTask: &mid, busy: false) == nil, "a model reply said mid-task still shows after")
}

/// Live on the Mac: "Hi flick" got say "Hi! How can I help?" and the island
/// went straight back to Listening, so the reply was never seen. A reply now
/// stays while it is spoken and 3 s after, and the user speaking ends it.
@MainActor @Test func aReplyStaysWhileSpokenAndThreeSecondsAfter() {
    let r = Rig()
    var now: TimeInterval = 100
    r.state.replyClock = { now }
    #expect(AppState.replyReadTime("Hi!") + AppState.replyLinger >= 6, "a reply nobody hears stays at least 6 s")
    r.state.startHandsFree()
    r.state.showReply("  Hi! How can I help?  ")
    #expect(r.state.reply == "Hi! How can I help?")
    r.voice.speak("Hi! How can I help?")
    now += 20  // a long reply, still being spoken
    r.state.checkReply()
    #expect(r.state.reply != nil, "never cut off while Flick is still saying it")
    r.voice.speaking = false
    now += AppState.replyLinger - 0.5
    r.state.checkReply()
    #expect(r.state.reply != nil, "still shown just after the voice ends")
    now += 1
    r.state.checkReply()
    #expect(r.state.reply == nil, "gone 3 s after it was spoken")

    // Spoken in a second: still in sight for 6 s in all.
    r.state.showReply("Hi!")
    r.voice.speak("Hi!")
    now += 1
    r.state.checkReply()
    r.voice.speaking = false
    now += AppState.replyLinger + 1  // 5 s after it appeared
    r.state.checkReply()
    #expect(r.state.reply == "Hi!", "a short spoken reply stays at least 6 s")
    now += 1.1
    r.state.checkReply()
    #expect(r.state.reply == nil)

    // Never spoken (voice off): it stays for its reading time plus 3 s.
    r.state.showReply("I'm good, thanks for asking!")
    now += AppState.replyReadTime("I'm good, thanks for asking!") + AppState.replyLinger - 0.5
    r.state.checkReply()
    #expect(r.state.reply != nil)
    now += 1
    r.state.checkReply()
    #expect(r.state.reply == nil)

    // Said mid-task: its time starts when the task ends and it is in sight.
    r.state.showReply("Found it.")
    r.state.overlay.model.set(state: .working)
    now += 30
    r.state.checkReply()
    #expect(r.state.reply == "Found it.")
    r.state.overlay.model.set(state: .done)
    r.state.checkReply()
    now += AppState.replyReadTime("Found it.") + AppState.replyLinger - 0.5
    r.state.checkReply()
    #expect(r.state.reply != nil, "the full time after the task ended")
    now += 1
    r.state.checkReply()
    #expect(r.state.reply == nil)

    // The user talks again: their words take the island at once.
    r.state.showReply("What would you like me to open?")
    r.mic.say(quiet(300))
    r.mic.say(tone(500, dbfs: -15))
    #expect(r.state.hearing)
    #expect(r.state.reply == nil)
}

@MainActor @Test func upgradedMicrophoneWaitsForNoticeThenStartsOnce() {
    let r = Rig()
    r.state.defaults.removeObject(forKey: "acceptedAllSpeechNotice")
    var requests = 0
    r.state.showDisclosure = { requests += 1 }
    r.state.toggleHandsFree()
    #expect(requests == 1 && r.state.wantsMicrophone)
    #expect(!r.state.microphoneOpen && r.mic.starts == 0)
    #expect(r.state.speechText.contains(Listening.notice))
    r.state.acceptDisclosure()
    #expect(r.state.microphoneOpen && r.mic.starts == 1)
    #expect(!r.state.wantsMicrophone)
    r.state.toggleHandsFree()
    r.state.toggleHandsFree()
    #expect(requests == 1 && r.mic.starts == 2)
    r.state.stopHandsFree()
}

@MainActor @Test func aReaderCanPauseAndScrollEvenAfterTheReadingTime() {
    let r = Rig()
    var now: TimeInterval = 100
    r.state.replyClock = { now }
    r.state.showReply("A reply to read")
    r.state.readingReply = { true }
    now += 60
    r.state.checkReply()
    #expect(r.state.reply != nil)
    r.state.readingReply = { false }
    now += 2
    r.state.replyScrolled()
    now += 2
    r.state.checkReply()
    #expect(r.state.reply != nil)
    now += AppState.replyLinger
    r.state.checkReply()
    #expect(r.state.reply == nil)
}

@Test func answerWidthAndHeightFollowTheTextAndDisplay() {
    #expect(ReplyLayout.width("Hi!", fontSize: 13.5, screen: 1440) < 160)
    #expect(ReplyLayout.width("First\nSecond", fontSize: 13.5, screen: 1440) < 200)
    #expect(ReplyLayout.width(String(repeating: "text ", count: 40), fontSize: 22, screen: 520) == 496)
    #expect(ReplyLayout.height(screen: 600, line: 20, spacing: 5) + 30 < 600 * 0.6)
    #expect(ReplyLayout.height(screen: 2160, line: 20, spacing: 5) < 740)
}

/// A bar in the margin beside the text tells that the answer goes on.
@MainActor @Test(arguments: [(3, false), (60, true)]) func onlyALongAnswerHasAScrollBar(lines: Int, bar: Bool) async throws {
    let text = (1...lines).map { "Step \($0). Read another section of the text." }.joined(separator: "\n")
    let host = NSHostingView(rootView: ReplyText(text: text, screen: CGSize(width: 1470, height: 956), scrolled: {}))
    let window = NSWindow(contentRect: CGRect(origin: .zero, size: host.fittingSize), styleMask: .borderless, backing: .buffered, defer: false)
    window.isReleasedWhenClosed = false
    window.contentView = host
    try await Task.sleep(for: .milliseconds(300))
    host.layoutSubtreeIfNeeded()
    let rep = try #require(host.bitmapImageRepForCachingDisplay(in: host.bounds))
    host.cacheDisplay(in: host.bounds, to: rep)
    if let dir = ProcessInfo.processInfo.environment["FLICK_TEST_SHOTS"] {
        try rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: "\(dir)/reply-\(lines).png"))
    }
    let scale = CGFloat(rep.pixelsWide) / host.bounds.width
    let x = Int((host.bounds.width - 10) * scale), inside = Int(host.bounds.width / 2 * scale)
    let y = Int(30 * scale)
    let margin = try #require(rep.colorAt(x: x, y: y)?.usingColorSpace(.deviceRGB))
    let corner = try #require(rep.colorAt(x: inside, y: Int(6 * scale))?.usingColorSpace(.deviceRGB))
    #expect((margin.brightnessComponent - corner.brightnessComponent > 0.15) == bar)
}

@MainActor @Test func aLongAnswerEndsOnAWholeLine() {
    let size: CGFloat = 16.5, spacing = size * 0.31
    func tall(_ lines: Int) -> CGFloat {
        NSHostingView(rootView: Text(verbatim: Array(repeating: "Ay", count: lines).joined(separator: "\n"))
            .font(.system(size: size)).lineSpacing(spacing).fixedSize()).fittingSize.height
    }
    let line = ReplyLayout.line(fontSize: size)
    for screen in [600, 800, 956, 1080, 1440] as [CGFloat] {
        let shown = ReplyLayout.height(screen: screen, line: line, spacing: spacing)
        let lines = ((shown + spacing) / (line + spacing)).rounded()
        #expect(abs(tall(Int(lines)) - shown) <= 2)
    }
}

@Test func emptySiblingCannotEraseTheReplyHitArea() {
    let answer = CGRect(x: 30, y: 60, width: 540, height: 330)
    var area = CGRect.null
    ReplyFrameKey.reduce(value: &area) { answer }
    ReplyFrameKey.reduce(value: &area) { .null }
    #expect(area == answer)
}
