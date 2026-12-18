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
        f.t += 1
        #expect(w.playing() == true)
        f.others = false
        f.t += 2.5
        #expect(w.playing() == true, "a pause in a video is still the video")
        f.t += 1
        #expect(w.playing() == false)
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
