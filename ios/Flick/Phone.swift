import ActionModels
import AgentLoop
import Foundation
import RunnerClient
import Security
import StardiveProtocol
import UIKit

enum Access: String, CaseIterable {
    case auto = "Auto"
    case full = "Full access"

    var config: AgentLoopConfig {
        var config = AgentLoopConfig(confirmationSeconds: self == .auto ? 3 : 0, correctionWindow: 0,
                                     startsWhileSpeaking: false)
        config.describeError = { SessionLog.issue($0) }
        return config
    }
}

enum Vault: String {
    case proxy, runner

    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "dev.flick.phone",
         kSecAttrAccount as String: rawValue]
    }

    func read<T: Decodable>(_ type: T.Type) -> T? {
        var request = query
        request[kSecReturnData as String] = true
        var value: CFTypeRef?
        guard SecItemCopyMatching(request as CFDictionary, &value) == errSecSuccess,
              let data = value as? Data else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }

    func save(_ item: some Encodable) throws {
        let fields: [String: Any] = [
            kSecValueData as String: try JSONEncoder().encode(item),
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        ]
        var status = SecItemUpdate(query as CFDictionary, fields as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query.merging(fields) { _, new in new } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw URLError(.cannotWriteToFile) }
    }

    func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw URLError(.cannotRemoveFile) }
    }
}

struct Proxy: Codable {
    /// The default model server: FLICK_MODEL_SERVER in Config/Local.xcconfig,
    /// which git ignores. Empty in a public build, so nothing is sent anywhere
    /// until the user enters an address in Settings.
    static let base = address(Bundle.main.object(forInfoDictionaryKey: "FlickModelServer") as? String)
    static let model = "opencode/qwen3.8-flash"
    static let userAgent = "Flick/2.0 (iOS)"

    /// The setting has no "https://": a build settings file reads "//" as a comment.
    static func address(_ server: String?) -> String {
        let server = server?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !server.isEmpty, !server.hasSuffix(":"), api("https://" + server) != nil else { return "" }
        return "https://" + server
    }

    static func migratedModel(_ value: String, base: String, original: String = Self.base) -> String {
        guard let original = api(original) else { return value }
        return value == "qwen3.8-flash" && api(base) == original ? model : value
    }

    /// The address to start with when the user has never edited it and this
    /// build has no default: the one their saved key belongs to. Builds up to
    /// 2.0 had a default address, which the phone never stored.
    static func savedBase(edited: String?, original: String = Self.base, key: Proxy?) -> String? {
        edited == nil && original.isEmpty ? key?.endpoint.absoluteString : nil
    }

    let endpoint: URL
    let key: String

    static func api(_ base: String) -> URL? {
        guard let parts = URLComponents(string: base.trimmingCharacters(in: .whitespacesAndNewlines)),
              parts.scheme == "https", let host = parts.host, !host.isEmpty,
              parts.user == nil, parts.password == nil, parts.query == nil, parts.fragment == nil,
              let url = parts.url else { return nil }
        return url.lastPathComponent == "v1" ? url : url.appendingPathComponent("v1")
    }

    static func stored(for base: String) -> Proxy? {
        guard let proxy = Vault.proxy.read(Proxy.self), proxy.endpoint == api(base) else { return nil }
        return proxy
    }

    func models() async throws -> [String] {
        struct Catalog: Decodable {
            struct Model: Decodable { let id: String }
            let data: [Model]
        }
        guard !key.isEmpty else { throw URLError(.userAuthenticationRequired) }
        var request = URLRequest(url: endpoint.appendingPathComponent("models"), timeoutInterval: 10)
        request.setValue("Bearer " + key, forHTTPHeaderField: "Authorization")
        request.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
        SessionLog.record("catalog start")
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            guard let http = response as? HTTPURLResponse else { throw URLError(.badServerResponse) }
            SessionLog.record("catalog HTTP \(http.statusCode)")
            guard http.statusCode == 200 else { throw ActionModelError.http(status: http.statusCode, message: "") }
            return try JSONDecoder().decode(Catalog.self, from: data).data.map(\.id).sorted()
        } catch {
            SessionLog.record("catalog error " + SessionLog.issue(error))
            throw error
        }
    }
}

enum Phone {
    static func pair() async throws {
        SessionLog.record("runner pair start")
        do {
            let grant = try await RunnerClient(credentials: nil).pair(clientName: "Flick")
            try Vault.runner.save(grant)
            SessionLog.record("runner pair ok")
        } catch {
            SessionLog.record("runner pair error " + SessionLog.issue(error))
            throw error
        }
    }

    static func setup(base: String, model: String) -> String {
        let paired = Vault.runner.read(RunnerCredentials.self) != nil
        let length = Proxy.stored(for: base)?.key.utf8.count ?? 0
        SessionLog.record("setup paired=\(paired) keyBytes=\(length) defaultModel=\(model == Proxy.model)")
        if !paired { return "Phone control not paired" }
        if Proxy.api(base) == nil { return "Check model URL" }
        if length == 0 { return "No key saved" }
        if model.isEmpty { return "Choose a model" }
        return ""
    }

    private static func runner() -> RunnerClient? {
        guard let credentials = Vault.runner.read(RunnerCredentials.self) else { return nil }
        return RunnerClient(credentials: credentials) { event in
            switch event {
            case .started(let method): SessionLog.record("runner \(method) start")
            case .ended(let method, let error):
                SessionLog.record("runner \(method) " + (error.map { "error " + SessionLog.issue($0) } ?? "ok"))
            }
        }
    }

    private static func backend(base: String, model: String) -> any ActionModel {
        guard let proxy = Proxy.stored(for: base), !proxy.key.isEmpty, !model.isEmpty else { return MissingKey() }
        var config = ChatCompletionsActionModel.Configuration(
            endpoint: proxy.endpoint.appendingPathComponent("chat/completions"),
            apiKey: proxy.key, model: model)
        config.userAgent = Proxy.userAgent
        config.trace = { event in
            switch event {
            case .started(let image): SessionLog.record("model start image=\(image)")
            case .response(let code): SessionLog.record("model HTTP \(code)")
            case .action(let action): SessionLog.record("model action " + SessionLog.action(action))
            case .ended(let error):
                SessionLog.record("model end " + (error.map { "error " + SessionLog.issue($0) } ?? "ok"))
            }
        }
        return ChatCompletionsActionModel(config)
    }

    static func loop(base: String, model: String, access: Access) -> AgentLoop? {
        guard let client = runner() else { return nil }
        let phone = RecoveringPhone(runner: client, recovery: recovery(client))
        return AgentLoop(phone: phone, model: backend(base: base, model: model), config: access.config)
    }

    #if DEBUG
    // Explicit development probe. Never captures a screen or executes the model's actions.
    @MainActor static func check(base: String, model: String) async {
        SessionLog.record("probe start")
        if let client = runner() {
            _ = try? await client.call("device_info", timeout: 5)
        }
        if let proxy = Proxy.stored(for: base) {
            if let catalog = try? await proxy.models() {
                SessionLog.record("catalog configured=\(catalog.contains(model))")
            }
            let image = UIGraphicsImageRenderer(size: CGSize(width: 128, height: 128)).image { context in
                UIColor.blue.setFill()
                context.fill(CGRect(x: 0, y: 0, width: 128, height: 128))
            }
            let request = ModelRequest(instruction: "What color fills the screen? Use say then done.",
                                       observation: .init(jpeg: image.jpegData(compressionQuality: 0.8),
                                                          width: 128, height: 128, elements: []), history: [])
            do {
                for try await event in backend(base: base, model: model).actions(for: request) {
                    if case .action(.say(let answer)) = event {
                        SessionLog.record("probe colorMatch=\(answer.lowercased().contains("blue"))")
                    }
                }
            } catch { SessionLog.record("probe error " + SessionLog.issue(error)) }
        }
        SessionLog.record("probe end")
    }
    #endif

    // Home and scrolling still work without a model key.
    private struct MissingKey: ActionModel {
        let name = "Unavailable"
        func actions(for request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            AsyncThrowingStream { $0.finish(throwing: URLError(.userAuthenticationRequired)) }
        }
    }
}

/// Ask only for a launch. Credentials stay on this phone, and a Link success
/// or a URL open is never proof that the runner is ready.
struct RunnerRecovery: Sendable {
    let requestComputer: @Sendable () async -> Bool
    let openLocal: @Sendable () async -> Bool
    let probe: @Sendable () async throws -> Void
    let reset: @Sendable () async throws -> Void

    func start() async throws {
        try Task.checkCancellation()
        if await requestComputer(), try await ready() { return }
        try Task.checkCancellation()
        if await openLocal(), try await ready() { return }
        try Task.checkCancellation()
        // A computer may have finished launching after Link timed out.
        try await probe()
    }

    private func ready() async throws -> Bool {
        let deadline = ContinuousClock.now + .seconds(5)
        repeat {
            try await Task.sleep(for: .milliseconds(300))
            do { try await probe(); return true }
            catch RunnerError.unreachable { continue }
            catch RunnerError.timeout { continue }
        } while ContinuousClock.now < deadline
        return false
    }
}

extension Phone {
    static func checkRunner(start: Bool) async throws {
        guard let client = runner() else { throw RunnerError.notPaired }
        let recovery = recovery(client)
        if start { try await recovery.start() }
        // Exercise the UI channel too. is_locked alone still works when it is wedged.
        do { _ = try await client.call("device_info", timeout: 3) }
        catch RunnerError.rpc(-32000, let message) where start && message.hasPrefix("UI automation is unresponsive") {
            try await recovery.reset()
            _ = try await client.call("device_info", timeout: 3)
        }
    }

    @MainActor static func openRunner() async -> Bool {
        guard UIApplication.shared.applicationState == .active, UIApplication.shared.isProtectedDataAvailable,
              let url = URL(string: "ictrl://start") else { return false }
        return await UIApplication.shared.open(url)
    }

    @MainActor private static func requestComputer() async -> Bool {
        let computers = LinkStore.desktops.filter { ["mac", "windows", "linux"].contains($0.kind) }
        guard !computers.isEmpty else { return false }
        let found = Assistant.shared.link.browser.found
        return await withTaskGroup(of: Bool?.self) { group in
            for desktop in computers {
                let host = found.first { $0.id == desktop.id }?.host
                group.addTask {
                    let link = LinkCall(desktop: desktop, found: { host })
                    let result = try? await link.call("runner/start", timeout: 3)
                    return result?["ok"] as? Bool == true
                }
            }
            group.addTask { try? await Task.sleep(for: .seconds(4)); return nil }
            defer { group.cancelAll() }
            var remaining = computers.count
            for await ok in group {
                guard let ok else { return false }
                if ok { return true }
                remaining -= 1
                if remaining == 0 { return false }
            }
            return false
        }
    }

    private static func recovery(_ client: RunnerClient) -> RunnerRecovery {
        RunnerRecovery(requestComputer: { await requestComputer() }, openLocal: { await openRunner() }, probe: {
            let result = try await client.call("is_locked", timeout: 1)
            guard let locked = result["locked"]?.boolValue else { throw RunnerError.invalidResponse("is_locked") }
            if locked { throw RunnerError.phoneLocked }
        }, reset: { _ = try await client.call("reset", timeout: 2) })
    }
}

/// Retry a read once. Never replay a tap, typing or a batch after a lost
/// response, even when the runner comes back on the same screen.
struct RecoveringPhone: PhoneControl {
    struct InterruptedAction: Error {}
    let runner: any PhoneControl
    let recovery: RunnerRecovery

    func observe(includeImage: Bool) async throws -> Observation {
        do { return try await runner.observe(includeImage: includeImage) }
        catch RunnerError.unreachable { try await recovery.start() }
        catch RunnerError.rpc(-32000, let message) where message.hasPrefix("UI automation is unresponsive") {
            try Task.checkCancellation()
            try await recovery.reset()
        }
        try Task.checkCancellation()
        return try await runner.observe(includeImage: includeImage)
    }

    func perform(_ action: Action, decidedFrom observation: Observation) async throws {
        try await once { try await runner.perform(action, decidedFrom: observation) }
    }

    func perform(taps: [Action], decidedFrom observation: Observation) async throws {
        try await once { try await runner.perform(taps: taps, decidedFrom: observation) }
    }

    private func once(_ action: () async throws -> Void) async throws {
        do { try await action() }
        catch RunnerError.unreachable {
            try await recovery.start()
            throw InterruptedAction()
        }
    }
}
