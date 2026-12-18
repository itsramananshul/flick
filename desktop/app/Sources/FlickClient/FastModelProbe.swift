import FlickCore
import Foundation

/// The two requests Settings > Agent > Fast model makes on the user's
/// click: the server's model list, and one tiny timed request (Test). The
/// key goes to that server only, in a header; it is never logged, printed or
/// put in a message, and no server text is shown (FastModel.failure).
public enum FastModelProbe {
    public enum Outcome: Equatable, Sendable {
        case models([String])
        case firstReply(seconds: Double)
        case failed(String)
    }

    static func session() -> URLSession {
        let c = URLSessionConfiguration.ephemeral
        c.httpCookieStorage = nil
        c.urlCache = nil
        return URLSession(configuration: c)
    }

    static func unreachable(_ host: String, _ error: Error) -> String {
        (error as? URLError)?.code == .timedOut ? "\(host) did not answer in time." : "Could not reach \(host)."
    }

    public static func models(_ fast: FastModel, key: String?, session: URLSession? = nil) async -> Outcome {
        guard let base = fast.baseURL, let host = base.host else { return .failed(FastModel.Problem.badAddress.text) }
        do {
            let (data, response) = try await (session ?? Self.session()).data(for: FastModel.modelsRequest(base: base, key: key))
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard status == 200 else { return .failed(FastModel.failure(status: status, host: host, listing: true)) }
            let names = FastModel.modelNames(from: data)
            return names.isEmpty ? .failed("\(host) listed no models.") : .models(names)
        } catch {
            return .failed(unreachable(host, error))
        }
    }

    public static func test(_ fast: FastModel, key: String?, session: URLSession? = nil) async -> Outcome {
        guard let base = fast.baseURL, let host = base.host else { return .failed(FastModel.Problem.badAddress.text) }
        let name = fast.model.trimmingCharacters(in: .whitespacesAndNewlines)
        guard FastModel.validModel(name) else { return .failed((fast.problem ?? .noModel).text) }
        let started = Date()
        do {
            let (bytes, response) = try await (session ?? Self.session()).bytes(for: FastModel.testRequest(base: base, model: name, key: key))
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            guard status == 200 else { return .failed(FastModel.failure(status: status, host: host, listing: false)) }
            if FastModel.fromCache(headers: (response as? HTTPURLResponse)?.allHeaderFields ?? [:]) {
                return .failed("\(host) answered from its cache, not from the model, so there is no time to show. Test again.")
            }
            for try await line in bytes.lines where FastModel.isFirstReply(line: line) {
                return .firstReply(seconds: Date().timeIntervalSince(started))
            }
            return .failed("\(host) answered, but with no text. Try another model.")
        } catch {
            return .failed(unreachable(host, error))
        }
    }
}
