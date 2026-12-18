import CoreGraphics
import FlickCore
import Foundation
import Testing
@testable import FlickClient

/// `ax.query` with `at`: the answer a session sends. The Accessibility read
/// is replaced; nothing on screen is touched.
@MainActor @Suite struct PointQueryTests {
    final class Box { var sent: [Envelope] = [] }

    func session(_ change: (inout SessionConfig) -> Void = { _ in }) -> (ClientSession, Box) {
        var cfg = SessionConfig()
        cfg.mode = .dryRun
        cfg.captureEnabled = false
        cfg.inputTap = false
        change(&cfg)
        let s = ClientSession(config: cfg)
        let box = Box()
        s.connection.sentTap = { box.sent.append($0) }
        return (s, box)
    }

    let mapping = Mapping(shotW: 1000, shotH: 500, display: DisplayGeometry(id: 1, x: 0, y: 0, widthPt: 2000, heightPt: 1000, scale: 2))

    func ask(_ s: ClientSession, _ box: Box, at: [Int]) async throws -> AXResult {
        let q = try JSONDecoder().decode(AXQuery.self, from: Data(#"{"query_id":"hit_1","at":[\#(at[0]),\#(at[1])]}"#.utf8))
        box.sent = []
        s.answerAX(q)
        for _ in 0..<200 where box.sent.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        let e = try #require(box.sent.first { $0.type == EventType.axResult })
        return try e.payload(AXResult.self)
    }

    @Test func aPointIsAnsweredWithTheOneElementThere() async throws {
        let (s, box) = session()
        s.latest = mapping
        let asked = Asked()
        s.elementAt = { p, _, only in
            asked.add(p, only)
            return AXElementInfo(role: "AXButton", label: "close button", id: "_XCUI:CloseWindow", x: 10, y: 4, w: 7, h: 7)
        }
        let r = try await ask(s, box, at: [12, 6])
        #expect(r.query_id == "hit_1" && r.elements.map(\.id) == ["_XCUI:CloseWindow"] && r.frame == [1000, 500])
        #expect(asked.points == [CGPoint(x: 25, y: 13)], "the global point the click would use")
        #expect(asked.only == [nil], "the whole screen is shared: any app")
    }

    @Test func noFrameOrAPointOutsideItReadsNothing() async throws {
        let (s, box) = session()
        let asked = Asked()
        s.elementAt = { p, _, only in asked.add(p, only); return nil }
        #expect(try await ask(s, box, at: [12, 6]).elements.isEmpty)
        s.latest = mapping
        #expect(try await ask(s, box, at: [1000, 6]).elements.isEmpty)
        #expect(try await ask(s, box, at: [-1, 6]).elements.isEmpty)
        #expect(asked.points.isEmpty)
    }

    @Test func aTargetThatIsNotRunningIsNeverReplacedByAnotherApp() async throws {
        let (s, box) = session { $0.targetApp = "dev.flick.no-such-app" }
        s.latest = mapping
        let asked = Asked()
        s.elementAt = { p, _, only in asked.add(p, only); return AXElementInfo(role: "AXButton", x: 0, y: 0, w: 1, h: 1) }
        #expect(try await ask(s, box, at: [12, 6]).elements.isEmpty)
        #expect(asked.points.isEmpty)
    }

    @Test func everySessionSaysItAnswersPoints() {
        #expect(session().0.capabilities.contains("ax.hit"))
    }
}

private final class Asked: @unchecked Sendable {
    private let lock = NSLock()
    private var seen: [(CGPoint, pid_t?)] = []
    func add(_ p: CGPoint, _ only: pid_t?) { lock.withLock { seen.append((p, only)) } }
    var points: [CGPoint] { lock.withLock { seen.map(\.0) } }
    var only: [pid_t?] { lock.withLock { seen.map(\.1) } }
}
