import ActionModels
import AgentLoop
import StardiveProtocol
import XCTest
@testable import Flick

private actor FakeRunner: PhoneControl {
    let label: String
    private(set) var actions = [Action]()
    init(_ label: String = "Search") { self.label = label }

    func observe(includeImage: Bool) async throws -> Observation {
        .init(jpeg: nil, width: 390, height: 850, elements: [
            .init(index: 1, kind: label == "Search" ? "SearchField" : "Button",
                  label: label, x: 10, y: 90, width: 100, height: 44)
        ])
    }

    func perform(_ action: Action, decidedFrom observation: Observation) async throws {
        actions.append(action)
    }
}

private struct FakeModel: ActionModel {
    let name = "Test"
    let stream: AsyncThrowingStream<ModelEvent, Error>
    func actions(for request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        stream
    }
}

final class PhoneTests: XCTestCase {
    private func waitFor(_ actions: [Action], on runner: FakeRunner) async throws {
        for _ in 0..<150 {
            if await runner.actions == actions { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        let actual = await runner.actions
        XCTAssertEqual(actual, actions)
    }

    func testSearchStreamsBeforeCompletion() async throws {
        let runner = FakeRunner()
        let (stream, output) = AsyncThrowingStream<ModelEvent, Error>.makeStream()
        let loop = AgentLoop(phone: runner, model: FakeModel(stream: stream), config: Access.auto.config)
        await loop.handle(utterance: "Search for coffee")
        var expected = [Action]()
        for action in [Action.tap(element: 1), .type(text: "coffee"), .enter] {
            output.yield(.action(action))
            expected.append(action)
            try await waitFor(expected, on: runner)
        }
        output.yield(.action(.done(summary: "Found coffee")))
        output.finish()
        await loop.stop()
    }

    func testLocalCommandsInterruptStalledModel() async throws {
        let runner = FakeRunner()
        let (stream, output) = AsyncThrowingStream<ModelEvent, Error>.makeStream()
        let loop = AgentLoop(phone: runner, model: FakeModel(stream: stream), config: Access.auto.config)
        await loop.handle(utterance: "Open Notes")
        output.yield(.action(.open(app: "Notes")))
        try await waitFor([.open(app: "Notes")], on: runner)
        await loop.handle(utterance: "Home")
        try await waitFor([.open(app: "Notes"), .home], on: runner)
        await loop.handle(utterance: "Scroll down")
        try await waitFor([.open(app: "Notes"), .home, .swipe(.up)], on: runner)
        await loop.stop()
        output.finish()
    }

    func testCancelEveryRiskBeforeTouch() async throws {
        for label in ["Send", "Post", "Pay", "Delete", "Sign Out", "logOutButton"] {
            let runner = FakeRunner(label)
            let model = FakeModel(stream: .init {
                $0.yield(.action(.tap(element: 1)))
                $0.yield(.action(.done(summary: "Finished")))
                $0.finish()
            })
            let loop = AgentLoop(phone: runner, model: model, config: Access.auto.config)
            await loop.handle(utterance: "Press the button")
            var cancelled = false
            for await state in loop.statuses {
                if state.phase == .confirming {
                    XCTAssertEqual(state.countdown, 3)
                    await loop.cancelPendingConfirmation()
                    cancelled = true
                } else if state.phase == .done || state.phase == .error || state.phase == .acting {
                    XCTAssertEqual(state.label, "Cancelled")
                    break
                }
            }
            XCTAssertTrue(cancelled, label)
            let actions = await runner.actions
            XCTAssertTrue(actions.isEmpty)
        }
    }

    func testFullAccessSkipsEvenExplicitConfirmation() async throws {
        let runner = FakeRunner("Delete")
        let model = FakeModel(stream: .init {
            $0.yield(.action(.confirm(what: "Delete")))
            $0.yield(.action(.tap(element: 1)))
            $0.yield(.action(.done(summary: "Finished")))
            $0.finish()
        })
        let loop = AgentLoop(phone: runner, model: model, config: Access.full.config)
        await loop.handle(utterance: "Delete")
        try await waitFor([.tap(element: 1)], on: runner)
        await loop.stop()
    }

    @MainActor
    func testBargeInCancelsPendingActionAndKeepsListening() async throws {
        let runner = FakeRunner("Send")
        let model = FakeModel(stream: .init {
            $0.yield(.action(.tap(element: 1)))
            $0.finish()
        })
        let voice = TestVoice()
        let app = Assistant(remote: nil, voice: voice) { _, _, _ in
            AgentLoop(phone: runner, model: model, config: Access.auto.config)
        }
        app.start()
        voice.command("Send it")
        for _ in 0..<100 where app.seconds == nil { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(app.seconds, 3)
        voice.preview("Actually")
        for _ in 0..<100 where app.seconds != nil { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertNil(app.seconds)
        XCTAssertTrue(app.running)
        voice.command("Home")
        try await waitFor([.home], on: runner)
        voice.command("Stop")
        XCTAssertFalse(app.running)
    }

    func testProxyRequiresSecureBase() {
        XCTAssertNil(Proxy.api("http://proxy.example"))
        XCTAssertNil(Proxy.api("https://token@proxy.example"))
        XCTAssertNil(Proxy.api("https://proxy.example?token=secret"))
        XCTAssertEqual(Proxy.api(Proxy.base), Proxy.api(Proxy.base + "/v1"))
    }
}

extension PhoneTests {
    @MainActor
    func testModelFailureRemainsVisibleWhenListeningResumes() async throws {
        let voice = TestVoice()
        let model = FakeModel(stream: .init {
            $0.finish(throwing: URLError(.userAuthenticationRequired))
        })
        let app = Assistant(remote: nil, voice: voice) { _, _, _ in
            var config = Access.auto.config
            config.outcomePause = 0.01
            return AgentLoop(phone: FakeRunner(), model: model, config: config)
        }
        app.start()
        defer { app.end() }
        voice.preview("Open Calculator")
        voice.command("Open Calculator")
        for _ in 0..<100 where app.working { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(app.running)
        XCTAssertEqual(app.caption, "No key saved")
        XCTAssertTrue(voice.speaking)
    }
}

extension PhoneTests {
    func testLogOmitsFreeTextAndServerMessages() {
        let privateText = "secret-1234@example.test"
        XCTAssertEqual(SessionLog.transcript("Open Calculator and multiply 12 by 12."),
                       "open calculator and multiply 12 by 12")
        XCTAssertEqual(SessionLog.transcript("type " + privateText), "[…] […]")
        for action in [Action.type(text: privateText), .say(text: privateText), .open(app: privateText),
                       .done(summary: privateText), .confirm(what: privateText)] {
            XCTAssertFalse(SessionLog.action(action).contains(privateText))
        }
        let message = SessionLog.issue(ActionModelError.http(status: 401, message: privateText))
        XCTAssertTrue(message.contains("401"))
        XCTAssertFalse(message.contains(privateText))
    }
}

extension PhoneTests {
    func testModelMigrationOnlyRepairsOriginalDefault() {
        XCTAssertEqual(Proxy.model, "opencode/qwen3.8-flash")
        XCTAssertEqual(Proxy.migratedModel("qwen3.8-flash", base: Proxy.base + "/v1"), Proxy.model)
        XCTAssertEqual(Proxy.migratedModel("custom", base: Proxy.base), "custom")
        XCTAssertEqual(Proxy.migratedModel("qwen3.8-flash", base: "https://example.com"), "qwen3.8-flash")
        let error = ActionModelError.http(status: 400, message: "Invalid model name passed in request")
        XCTAssertEqual(SessionLog.issue(error), "Model error 400: Check model name")
    }
}
