import Foundation

/// Settings > Agent > Fast model: a second, faster model on a server the
/// user names (any OpenAI-compatible one, e.g. a LiteLLM proxy). Simple
/// steps go to it first and the chosen agent takes over when needed (the
/// brain's `fast_provider`, providers/router.py). Off unless turned on.
///
/// The key is a Keychain account like the provider keys and reaches the
/// brain the same way; the address and the model name are plain settings.
public struct FastModel: Equatable, Sendable {
    /// The brain's vendor for such a server, and the variable its key is read from.
    public static let vendor = "litellm"
    public static let keyAccount = "LITELLM_API_KEY"

    public var on: Bool
    /// As typed: "https://models.example.com" or ".../v1".
    public var address: String
    public var model: String

    public init(on: Bool = false, address: String = "", model: String = "") {
        self.on = on
        self.address = address
        self.model = model
    }

    static let cleartextAllowed = ProcessInfo.processInfo.environment["FLICK_ALLOW_CLEARTEXT_BASE_URL"] == "1"

    public enum Problem: Equatable, Sendable {
        case noAddress, badAddress, cleartext, noModel, badModel

        public var text: String {
            switch self {
            case .noAddress: return "Enter the server's address."
            case .badAddress: return "That is not an address. It looks like https://models.example.com/v1"
            case .cleartext: return "Use an https:// address. Plain http:// is only for a server on this Mac."
            case .noModel: return "Enter the model's name, or pick one from the server's list."
            case .badModel: return "A model name has letters, digits and . _ - / : only."
            }
        }
    }

    /// The server's base URL as the brain gets it: no spaces, no trailing
    /// slash, and "/v1" when the address has no path. nil when the address
    /// is no http(s) URL with a host, or carries a user, password or query.
    public var baseURL: URL? {
        let raw = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty, !raw.contains(where: \.isWhitespace), var c = URLComponents(string: raw),
              let scheme = c.scheme?.lowercased(), scheme == "https" || scheme == "http",
              let host = c.host, !host.isEmpty, c.user == nil, c.password == nil, c.query == nil, c.fragment == nil
        else { return nil }
        c.scheme = scheme
        var path = c.path
        while path.hasSuffix("/") { path.removeLast() }
        c.path = path.isEmpty ? "/v1" : path
        return c.url
    }

    /// Why the setting cannot be used as it is; nil when it can.
    public var problem: Problem? {
        if address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return .noAddress }
        guard let url = baseURL, let host = url.host else { return .badAddress }
        // The brain's own rule: cleartext only to this Mac, unless its
        // FLICK_ALLOW_CLEARTEXT_BASE_URL=1 says otherwise (the brain we start inherits it).
        if url.scheme == "http" && !Disclosure.isLoopback(host: host) && !Self.cleartextAllowed { return .cleartext }
        let name = model.trimmingCharacters(in: .whitespacesAndNewlines)
        if name.isEmpty { return .noModel }
        return Self.validModel(name) ? nil : .badModel
    }

    /// A model name is one argument's worth of plain characters: it can
    /// never read as another flag or carry a space.
    public static func validModel(_ name: String) -> Bool {
        let allowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-/:@+")
        return !name.isEmpty && name.count <= 120 && !name.hasPrefix("-")
            && name.unicodeScalars.allSatisfy(allowed.contains)
    }

    /// On, and complete enough to use.
    public var ready: Bool { on && problem == nil }

    /// `serve` arguments for the brain the app starts. Always present: `off`
    /// tells that brain to use no fast model even when its config file or
    /// the environment names one, so only this setting (and the consent
    /// that names its server) decides.
    public var serveArguments: [String] {
        guard ready, let url = baseURL else { return ["--fast-provider", "off"] }
        let name = model.trimmingCharacters(in: .whitespacesAndNewlines)
        return ["--fast-provider", "\(Self.vendor):\(name)", "--fast-base-url", url.absoluteString]
    }

    /// The Keychain accounts the brain needs for it (none while off).
    public var keyAccounts: [String] { ready ? [Self.keyAccount] : [] }

    /// How "What Flick sends" names the server; nil while off, incomplete,
    /// or when the server runs on this Mac (nothing leaves it).
    public var recipient: String? {
        guard ready, let host = baseURL?.host, !Disclosure.isLoopback(host: host) else { return nil }
        return "the fast model server at \(host)"
    }

    // MARK: - Talking to the server (Settings: the model list and the Test button)

    /// GET /models, with the key when there is one.
    public static func modelsRequest(base: URL, key: String?) -> URLRequest {
        var r = URLRequest(url: base.appendingPathComponent("models"), timeoutInterval: 15)
        if let key, !key.isEmpty { r.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization") }
        return r
    }

    /// The names in a /models answer (`{"data": [{"id": ...}]}`), sorted,
    /// each once, only names a setting may hold.
    public static func modelNames(from data: Data) -> [String] {
        guard let body = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let rows = body["data"] as? [[String: Any]] else { return [] }
        return Array(Set(rows.compactMap { $0["id"] as? String }.filter(validModel))).sorted()
    }

    /// The smallest streamed request: one word asked, a few tokens allowed.
    /// Nothing of the screen or the user is in it.
    /// `id` makes every test a text of its own: a proxy that caches answers
    /// gave the second press of Test the first one's reply in a tenth of a second.
    public static func testRequest(base: URL, model: String, key: String?,
                                   id: String = UUID().uuidString) -> URLRequest {
        var r = URLRequest(url: base.appendingPathComponent("chat/completions"), timeoutInterval: 20)
        r.httpMethod = "POST"
        r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key, !key.isEmpty { r.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization") }
        let body: [String: Any] = ["model": model, "stream": true, "max_tokens": 8,
                                   "messages": [["role": "user", "content": "Reply with the word ok. [request \(id): an id for this test only]"]]]
        r.httpBody = try? JSONSerialization.data(withJSONObject: body)
        return r
    }

    /// True when the answer came from the server's cache, not from the model
    /// (LiteLLM names the cache entry in `x-litellm-cache-key`): its time
    /// says nothing about the model.
    public static func fromCache(headers: [AnyHashable: Any]) -> Bool {
        headers.contains { key, value in
            guard let name = (key as? String)?.lowercased() else { return false }
            return name == "x-litellm-cache-key" && !"\(value)".trimmingCharacters(in: .whitespaces).isEmpty
        }
    }

    /// True for a streamed line that carries the first piece of an answer.
    public static func isFirstReply(line: String) -> Bool {
        guard line.hasPrefix("data:") else { return false }
        let payload = line.dropFirst(5).trimmingCharacters(in: .whitespaces)
        guard payload != "[DONE]", let data = payload.data(using: .utf8),
              let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choices = obj["choices"] as? [[String: Any]] else { return false }
        return choices.contains { choice in
            guard let delta = choice["delta"] as? [String: Any] else { return false }
            if let s = delta["content"] as? String, !s.isEmpty { return true }
            if let s = delta["reasoning_content"] as? String, !s.isEmpty { return true }
            return false
        }
    }

    /// What an HTTP status from the server means, in plain words. Never
    /// includes the server's own text (it could repeat the key).
    public static func failure(status: Int, host: String, listing: Bool) -> String {
        switch status {
        case 401, 403: return "\(host) refused the key."
        case 404: return listing ? "\(host) has no model list at that address. Check the address (it usually ends in /v1)."
                                 : "\(host) has no such model, or the address is wrong (it usually ends in /v1)."
        case 400, 422: return "\(host) did not accept the request. Check the model's name."
        case 429: return "\(host) says too many requests, or the key is out of credit."
        case 500...599: return "\(host) had an error of its own (HTTP \(status)). Try again."
        default: return "\(host) answered HTTP \(status)."
        }
    }

    /// The result line of a test: "First reply after 0.42 s".
    public static func timeText(_ seconds: Double) -> String {
        String(format: "First reply after %.2f s", locale: Locale(identifier: "en_US_POSIX"), seconds)
    }
}
