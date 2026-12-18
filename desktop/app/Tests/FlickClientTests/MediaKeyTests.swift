import AppKit
import Testing
@testable import FlickClient
@testable import FlickCore

/// "Lower the volume": key code 72/73 keyboard events change nothing on a
/// Mac. The volume keys are system-defined events, sent to the system in any
/// acting mode, with no app receiving input.
struct MediaKeyTests {
    @Test func volumeKeysAreSystemDefinedEvents() throws {
        #expect(MediaKey("volumeup")?.keyType == 0)
        #expect(MediaKey("volumedown")?.keyType == 1)
        #expect(MediaKey("mute")?.keyType == 7)
        #expect(MediaKey("playpause")?.keyType == 16)  // NX_KEYTYPE_PLAY: "pause", "play"
        #expect(Keys.normalize("playpause") == "playpause")
        #expect(MediaKey("a") == nil && MediaKey("return") == nil)
        let down = try #require(MediaKey("volumedown"))
        #expect(down.data1(down: true) == 0x10A00)
        #expect(down.data1(down: false) == 0x10B00)
        let ev = try #require(down.event(down: true))
        let ns = try #require(NSEvent(cgEvent: ev))
        #expect(ns.type == .systemDefined && ns.subtype.rawValue == 8 && ns.data1 == 0x10A00)
    }

    @Test func drivePressesTheVolumeWithNoTargetApp() {
        let poster = RecordingPoster()
        let ex = Executor(mode: .drive, poster: poster)
        let out = ex.execute(.press(keys: ["volumedown"]), mapping: nil)
        #expect(out.ok && out.via == "media-key" && out.error == nil)
        #expect(poster.log.map(\.0.kind) == [.keyDown, .keyUp])
        #expect(poster.log.allSatisfy { $0.1 == .system })
    }

    @Test func otherKeysAndChordsAreNotMediaKeys() {
        let ex = Executor(mode: .drive, poster: RecordingPoster())
        #expect(ex.mediaKey(.press(keys: ["cmd", "volumeup"])) == nil)
        #expect(ex.mediaKey(.press(keys: ["down"])) == nil)
        #expect(Executor(mode: .guide).mediaKey(.press(keys: ["volumeup"])) == nil)
    }
}
