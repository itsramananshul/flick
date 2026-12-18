import Foundation
import Testing
@testable import FlickCore

/// Settings > Agent > Fast model: what reaches the brain, what the consent
/// names, and what the server's answers are read as.
@Suite struct FastModelTests {
    let set = FastModel(on: true, address: "https://models.example.com", model: "small/fast-1")

    @Test func offByDefaultAndTheBrainIsToldSo() {
        let fast = FastModel()
        #expect(!fast.on && !fast.ready)
        #expect(fast.serveArguments == ["--fast-provider", "off"])
        #expect(fast.keyAccounts.isEmpty && fast.recipient == nil)
    }

    @Test func onAndCompleteItGoesToTheBrainWithItsKey() {
        #expect(set.ready)
        #expect(set.serveArguments == ["--fast-provider", "litellm:small/fast-1", "--fast-base-url", "https://models.example.com/v1"])
        #expect(set.keyAccounts == ["LITELLM_API_KEY"])
    }

    @Test func theConsentNamesTheServer() {
        #expect(set.recipient == "the fast model server at models.example.com")
        // A server on this Mac sends nothing anywhere.
        #expect(FastModel(on: true, address: "http://127.0.0.1:4000/v1", model: "m").recipient == nil)
        // Set up but switched off: nothing goes there, so nothing is named.
        #expect(FastModel(on: false, address: set.address, model: set.model).recipient == nil)
    }

    @Test func theAddressIsMadeTheBaseURL() {
        func base(_ a: String) -> String? { FastModel(on: true, address: a, model: "m").baseURL?.absoluteString }
        #expect(base("https://models.example.com") == "https://models.example.com/v1")
        #expect(base(" https://models.example.com/v1/ ") == "https://models.example.com/v1")
        #expect(base("HTTPS://models.example.com:8443/api") == "https://models.example.com:8443/api")
        #expect(base("models.example.com") == nil)
        #expect(base("ftp://models.example.com") == nil)
        #expect(base("https://user:secret@models.example.com") == nil)
        #expect(base("https://models.example.com/v1?key=abc") == nil)
        #expect(base("https://models.example.com/v1 --provider x") == nil)
    }

    @Test func turnedOnButIncompleteIsNotUsedAndSaysWhy() {
        func problem(_ a: String, _ m: String) -> FastModel.Problem? { FastModel(on: true, address: a, model: m).problem }
        #expect(problem("", "m") == .noAddress)
        #expect(problem("not an address", "m") == .badAddress)
        #expect(problem("http://models.example.com/v1", "m") == .cleartext)
        #expect(problem("http://localhost:4000/v1", "m") == nil)
        #expect(problem("https://models.example.com", " ") == .noModel)
        #expect(problem("https://models.example.com", "two words") == .badModel)
        #expect(problem("https://models.example.com", "--config") == .badModel)
        let broken = FastModel(on: true, address: "http://models.example.com/v1", model: "m")
        #expect(!broken.ready && broken.serveArguments == ["--fast-provider", "off"] && broken.keyAccounts.isEmpty)
    }

    @Test func theModelListIsReadFromTheServersAnswer() {
        let body = #"{"object":"list","data":[{"id":"b-model"},{"id":"a/model:1"},{"id":"b-model"},{"id":"bad name"},{"x":1}]}"#
        #expect(FastModel.modelNames(from: Data(body.utf8)) == ["a/model:1", "b-model"])
        #expect(FastModel.modelNames(from: Data("not json".utf8)).isEmpty)
    }

    @Test func theRequestsCarryTheKeyOnlyInTheHeader() throws {
        let base = try #require(set.baseURL)
        let list = FastModel.modelsRequest(base: base, key: "sk-secret")
        #expect(list.url?.absoluteString == "https://models.example.com/v1/models")
        #expect(list.value(forHTTPHeaderField: "Authorization") == "Bearer sk-secret")
        let test = FastModel.testRequest(base: base, model: "small/fast-1", key: "sk-secret")
        #expect(test.url?.absoluteString == "https://models.example.com/v1/chat/completions" && test.httpMethod == "POST")
        let sent = String(data: try #require(test.httpBody), encoding: .utf8) ?? ""
        #expect(!sent.contains("sk-secret"))
        let raw = try #require(test.httpBody)
        let body = try #require(JSONSerialization.jsonObject(with: raw) as? [String: Any])
        #expect(body["model"] as? String == "small/fast-1" && body["stream"] as? Bool == true)
        let url = test.url?.absoluteString ?? ""
        #expect(!url.contains("sk-secret"))
        // No key saved (a server that needs none): no header at all.
        #expect(FastModel.modelsRequest(base: base, key: nil).value(forHTTPHeaderField: "Authorization") == nil)
    }

    @Test func noTwoTestsSendTheSameTextAndACachedReplyIsNotATime() throws {
        let base = try #require(set.baseURL)
        let a = FastModel.testRequest(base: base, model: "m", key: nil)
        let b = FastModel.testRequest(base: base, model: "m", key: nil)
        #expect(a.httpBody != b.httpBody)  // a proxy that caches by the text cannot answer the second from the first
        let fixed = FastModel.testRequest(base: base, model: "m", key: nil, id: "abc")
        #expect(String(data: try #require(fixed.httpBody), encoding: .utf8)?.contains("[request abc") == true)
        #expect(FastModel.fromCache(headers: ["x-litellm-cache-key": "9f2c"]))
        #expect(FastModel.fromCache(headers: ["X-LiteLLM-Cache-Key": "9f2c"]))
        #expect(!FastModel.fromCache(headers: ["x-litellm-cache-key": ""]))
        #expect(!FastModel.fromCache(headers: ["x-litellm-call-id": "1", "Content-Type": "text/event-stream"]))
    }

    @Test func theFirstReplyIsTheFirstLineWithText() {
        #expect(!FastModel.isFirstReply(line: #"data: {"choices":[{"delta":{"role":"assistant"}}]}"#))
        #expect(!FastModel.isFirstReply(line: #"data: {"choices":[{"delta":{"content":""}}]}"#))
        #expect(FastModel.isFirstReply(line: #"data: {"choices":[{"delta":{"content":"ok"}}]}"#))
        #expect(FastModel.isFirstReply(line: #"data: {"choices":[{"delta":{"reasoning_content":"hm"}}]}"#))
        #expect(!FastModel.isFirstReply(line: "data: [DONE]"))
        #expect(!FastModel.isFirstReply(line: ": keep-alive"))
    }

    @Test func aFailureIsSaidInPlainWordsWithoutTheServersText() {
        #expect(FastModel.failure(status: 401, host: "h.example", listing: false) == "h.example refused the key.")
        #expect(FastModel.failure(status: 404, host: "h.example", listing: true).contains("no model list"))
        #expect(FastModel.failure(status: 404, host: "h.example", listing: false).contains("no such model"))
        #expect(FastModel.failure(status: 503, host: "h.example", listing: false).contains("HTTP 503"))
        #expect(FastModel.timeText(0.4234) == "First reply after 0.42 s")
    }

    @Test func theAppsBrainNeverInheritsAFastModelKey() {
        // The key reaches the brain only from the Keychain, when the setting is on.
        let env = BrainLaunch.childEnvironment(base: ["LITELLM_API_KEY": "inherited", "PATH": "/usr/bin"], keys: [:])
        #expect(env["LITELLM_API_KEY"] == nil && env["PATH"] == "/usr/bin")
        let given = BrainLaunch.childEnvironment(base: ["LITELLM_API_KEY": "inherited"], keys: ["LITELLM_API_KEY": "from-keychain"])
        #expect(given["LITELLM_API_KEY"] == "from-keychain")
    }
}
