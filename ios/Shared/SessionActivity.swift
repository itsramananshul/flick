import ActivityKit
import AppIntents

struct SessionActivity: ActivityAttributes {
    struct ContentState: Codable, Hashable {
        var heard: String
        var doing: String
        var seconds: Int?
    }
}

struct StopFlick: LiveActivityIntent {
    static var title: LocalizedStringResource = "Stop Flick"
    static var isDiscoverable = false
    @MainActor func perform() async throws -> some IntentResult {
        #if !FLICK_WIDGET
        Assistant.shared.end()
        #endif
        return .result()
    }
}

struct CancelAction: LiveActivityIntent {
    static var title: LocalizedStringResource = "Cancel action"
    static var isDiscoverable = false
    @MainActor func perform() async throws -> some IntentResult {
        #if !FLICK_WIDGET
        await Assistant.shared.cancelAction()
        #endif
        return .result()
    }
}
