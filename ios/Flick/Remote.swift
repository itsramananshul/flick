import CryptoKit
import Foundation
import Security

struct Pairing: Codable {
    let host: String
    let port: Int
    let token: String
    let pin: String

    static func parse(_ data: Data) throws -> Self {
        let pair = try JSONDecoder().decode(Self.self, from: data)
        let octets = pair.host.split(separator: ".").compactMap { UInt8($0) }
        guard octets.count == 4, octets.map(String.init).joined(separator: ".") == pair.host,
              octets[0] == 10 || octets[0] == 127 ||
              (octets[0] == 192 && octets[1] == 168) ||
              (octets[0] == 172 && (16...31).contains(octets[1])),
              (1...65535).contains(pair.port),
              [pair.pin, pair.token].allSatisfy({ value in
                  value.count == 64 && value.allSatisfy { $0.isASCII && $0.isHexDigit }
              }) else { throw URLError(.badURL) }
        return pair
    }

    private static let query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "dev.flick.remote",
        kSecAttrAccount as String: "Mac"
    ]

    static func load() -> Pairing? {
        var request = query
        request[kSecReturnData as String] = true
        var data: CFTypeRef?
        guard SecItemCopyMatching(request as CFDictionary, &data) == errSecSuccess,
              let bytes = data as? Data else { return nil }
        return try? parse(bytes)
    }

    func save() throws {
        let attributes: [String: Any] = [
            kSecValueData as String: try JSONEncoder().encode(self),
            kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        ]
        var status = SecItemUpdate(Self.query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(Self.query.merging(attributes) { _, new in new } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw URLError(.cannotWriteToFile) }
    }

    static func forget() -> Bool {
        [errSecSuccess, errSecItemNotFound].contains(SecItemDelete(query as CFDictionary))
    }
}

private final class PinnedTLS: NSObject, URLSessionTaskDelegate {
    let pin: String
    init(_ pin: String) { self.pin = pin }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              let trust = challenge.protectionSpace.serverTrust,
              let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate],
              let leaf = chain.first,
              SHA256.hash(data: SecCertificateCopyData(leaf) as Data)
                .map({ String(format: "%02x", $0) }).joined() == pin else {
            completionHandler(.cancelAuthenticationChallenge, nil)
            return
        }
        completionHandler(.useCredential, URLCredential(trust: trust))
    }

    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

struct Update: Decodable {
    enum State: String, Decodable { case active, done, stopped }
    let state: State
    let message: String?

    var reply: String {
        guard state == .done else { return "Task stopped" }
        guard let message, !message.isEmpty else { return "Done" }
        return message
    }
}

protocol Remote {
    func send(_ operation: String, id: UUID, text: String?) async throws -> Update
}

final class Mac: Remote {
    private let pair: Pairing
    private let session: URLSession

    init(_ pair: Pairing) {
        self.pair = pair
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForResource = 8
        config.urlCache = nil
        config.urlCredentialStorage = nil
        session = URLSession(configuration: config, delegate: PinnedTLS(pair.pin), delegateQueue: nil)
    }

    deinit { session.invalidateAndCancel() }

    func send(_ operation: String, id: UUID, text: String?) async throws -> Update {
        guard let url = URL(string: "https://\(pair.host):\(pair.port)/v1/remote") else {
            throw URLError(.badURL)
        }
        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.setValue("Bearer " + pair.token, forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        var body = ["op": operation, "id": id.uuidString.lowercased()]
        body["text"] = text
        request.httpBody = try JSONEncoder().encode(body)
        let (data, response) = try await session.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        return try JSONDecoder().decode(Update.self, from: data)
    }
}
