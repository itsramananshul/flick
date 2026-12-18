import RunnerClient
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
        XCTAssertEqual(Proxy.api("https://proxy.example"), Proxy.api("https://proxy.example/v1"))
        XCTAssertNil(Proxy.api(""))
    }

    func testDefaultAddressComesFromTheBuildSetting() {
        XCTAssertEqual(Proxy.address(nil), "")
        XCTAssertEqual(Proxy.address(" "), "")
        XCTAssertEqual(Proxy.address("models.example.com"), "https://models.example.com")
        XCTAssertEqual(Proxy.address("models.example.com:8443/v1"), "https://models.example.com:8443/v1")
        // "https://…" in the file is cut off at "//", and is no address.
        XCTAssertEqual(Proxy.address("https:"), "")
    }

    func testSavedAddressStaysWithoutADefault() throws {
        let key = Proxy(endpoint: try XCTUnwrap(Proxy.api("https://models.example.com")), key: "k")
        let kept = try XCTUnwrap(Proxy.savedBase(edited: nil, original: "", key: key))
        XCTAssertEqual(Proxy.api(kept), key.endpoint)
        XCTAssertNil(Proxy.savedBase(edited: nil, original: "", key: nil))
        XCTAssertNil(Proxy.savedBase(edited: "https://other.example", original: "", key: key))
        XCTAssertNil(Proxy.savedBase(edited: "", original: "", key: key), "a cleared address stays cleared")
        XCTAssertNil(Proxy.savedBase(edited: nil, original: "https://models.example.com", key: key))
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
        let original = "https://models.example.com"
        XCTAssertEqual(Proxy.migratedModel("qwen3.8-flash", base: original + "/v1", original: original), Proxy.model)
        XCTAssertEqual(Proxy.migratedModel("custom", base: original, original: original), "custom")
        XCTAssertEqual(Proxy.migratedModel("qwen3.8-flash", base: "https://example.com", original: original), "qwen3.8-flash")
        XCTAssertEqual(Proxy.migratedModel("qwen3.8-flash", base: "", original: ""), "qwen3.8-flash")
        let error = ActionModelError.http(status: 400, message: "Invalid model name passed in request")
        XCTAssertEqual(SessionLog.issue(error), "Model error 400: Check model name")
    }
}

final class RunnerRecoveryTests: XCTestCase {
    func testRunnerErrorsAreActionable() {
        for code in [-32000, -48000] {
            let text = SessionLog.issue(RunnerError.rpc(code: code, message: "private"))
            XCTAssertFalse(text.contains(String(code)), text)
            XCTAssertFalse(text.contains("private"))
        }
        XCTAssertTrue(SessionLog.issue(RunnerError.unreachable("private")).contains("Mac"))
    }
}

private actor RunnerRig: PhoneControl {
    var events = [String]()
    var failures: [RunnerError]
    let mac: Bool

    init(_ failures: [RunnerError], mac: Bool = true) {
        self.failures = failures
        self.mac = mac
    }

    func record(_ event: String) { events.append(event) }
    func observe(includeImage: Bool) throws -> Observation {
        events.append("observe")
        if !failures.isEmpty { throw failures.removeFirst() }
        return Observation(jpeg: Data([1]), width: 390, height: 850, elements: [])
    }
    func perform(_ action: Action, decidedFrom observation: Observation) throws {
        events.append("action")
        throw RunnerError.unreachable("lost response")
    }
    nonisolated var phone: RecoveringPhone {
        RecoveringPhone(runner: self, recovery: RunnerRecovery(
            requestComputer: { await self.record("Mac"); return self.mac },
            openLocal: { await self.record("URL"); return true },
            probe: { await self.record("probe") }, reset: { await self.record("reset") }))
    }
}

extension RunnerRecoveryTests {
    func testRestartOnMacOrLocallyThenRetryOnlyOnce() async throws {
        for mac in [true, false] {
            let rig = RunnerRig([.unreachable("offline")], mac: mac)
            _ = try await rig.phone.observe(includeImage: true)
            let events = await rig.events
            XCTAssertEqual(events, ["observe", "Mac"] + (mac ? [] : ["URL"]) + ["probe", "observe"])
        }
        let down = RunnerRig([.unreachable("offline"), .unreachable("offline")])
        do { _ = try await down.phone.observe(includeImage: true); XCTFail() }
        catch RunnerError.unreachable {}
        let events = await down.events
        XCTAssertEqual(events, ["observe", "Mac", "probe", "observe"])
    }

    func testOnlyKeyRejectionSuggestsForgetting() async throws {
        for failure in [RunnerError.unauthorized(code: "ts_skew", message: ""),
                        .unauthorized(code: "auth_failed", message: ""), .rpc(code: -32000, message: "busy"),
                        .timeout(method: "type", seconds: 30)] {
            let rig = RunnerRig([failure])
            do { _ = try await rig.phone.observe(includeImage: true); XCTFail() }
            catch {
                XCTAssertEqual(SessionLog.issue(error).contains("Forget runner"),
                               failure == .unauthorized(code: "auth_failed", message: ""))
            }
            let events = await rig.events
            XCTAssertEqual(events, ["observe"])
        }
    }

    func testResetStuckChannelAndNeverRepeatLostAction() async throws {
        let rig = RunnerRig([.rpc(code: -32000, message: "UI automation is unresponsive: two timeouts")])
        let screen = try await rig.phone.observe(includeImage: true)
        do { try await rig.phone.perform(.enter, decidedFrom: screen); XCTFail() }
        catch is RecoveringPhone.InterruptedAction {}
        let events = await rig.events
        XCTAssertEqual(events, ["observe", "reset", "observe", "action", "Mac", "probe"])
    }

    func testVisionOnlyTapKeepsAutoCountdown() async throws {
        let rig = RunnerRig([])
        let model = FakeModel(stream: .init {
            $0.yield(.action(.tapPoint(x: 12, y: 45)))
            $0.finish()
        })
        let loop = AgentLoop(phone: rig.phone, model: model, config: Access.auto.config)
        await loop.handle(utterance: "Choose an item")
        for await status in loop.statuses {
            if status.phase == .confirming {
                XCTAssertEqual(status.countdown, 3)
                await loop.stop()
                return
            }
            if status.phase == .error || status.phase == .done { break }
        }
        XCTFail("Missing countdown")
    }
}
