import Testing
import FlickCore
@testable import FlickClient

struct OpenItemsTests {
    @Test func requiresExplicitOptIn() {
        var cfg = SessionConfig()
        #expect(!ClientSession(config: cfg).capabilities.contains("open.items.v1"))
        cfg.shareOpenItems = true
        #expect(ClientSession(config: cfg).capabilities.contains("open.items.v1"))
        cfg.captureEnabled = false
        #expect(!ClientSession(config: cfg).capabilities.contains("open.items.v1"))
    }

    @Test func missingOrStaleRevisionsFail() {
        #expect(!OpenWindows.current(nil, "current"))
        #expect(!OpenWindows.current(.string("previous"), "current"))
        #expect(!OpenWindows.current(.string(""), ""))
        #expect(OpenWindows.current(.string("current"), "current"))
    }

    @Test func privacyRequiresPositiveEvidence() {
        #expect(OpenWindows.privacy("Work", explicit: nil) == "unknown")
        #expect(OpenWindows.privacy("Work", explicit: false) == "ordinary")
        #expect(OpenWindows.privacy("Work", explicit: true) == "private")
        #expect(OpenWindows.privacy("Private Window", explicit: false) == "private")
        #expect(OpenWindows.privacy("Password Manager", explicit: nil) == "private")
        #expect(OpenWindows.title("Calendar", local: true, privacy: "private") == nil)
        #expect(OpenWindows.title("Calendar", local: true, privacy: "unknown") == "Calendar")
        #expect(OpenWindows.title("Calendar", local: false, privacy: "unknown") == nil)
        #expect(OpenWindows.title("Calendar", local: false, privacy: "ordinary") == nil)
        #expect(OpenWindows.title("https://example.org", local: true, privacy: "ordinary") == nil)
    }
}
