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
    static let base = "https://ai.anshullabs.com"
    static let model = "opencode/qwen3.8-flash"
    static let userAgent = "Flick/2.0 (iOS)"

    static func migratedModel(_ value: String, base: String) -> String {
        value == "qwen3.8-flash" && api(base) == api(Self.base) ? model : value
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
        return AgentLoop(phone: client, model: backend(base: base, model: model), config: access.config)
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
