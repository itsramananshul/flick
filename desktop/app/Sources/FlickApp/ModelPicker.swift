import FlickClient
import FlickCore
import Foundation
import SwiftUI

/// What the model list of each provider is doing: loading, the list, or why
/// it could not be had. The list comes from the brain's own command
/// (`flick models --provider <vendor> --json`, src/flick/model_list.py),
/// which asks the provider's real source. Nothing here guesses a name.
@MainActor
final class ModelListPanel: ObservableObject {
    static let shared = ModelListPanel()

    enum Load: Equatable {
        case loading
        case loaded([ModelOption], source: String)
        case failed(String)
    }

    @Published var loads: [String: Load] = [:]  // by provider name

    /// Runs the brain command; replaced in tests and in the offline renders.
    var fetch: (_ provider: String, _ keys: [String: String], _ refresh: Bool) async -> ModelPick.Answer = { provider, keys, refresh in
        await ModelListPanel.runBrain(provider: provider, keys: keys, refresh: refresh)
    }

    /// Loads once per provider while the app runs; `refresh` asks again.
    func ensure(provider: String, keys: @autoclosure () -> [String: String], refresh: Bool = false) {
        if !refresh, loads[provider] != nil, loads[provider] != .loading, !isFailed(provider) { return }
        guard loads[provider] != .loading else { return }
        guard ModelPick.arguments(provider: provider) != nil else { return }
        loads[provider] = .loading
        let k = keys()
        Task { @MainActor in
            switch await fetch(provider, k, refresh) {
            case .models(let list, let source): loads[provider] = .loaded(list, source: source)
            case .failed(let why): loads[provider] = .failed(why)
            }
        }
    }

    private func isFailed(_ provider: String) -> Bool {
        if case .failed = loads[provider] { return true }
        return false
    }

    nonisolated static let timeout: TimeInterval = 75

    /// The brain's Python, one JSON answer on stdout, a timeout; the keys go
    /// in this child's environment only, as for the brain the app starts.
    nonisolated static func runBrain(provider: String, keys: [String: String], refresh: Bool) async -> ModelPick.Answer {
        guard let args = ModelPick.arguments(provider: provider, refresh: refresh) else { return .failed("This model has no list.") }
        guard let cmd = try? BrainProcess.tool(args) else { return .failed("The brain is not installed, so Flick cannot ask for the list.") }
        return await withCheckedContinuation { cont in
            DispatchQueue.global().async {
                let p = Process()
                p.executableURL = URL(fileURLWithPath: cmd.executable)
                p.arguments = cmd.arguments
                p.environment = BrainLaunch.childEnvironment(base: ProcessInfo.processInfo.environment, keys: keys)
                let out = Pipe()
                p.standardOutput = out
                p.standardError = FileHandle.nullDevice  // no key, prompt or screen is ever written there
                p.standardInput = FileHandle.nullDevice
                do { try p.run() } catch { cont.resume(returning: .failed("Could not start the brain to ask for the list.")); return }
                let pid = p.processIdentifier
                var timedOut = false
                let killer = DispatchWorkItem { timedOut = true; if p.isRunning { kill(pid, SIGTERM) } }
                DispatchQueue.global().asyncAfter(deadline: .now() + timeout, execute: killer)
                let data = out.fileHandleForReading.readDataToEndOfFile()
                p.waitUntilExit()
                killer.cancel()
                if timedOut { cont.resume(returning: .failed("The list did not arrive in time.")); return }
                cont.resume(returning: ModelPick.parse(data, exitCode: p.terminationStatus))
            }
        }
    }
}

/// Settings > Agent and onboarding: the models of the provider that is in
/// use, right under the choice of agent. "Default" first, a list (with a
/// search field above \(ModelPick.searchAbove)), "Other…" for a name that is
/// not listed. The choice is kept per provider (ModelPick.remember).
struct ModelPicker: View {
    @ObservedObject var state: AppState
    @ObservedObject var panel: ModelListPanel = .shared
    var isStatic = false
    @ViewState var query = ""
    @ViewState var otherOpen = false
    /// Rows drawn without a scroll view (the offline renders).
    var staticRows = 9

    var provider: BrainLaunch.Provider { BrainLaunch.provider(named: state.provider) }
    var keyMissing: Bool { provider.keyAccount.map { !state.keyIsSaved($0) } ?? false }
    var load: ModelListPanel.Load? { panel.loads[state.provider] }
    var options: [ModelOption] {
        if case .loaded(let list, _) = load { return list }
        return []
    }
    var isDefault: Bool { ModelPick.isDefault(model: state.model, provider: state.provider) }
    var isOther: Bool { otherOpen || ModelPick.isOther(model: state.model, provider: state.provider, options: options) && load != nil && load != .loading }

    var body: some View {
        if ModelPick.arguments(provider: state.provider) != nil {
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Text("Model for \(provider.name)").font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.ink)
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    if case .loaded = load, !isStatic {
                        Button("Refresh") { request(refresh: true) }.buttonStyle(OBTextButton(accent: true))
                            .obControl("Refresh the list", hint: "Asks \(provider.name) for its models again")
                    }
                }
                content
            }
            .onAppear { request() }
            .onChange(of: state.provider) { _, _ in query = ""; otherOpen = false; request() }
            .onChange(of: panel.loads[state.provider]) { _, new in
                if case .loaded = new { otherOpen = false }
            }
        }
    }

    func request(refresh: Bool = false) {
        guard !isStatic, !keyMissing else { return }
        let accounts = provider.keyAccount.map { [$0] } ?? []
        panel.ensure(provider: state.provider, keys: state.brainKeys(accounts), refresh: refresh)
    }

    @ViewBuilder var content: some View {
        if keyMissing {
            note("Save a key above to see this provider's models.")
            otherField
        } else {
            switch load {
            case .none, .loading:
                HStack(spacing: 8) {
                    if isStatic { Image(systemName: "hourglass").foregroundStyle(OB.ink2) } else { ProgressView().controlSize(.small) }
                    Text("Getting the list of models").font(.callout).foregroundStyle(OB.ink2)
                }.obLabel("Getting the list of models")
            case .failed(let why):
                VStack(alignment: .leading, spacing: 6) {
                    Label("Couldn't get the list", systemImage: "exclamationmark.triangle.fill")
                        .font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.ink)
                    Text(why).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                    HStack(spacing: 12) {
                        Button("Try again") { request(refresh: true) }.buttonStyle(OBSecondaryButton())
                            .obControl("Try again", hint: "Asks \(provider.name) for its models again")
                    }
                    Text("You can still type a model name:").font(.callout).foregroundStyle(OB.ink2)
                    otherField
                }
            case .loaded(let list, let source):
                loadedList(list, source: source)
            }
        }
    }

    func note(_ text: String) -> some View {
        Text(text).font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder func loadedList(_ list: [ModelOption], source: String) -> some View {
        let shown = ModelPick.filter(list, query: query)
        VStack(alignment: .leading, spacing: 8) {
            if ModelPick.needsSearch(list.count) {
                Group {
                    if isStatic {
                        OBFieldLook(text: query, placeholder: query.isEmpty).overlay(alignment: .leading) {
                            if query.isEmpty { Text("Search \(list.count) models").font(.body).foregroundStyle(OB.ink2).padding(.leading, 10) }
                        }
                    } else {
                        TextField("Search \(list.count) models", text: $query).textFieldStyle(.roundedBorder)
                    }
                }.obControl("Search models", hint: "Narrows the list by name")
            }
            let rows = VStack(spacing: 0) {
                if query.isEmpty { defaultRow(list) }
                ForEach(Array(shown.enumerated()), id: \.element.id) { i, o in
                    if i > 0 || query.isEmpty { Rectangle().fill(OB.line).frame(height: 1) }
                    optionRow(o)
                }
                if shown.isEmpty { note("No model matches “\(query)”.").padding(12) }
                if query.isEmpty { Rectangle().fill(OB.line).frame(height: 1); otherRow }
            }
            Group {
                if isStatic {
                    rows.frame(maxHeight: CGFloat(staticRows) * 40, alignment: .top).clipped()
                } else {
                    ScrollView { rows }.frame(maxHeight: 260)
                }
            }
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(OB.surface))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(OB.line, lineWidth: 1))
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            if isOther { otherField }
            if source.hasPrefix("stale") {
                note("This is an older copy of the list: " + source.replacingOccurrences(of: "stale cache ", with: "") + ".")
            }
        }
    }

    func row(_ title: String, detail: String?, selected: Bool, noImages: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: "checkmark").font(.system(size: 11, weight: .bold)).foregroundStyle(OB.ink)
                    .opacity(selected ? 1 : 0).frame(width: 14)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(.system(size: 13, weight: selected ? .semibold : .regular)).foregroundStyle(OB.ink).lineLimit(1)
                    if let detail {
                        Text(detail).font(.system(size: 11, design: .monospaced)).foregroundStyle(OB.ink2).lineLimit(1)
                    }
                }
                Spacer(minLength: 8)
                if noImages {
                    Text("No images").font(.system(size: 11)).foregroundStyle(OB.ink2)
                        .padding(.horizontal, 7).padding(.vertical, 2)
                        .background(Capsule().fill(OB.card))
                        .help("Flick needs to see the screen. This model does not take images.")
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 8).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title + (noImages ? ", does not take images" : "") + (selected ? ", selected" : ""))
    }

    func defaultRow(_ list: [ModelOption]) -> some View {
        let named = list.first { $0.isDefault }.map { "Currently " + $0.name }
        return row("Default", detail: named ?? (provider.defaultModel == "default" ? nil : provider.defaultModel),
                   selected: isDefault && !isOther) {
            otherOpen = false
            choose(provider.defaultModel)
        }
    }

    func optionRow(_ o: ModelOption) -> some View {
        row(o.name, detail: o.name == o.id ? nil : o.id, selected: !isDefault && state.model == o.id && !otherOpen,
            noImages: o.noImages) {
            otherOpen = false
            choose(o.id)
        }
    }

    var otherRow: some View {
        row("Other…", detail: nil, selected: isOther) { otherOpen = true }
    }

    @ViewBuilder var otherField: some View {
        Group {
            if isStatic {
                OBFieldLook(text: state.model, mono: true)
            } else {
                TextField("Model name", text: $state.model).font(.system(.body, design: .monospaced))
                    .textFieldStyle(.roundedBorder).onSubmit { state.applyBrainSettings() }
            }
        }.obControl("Model name", hint: "The model name for \(provider.name), when it is not in the list")
    }

    func choose(_ id: String) {
        guard state.model != id else { return }
        state.model = id
        state.applyBrainSettings()  // the next request uses it; a running brain is restarted as before
    }
}

/// `FlickApp --render-model-picker DIR`: Settings > Agent with the model list
/// open, and with "Couldn't get the list", to PNG. Made-up data only: no
/// brain command runs, no Keychain read, nothing shows on screen.
@MainActor
enum ModelPickerRender {
    static func run(to dir: String) -> Bool {
        KeychainStore.service = "dev.flick.desktop.model-picker-render"
        let app = NSApplication.shared
        app.setActivationPolicy(.prohibited)
        let out = URL(fileURLWithPath: dir)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        guard let store = UserDefaults(suiteName: Shots.suite) else { return false }
        store.removePersistentDomain(forName: Shots.suite)
        defer { store.removePersistentDomain(forName: Shots.suite) }
        Shots.isolateSettings(store: store)
        let state = Shots.sample()
        state.provider = "OpenCode"
        state.model = "provider-b/vision-large"
        let panel = ModelListPanel.shared
        panel.fetch = { _, _, _ in .failed("OpenCode did not answer in time.") }  // never runs a process
        let made: [ModelOption] = [
            ("provider-a/vision-large", "Vision Large", true), ("provider-a/vision-small", "Vision Small", true),
            ("provider-a/text-only", "Text Only", false), ("provider-b/vision-large", "Vision Large", true),
            ("provider-b/vision-mini", "Vision Mini", true), ("provider-b/code-plus", "Code Plus", false),
            ("provider-c/alpha-1", "Alpha 1", true), ("provider-c/alpha-2", "Alpha 2", true),
            ("provider-c/beta-1", "Beta 1", nil), ("provider-d/gamma-fast", "Gamma Fast", true),
            ("provider-d/gamma-pro", "Gamma Pro", true), ("provider-d/delta", "Delta", nil),
            ("provider-e/epsilon-1", "Epsilon 1", true), ("provider-e/epsilon-2", "Epsilon 2", true),
        ].map { ModelOption(id: $0.0, name: $0.1, images: $0.2) }
        var ok = true
        func shot(_ name: String) -> Bool {
            LinkRender.png(SettingsView(state: state, page: .agent, height: 1250),
                           size: CGSize(width: SettingsView.size.width, height: 1250),
                           to: out.appendingPathComponent(name + ".png"))
        }
        panel.loads["OpenCode"] = .loaded(made, source: "the CLI")
        ok = shot("mac-settings-model-list") && ok
        panel.loads["OpenCode"] = .failed("OpenCode did not answer in time.")
        state.model = "default"
        ok = shot("mac-settings-model-list-error") && ok
        return ok
    }
}
