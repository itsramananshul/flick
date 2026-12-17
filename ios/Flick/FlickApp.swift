import AppIntents
import AVFoundation
import SwiftUI

struct StartFlick: AppIntent {
    static var title: LocalizedStringResource = "Start listening"
    static var openAppWhenRun = true
    static var authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        Assistant.shared.start()
        return .result()
    }
}

struct FlickShortcuts: AppShortcutsProvider {
    static var appShortcuts: [AppShortcut] {
        AppShortcut(intent: StartFlick(), phrases: ["Start listening with \(.applicationName)",
                                                   "Talk to \(.applicationName)"],
                    shortTitle: "Start listening", systemImageName: "waveform")
    }
}

@main
struct FlickApp: App {
    @StateObject private var assistant = Assistant.shared
    #if DEBUG
    init() {
        if let value = getenv("FLICK_PROXY_KEY") {
            let key = String(cString: value).trimmingCharacters(in: .whitespacesAndNewlines)
            unsetenv("FLICK_PROXY_KEY")
            if !key.isEmpty, let endpoint = Proxy.api(Proxy.base) {
                do { try Vault.proxy.save(Proxy(endpoint: endpoint, key: key)) }
                catch { SessionLog.record("key save error " + SessionLog.issue(error)) }
            }
        }
        if ProcessInfo.processInfo.arguments.contains("--check-connections") {
            Task { @MainActor in
                let app = Assistant.shared
                await Phone.check(base: app.base, model: app.model)
            }
        }
    }
    #endif

    var body: some Scene {
        WindowGroup {
            Home(assistant: assistant)
                .preferredColorScheme(.dark)
                .tint(.white)
                .onOpenURL { url in assistant.openLink(url) }
                .onReceive(NotificationCenter.default.publisher(for: UIApplication.protectedDataWillBecomeUnavailableNotification)) { _ in
                    assistant.end()
                }
                .onReceive(NotificationCenter.default.publisher(for: AVAudioSession.interruptionNotification)) { note in
                    if note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt == AVAudioSession.InterruptionType.began.rawValue {
                        assistant.end("Audio interrupted. Tap to restart.")
                    }
                }
        }
    }
}
