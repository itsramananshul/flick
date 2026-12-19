import Foundation
import Testing
@testable import FlickCore

// MARK: - Synthetic audio (24 kHz mono PCM16)

/// A tone at `dbfs` (RMS), `ms` long, with a little noise so it is not pure.
func tone(_ ms: Int, dbfs: Double, hz: Double = 220, seed: UInt64 = 1) -> [Int16] {
    let n = 24 * ms
    let rms = pow(10, dbfs / 20)
    let amp = rms * 2.squareRoot() * 32768
    var rng = seed
    return (0..<n).map { i in
        rng = rng &* 6364136223846793005 &+ 1442695040888963407
        let jitter = Double(Int64(bitPattern: rng >> 1) % 64) - 32
        let v = amp * sin(2 * Double.pi * hz * Double(i) / 24_000) + jitter
        return Int16(max(-32768, min(32767, v)))
    }
}

/// Room noise at about `dbfs`.
func noise(_ ms: Int, dbfs: Double = -65, seed: UInt64 = 7) -> [Int16] {
    let n = 24 * ms
    let amp = pow(10, dbfs / 20) * 32768 * 3.0.squareRoot()
    var rng = seed
    return (0..<n).map { _ in
        rng = rng &* 6364136223846793005 &+ 1442695040888963407
        let u = Double(rng >> 11) / Double(1 << 53) * 2 - 1
        return Int16(amp * u)
    }
}

/// Feeds `samples` in 40 ms chunks (as the microphone delivers them).
func feed(_ d: inout UtteranceDetector, _ samples: [Int16], speaking: Bool = false) -> [UtteranceDetector.Event] {
    var out: [UtteranceDetector.Event] = []
    var rest = samples[...]
    while !rest.isEmpty {
        let c = Array(rest.prefix(960))
        rest = rest.dropFirst(c.count)
        out += d.push(c, speaking: speaking)
    }
    return out
}

func summary(_ events: [UtteranceDetector.Event]) -> [String] {
    var out: [String] = []
    for e in events {
        switch e {
        case .started: out.append("started")
        case .audio: if out.last != "audio" { out.append("audio") }
        case .ended: out.append("ended")
        }
    }
    return out
}

func audioSamples(_ events: [UtteranceDetector.Event]) -> Int {
    events.reduce(0) { n, e in
        switch e {
        case .started(let p): return n + p.count
        case .audio(let a): return n + a.count
        case .ended: return n
        }
    }
}

// MARK: - Utterance detector

@Test func silenceAndRoomNoiseSendNothing() {
    var d = UtteranceDetector()
    #expect(feed(&d, [Int16](repeating: 0, count: 24 * 2000)).isEmpty)
    #expect(feed(&d, noise(3000)).isEmpty)
    #expect(!d.inSpeech)
}

@Test func anUtteranceStartsWithItsPrerollAndEndsAfterSilence() {
    var d = UtteranceDetector()
    _ = feed(&d, noise(1000))
    let speech = feed(&d, tone(1200, dbfs: -22))
    #expect(summary(speech) == ["started", "audio"])
    if case .started(let preroll) = speech.first {
        // The onset and a little before it: the first syllable is kept.
        #expect(preroll.count >= 24 * 300)
    } else {
        Issue.record("no start")
    }
    #expect(d.inSpeech)
    // A short pause inside a sentence does not end it.
    let pause = feed(&d, noise(400))
    #expect(!pause.contains(.ended))
    _ = feed(&d, tone(500, dbfs: -22))
    let tail = feed(&d, noise(1_400))
    #expect(tail.contains(.ended))
    #expect(!d.inSpeech)
    // Nothing more after the end.
    #expect(feed(&d, noise(1000)).isEmpty)
}

@Test func aLongSentenceWithShortPausesIsOneUtterance() {
    // "open calculator and type 8 + 7 + 6 + 4 + 3 + 2 + one": each number
    // a short burst, with up to 0.6 s between them. Longer pauses end the
    // utterance; the brain joins the pieces of one sentence (HeldSpeech,
    // tests/test_hands_free_listening.py).
    var d = UtteranceDetector()
    _ = feed(&d, noise(500))
    var events = feed(&d, tone(1_400, dbfs: -22))
    for (i, gap) in [400, 600, 500, 300, 600, 450, 600].enumerated() {
        events += feed(&d, noise(gap, seed: UInt64(10 + i)))
        events += feed(&d, tone(350, dbfs: -22, seed: UInt64(20 + i)))
    }
    #expect(summary(events) == ["started", "audio"], "no pause ended it")
    let tail = feed(&d, noise(1_400))
    #expect(summary(tail) == ["audio", "ended"])
    #expect(events.filter { if case .started = $0 { return true } else { return false } }.count == 1)
}

@Test func aShortStopEndsAfterTheBaseSilence() {
    // "stop" waits no longer than any other utterance: 0.7 s of quiet.
    var d = UtteranceDetector()
    _ = feed(&d, noise(500))
    #expect(summary(feed(&d, tone(400, dbfs: -20))) == ["started", "audio"])
    #expect(!feed(&d, noise(600)).contains(.ended))
    #expect(feed(&d, noise(200)).contains(.ended))
}

@Test func aClickOrACoughTooShortIsNotSpeech() {
    var d = UtteranceDetector()
    _ = feed(&d, noise(500))
    #expect(feed(&d, tone(80, dbfs: -15) + noise(600)).isEmpty)
}

@Test func whileFlickSpeaksItsEchoDoesNotBargeInButTheUserDoes() {
    var d = UtteranceDetector()
    _ = feed(&d, noise(800))
    // What echo cancellation leaves of Flick's own voice: quiet.
    #expect(feed(&d, tone(1500, dbfs: -42), speaking: true).isEmpty)
    // The same level counts once Flick is quiet: the bar is only higher while it speaks.
    var quiet = UtteranceDetector()
    _ = feed(&quiet, noise(800))
    #expect(summary(feed(&quiet, tone(600, dbfs: -42))).first == "started")
    // The user talking over it, close to the microphone.
    let barge = feed(&d, tone(600, dbfs: -16), speaking: true)
    #expect(summary(barge).first == "started")
}

@Test func aLongUtteranceIsCutAtTheLimit() {
    var t = UtteranceDetector.Tuning()
    t.maxUtteranceMs = 2_000
    var d = UtteranceDetector(tuning: t)
    _ = feed(&d, noise(500))
    let events = feed(&d, tone(3_000, dbfs: -20))
    #expect(summary(events).prefix(3) == ["started", "audio", "ended"])
    // Everything sent belongs to the utterance: at most the limit.
    let firstEnd = events.firstIndex(of: .ended)!
    #expect(audioSamples(Array(events[...firstEnd])) <= 24 * 2_000 + 960)
}

@Test func theNoiseFloorAdaptsToALouderRoom() {
    var d = UtteranceDetector()
    // A fan at -45 dBFS: loud for the absolute floor, but steady.
    _ = feed(&d, noise(4000, dbfs: -45))
    #expect(!d.inSpeech)
    #expect(d.noiseFloor > -50)
    #expect(summary(feed(&d, tone(600, dbfs: -20))).first == "started")
    // A fan from the first moment never reads as one long utterance.
    var fan = UtteranceDetector()
    let fanEvents = feed(&fan, noise(8_000, dbfs: -40))
    #expect(!fanEvents.contains { if case .started = $0 { return true } else { return false } })
}

@Test func speakingRightAwayIsStillHeard() {
    var d = UtteranceDetector()
    #expect(summary(feed(&d, tone(800, dbfs: -18))).first == "started")
}

@Test func resetDropsAnUtteranceInProgress() {
    var d = UtteranceDetector()
    _ = feed(&d, noise(300) + tone(600, dbfs: -20))
    #expect(d.inSpeech)
    d.reset()
    #expect(!d.inSpeech)
    #expect(feed(&d, noise(1500)).isEmpty)
}

// MARK: - Modifier chord (⌃⌘)

@Test func tappingControlAndCommandTogglesCleanly() {
    var c = ModifierChord([.control, .cmd])
    #expect(c.flags([.control], at: 0) == nil)
    #expect(c.flags([.control, .cmd], at: 0.05) == .pressed)
    #expect(c.isHeld)
    #expect(c.flags([.control], at: 0.2) == .released(clean: true))
    #expect(c.flags([], at: 0.25) == nil)
    // Either order.
    #expect(c.flags([.cmd], at: 1) == nil)
    #expect(c.flags([.cmd, .control], at: 1.05) == .pressed)
    #expect(c.flags([], at: 1.2) == .released(clean: true))
}

@Test func aChordUsedForAnotherShortcutDoesNotToggle() {
    var c = ModifierChord([.control, .cmd])
    // ⌃⌘Q (Lock Screen): a key while held.
    #expect(c.flags([.control, .cmd], at: 0) == .pressed)
    #expect(c.otherInput() == .cancelled)
    #expect(c.otherInput() == nil)  // said once
    #expect(c.flags([], at: 0.3) == .released(clean: false))
    // ⌃⌘-click.
    #expect(c.flags([.control, .cmd], at: 1) == .pressed)
    #expect(c.otherInput() == .cancelled)
    #expect(c.flags([.control], at: 1.2) == .released(clean: false))
    // ⌃⇧⌘: another modifier joined.
    #expect(c.flags([.control, .cmd], at: 2) == .pressed)
    #expect(c.flags([.control, .cmd, .shift], at: 2.1) == .cancelled)
    #expect(c.flags([], at: 2.2) == .released(clean: false))
    // A slow hold is not a tap.
    #expect(c.flags([.control, .cmd], at: 3) == .pressed)
    #expect(c.flags([], at: 4.5) == .released(clean: false))
}

@Test func theChordIsNotReachedByLettingGoOfAThirdKey() {
    var c = ModifierChord([.control, .cmd])
    #expect(c.flags([.control, .cmd, .shift], at: 0) == nil)
    #expect(c.flags([.control, .cmd], at: 0.1) == .pressed)
}

@Test func keysOutsideTheChordAreIgnored() {
    var c = ModifierChord([.control, .cmd])
    #expect(c.otherInput() == nil)
    #expect(c.flags([.option], at: 0) == nil)
    #expect(!c.isHeld)
}

// MARK: - Shortcuts

@Test func theStartShortcutIsControlCommandAlone() {
    let s = Shortcut.defaultStart
    #expect(s.isModifierOnly)
    #expect(s.display == "⌃⌘")
    #expect(s.words == "Control and Command")
    #expect(ShortcutRules.conflict(s) == nil)
    #expect(ShortcutRules.allowed(s, others: [Shortcut.defaultTalk, Shortcut.defaultOpen]))
    // Its keyed relatives stay macOS's.
    #expect(Shortcut("control+cmd+space") != s)
    #expect(!Shortcut.defaultTalk.isModifierOnly)
}

@Test func modifierChordsNeedTwoKeysAndNotVoiceOvers() {
    #expect(ShortcutRules.conflict(Shortcut.chord([.cmd]))?.blocking == true)
    #expect(ShortcutRules.conflict(Shortcut.chord([.control, .option]))?.message.contains("VoiceOver") == true)
    #expect(ShortcutRules.allowed(Shortcut.chord([.option, .cmd])))
    #expect(!ShortcutRules.allowed(Shortcut.defaultStart, others: [Shortcut.defaultStart]))
}

@Test func theNewDefaultsAreNotOtherProductsShortcuts() {
    #expect(Shortcut.defaultTalk != Shortcut.legacyTalk)  // ⌃Space
    #expect(Shortcut.defaultOpen != Shortcut.legacyOpen)  // ⌥Space: Gemini, ChatGPT
    let all = [Shortcut.defaultStart, Shortcut.defaultTalk, Shortcut.defaultOpen]
    #expect(Set(all).count == 3)
    for s in all { #expect(ShortcutRules.conflict(s) == nil, "\(s.display)") }
    // The open fallbacks are all usable and none is another Flick default.
    for s in Shortcut.openFallbacks {
        #expect(ShortcutRules.allowed(s, others: [Shortcut.defaultStart, Shortcut.defaultTalk]), "\(s.display)")
    }
}

// MARK: - Settings

@Test func settingsSavedWithPushToTalkLoadAsTheOneMicrophoneMode() throws {
    // What a version before 0.2.6 saved, with push to talk chosen and ⌃V to hold.
    let saved = #"{"listening":"pushToTalk","talk":{"keyCode":9,"modifiers":["control"]},"memoryEnabled":false}"#
    let s = try JSONDecoder().decode(CompanionSettings.self, from: Data(saved.utf8))
    #expect(s.start == Shortcut.defaultStart)  // the one shortcut of the microphone
    #expect(s.talk == Shortcut(keyCode: 9, modifiers: [.control]))  // kept, never registered
    #expect(!s.all.contains(s.talk))
    #expect(!s.memoryEnabled)  // the rest is kept
    // Saved again, an older version reads always listening.
    let again = try JSONSerialization.jsonObject(with: JSONEncoder().encode(s)) as? [String: Any]
    #expect(again?["listening"] as? String == "always")
    #expect(try JSONDecoder().decode(CompanionSettings.self, from: JSONEncoder().encode(s)) == s)
    // A start that was also the talk shortcut is fine now: nothing else holds those keys.
    let same = try JSONDecoder().decode(CompanionSettings.self, from: Data(
        #"{"talk":{"keyCode":40,"modifiers":["option","cmd"]},"start":{"keyCode":40,"modifiers":["option","cmd"]}}"#.utf8))
    #expect(same.start == Shortcut(keyCode: 40, modifiers: [.option, .cmd]))
}

@Test func theStripSaysOnceThatPushToTalkBecameTheOneMode() {
    let d = MemoryDefaults()
    d.set(Data(#"{"listening":"pushToTalk","talk":{"keyCode":9,"modifiers":["control"]}}"#.utf8), forKey: CompanionSettings.defaultsKey)
    #expect(CompanionSettings.movedToOneMic(in: d))
    #expect(!CompanionSettings.movedToOneMic(in: d), "once")
    let note = CompanionSettings.load(from: d).oneMicNote()
    #expect(note.contains("⌃⌘") && note.contains("⌃V"))
    // Always listening already, or never saved: nothing to say.
    let always = MemoryDefaults()
    CompanionSettings().save(to: always)
    #expect(!CompanionSettings.movedToOneMic(in: always))
    #expect(!CompanionSettings.movedToOneMic(in: MemoryDefaults()))
}

@Test func aSavedOptionSpaceOpenShortcutMovesOnceAndSaysSo() {
    let d = MemoryDefaults()
    var old = CompanionSettings()
    old.open = Shortcut.legacyOpen
    old.memoryEnabled = false
    old.save(to: d)
    #expect(CompanionSettings.moveLegacyOpen(in: d))
    let moved = CompanionSettings.load(from: d)
    #expect(moved.open == Shortcut.defaultOpen)
    #expect(!moved.memoryEnabled)  // the rest is kept
    #expect(CompanionSettings.openMovedNote().contains("Gemini"))
    // Picked again on purpose: kept.
    old.save(to: d)
    #expect(!CompanionSettings.moveLegacyOpen(in: d))
    #expect(CompanionSettings.load(from: d).open == Shortcut.legacyOpen)
}

@Test func nothingSavedOrAnotherOpenShortcutIsLeftAlone() {
    let fresh = MemoryDefaults()
    #expect(!CompanionSettings.moveLegacyOpen(in: fresh))
    #expect(fresh.data(forKey: CompanionSettings.defaultsKey) == nil)
    let mine = MemoryDefaults()
    var s = CompanionSettings()
    s.open = Shortcut("option+cmd+k")
    s.save(to: mine)
    #expect(!CompanionSettings.moveLegacyOpen(in: mine))
    #expect(CompanionSettings.load(from: mine).open == Shortcut("option+cmd+k"))
}

@Test func theMicrophoneIsHeldWhileTheMacIsLockedOrAsleepAndComesBackAsItWasLeft() {
    var p = MicPause()
    let closes = p.began(.locked, micOn: true)
    #expect(closes && p.paused)
    // Asleep as well, with the microphone already closed: nothing more to close.
    let closesAgain = p.began(.asleep, micOn: false)
    let opensWhileLocked = p.ended(.asleep)
    let opens = p.ended(.locked)
    #expect(!closesAgain && !opensWhileLocked && opens && !p.paused)
    // It was off: it stays off.
    let closesOff = p.began(.asleep, micOn: false)
    let opensOff = p.ended(.asleep)
    #expect(!closesOff && !opensOff)
    // An unlock with no lock before it changes nothing.
    let opensUnasked = p.ended(.locked)
    #expect(!opensUnasked)
    // Turned off by the user meanwhile: that is how they left it.
    _ = p.began(.locked, micOn: true)
    p.userSwitched()
    let opensAfterSwitch = p.ended(.locked)
    #expect(!opensAfterSwitch)
}

@Test func firstWordSurvivesQuietAndAbruptOnsets() {
    for quietMs in [0, 440] {
        var d = UtteranceDetector()
        _ = feed(&d, noise(1000))
        let first = tone(quietMs, dbfs: -54) + tone(240, dbfs: -22)
        let events = feed(&d, first)
        let audio = events.flatMap { event -> [Int16] in
            switch event {
            case .started(let p): return p
            case .audio(let frame): return frame
            case .ended: return []
            }
        }
        #expect(audio.suffix(first.count).elementsEqual(first))
    }
}
