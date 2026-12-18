import AppKit
import FlickClient
import FlickCore
import SwiftUI

/// What the Fast model section shows besides the setting itself: the
/// server's model list and the last Test result. Both come from a click.
@MainActor
final class FastModelPanel: ObservableObject {
    static let shared = FastModelPanel()

    enum Line: Equatable {
        case working(String)
        case good(String)
        case failed(String)
    }

    @Published var models: [String] = []
    @Published var line: Line?
    /// Is a key saved (existence only); renders answer without the Keychain.
    var keyIsSaved: () -> Bool = { KeychainStore.has(account: FastModel.keyAccount) }
    /// Read only to send to the user's own server, on their click.
    var readKey: () -> String? = { KeychainStore.read(account: FastModel.keyAccount) }

    func loadModels(_ fast: FastModel) {
        line = .working("Asking the server for its models")
        let key = readKey()
        Task {
            switch await FastModelProbe.models(fast, key: key) {
            case .models(let names):
                models = names
                line = .good(names.count == 1 ? "1 model" : "\(names.count) models: pick one from the list")
            case .failed(let why): line = .failed(why)
            case .firstReply: break
            }
        }
    }

    func test(_ fast: FastModel) {
        line = .working("Testing")
        let key = readKey()
        Task {
            switch await FastModelProbe.test(fast, key: key) {
            case .firstReply(let seconds): line = .good(FastModel.timeText(seconds))
            case .failed(let why): line = .failed(why)
            case .models: break
            }
        }
    }
}

/// Settings > Agent > Fast model.
struct FastModelSection: View {
    @ObservedObject var state: AppState
    @ObservedObject var panel: FastModelPanel
    @ViewState var keyDraft = KeychainDraft()

    static let intro = "Simple steps (one click, one key, a short search) go to this model first, so they start sooner. "
        + "Your agent takes over when a step is harder, or when this model fails or is slow."
    static let sends = "For those steps the request and the text of what is on screen go to this server: no screenshot "
        + "and not your voice. Before anything goes there, Flick shows “What Flick sends” with this server's name, "
        + "and waits for you to accept it. The key stays in your login Keychain."

    var fast: FastModel { state.fastModel }
    var canAsk: Bool { fast.baseURL != nil && fast.problem != .cleartext }

    var body: some View {
        Section(header: FormHeader("Fast model")) {
            Toggle(isOn: Binding(get: { state.fastModel.on }, set: { on in
                state.fastModel.on = on
                state.fastModelChanged()
            })) {
                VStack(alignment: .leading, spacing: 2) {
                    Text("Use a fast model for simple steps")
                    Text(Self.intro).font(T.callout).foregroundStyle(P.ink2)
                }
            }
            LabeledContent("Server") {
                TextField("", text: $state.fastModel.address, prompt: Text("https://models.example.com/v1"))
                    .font(T.mono).textFieldStyle(.roundedBorder).frame(width: 300)
                    .onSubmit { state.fastModelChanged() }
            }
            LabeledContent("Model") {
                HStack(spacing: 6) {
                    TextField("", text: $state.fastModel.model, prompt: Text("model name"))
                        .font(T.mono).textFieldStyle(.roundedBorder).frame(width: 206)
                        .onSubmit { state.fastModelChanged() }
                    Menu("List") {
                        if panel.models.isEmpty {
                            Button("Get the server's models") { panel.loadModels(fast) }
                        } else {
                            ForEach(panel.models, id: \.self) { name in
                                Button(name) {
                                    state.fastModel.model = name
                                    state.fastModelChanged()
                                }
                            }
                            Divider()
                            Button("Get the list again") { panel.loadModels(fast) }
                        }
                    }
                    .frame(width: 88).disabled(!canAsk)
                }
            }
            if panel.keyIsSaved() && !keyDraft.replacing {
                LabeledContent("Key") {
                    HStack(spacing: 8) {
                        Text("Saved in Keychain").font(T.callout).foregroundStyle(P.ink2)
                        Button("Replace") { keyDraft.beginReplacement() }
                    }
                }
            } else {
                LabeledContent("Key") {
                    HStack(spacing: 6) {
                        SecureField("", text: $keyDraft.value, prompt: Text("Paste the server's key")).frame(width: 236)
                        Button("Save") {
                            if keyDraft.save(using: { KeychainStore.save($0, account: FastModel.keyAccount) }) {
                                state.fastModelChanged()
                            }
                        }.disabled(!keyDraft.canSave)
                    }
                }
            }
            if keyDraft.saveFailed { Text("Could not save to Keychain. Try again.").foregroundStyle(P.ink) }
            LabeledContent {
                Button("Test") { panel.test(fast) }
                    .disabled(!canAsk || fast.problem != nil || panel.line == .working("Testing"))
            } label: {
                resultLine
            }
            if fast.on, let problem = fast.problem {
                Text("Not in use yet. " + problem.text).font(T.callout).foregroundStyle(P.hold)
            }
            Text(Self.sends).font(T.callout).foregroundStyle(P.ink2)
        }
    }

    @ViewBuilder var resultLine: some View {
        switch panel.line {
        case .none:
            Text("One tiny request: how long until the first reply.").font(T.callout).foregroundStyle(P.ink2)
        case .working(let text):
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(text).font(T.callout).foregroundStyle(P.ink2)
            }
        case .good(let text):
            HStack(spacing: 6) {
                Circle().fill(P.landed).frame(width: 6, height: 6)
                Text(text).font(T.callout).foregroundStyle(P.ink)
            }
        case .failed(let text):
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Circle().fill(P.cutaway).frame(width: 6, height: 6)
                Text(text).font(T.callout).foregroundStyle(P.ink).textSelection(.enabled)
            }
        }
    }
}

/// `FlickApp --render-fast-model DIR`: the Fast model section in its states
/// (off, set up and tested, a failed test, turned on before it is complete)
/// and the "What Flick sends" sentence with the server named, to PNG. Never
/// shown on screen; sample data only, a throwaway settings suite, no
/// Keychain read and no request to any server.
@MainActor
enum FastModelRender {
    static func run(to dir: String) -> Bool {
        KeychainStore.service = "dev.flick.desktop.fast-model-render"
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        guard let store = UserDefaults(suiteName: Shots.suite) else { return false }
        store.removePersistentDomain(forName: Shots.suite)
        defer { store.removePersistentDomain(forName: Shots.suite) }
        Shots.isolateSettings(store: store)
        let state = Shots.sample()
        let panel = FastModelPanel()
        var saved = false
        panel.keyIsSaved = { saved }
        panel.readKey = { nil }
        let width = SettingsView.size.width - SettingsView.sidebarWidth - 1
        func shot(_ name: String, height: CGFloat) -> Bool {
            let view = Form { FastModelSection(state: state, panel: panel) }
                .formStyle(.grouped).scrollContentBackground(.hidden).toggleStyle(FlickSwitch())
                .environment(\.colorScheme, .dark).tint(P.ink)
                .background(Theme.Strip.background)
            return LinkRender.png(view, size: CGSize(width: width, height: height), to: out.appendingPathComponent(name + ".png"))
        }
        var ok = true
        state.fastModel = FastModel()
        ok = shot("mac-settings-fast-model-off", height: 430) && ok

        saved = true
        state.fastModel = FastModel(on: true, address: "https://models.example.com/v1", model: "small-fast-model")
        panel.models = ["large-model", "small-fast-model"]
        panel.line = .good(FastModel.timeText(0.42))
        ok = shot("mac-settings-fast-model-on-tested", height: 430) && ok

        panel.line = .failed(FastModel.failure(status: 401, host: "models.example.com", listing: false))
        ok = shot("mac-settings-fast-model-test-failed", height: 430) && ok

        saved = false
        panel.line = nil
        state.fastModel = FastModel(on: true, address: "http://models.example.com", model: "")
        ok = shot("mac-settings-fast-model-incomplete", height: 470) && ok

        // The whole Agent page, as the window shows it, and the consent sentence that names the server.
        saved = true
        state.fastModel = FastModel(on: true, address: "https://models.example.com/v1", model: "small-fast-model")
        panel.line = .good(FastModel.timeText(0.42))
        ok = LinkRender.png(SettingsView(state: state, page: .agent, fastPanel: panel, height: 1900),
                            size: CGSize(width: SettingsView.size.width, height: 1900),
                            to: out.appendingPathComponent("mac-settings-agent-full-page.png")) && ok
        let sentence = VStack(alignment: .leading, spacing: 10) {
            Text("What Flick sends").font(.system(size: 15, weight: .semibold)).foregroundStyle(P.ink)
            Text(state.disclosureText).font(T.body).foregroundStyle(P.ink2).fixedSize(horizontal: false, vertical: true)
        }
        .padding(24).frame(width: 520, alignment: .leading).background(Theme.Strip.background).environment(\.colorScheme, .dark)
        ok = LinkRender.png(sentence, size: CGSize(width: 520, height: 170),
                            to: out.appendingPathComponent("mac-what-flick-sends-with-fast-model.png")) && ok
        return ok
    }
}
