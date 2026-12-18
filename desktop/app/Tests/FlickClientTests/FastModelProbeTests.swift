import Foundation
import Testing
@testable import FlickClient
@testable import FlickCore

/// Answers every request of its session with `reply`, no network.
final class CannedServer: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var reply: (status: Int, headers: [String: String], body: String) = (200, [:], "")
    nonisolated(unsafe) static var bodies: [Data] = []

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}
    override func startLoading() {
        if let stream = request.httpBodyStream {
            stream.open()
            var data = Data()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let n = stream.read(&buffer, maxLength: buffer.count)
                if n <= 0 { break }
                data.append(buffer, count: n)
            }
            Self.bodies.append(data)
        } else if let body = request.httpBody {
            Self.bodies.append(body)
        }
        let r = Self.reply
        let response = HTTPURLResponse(url: request.url!, statusCode: r.status, httpVersion: "HTTP/1.1", headerFields: r.headers)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(r.body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    static func session() -> URLSession {
        let c = URLSessionConfiguration.ephemeral
        c.protocolClasses = [CannedServer.self]
        return URLSession(configuration: c)
    }
}

@Suite(.serialized) struct FastModelProbeTests {
    let fast = FastModel(on: true, address: "https://models.example.com/v1", model: "small-fast")
    let answer = "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\ndata: [DONE]\n\n"

    @Test func aReplyFromTheModelIsTimed() async {
        CannedServer.reply = (200, ["Content-Type": "text/event-stream"], answer)
        guard case .firstReply = await FastModelProbe.test(fast, key: "k", session: CannedServer.session()) else {
            Issue.record("expected a time")
            return
        }
    }

    @Test func aReplyFromTheProxysCacheIsNotShownAsATime() async {
        CannedServer.reply = (200, ["Content-Type": "text/event-stream", "x-litellm-cache-key": "9f2c"], answer)
        let outcome = await FastModelProbe.test(fast, key: "k", session: CannedServer.session())
        guard case .failed(let why) = outcome else {
            Issue.record("a cached reply was timed: \(outcome)")
            return
        }
        #expect(why.contains("cache") && !why.contains("9f2c"))
    }

    @Test func twoPressesOfTestSendDifferentText() async {
        CannedServer.reply = (200, [:], answer)
        CannedServer.bodies = []
        _ = await FastModelProbe.test(fast, key: "k", session: CannedServer.session())
        _ = await FastModelProbe.test(fast, key: "k", session: CannedServer.session())
        #expect(CannedServer.bodies.count == 2 && CannedServer.bodies[0] != CannedServer.bodies[1])
    }
}
