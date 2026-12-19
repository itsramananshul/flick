import AppKit
import Testing
@testable import FlickClient

struct ContextReaderTests {
    @Test func columnViewKeepsTheFileAndDropsItsFolders() {
        let urls = ["/", "/tmp/pics", "/tmp/pics/garden.png", "/tmp"].map { URL(fileURLWithPath: $0) }
        #expect(ContextReader.files(urls) == ["/tmp/pics/garden.png"])
        // Two files side by side both stay, also when one name starts with the other.
        let two = ["/tmp/a", "/tmp/ab"].map { URL(fileURLWithPath: $0) }
        #expect(ContextReader.files(two) == ["/tmp/a", "/tmp/ab"])
    }

    @Test func theAccountNameStaysHere() {
        #expect(ContextReader.shown("/Users/someone/Pictures/a.png", home: "/Users/someone") == "~/Pictures/a.png")
        let other = ["", "Users", "someone-else", "a.png"].joined(separator: "/")
        #expect(ContextReader.shown(other, home: "/Users/someone") == other)
        #expect(ContextReader.path("https://example.com/deck") == nil)
        #expect(ContextReader.path("file:///tmp/my%20deck.pptx") == "/tmp/my deck.pptx")
    }

    @Test func theClipboardIsNamedByKindOnly() {
        #expect(ContextReader.clipboard([.tiff]) == "picture")
        #expect(ContextReader.clipboard([.string, .fileURL]) == "files")
        #expect(ContextReader.clipboard([.html, .string]) == "text")
        #expect(ContextReader.clipboard([.sound]) == "other")
        #expect(ContextReader.clipboard([]) == nil)
    }
}
