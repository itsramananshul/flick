import CryptoKit
import Foundation
import Network
import Security
import UIKit

// Flick Link on iPhone (docs/link.md): pair with Flick on a Mac or PC, send
// "on my Mac, …" there, and run tasks those computers send to this phone.
// A phone never listens: it keeps a long poll open to each paired computer.

enum LinkCodes {
    private static let alphabet = Set("0123456789ABCDEFGHJKMNPQRSTVWXYZ")

    /// The code as typed (any case, dashes, spaces, O for 0) in canonical form.
    static func normalize(_ code: String) -> String? {
        guard code.count <= 64 else { return nil }
        let plain = code.uppercased().compactMap { c -> Character? in
            if c.isWhitespace || "-_.".contains(c) { return nil }
            switch c { case "O": return "0"; case "I", "L": return "1"; default: return c }
        }
        guard plain.count == 16, plain.allSatisfy(alphabet.contains) else { return nil }
        return String(plain)
    }

    static func key(_ code: String) -> SymmetricKey? {
        guard let plain = normalize(code) else { return nil }
        return SymmetricKey(data: SHA256.hash(data: Data("flick-link v1 code\n\(plain)".utf8)))
    }

    private static func mac(_ key: SymmetricKey, _ parts: [String]) -> String {
        HMAC<SHA256>.authenticationCode(for: Data(parts.joined(separator: "\n").utf8), using: key).hex
    }

    static func joinerProof(_ key: SymmetricKey, pin: String, nonce: String) -> String {
        mac(key, ["joiner", pin, nonce])
    }

    static func inviterConfirm(_ key: SymmetricKey, pin: String, nonce: String, token: String) -> String {
        mac(key, ["inviter", pin, nonce, token])
    }

    static func randomHex(_ bytes: Int) -> String {
        var data = Data(count: bytes)
        _ = data.withUnsafeMutableBytes { SecRandomCopyBytes(kSecRandomDefault, bytes, $0.baseAddress!) }
        return data.hex
    }

    static func isHex(_ value: String?, _ length: Int) -> Bool {
        guard let value, value.count == length else { return false }
        return value.allSatisfy { $0.isHexDigit && !$0.isUppercase }
    }

    /// Constant time.
    static func same(_ a: String, _ b: String) -> Bool {
        let x = Array(a.utf8), y = Array(b.utf8)
        guard x.count == y.count else { return false }
        return zip(x, y).reduce(0) { $0 | ($1.0 ^ $1.1) } == 0
    }

    struct PairLink: Equatable {
        let host: String, port: Int, code: String, pin: String, name: String
    }

    /// A computer's QR code: flick://link/pair?h=&p=&c=&f=&n=
    static func parse(_ url: URL) -> PairLink? {
        guard url.scheme == "flick", url.host == "link", url.path == "/pair",
              let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems else { return nil }
        let q = Dictionary(items.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a })
        guard let host = q["h"], LinkRoute.validHost(host), let port = Int(q["p"] ?? ""), (1...65535).contains(port),
              let code = normalize(q["c"] ?? ""), isHex(q["f"], 64) else { return nil }
        return PairLink(host: host, port: port, code: code, pin: q["f"]!, name: String((q["n"] ?? "").prefix(64)))
    }
}

extension Sequence where Element == UInt8 {
    var hex: String { map { String(format: "%02x", $0) }.joined() }
}

// MARK: - Paired computers

struct LinkDesktop: Codable, Equatable, Identifiable {
    let id: String
    var name: String
    var kind: String
    var hosts: [String]
    var port: Int
    var pin: String
}

/// Public data in UserDefaults; each token in a device-only Keychain item.
enum LinkStore {
    private static let service = "dev.flick.link"

    static var nodeID: String {
        if let id = UserDefaults.standard.string(forKey: "link.node"), LinkCodes.isHex(id, 32) { return id }
        let id = LinkCodes.randomHex(16)
        UserDefaults.standard.set(id, forKey: "link.node")
        return id
    }

    static var nodeName: String { String(UIDevice.current.name.prefix(40)) }

    static var desktops: [LinkDesktop] {
        guard let data = UserDefaults.standard.data(forKey: "link.desktops") else { return [] }
        return (try? JSONDecoder().decode([LinkDesktop].self, from: data)) ?? []
    }

    static var defaultTarget: String? {
        get { UserDefaults.standard.string(forKey: "link.default").flatMap { id in desktops.contains { $0.id == id } ? id : nil } }
        set { UserDefaults.standard.set(newValue, forKey: "link.default"); changed() }
    }

    static func save(_ desktop: LinkDesktop, token: String) throws {
        try keychain(set: token, account: desktop.id)
        write(desktops.filter { $0.id != desktop.id } + [desktop])
    }

    static func remove(_ id: String) {
        SecItemDelete(query(id) as CFDictionary)
        write(desktops.filter { $0.id != id })
        if UserDefaults.standard.string(forKey: "link.default") == id { defaultTarget = nil }
    }

    static func token(_ id: String) -> String? {
        var request = query(id)
        request[kSecReturnData as String] = true
        var data: CFTypeRef?
        guard SecItemCopyMatching(request as CFDictionary, &data) == errSecSuccess, let bytes = data as? Data else { return nil }
        return String(data: bytes, encoding: .utf8)
    }

    static func addHost(_ host: String, to id: String) {
        var list = desktops
        guard let i = list.firstIndex(where: { $0.id == id }), !list[i].hosts.contains(host) else { return }
        list[i].hosts = Array(([host] + list[i].hosts).prefix(6))
        write(list)
    }

    private static func write(_ list: [LinkDesktop]) {
        UserDefaults.standard.set(try? JSONEncoder().encode(list), forKey: "link.desktops")
        changed()
    }

    private static func changed() { NotificationCenter.default.post(name: .linkChanged, object: nil) }

    private static func query(_ account: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
    }

    private static func keychain(set token: String, account: String) throws {
        let attributes: [String: Any] = [kSecValueData as String: Data(token.utf8),
                                         kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly]
        var status = SecItemUpdate(query(account) as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query(account).merging(attributes) { _, new in new } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw URLError(.cannotWriteToFile) }
    }
}

extension Notification.Name { static let linkChanged = Notification.Name("dev.flick.link.changed") }

// MARK: - Pinned HTTPS

struct LinkRefused: LocalizedError {
    let status: Int, message: String
    var pin: String? = nil
    var errorDescription: String? { message }
}

/// Checks the leaf certificate's SHA-256 against the pin (or records it on first contact).
private final class LinkPin: NSObject, URLSessionTaskDelegate {
    let pin: String?
    var seen: String?
    init(_ pin: String?) { self.pin = pin }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust,
              let leaf = (SecTrustCopyCertificateChain(trust) as? [SecCertificate])?.first else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        let fingerprint = SHA256.hash(data: SecCertificateCopyData(leaf) as Data).hex
        seen = fingerprint
        guard pin == nil || LinkCodes.same(fingerprint, pin!) else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

enum LinkHTTP {
    /// POST /v1/link/<op>. With pin nil (pairing's first contact) the pin seen is returned.
    static func post(host: String, port: Int, op: String, body: [String: Any], pin: String?,
                     token: String? = nil, timeout: TimeInterval = 8) async throws -> (pin: String, answer: [String: Any]) {
        let bracketed = host.contains(":") ? "[\(host)]" : host
        guard let url = URL(string: "https://\(bracketed):\(port)/v1/link/\(op)") else { throw URLError(.badURL) }
        var request = URLRequest(url: url, timeoutInterval: timeout)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let token {
            request.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")
            request.setValue(LinkStore.nodeID, forHTTPHeaderField: "X-Flick-Node")
        }
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForResource = timeout + 2
        config.urlCache = nil
        config.urlCredentialStorage = nil
        let delegate = LinkPin(pin)
        let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        let (data, response) = try await session.data(for: request)
        let answer = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] ?? [:]
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard status == 200, let seen = delegate.seen else {
            throw LinkRefused(status: status, message: answer["error"] as? String ?? "The computer refused the request.",
                              pin: delegate.seen)
        }
        return (seen, answer)
    }
}

// MARK: - Calls to a paired computer

struct LinkCall {
    let desktop: LinkDesktop
    var found: () -> String? = { nil }

    func call(_ op: String, _ body: [String: Any] = [:], timeout: TimeInterval = 8) async throws -> [String: Any] {
        guard let token = LinkStore.token(desktop.id) else {
            throw LinkRefused(status: 401, message: "\(desktop.name) is not paired with this iPhone.")
        }
        var failure: Error = LinkRefused(status: 503, message: "\(desktop.name) is not reachable.")
        let discovered = found()
        for host in Array(NSOrderedSet(array: desktop.hosts + [discovered].compactMap { $0 })) as? [String] ?? [] {
            do {
                let answer = try await LinkHTTP.post(host: host, port: desktop.port, op: op, body: body, pin: desktop.pin,
                                                     token: token, timeout: timeout).answer
                if host == discovered { LinkStore.addHost(host, to: desktop.id) }
                return answer
            } catch let refused as LinkRefused where refused.status != 0 {
                throw refused
            } catch {
                failure = error
            }
        }
        throw failure
    }
}

enum LinkPairing {
    /// Pairs with the computer at host:port that shows `code` (docs/link.md, Pairing).
    /// `pin` comes from a QR code and must match the certificate seen.
    static func join(host: String, port: Int, code: String, pin: String?) async throws -> LinkDesktop {
        let host = host.trimmingCharacters(in: .whitespaces)
        guard LinkRoute.validHost(host) else { throw LinkRefused(status: 400, message: "Enter the computer's address.") }
        guard let key = LinkCodes.key(code) else { throw LinkRefused(status: 400, message: "Check the pairing code.") }
        // First contact sends nothing secret: a hello without a token only shows the certificate.
        let seen: String
        do {
            seen = try await LinkHTTP.post(host: host, port: port, op: "hello", body: [:], pin: nil).pin
        } catch let refused as LinkRefused where refused.pin != nil {
            seen = refused.pin!
        }
        if let pin, !LinkCodes.same(seen, pin) {
            throw LinkRefused(status: 495, message: "That address shows a different computer than the QR code.")
        }
        let nonce = LinkCodes.randomHex(16)
        let me: [String: Any] = ["id": LinkStore.nodeID, "name": LinkStore.nodeName, "kind": "iphone"]
        let body: [String: Any] = ["v": 1, "nonce": nonce, "node": me,
                                   "proof": LinkCodes.joinerProof(key, pin: seen, nonce: nonce)]
        let answer = try await LinkHTTP.post(host: host, port: port, op: "pair", body: body, pin: seen).answer
        guard let node = answer["node"] as? [String: Any], let id = node["id"] as? String, LinkCodes.isHex(id, 32),
              let token = answer["token"] as? String, LinkCodes.isHex(token, 64),
              let confirm = answer["confirm"] as? String,
              LinkCodes.same(confirm, LinkCodes.inviterConfirm(key, pin: seen, nonce: nonce, token: token)) else {
            throw LinkRefused(status: 401, message: "The computer did not prove it shows this code.")
        }
        _ = try await LinkHTTP.post(host: host, port: port, op: "pair/finish",
                                    body: ["endpoint": NSNull(), "token": NSNull()], pin: seen, token: token)
        let desktop = LinkDesktop(id: id, name: String(((node["name"] as? String) ?? "Computer").prefix(40)),
                                  kind: String(((node["kind"] as? String) ?? "").prefix(10)), hosts: [host],
                                  port: port, pin: seen)
        try LinkStore.save(desktop, token: token)
        return desktop
    }

    /// Tells the computer to forget this iPhone (best effort), then forgets it here.
    static func remove(_ desktop: LinkDesktop) async {
        _ = try? await LinkCall(desktop: desktop).call("unpair", timeout: 4)
        LinkStore.remove(desktop.id)
    }
}

// MARK: - Routing

enum LinkRoute {
    struct Node: Equatable { let id: String, name: String, kind: String, via: String? }
    enum Decision: Equatable { case here(String), remote(String, Node), refused(String, String) }

    private static let kindWords: [(String, String)] = [
        ("mac", "mac"), ("macbook", "mac"), ("macbook pro", "mac"), ("macbook air", "mac"), ("imac", "mac"),
        ("mac mini", "mac"), ("mac studio", "mac"), ("mac pro", "mac"),
        ("windows", "windows"), ("windows pc", "windows"), ("windows laptop", "windows"),
        ("windows computer", "windows"), ("pc", "windows"),
        ("linux", "linux"), ("linux pc", "linux"), ("linux computer", "linux"),
        ("iphone", "iphone"), ("android", "android"), ("android phone", "android"), ("pixel", "android"),
        ("galaxy", "android"),
    ]
    private static let phoneWords = ["phone", "mobile", "cell phone", "cellphone"]
    private static let particles: Set<String> = ["turn", "switch", "log", "logged", "sign", "signed", "click", "tap",
                                                 "press", "focus", "hold"]

    static func route(_ text: String, me: Node, desktops: [Node], phones: [Node], defaultTarget: String?,
                      seen: [String: Date] = [:]) -> Decision {
        let candidates = desktops + phones.filter { p in p.id != me.id && !desktops.contains { $0.id == p.id } }
        var phrases: [(String, String)] = []
        for node in [me] + candidates {
            let name = normalized(node.name)
            if name.count >= 2 { phrases.append((name, "id:" + node.id)) }
        }
        phrases += kindWords.map { ($0.0, "kind:" + $0.1) } + phoneWords.map { ($0, "phone") }
        phrases.sort { $0.0.count > $1.0.count }
        func latest(_ nodes: [Node]) -> Node? { nodes.max { (seen[$0.id] ?? .distantPast) < (seen[$1.id] ?? .distantPast) } }
        guard let (key, rest) = split(text, phrases) else {
            guard let defaultTarget else { return .here(text) }
            guard let node = candidates.first(where: { $0.id == defaultTarget }) else {
                return .refused(text, "The default device is no longer paired. Choose another in Settings.")
            }
            return .remote(text, node)
        }
        if key.hasPrefix("id:") {
            let id = String(key.dropFirst(3))
            guard id != me.id, let node = candidates.first(where: { $0.id == id }) else { return .here(rest) }
            return .remote(rest, node)
        }
        if key.hasPrefix("kind:") {
            let kind = String(key.dropFirst(5))
            if kind == me.kind { return .here(rest) }
            guard let node = latest(candidates.filter { $0.kind == kind }) else {
                return .refused(rest, "No \(kindName(kind)) is paired with this device.")
            }
            return .remote(rest, node)
        }
        return .here(rest) // "my phone" on a phone is this phone
    }

    static func split(_ text: String, _ phrases: [(String, String)]) -> (String, String)? {
        for (phrase, key) in phrases {
            let words = phrase.split(separator: " ").map { NSRegularExpression.escapedPattern(for: String($0)) }
                .joined(separator: "\\s+")
            if let m = match("^\\s*(?:please\\s+)?on\\s+(?:my\\s+|the\\s+)?\(words)\\b[\\s,:;.!\\-–—]*(\\S.*)$", text) {
                return (key, m.trimmingCharacters(in: .whitespaces))
            }
            if let m = match("^(.*\\S)\\s+on\\s+(?:my\\s+|the\\s+)?\(words)\\s*[.!?]*\\s*$", text),
               !particles.contains(m.split(separator: " ").last.map { $0.lowercased() } ?? "") {
                return (key, m.trimmingCharacters(in: CharacterSet(charactersIn: " ,")))
            }
        }
        return nil
    }

    private static func match(_ pattern: String, _ text: String) -> String? {
        guard let re = try? NSRegularExpression(pattern: pattern, options: [.caseInsensitive, .dotMatchesLineSeparators]),
              let m = re.firstMatch(in: text, range: NSRange(text.startIndex..., in: text)),
              let r = Range(m.range(at: 1), in: text) else { return nil }
        return String(text[r])
    }

    private static func normalized(_ s: String) -> String {
        String(s.lowercased().map { $0.isLetter || $0.isNumber ? $0 : " " }).split(separator: " ").joined(separator: " ")
    }

    static func kindName(_ kind: String) -> String {
        ["mac": "Mac", "windows": "Windows PC", "linux": "Linux computer", "iphone": "iPhone",
         "android": "Android phone"][kind] ?? kind
    }

    static func validHost(_ host: String) -> Bool {
        guard !host.isEmpty, host.count <= 253 else { return false }
        if host.contains(":") { return host.allSatisfy { $0.isHexDigit || ":.%".contains($0) || $0.isLetter } }
        return host.split(separator: ".", omittingEmptySubsequences: false).enumerated().allSatisfy { i, label in
            (label.isEmpty && i > 0 && host.hasSuffix(".")) ||
                (!label.isEmpty && label.count <= 63 && label.allSatisfy { ($0.isLetter || $0.isNumber) && $0.isASCII || $0 == "-" })
        }
    }
}
