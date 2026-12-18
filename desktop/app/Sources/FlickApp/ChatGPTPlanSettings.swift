import FlickCore
import SwiftUI

/// What the brain runs on the ChatGPT plan: the model it says it uses, and
/// whether it asks for the plan's faster tier.
final class ChatGPTPlanModel: ObservableObject {
    static let shared = ChatGPTPlanModel()
    static let fastTierKey = "chatgptFastTier"

    /// The model the connected brain reported (`computer.label.updated`,
    /// `model`); nil until it did.
    @Published var used: String?

    /// On unless the user turned it off.
    static func fastTier(_ defaults: UserDefaults) -> Bool { defaults.object(forKey: fastTierKey) as? Bool ?? true }

    static func serveArguments(provider: String, defaults: UserDefaults) -> [String] {
        provider == ChatGPTPlan.providerName && !fastTier(defaults) ? ["--codex-fast-tier", "off"] : []
    }
}

/// Settings > Agent, while the ChatGPT plan plans.
struct ChatGPTPlanSection: View {
    @ObservedObject var state: AppState
    @ObservedObject var plan = ChatGPTPlanModel.shared
    @ViewState var fastTier: Bool

    init(state: AppState) {
        self.state = state
        _fastTier = ViewState(wrappedValue: ChatGPTPlanModel.fastTier(AppState.store))
    }

    var body: some View {
        Section(header: FormHeader("ChatGPT plan")) {
            LabeledContent("Model in use") {
                Text(plan.used ?? "Shown once Flick is connected").font(plan.used == nil ? T.body : T.mono)
                    .foregroundStyle(P.ink2)
            }
            Toggle(isOn: $fastTier) {
                Text("Faster replies")
                Text("Asks for your plan's faster tier when the model has one. Some models use up your plan sooner on it.")
            }
            .onChange(of: fastTier) { _, on in
                AppState.store.set(on, forKey: ChatGPTPlanModel.fastTierKey)
                state.fastModelChanged()
            }
        }
    }
}
