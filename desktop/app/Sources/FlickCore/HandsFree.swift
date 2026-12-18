import Foundation

/// The microphone has one mode: on or off. While it is on Flick listens the
/// whole time, also while it works, and sorts what it hears (docs/talk.md).
public enum Listening {
    public static let detail =
        "Click the microphone or press its keys once, and just talk. Flick listens until you turn it off, also while it works: say what you want, add to it, change your mind, or say stop. It acts on the first part of a sentence while you are still speaking, and leaves alone what is not meant for it."
}

/// A shortcut made of modifier keys alone (⌃⌘), pressed together and let go.
/// Carbon hot keys need a key, so the app feeds this from flagsChanged,
/// keyDown and mouse-down monitors. Pure and clock-injected for tests.
///
/// - `pressed` when exactly the chord's modifiers become held.
/// - `released(clean:)` when one of them is let go. Clean means nothing else
///   happened while they were held: no other modifier, no key, no click,
///   and not held longer than `maxTap` (a tap toggles; a slow hold does not).
/// - `cancelled` once, as soon as the chord becomes part of something else
///   (⌃⌘Q, ⌃⌘-click), so a hold-to-talk chord can drop what it recorded.
public struct ModifierChord: Equatable, Sendable {
    public enum Event: Equatable, Sendable {
        case pressed
        case released(clean: Bool)
        case cancelled
    }

    public let modifiers: Set<Shortcut.Modifier>
    public let maxTap: TimeInterval
    private var down = false
    private var tainted = false
    private var downAt: TimeInterval = 0

    public init(_ modifiers: Set<Shortcut.Modifier>, maxTap: TimeInterval = 1.0) {
        self.modifiers = modifiers
        self.maxTap = maxTap
    }

    public var isHeld: Bool { down }

    /// The modifier state after a flagsChanged event.
    public mutating func flags(_ now: Set<Shortcut.Modifier>, at t: TimeInterval) -> Event? {
        if !down {
            // Only the chord, from fewer keys: pressing ⌃ then ⌘ counts; a
            // chord reached by letting go of ⇧ from ⌃⇧⌘ does not.
            guard now == modifiers else { return nil }
            down = true
            tainted = false
            downAt = t
            return .pressed
        }
        if now == modifiers { return nil }
        if now.isSuperset(of: modifiers) {
            // Another modifier joined: this is some other shortcut.
            return taint()
        }
        down = false
        let clean = !tainted && t - downAt <= maxTap
        return .released(clean: clean)
    }

    /// A key or a mouse button went down (anywhere).
    public mutating func otherInput() -> Event? {
        guard down else { return nil }
        return taint()
    }

    private mutating func taint() -> Event? {
        guard !tainted else { return nil }
        tainted = true
        return .cancelled
    }
}

/// Always listening: splits the microphone stream into utterances with an
/// energy voice-activity detector and an adaptive noise floor (the quietest
/// frame of the last few seconds: speech always has gaps, a fan does not). Pure: feed it
/// 24 kHz mono PCM16 samples; it says when speech starts (with a short
/// pre-roll so the first syllable is kept), which samples belong to the
/// utterance, and when it ended (silence for `endSilence`, or too long).
///
/// Silence between utterances is never emitted: only speech leaves the Mac.
/// While Flick itself is speaking (`speaking: true`) speech has to be louder
/// and longer before it counts, so the echo cancellation's residue of
/// Flick's own voice does not barge in.
public struct UtteranceDetector: Sendable {
    public struct Tuning: Equatable, Sendable {
        public var sampleRate = 24_000
        public var frameMs = 20
        /// Voiced this long, nearly without a gap, before speech counts.
        public var onsetMs = 160
        /// The same while Flick is speaking.
        public var bargeInOnsetMs = 280
        /// Kept from just before the onset.
        public var prerollMs = 300
        /// Quiet this long ends the utterance. Every millisecond here comes
        /// before anything happens ("open Safari" waited 1.2 s for it). The
        /// brain, which has the words, joins the pieces of a sentence said
        /// with pauses ("8 plus 7 … plus 6") and waits longer when they stop
        /// on "plus" or "and" (HeldSpeech).
        public var endSilenceMs = 700
        /// An utterance is cut here (the brain transcribes up to 120 s).
        public var maxUtteranceMs = 30_000
        /// Above the noise floor by this much is voice.
        public var marginDB = 10.0
        /// The same while Flick is speaking.
        public var bargeInMarginDB = 18.0
        /// Never voice below this, however quiet the room.
        public var minVoiceDBFS = -50.0
        /// While Flick is speaking.
        public var bargeInMinVoiceDBFS = -38.0
        /// Within an utterance a frame this much under the onset threshold still counts as voice.
        public var hangoverDB = 4.0
        /// One request only: within an utterance, sound this much quieter than
        /// the speech itself is the room (a café, a street), not more speech,
        /// and one loud moment in the quiet does not start the wait again.
        /// nil: any sound above the noise floor goes on counting.
        public var belowSpeechDB: Double?
        /// The noise floor is the quietest frame of this long.
        public var floorWindowMs = 5_000
        /// Heard this long before anything can count as speech (the floor has a first measure).
        public var warmUpMs = 200
        /// The floor never goes above this, so a long loud stretch cannot deafen it.
        public var maxFloorDBFS = -30.0

        public init() {}

        /// The mic button's one request. The brain joins no pieces here, so a
        /// short pause inside a sentence is waited out a little longer.
        public static var oneRequest: Tuning {
            var t = Tuning()
            t.endSilenceMs = 900
            t.maxUtteranceMs = 110_000
            t.belowSpeechDB = 14
            return t
        }

        var frameSamples: Int { sampleRate * frameMs / 1000 }
    }

    public enum Event: Equatable, Sendable {
        /// Speech began; `preroll` is the audio just before and during the onset.
        case started(preroll: [Int16])
        /// More of the utterance.
        case audio([Int16])
        /// The utterance is over: send it for transcription.
        case ended
    }

    public let tuning: Tuning
    public private(set) var inSpeech = false
    /// The running estimate of the room's noise, in dBFS.
    public private(set) var noiseFloor: Double = -60
    private var pending: [Int16] = []
    private var history: [[Int16]] = []
    /// Every frame's level over the floor window, oldest first (ring).
    private var levels: [Double] = []
    private var levelAt = 0
    private var voicedRun = 0
    private var silentRun = 0
    private var utteranceMs = 0
    /// How loud this utterance's speech is: follows its voiced frames, mostly the loud ones.
    private var speechLevel = -120.0

    public init(tuning: Tuning = Tuning()) {
        self.tuning = tuning
    }

    /// Feed samples as they arrive. `speaking`: Flick's own voice is playing.
    public mutating func push(_ samples: [Int16], speaking: Bool = false) -> [Event] {
        pending += samples
        var out: [Event] = []
        let n = tuning.frameSamples
        while pending.count >= n {
            let frame = Array(pending.prefix(n))
            pending.removeFirst(n)
            out += step(frame, speaking: speaking)
        }
        return out
    }

    /// Drop everything (listening turned off, or the brain is stopping).
    /// An utterance in progress ends without `ended`.
    public mutating func reset() {
        inSpeech = false
        pending.removeAll()
        history.removeAll()
        voicedRun = 0
        silentRun = 0
        utteranceMs = 0
        levels.removeAll()
        levelAt = 0
        noiseFloor = -60
    }

    private mutating func noteLevel(_ db: Double) {
        let cap = max(1, tuning.floorWindowMs / tuning.frameMs)
        if levels.count < cap {
            levels.append(db)
        } else {
            levels[levelAt] = db
            levelAt = (levelAt + 1) % cap
        }
        noiseFloor = min(max(levels.min() ?? db, -90), tuning.maxFloorDBFS)
    }

    public static func dbfs(_ s: [Int16]) -> Double {
        let r = AudioLevelMath.rms(s)
        return r > 0 ? 20 * log10(r) : -120
    }

    func threshold(speaking: Bool) -> Double {
        let margin = speaking ? tuning.bargeInMarginDB : tuning.marginDB
        let floor = speaking ? tuning.bargeInMinVoiceDBFS : tuning.minVoiceDBFS
        return max(noiseFloor + margin, floor)
    }

    private mutating func step(_ frame: [Int16], speaking: Bool) -> [Event] {
        let db = Self.dbfs(frame)
        let ms = tuning.frameMs
        noteLevel(db)
        if inSpeech {
            utteranceMs += ms
            var voiced = db >= threshold(speaking: false) - tuning.hangoverDB
            if let below = tuning.belowSpeechDB {
                voiced = voiced && db >= speechLevel - below
                if voiced { speechLevel += (db - speechLevel) * (db > speechLevel ? 0.3 : 0.02) }
                // Speech going on takes the quiet back in a few frames; a clink does not.
                silentRun = voiced ? max(0, silentRun - 5 * ms) : silentRun + ms
            } else {
                silentRun = voiced ? 0 : silentRun + ms
            }
            if silentRun >= tuning.endSilenceMs || utteranceMs >= tuning.maxUtteranceMs {
                inSpeech = false
                silentRun = 0
                voicedRun = 0
                history.removeAll()
                return [.audio(frame), .ended]
            }
            return [.audio(frame)]
        }
        let voiced = db >= threshold(speaking: speaking) && levels.count * ms >= tuning.warmUpMs
        history.append(frame)
        let keep = max(1, (tuning.prerollMs + tuning.bargeInOnsetMs) / ms)
        if history.count > keep { history.removeFirst(history.count - keep) }
        // One quiet frame inside an onset is a gap between sounds, not the end.
        voicedRun = voiced ? voicedRun + ms : max(0, voicedRun - ms)
        let onset = speaking ? tuning.bargeInOnsetMs : tuning.onsetMs
        guard voicedRun >= onset else { return [] }
        inSpeech = true
        voicedRun = 0
        silentRun = 0
        let prerollFrames = max(1, (tuning.prerollMs + onset) / ms)
        let preroll = Array(history.suffix(prerollFrames).joined())
        speechLevel = history.suffix(prerollFrames).map(Self.dbfs).max() ?? db
        utteranceMs = preroll.count * 1000 / tuning.sampleRate
        history.removeAll()
        return [.started(preroll: preroll)]
    }
}

/// The microphone while the Mac is locked or asleep: closed, and back to how
/// the user left it afterwards. Only the user's switch turns it on or off for
/// good; this holds it for a while.
public struct MicPause: Equatable, Sendable {
    public enum Reason: Hashable, Sendable { case locked, asleep }
    public private(set) var reasons: Set<Reason> = []
    /// The microphone was on when the first reason began.
    public private(set) var resumes = false

    public init() {}

    public var paused: Bool { !reasons.isEmpty }

    /// `reason` began. True: close the microphone now.
    public mutating func began(_ reason: Reason, micOn: Bool) -> Bool {
        let first = reasons.isEmpty
        reasons.insert(reason)
        if first { resumes = micOn }
        return first && micOn
    }

    /// `reason` is over. True: open the microphone again.
    public mutating func ended(_ reason: Reason) -> Bool {
        guard reasons.remove(reason) != nil, reasons.isEmpty else { return false }
        defer { resumes = false }
        return resumes
    }

    /// The user used the switch meanwhile: that is how they left it.
    public mutating func userSwitched() { resumes = false }
}

/// RMS in 0...1 of PCM16 samples (FlickClient's AudioLevel shares the formula).
public enum AudioLevelMath {
    public static func rms(_ s: [Int16]) -> Double {
        guard !s.isEmpty else { return 0 }
        var sum = 0.0
        for v in s { let f = Double(v) / 32768; sum += f * f }
        return (sum / Double(s.count)).squareRoot()
    }
}
