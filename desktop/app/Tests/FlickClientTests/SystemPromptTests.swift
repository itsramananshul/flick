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

    @Test func otherPromptsAreNot() {
        #expect(!SystemPrompt.authenticates(path: "/System/Library/CoreServices/CoreServicesUIAgent.app/Contents/MacOS/CoreServicesUIAgent"))
        #expect(!SystemPrompt.authenticates(path: "/System/Library/CoreServices/UserNotificationCenter.app/Contents/MacOS/UserNotificationCenter"))
    }
}
