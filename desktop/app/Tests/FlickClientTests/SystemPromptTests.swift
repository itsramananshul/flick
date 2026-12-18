import Darwin
import FlickCore
import Testing
@testable import FlickClient

@Suite struct SystemPromptTests {
    @Test(arguments: [
        "/System/Library/CoreServices/CoreServicesUIAgent.app/Contents/MacOS/CoreServicesUIAgent",
        "/System/Library/CoreServices/UserNotificationCenter.app/Contents/MacOS/UserNotificationCenter",
        "/System/Library/Frameworks/Security.framework/Versions/A/MachServices/SecurityAgent.bundle/Contents/MacOS/SecurityAgent",
        "/System/Library/CoreServices/SomethingNew.app/Contents/MacOS/SomethingNew",
    ])
    func aHelperOfTheSystemIsAPrompt(path: String) {
        #expect(SystemPrompt.isPrompter(path: path, regularApp: false))
    }

    @Test func appsTheDockAndPagesAreNot() {
        #expect(!SystemPrompt.isPrompter(path: "/System/Applications/Notes.app/Contents/MacOS/Notes", regularApp: true))
        #expect(!SystemPrompt.isPrompter(path: "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder", regularApp: true))
        #expect(!SystemPrompt.isPrompter(path: "/System/Library/CoreServices/Dock.app/Contents/MacOS/Dock", regularApp: false))
        #expect(!SystemPrompt.isPrompter(path: "/Applications/Some.app/Contents/MacOS/Helper", regularApp: false))
        #expect(!SystemPrompt.isPrompter(
            path: "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.WebContent.xpc/Contents/MacOS/com.apple.WebKit.WebContent",
            regularApp: false))
    }

    @Test(arguments: [
        "/System/Library/Frameworks/Security.framework/Versions/A/MachServices/SecurityAgent.bundle/Contents/MacOS/SecurityAgent",
        "/System/Library/Frameworks/LocalAuthentication.framework/Support/coreauthd",
        "/System/Library/Frameworks/LocalAuthentication.framework/Support/coreautha.bundle/Contents/MacOS/coreautha",
    ])
    func passwordAndFingerprintPromptsAreTheUsers(path: String) {
        #expect(SystemPrompt.authenticates(path: path))
    }

    /// The alert was in front, so its button was pressed by its number and not at a point.
    @Test(arguments: [true, false])
    func itsListedButtonsAreMarked(secret: Bool) {
        func entry(_ title: String, pid: pid_t) -> ElementEntry<Int> {
            ElementEntry(info: AXElementInfo(role: "AXButton", title: title, x: 10, y: 10, w: 80, h: 20), actionable: true,
                         snapshot: ElementSnapshot(role: "AXButton", name: title, frame: [10, 10, 80, 20], enabled: true, pid: pid), ref: 0)
        }
        var entries = [entry("Open", pid: 7), entry("Finder", pid: 8)]
        ScreenElementReader.markPrompt(&entries, pid: 7, secret: secret)
        #expect(entries[0].info.system == true && entries[0].info.secret == (secret ? true : nil))
        #expect(entries[1].info.system == nil && entries[1].info.secret == nil)
    }

    @Test func otherPromptsAreNot() {
        #expect(!SystemPrompt.authenticates(path: "/System/Library/CoreServices/CoreServicesUIAgent.app/Contents/MacOS/CoreServicesUIAgent"))
        #expect(!SystemPrompt.authenticates(path: "/System/Library/CoreServices/UserNotificationCenter.app/Contents/MacOS/UserNotificationCenter"))
    }
}
