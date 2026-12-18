import Testing
@testable import FlickClient

@Suite struct SoundWatchTests {
    final class Fake: @unchecked Sendable {
        var others: Bool? = false
        var t = 100.0
    }

    @Test func anotherAppPlayingCountsWhileItPlaysAndThreeSecondsAfter() {
        let f = Fake()
        let w = SoundWatch(others: { f.others }, now: { f.t })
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
        let w = SoundWatch(others: { f.others }, now: { f.t })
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
        let w = SoundWatch(others: { f.others }, now: { f.t })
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
        let w = SoundWatch(others: { f.others }, now: { f.t })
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
        let w = SoundWatch(others: { f.others }, now: { f.t })
        #expect(w.playing() == nil)
    }

    @Test func theSystemAnswers() {
        #expect(SoundWatch.othersPlaying() != nil)
    }
}
