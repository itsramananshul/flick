import Testing
@testable import FlickClient

@Suite struct SoundWatchTests {
    final class Fake: @unchecked Sendable {
        var others: Bool? = false
        var t = 100.0
    }

    @Test func anotherAppPlayingCountsWhileItPlaysAndThreeSecondsAfter() {
        let f = Fake()
        let w = SoundWatch(others: { f.others }, level: { _, _ in .unavailable }, now: { f.t })
        #expect(w.playing() == false)
        f.others = true
        for _ in 0..<10 {  // five seconds of a video
            f.t += 0.5
            #expect(w.playing() == true)
        }
        f.others = false
        f.t += 2.5
        #expect(w.playing() == true, "a pause in a video is still the video")
        f.t += 1
        #expect(w.playing() == false)
    }

    @Test func aShortSoundIsHeldOnlyAsLongAsItLasted() {
        let f = Fake()
        let w = SoundWatch(others: { f.others }, level: { _, _ in .unavailable }, now: { f.t })
        f.others = true  // an alert: seen at one reading
        #expect(w.playing() == true)
        f.others = false
        f.t += 0.9
        #expect(w.playing() == true, "never less than a second")
        f.t += 0.2
        #expect(w.playing() == false, "not three seconds for a beep")
        // Two seconds of sound: two seconds after.
        f.others = true
        for _ in 0..<5 {
            f.t += 0.5
            #expect(w.playing() == true)
        }
        f.others = false
        f.t += 1.9
        #expect(w.playing() == true)
        f.t += 0.2
        #expect(w.playing() == false)
    }

    @Test func shortClipsOneAfterAnotherAreOneSound() {
        let f = Fake()
        let w = SoundWatch(others: { f.others }, level: { _, _ in .unavailable }, now: { f.t })
        // Clips that each open the output for under a second, with gaps
        // shorter than the hold.
        for _ in 0..<4 {
            f.others = true
            f.t += 0.4
            #expect(w.playing() == true)
            f.t += 0.4
            #expect(w.playing() == true)
            f.others = false
            f.t += 0.4
            #expect(w.playing() == true, "the gap between two clips")
        }
        f.t += 2.5
        #expect(w.playing() == true, "by now it has gone on long enough for the whole three seconds")
        f.t += 1
        #expect(w.playing() == false)
    }

    final class Level: @unchecked Sendable {
        var reading = SoundLevel.Reading.unavailable
        var asked: [Bool] = []
    }

    @Test func anOpenOutputWithNoSoundInItIsNotSound() {
        let f = Fake(), l = Level()
        let w = SoundWatch(others: { f.others }, level: { on, _ in l.asked.append(on); return l.reading }, now: { f.t })
        w.micOn = true
        l.asked = []
        f.others = true
        // Just opened: not known yet, so it counts for now, and is held for nothing.
        l.reading = .starting
        #expect(w.playing(sharing: true) == true)
        l.reading = .silent
        f.t += 0.5
        #expect(w.playing(sharing: true) == false, "a paused video holds nothing up")
        // The video goes on: sound, and the hold after it as ever.
        l.reading = .loud
        for _ in 0..<8 {
            f.t += 0.5
            #expect(w.playing(sharing: true) == true)
        }
        l.reading = .silent
        f.t += 2.5
        #expect(w.playing(sharing: true) == true, "a pause between two lines of the video")
        f.t += 1
        #expect(w.playing(sharing: true) == false)
        #expect(l.asked.allSatisfy { $0 }, "measured the whole time the output was open")
    }

    @Test func loudnessIsMeasuredOnlyWithTheMicOnTheScreenSharedAndAnOutputOpen() {
        let f = Fake(), l = Level()
        let w = SoundWatch(others: { f.others }, level: { on, _ in l.asked.append(on); return on ? l.reading : .unavailable }, now: { f.t })
        l.reading = .silent
        f.others = true
        #expect(w.playing(sharing: true) == true, "microphone off: by the open output, as before")
        #expect(l.asked == [false])
        w.micOn = true
        f.t += 0.5
        #expect(w.playing(sharing: false) == true, "screen not shared: nothing is measured")
        f.t += 0.5
        _ = w.playing(sharing: true)
        f.others = false
        f.t += 0.5
        _ = w.playing(sharing: true)
        #expect(l.asked == [false, false, true, false], "it stops with the reading that finds the output closed")
        w.micOn = false
        #expect(l.asked.last == false && l.asked.count == 5, "and when the microphone goes off")
    }

    @Test func whenTheLoudnessCannotBeMeasuredTheOpenOutputCounts() {
        let f = Fake(), l = Level()
        let w = SoundWatch(others: { f.others }, level: { _, _ in l.reading }, now: { f.t })
        w.micOn = true
        f.others = true
        l.reading = .unavailable
        #expect(w.playing(sharing: true) == true)
        f.others = false
        f.t += 0.9
        #expect(w.playing(sharing: true) == true, "held as an open output is")
    }

    @Test func theMeterKnowsSilenceOnlyAfterItHasListenedAWhile() {
        var m = SoundLevel.Meter()
        #expect(m.reading(since: 0, now: 10) == .starting, "no stream yet")
        m.began = 10
        #expect(m.reading(since: 9.6, now: 10.2) == .starting)
        #expect(m.reading(since: 10.2, now: 10.6) == .silent)
        m.heard(0.0004, at: 10.7)  // below what counts
        #expect(m.reading(since: 10.6, now: 11.0) == .silent)
        m.heard(0.05, at: 11.1)
        #expect(m.reading(since: 11.0, now: 11.4) == .loud)
        #expect(m.reading(since: 11.4, now: 11.8) == .silent, "sound before the last reading is not sound now")
        // Sound in the first moment is sound at once.
        var n = SoundLevel.Meter(began: 20)
        n.heard(0.2, at: 20.1)
        #expect(n.reading(since: 19.8, now: 20.2) == .loud)
    }

    @Test func anOutputNobodyCanHearIsNotSound() {
        #expect(SoundWatch.heard(muted: false, volume: 0.5, builtIn: true, source: 0x6973_706B))  // the speakers
        #expect(!SoundWatch.heard(muted: true, volume: 0.5, builtIn: true, source: nil))
        #expect(!SoundWatch.heard(muted: false, volume: 0, builtIn: false, source: nil))
        #expect(!SoundWatch.heard(muted: false, volume: 0.5, builtIn: true, source: SoundWatch.headphoneJack))
        // Headphones plugged in while the sound goes to another output: that
        // output is asked, and it is heard.
        #expect(SoundWatch.heard(muted: false, volume: 0.5, builtIn: false, source: SoundWatch.headphoneJack))
        // What an output does not say counts as heard.
        #expect(SoundWatch.heard(muted: nil, volume: nil, builtIn: false, source: nil))
    }

    @Test func flickOwnVoiceIsNotAnotherAppPlaying() {
        let f = Fake()
        let w = SoundWatch(others: { f.others }, level: { _, _ in .unavailable }, now: { f.t })
        f.others = true  // the system speaks for Flick from another process
        #expect(w.playing(ownVoice: true) == false)
        f.t += 0.5
        #expect(w.playing() == false, "the tail of its voice")
        f.others = false
        f.t += 1
        #expect(w.playing() == false)
        // Music that goes on after Flick spoke is music.
        f.others = true
        f.t += 2
        #expect(w.playing() == true)
    }

    @Test func aSystemThatDoesNotSayIsUnknown() {
        let f = Fake()
        f.others = nil
        let w = SoundWatch(others: { f.others }, level: { _, _ in .unavailable }, now: { f.t })
        #expect(w.playing() == nil)
    }

    @Test func theSystemAnswers() {
        #expect(SoundWatch.othersPlaying() != nil)
    }
}
