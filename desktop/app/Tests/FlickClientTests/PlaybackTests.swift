import Foundation
import Testing
@testable import FlickClient
@testable import FlickCore

@Suite struct PlayerControlTests {
    @Test func aButtonSaysWhatItOffers() {
        for n in ["Pause", "Pause (k)", "Pause keyboard shortcut k", "pause video", "Pausieren", "一時停止", "Wiedergabe anhalten"] {
            #expect(PlayerControl(n) == .pause, "\(n)")
        }
        for n in ["Play", "Play (k)", "Resume playback", "Abspielen", "Wiedergabe", "Play video"] { #expect(PlayerControl(n) == .play, "\(n)") }
        for n in ["Play/Pause", "Play or Pause", "Play / Pause (space)"] { #expect(PlayerControl(n) == .both, "\(n)") }
        for n in ["Play Slideshow", "Play All", "Play Ed Sheeran", "Pause Sync for 2 Hours", "Display", "", "Autoplay is on", "Delete"] {
            #expect(PlayerControl(n) == nil, "\(n)")
        }
    }

    @Test func pauseWinsAndAListOfPlayButtonsSaysNothing() {
        #expect(PlayerControl.told([(.play, 1), (.pause, 2), (.play, 3)])?.1 == 2)
        #expect(PlayerControl.told([(.play, 1), (.play, 2)]) == nil)
        #expect(PlayerControl.told([(.play, 1), (.both, 2)])?.1 == 1)
        #expect(PlayerControl.told([(PlayerControl, Int)]()) == nil)
    }
}

/// A player and the sound of the computer, as `media` reads them.
private final class Room {
    var says: PlayerControl?
    var sound: Set<SoundingApp> = []
    var presses = 0
    var onPress: (Room) -> Void = { _ in }
    let poster = RecordingPoster()

    init(_ says: PlayerControl?, sound: Set<SoundingApp> = []) { self.says = says; self.sound = sound }

    func run(play: Bool, any: Bool = false, mode: InputMode = .drive) -> ExecOutcome {
        let ex = Executor(mode: mode, poster: poster)
        ex.soundingApps = { self.keys > 0 ? self.afterKey : self.sound }
        ex.findPlayer = {
            self.says.map { s in
                Executor.Player(says: s, name: { self.says }, press: { self.presses += 1; self.onPress(self); return true })
            }
        }
        return ex.execute(.media(play: play, any: any), mapping: nil)
    }
    var afterKey: Set<SoundingApp> = []
    var keys: Int { poster.log.count / 2 }
}

@Suite struct PlaybackTests {
    let music = SoundingApp(pid: 999_991, bundle: "x.music"), other = SoundingApp(pid: 999_992, bundle: "x.other")

    @Test func pausesThePlayerInFrontAndSeesThatItDid() {
        let r = Room(.pause)
        r.onPress = { $0.says = .play }
        let out = r.run(play: false)
        #expect(out.ok && out.observed["playback"] == "paused" && r.presses == 1 && r.keys == 0)
    }

    @Test func neverStartsWhatStandsStill() {
        let r = Room(.play)
        let out = r.run(play: false)
        #expect(out.ok && out.observed["playback"] == "nothing playing" && r.presses == 0 && r.keys == 0)
        let quiet = Room(nil)
        #expect(quiet.run(play: false).error == "no_player" && quiet.keys == 0)
        // One button for both and no sound: still, or a silent video. The model looks.
        let both = Room(.both)
        #expect(both.run(play: false).error == "no_player" && both.presses == 0)
    }

    @Test func playsOnceAndNotWhenItPlaysAlready() {
        let r = Room(.play)
        r.onPress = { $0.says = .pause }
        #expect(r.run(play: true).observed["playback"] == "playing" && r.presses == 1)
        #expect(r.run(play: true).observed["playback"] == "playing" && r.presses == 1)
    }

    @Test func aPlayerThatDoesNotFollowIsSaid() {
        let out = Room(.pause).run(play: false)
        #expect(!out.ok && out.error == "media_failed")
    }

    @Test func withoutAPlayerInFrontOnlyWhatSoundsIsPaused() {
        let r = Room(nil, sound: [music])
        let out = r.run(play: false)
        #expect(out.ok && out.observed["playback"] == "paused" && out.via == "media-key" && r.keys == 1)
    }

    @Test func aKeyThatStartedAnotherAppIsTakenBack() {
        let r = Room(nil, sound: [music])
        r.afterKey = [music, other]
        let out = r.run(play: false)
        #expect(out.error == "media_failed" && r.keys == 2)
    }

    @Test func playWithoutAPlayerGoesBackUnlessAnyAppMayPlay() {
        let r = Room(nil)
        #expect(r.run(play: true).error == "no_player" && r.keys == 0)
        #expect(r.run(play: true, any: true).ok && r.keys == 1)
        #expect(Room(nil, sound: [music]).run(play: true, any: true).observed["playback"] == "playing")
    }

    @Test func guideNeverActs() {
        #expect(Room(.pause).run(play: false, mode: .guide).error == Executor.guideRefusal)
    }

    @Test func parsesTheLine() {
        #expect(CommandParser.parse("media pause", width: nil, height: nil)?.command == .media(play: false, any: false))
        #expect(CommandParser.parse("media play any", width: nil, height: nil)?.command == .media(play: true, any: true))
        #expect(CommandParser.parse("media pause any", width: nil, height: nil)?.command == nil)
        #expect(CommandParser.parse("media is on", width: nil, height: nil)?.command == nil)
    }
}
