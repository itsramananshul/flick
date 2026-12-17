import Foundation
import Testing
@testable import FlickClient

/// A spoken app name a letter or two off still opens the app meant.
@Suite struct AppNameMatchTests {
    let apps = ["Safari", "Spotify", "Calculator", "Notes", "Numbers", "WhatsApp"]
        .map { URL(fileURLWithPath: "/Applications/\($0).app") }

    func opens(_ name: String) -> String? {
        guard case .app(let path)? = ApplicationNames.closest(name, among: apps) else { return nil }
        return URL(fileURLWithPath: path).deletingPathExtension().lastPathComponent
    }

    @Test func aNameALetterOffOpensTheAppMeant() {
        #expect(opens("Sofari") == "Safari")
        #expect(opens("spotfy") == "Spotify")
        #expect(opens("calculater") == "Calculator")
        #expect(opens("Whats app") == "WhatsApp")
    }

    @Test func shortOrUnclearNamesOpenNothing() {
        #expect(opens("Note") == nil)  // under 5 letters
        #expect(opens("Rain Notes") == nil)
        #expect(opens("Photoshop") == nil)
    }
}
