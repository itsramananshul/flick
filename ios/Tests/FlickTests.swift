import XCTest
@testable import Flick

final class FlickTests: XCTestCase {
    func testStopIsLocal() {
        for words in ["Stop!", "stop flick", "Please stop.", "Cancel"] {
            XCTAssertEqual(Request(words, paired: true), .stop)
        }
        XCTAssertEqual(Request("stop the music", paired: true), .mac("stop the music"))
    }

    func testLocalActionsDoNotFallThrough() {
        XCTAssertEqual(Request("On my phone, find coffee in Maps.", paired: true), .maps("coffee"))
        XCTAssertEqual(Request("On my phone delete a file", paired: true), .phone("delete a file"))
        XCTAssertEqual(Request("What time is it?", paired: false), .time)
        XCTAssertEqual(Request("What day is it?", paired: false), .date)
        XCTAssertEqual(Request("Open Calendar", paired: false), .phone("Open Calendar"))
        XCTAssertEqual(Request("Open Calendar", paired: true), .mac("Open Calendar"))
    }

    func testPairingInputIsConstrained() throws {
        let hex = String(repeating: "a", count: 64)
        func decode(_ host: String, token: String) throws -> Pairing {
            let data = try JSONEncoder().encode(Pairing(host: host, port: 8766, token: token, pin: hex))
            return try Pairing.parse(data)
        }
        XCTAssertEqual(try decode("192.168.0.2", token: hex).host, "192.168.0.2")
        for host in ["example.com", "192.168.0.1@untrusted", "8.8.8.8", "10..0.0.1"] {
            XCTAssertThrowsError(try decode(host, token: hex))
        }
        XCTAssertThrowsError(try decode("10.0.0.1", token: "bad"))
    }

    func testStoppedIsNeverSuccess() {
        XCTAssertEqual(Update(state: .stopped, message: "Done").reply, "Task stopped")
    }
}

@MainActor
final class TestVoice: VoiceSession {
    var preview: (String) -> Void = { _ in }
    var command: (String) -> Void = { _ in }
    var failure: (String) -> Void = { _ in }
    var speaking = false
    func start() async {}
    func end() { hush() }
    func hush() { speaking = false }
    func speak(_ text: String) { speaking = true }
}

private actor TestMac: Remote {
    var operations: [String] = []
    func send(_ operation: String, id: UUID, text: String?) async throws -> Update {
        operations.append(operation)
        return Update(state: operation == "stop" ? .stopped : .active, message: nil)
    }
}

extension FlickTests {
    @MainActor
    func testPartialSpeechInterruptsReplyAndStopEndsSession() async throws {
        let voice = TestVoice()
        let app = Assistant(remote: nil, voice: voice)
        app.start()
        try await waitUntil { app.ready }
        voice.speak("This is a reply")
        voice.preview("Please")
        XCTAssertFalse(voice.speaking)
        XCTAssertTrue(app.ready)
        voice.command("Flick, stop.")
        XCTAssertFalse(app.running)
    }

    @MainActor
    func testNewRequestWaitsForCancellation() async throws {
        let voice = TestVoice()
        let mac = TestMac()
        let app = Assistant(remote: mac, voice: voice)
        app.targetMac = true
        defer { app.targetMac = false }
        app.start()
        try await waitUntil { app.ready }
        voice.command("Open Maps")
        try await waitUntil { await mac.operations.count == 1 }
        voice.command("Open Notes instead")
        try await waitUntil { await mac.operations.count == 3 }
        voice.command("Stop")
        try await waitUntil { await mac.operations.count == 4 }
        let calls = await mac.operations
        XCTAssertEqual(calls, ["run", "stop", "run", "stop"])
        XCTAssertFalse(app.running)
    }

    @MainActor
    private func waitUntil(_ ready: () async -> Bool) async throws {
        for _ in 0..<100 {
            if await ready() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("Timed out waiting for voice state")
    }
}
