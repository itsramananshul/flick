import ActionModels
import Foundation
import RunnerClient
import StardiveProtocol

/// Write only app-owned events. Never interpolate error descriptions, server bodies,
/// screen content, credentials, dictated arguments or free-form model output.
enum SessionLog {
    private static let queue = DispatchQueue(label: "dev.flick.session-log")
    private static let limit = 128 * 1024

    static func record(_ event: String) {
        let time = Date().ISO8601Format()
        queue.async {
            var url = URL.documentsDirectory.appending(path: "flick.log")
            do {
                let line = Data("\(time) \(event)\n".utf8)
                if !FileManager.default.fileExists(atPath: url.path) {
                    try Data().write(to: url, options: .completeFileProtection)
                    var flags = URLResourceValues()
                    flags.isExcludedFromBackup = true
                    try url.setResourceValues(flags)
                }
                let file = try FileHandle(forUpdating: url)
                defer { try? file.close() }
                if try file.seekToEnd() + UInt64(line.count) > limit {
                    try file.seek(toOffset: UInt64(limit / 2))
                    let tail = try file.readToEnd() ?? Data()
                    try file.truncate(atOffset: 0)
                    try file.seek(toOffset: 0)
                    try file.write(contentsOf: tail.drop(while: { $0 != 10 }).dropFirst())
                }
                try file.write(contentsOf: line)
            } catch {
                // Protected data may be unavailable. Never fall back to system logs.
            }
        }
    }

    // Only known command vocabulary can reach disk. The live caption stays verbatim.
    private static let vocabulary = Set("""
    flick on my phone please can you open launch calculator and multiply twelve by
    twelve times 12 x × * plus minus divide calculate what is the time day it tell
    me date go home scroll down up stop cancel maps notes calendar search for find in
    """.split(whereSeparator: \.isWhitespace).map(String.init))

    static func transcript(_ words: String) -> String {
        words.lowercased().split(whereSeparator: \.isWhitespace).prefix(48).map {
            let word = String($0.trimmingCharacters(in: .punctuationCharacters))
            return vocabulary.contains(word) ? word : "[…]"
        }.joined(separator: " ")
    }

    static func action(_ action: Action) -> String {
        switch action {
        case .type: return "type [redacted]"
        case .say: return "say [redacted]"
        case .confirm: return "confirm [redacted]"
        case .done: return "done [redacted]"
        case .open(let name): return "open " + transcript(name)
        default: return ActionLine.format(action)
        }
    }

    static func issue(_ error: Error) -> String {
        switch error {
        case is CancellationError: return "Cancelled"
        case let failure as ActionModelError:
            switch failure {
            case .http(let code, let message):
                if code == 400 {
                    let reason = message.lowercased()
                    if ["invalid model", "model not found", "model_name", "model group", "no deployment"].contains(where: reason.contains) {
                        return "Model error 400: Check model name"
                    }
                    if reason.contains("image") || reason.contains("vision") { return "Model error 400: Image rejected" }
                    if reason.contains("stream") { return "Model error 400: Streaming rejected" }
                }
                return "Model error \(code): " + HTTPURLResponse.localizedString(forStatusCode: code)
            case .rateLimited: return "Model error 429: Try again later"
            case .network: return "Model connection failed"
            case .timedOut: return "Model timed out"
            case .badReply: return "Invalid model reply"
            }
        case is RecoveringPhone.InterruptedAction:
            return "Phone control is back. Check the screen before trying again."
        case let failure as RunnerError:
            switch failure {
            case .notPaired: return "Phone control not paired"
            case .unauthorized(code: "auth_failed", message: _):
                return "Runner key rejected. In Settings, tap Forget runner and pair again."
            case .unauthorized(code: "ts_skew", message: _): return "Check the date and time on this iPhone."
            case .unauthorized: return "Runner refused the request. Try again."
            case .unreachable: return "Phone control is off. Tap Flick Runner or connect to your Mac and open Flick."
            case .timeout: return "Phone control timed out. Check the screen before trying again."
            case .pairingDenied: return "Pairing denied or expired"
            case .pairingBusy: return "Pairing busy. Try again later"
            case .phoneLocked: return "Phone locked"
            case .rpc(-32000, let message):
                if message.hasPrefix("UI automation is unresponsive") {
                    return "Phone control is stuck. Open Settings and check the runner."
                }
                if message.contains("exceeded ") || message.contains("queued behind") {
                    return "Phone control is still busy. Check the screen before trying again."
                }
                if message.hasPrefix("Could not snapshot") { return "Flick couldn’t read this screen. Try again." }
                return "Flick couldn’t complete that step. Check the screen and try again."
            case .rpc: return "Phone control failed. Check the screen and try again."
            case .rejected: return "Runner refused the request. Try again."
            case .invalidResponse: return "Invalid phone control reply"
            case .unknownElement: return "Control no longer visible"
            case .notAPhoneAction: return "Unknown phone action"
            }
        case let url as URLError where url.code == .userAuthenticationRequired: return "No key saved"
        default: return "Request failed (\((error as NSError).code))"
        }
    }
}
