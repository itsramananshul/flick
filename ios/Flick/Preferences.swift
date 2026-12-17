import SwiftUI
import RunnerClient
import UniformTypeIdentifiers

struct Preferences: View {
    @ObservedObject var assistant: Assistant
    @Environment(\.dismiss) private var dismiss
    @State private var importing = false
    @State private var problem = false

    @State private var key = ""
    @State private var hasKey = false
    @State private var paired = Vault.runner.read(RunnerCredentials.self) != nil
    @State private var pairing = false
    private enum RunnerState { case checking, online, offline, rejected, failed }
    @State private var runnerState = RunnerState.checking
    @State private var runnerNote = ""
    @State private var proxyNote = ""
    @State private var models = [String]()

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 26) {
                    group("Control", icon: "dot.radiowaves.left.and.right") {
                        Picker("Control", selection: $assistant.targetMac) {
                            Text("iPhone").tag(false)
                            Text("Mac").tag(true)
                        }.pickerStyle(.segmented)
                        if !assistant.targetMac {
                            Picker("Access", selection: $assistant.access) {
                                ForEach(Access.allCases, id: \.self) { Text($0.rawValue).tag($0) }
                            }.pickerStyle(.segmented)
                            Text(assistant.access == .auto
                                ? "You have 3 seconds to cancel when Flick detects a risky action like sending or deleting."
                                : "Flick can send, pay, delete or sign out immediately. Stay close and say “stop” to interrupt.")
                        }
                    }
                    if assistant.targetMac {
                        group("Mac", icon: "desktopcomputer") {
                            Text(assistant.paired
                                 ? "Requests go to your Mac. Its safety settings apply. Approve actions there."
                                 : "Run the Flick bridge on your Mac, then import its private Flick.json file from Files.")
                            Button {
                                if assistant.paired {
                                    if Pairing.forget() { assistant.connect(nil) } else { problem = true }
                                } else { importing = true }
                            } label: {
                                Text(assistant.paired ? "Forget Mac" : "Pair Mac")
                                    .font(.body.weight(.semibold)).foregroundStyle(Color.ink)
                                    .frame(maxWidth: .infinity, minHeight: 46)
                                    .background(.white, in: Capsule())
                            }
                            .disabled(assistant.running)
                            if assistant.running { Text("Stop Flick to change pairing.") }
                        }
                    } else {
                        runner
                        proxy
                    }
                    LinkSection(assistant: assistant)
                    group("Voice", icon: "waveform") {
                        Toggle("Speak replies", isOn: $assistant.spokenReplies)
                            .foregroundStyle(.white).font(.body).tint(Color(white: 0.48))
                        Text("English audio stays on this iPhone. Flick listens across apps until you say “stop”. Speak to interrupt.")
                        Text("Say “Siri, talk to Flick” or assign Start listening to your Action button.")
                    }
                }
                .padding(20)
            }
            .background(Color.ink)
            .navigationTitle("Settings")
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
            }
        }
        .onAppear { hasKey = Proxy.stored(for: assistant.base) != nil }
        .onChange(of: assistant.base) { _, base in
            hasKey = Proxy.stored(for: base) != nil
            models = []
            key = ""
            proxyNote = ""
        }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.json]) { result in
            do {
                let url = try result.get()
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                let file = try FileHandle(forReadingFrom: url)
                defer { try? file.close() }
                guard let data = try file.read(upToCount: 4097), data.count <= 4096 else {
                    throw URLError(.dataLengthExceedsMaximum)
                }
                let pair = try Pairing.parse(data)
                try pair.save()
                assistant.connect(pair)
            } catch { problem = true }
        }
        .alert("Couldn’t update pairing", isPresented: $problem) {
            Button("OK", role: .cancel) {}
        } message: { Text("Use the private Flick.json file from your Mac.") }
    }

    private var runner: some View {
        group("iPhone runner", icon: "hand.tap") {
            if !paired {
                Text(pairing ? "Hold the Authorization Request notification and choose Allow." :
                    "Start Flick Runner, then approve the pairing request on this iPhone.")
                Button(pairing ? "Waiting for approval…" : "Pair runner") {
                    pairing = true
                    runnerNote = ""
                    Task {
                        defer { pairing = false }
                        do {
                            try await Phone.pair()
                            paired = true
                        } catch { runnerNote = SessionLog.issue(error) }
                    }
                }
                .font(.body.weight(.semibold)).foregroundStyle(Color.ink)
                .frame(maxWidth: .infinity, minHeight: 46).background(.white, in: Capsule())
                .disabled(pairing)
            } else {
                switch runnerState {
                case .checking: Text("Checking runner…")
                case .online: Text("Runner online · Paired")
                case .offline: Text("Runner offline · Pairing saved")
                case .rejected: Text("Runner key rejected")
                case .failed: Text("Runner unavailable · Pairing saved")
                }
                if runnerState == .offline || runnerState == .failed {
                    Button("Start runner") { Task { await checkRunner(start: true) } }
                        .font(.body.weight(.semibold)).foregroundStyle(.white)
                }
                if runnerState == .online || runnerState == .rejected {
                    Button(runnerState == .rejected ? "Forget runner" : "Remove pairing", role: .destructive) {
                        do { try Vault.runner.clear(); paired = false; runnerNote = "" }
                        catch { runnerNote = "Couldn’t remove pairing." }
                    }
                }
            }
            if !runnerNote.isEmpty { Text(runnerNote) }
        }
        .task(id: paired) { if paired { await checkRunner(start: false) } }
    }

    @MainActor private func checkRunner(start: Bool) async {
        runnerState = .checking
        runnerNote = ""
        do {
            try await Phone.checkRunner(start: start)
            runnerState = .online
        } catch {
            guard !Task.isCancelled else { return }
            switch error {
            case RunnerError.unreachable, RunnerError.timeout: runnerState = .offline
            case RunnerError.unauthorized(code: "auth_failed", message: _): runnerState = .rejected
            default: runnerState = .failed
            }
            runnerNote = SessionLog.issue(error)
        }
    }

    private var proxy: some View {
        group("Model", icon: "sparkles") {
            TextField("Base URL", text: $assistant.base).keyboardType(.URL)
                .accessibilityLabel("Base URL").foregroundStyle(.white)
            Divider()
            HStack {
                TextField("Vision model", text: $assistant.model).foregroundStyle(.white)
                if !models.isEmpty {
                    Menu("Choose") {
                        ForEach(models, id: \.self) { name in
                            Button(name) { assistant.model = name }
                        }
                    }
                }
            }
            Divider()
            SecureField(hasKey ? "Key saved · enter to replace" : "API key", text: $key)
                .foregroundStyle(.white)
            HStack {
                Button("Save key") {
                    guard let endpoint = Proxy.api(assistant.base) else {
                        proxyNote = "Enter an HTTPS base URL."
                        return
                    }
                    do {
                        try Vault.proxy.save(Proxy(endpoint: endpoint, key: key.trimmingCharacters(in: .whitespacesAndNewlines)))
                        key = ""
                        hasKey = true
                        proxyNote = "Saved in Keychain."
                        models = []
                    } catch { proxyNote = "Couldn’t save the key." }
                }.disabled(key.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                Spacer()
                if hasKey {
                    Button("List models") { loadModels() }
                    Spacer()
                    Button("Remove") {
                        do { try Vault.proxy.clear(); hasKey = false; models = []; proxyNote = "" }
                        catch { proxyNote = "Couldn’t remove the key." }
                    }
                }
            }.foregroundStyle(.white).fontWeight(.semibold)
            if !proxyNote.isEmpty { Text(proxyNote) }
            Text("Your words, screenshots and on-screen text go to this endpoint. Use a trusted vision model.")
        }
        .textInputAutocapitalization(.never).autocorrectionDisabled()
    }

    private func loadModels() {
        guard let proxy = Proxy.stored(for: assistant.base) else { return }
        proxyNote = "Checking models…"
        Task {
            let result = try? await proxy.models()
            guard Proxy.stored(for: assistant.base)?.key == proxy.key else { return }
            models = result ?? []
            proxyNote = models.isEmpty ? "No models found. Check the URL and key." : "Choose a vision model from the list."
        }
    }

    private func group<Content: View>(_ title: String, icon: String,
                                      @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 14) {
            Label(title, systemImage: icon).font(.headline).foregroundStyle(.white)
            content()
        }
        .font(.subheadline)
        .foregroundStyle(Color.muted)
        .lineSpacing(3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(18)
        .background(Glass(shape: RoundedRectangle(cornerRadius: 20)))
    }
}
