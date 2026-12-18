import Foundation
import Testing
@testable import FlickClient
@testable import FlickCore

@Suite struct PlanningTakeoverTests {
    @Test func ownWindowInputDoesNotPausePlanningButEscapeStillStops() {
        let tap = UserInputTap(clock: SessionClock())
        tap.agentBusy = { true }
        tap.ownsKeyboard = { true }
        tap.ownsPoint = { $0.x < 100 && $0.y < 100 }
        var decisions: [InputArbiter.Decision] = []
        tap.onDecision = { decision, _ in decisions.append(decision) }
        #expect(tap.handle(.init(kind: .keyDown, keyCode: 0, time: 0)) == .ignore)
        for kind in [ObservedInput.Kind.mouseDown, .scroll] {
            #expect(tap.handle(.init(kind: kind, time: 0.1, x: 50, y: 50)) == .ignore)
        }
        #expect(decisions.isEmpty)
        #expect(tap.handle(.init(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 0.2)) == .interrupt)
        #expect(tap.handle(.init(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 0.3)) == .killAll)
        #expect(decisions == [.interrupt, .killAll])
        tap.resetKillSwitch()
        tap.ownsKeyboard = { false }
        #expect(tap.handle(.init(kind: .keyDown, keyCode: 0, time: 1)) == .interrupt)
        for kind in [ObservedInput.Kind.mouseDown, .scroll] {
            #expect(tap.handle(.init(kind: kind, time: 1.1, x: 150, y: 50)) == .interrupt)
            #expect(tap.handle(.init(kind: kind, time: 1.2)) == .interrupt)
        }
        #expect(tap.handle(.init(kind: .mouseDrag, time: 1.3, x: 50, y: 50)) == .interrupt)
    }

    @MainActor @Test func stopPendingPlanningBeforeTheFirstCommand() {
        var cfg = SessionConfig()
        cfg.mode = .drive
        cfg.driveConsent = true
        cfg.captureEnabled = false
        let session = ClientSession(config: cfg)
        session.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        #expect(session.inFlight == nil && session.queue.isEmpty)
        session.userInput(.interrupt)
        #expect(session.connection.sentEvents == 1)
        session.userInput(.interrupt)
        #expect(session.connection.sentEvents == 1)
        session.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Paused"]))
        session.handle(Envelope(type: EventType.labelUpdated, ts: 1, data: ["label": "Thinking"]))
        session.userInput(.interrupt)
        #expect(session.connection.sentEvents == 2)
    }

    @MainActor @Test func takeoverUsesTheExistingInputThresholdAndStopsLateCommands() {
        var config = SessionConfig()
        config.mode = .dryRun
        let s = ClientSession(config: config)
        let tap = UserInputTap(clock: s.clock)
        tap.agentBusy = { s.acceptsTakeover }
        tap.onDecision = { d, _ in s.userInput(d) }
        s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
        #expect(s.acceptsTakeover)
        #expect(tap.handle(ObservedInput(kind: .keyDown, userData: Flick.eventTag, time: 0)) == .ignore)
        for i in 0..<8 {
            tap.handle(ObservedInput(kind: .mouseMove, time: 0.01 * Double(i), x: 12 * Double(i), y: 0))
        }
        #expect(!s.acceptsTakeover && s.connection.sentEvents == 1)
        s.handle(Envelope(type: EventType.labelUpdated, ts: 1, data: ["label": "Working"]))
        s.handle(Envelope(type: EventType.commands, ts: 1,
                          data: ["cmds": [["cmd_id": "late", "line": "click 10 10", "mode": "dry-run"]]]))
        #expect(!s.acceptsTakeover && !s.busy && s.queue.isEmpty && s.connection.sentEvents == 1)
        s.handle(Envelope(type: EventType.labelUpdated, ts: 2, data: ["label": "Paused"]))
        #expect(!s.acceptsTakeover)
        s.handle(Envelope(type: EventType.labelUpdated, ts: 3, data: ["label": "Working"]))
        #expect(s.acceptsTakeover)
    }

    @MainActor @Test func typingDuringGuideBackgroundOrConfirmationDoesNotCancelTheTask() {
        for mode in InputMode.allCases {
            var config = SessionConfig()
            config.mode = mode
            let s = ClientSession(config: config)
            #expect(!s.acceptsTakeover)
            s.handle(Envelope(type: EventType.labelUpdated, ts: 0, data: ["label": "Thinking"]))
            #expect(s.acceptsTakeover == (mode == .dryRun || mode == .drive))
            s.handle(Envelope(type: EventType.labelUpdated, ts: 1, data: ["label": "Waiting for you"]))
            #expect(!s.acceptsTakeover)
            s.handle(Envelope(type: EventType.labelUpdated, ts: 2, data: ["label": "Listening"]))
            #expect(!s.acceptsTakeover)
        }
    }
}
