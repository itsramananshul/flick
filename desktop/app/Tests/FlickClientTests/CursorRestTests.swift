import CoreGraphics
import FlickCore
import Foundation
import Testing
@testable import FlickClient

/// The cursor stays on the work while a task runs, and goes home once.
/// Frames are stepped by hand: nothing is drawn and no time passes.
private final class Steps {
    let m = FlickModel()
    var t = FlickModel.now
    var trips = 0
    private var wasGoingHome = false

    init() {
        m.home = CGPoint(x: 700, y: 20)
        m.visible = true
    }

    /// `seconds` of frames from where the last run ended. Commands stamp
    /// themselves with the real clock, so frames never run behind it.
    func run(_ seconds: Double) {
        t = max(t, FlickModel.now)
        let end = t + seconds
        while t < end {
            t += 1.0 / 30
            m.advance(now: t)
            if m.goingHome, !wasGoingHome { trips += 1 }
            wasGoingHome = m.goingHome
        }
    }

    /// A step: fly, land, click. The flight starts on the stepped clock.
    func act(_ p: CGPoint) {
        m.fly(to: p)
        if let f = m.flight { m.flight = Flight.plan(from: f.start, to: p, at: t) }
        run(1.5)
    }
}

private let spots = [CGPoint(x: 200, y: 400), CGPoint(x: 900, y: 500), CGPoint(x: 300, y: 700)]

@Suite(.serialized) struct CursorRestTests {
    @Test func longPlanningGapsBringNoTripHome() {
        let s = Steps()
        s.m.set(state: .working)
        s.m.taskRunning = true
        for p in spots {
            s.act(p)
            s.run(6)  // the next step is being planned
            #expect(s.m.away && s.m.flight == nil, "still out at \(p)")
            #expect(hypot(s.m.pose.tip.x - p.x, s.m.pose.tip.y - p.y) < 30, "beside its target")
            #expect(hypot(s.m.pose.tip.x - p.x, s.m.pose.tip.y - p.y) > 15, "not on what it clicked")
        }
        #expect(s.trips == 0)
        s.m.taskRunning = false
        s.run(8)
        #expect(s.trips == 1 && !s.m.away && s.m.pose.tip == s.m.home)
    }

    @Test func theNextFlightStartsWhereItRested() {
        let s = Steps()
        s.m.taskRunning = true
        s.act(spots[0])
        s.run(3)
        let resting = s.m.pose.tip
        s.m.fly(to: spots[1])
        #expect(s.m.flight?.start == resting)
    }

    @Test func aCancelledPreviewStaysOutDuringATaskWithNoRipple() {
        let s = Steps()
        s.m.taskRunning = true
        s.act(spots[0])
        s.run(1)
        s.m.preview(to: spots[1])
        s.m.cancelPreview()
        s.run(6)
        #expect(s.trips == 0 && s.m.away && !s.m.previewing && s.m.ripple == nil)
        s.m.taskRunning = false
        s.run(6)
        #expect(s.trips == 1 && !s.m.away)
        // With no task it goes back at once, as before.
        s.m.preview(to: spots[1])
        s.m.cancelPreview()
        s.run(3)
        #expect(!s.m.away)
    }

    @Test func aHeldPointWaitsForTheTaskToo() {
        let s = Steps()
        s.m.taskRunning = true
        s.m.point(to: spots[0], hold: 2)
        s.run(8)
        #expect(s.trips == 0 && s.m.away && s.m.pointingLabel == nil)
        s.m.taskRunning = false
        s.run(4)
        #expect(s.trips == 1 && !s.m.away)
    }

    @Test func aTaskThatGoesSilentDoesNotStrandIt() {
        let s = Steps()
        s.m.taskRunning = true
        s.act(spots[0])
        s.m.set(state: .error, text: "Blocked")  // shown 4 s, then idle; no label ever follows
        s.run(40)
        #expect(!s.m.away && !s.m.taskRunning)
    }

    /// Every end a session reports: the task's own, a stop, a pause and a drop.
    @MainActor @Test func everyEndOfATaskSendsItHome() throws {
        func label(_ l: String) throws -> Envelope {
            try Envelope(type: EventType.labelUpdated, ts: 0, data: JSONValue.from(["label": l]))
        }
        func task(_ state: String) -> Envelope {
            Envelope(type: EventType.taskUpdated, ts: 0,
                     data: .object(["task_id": .string("t1"), "title": .string("x"), "state": .string(state)]))
        }
        let ends: [(String, (ClientSession) throws -> Void)] = [
            ("done", { $0.handle(task("done")) }),
            ("stopped", { $0.handle(task("stopped")) }),
            ("failed", { $0.handle(task("failed")) }),
            ("listening", { try $0.handle(label("Listening")) }),
            ("the user took over", { try $0.handle(label("Paused")) }),
            ("stop", { $0.userStop() }),
            ("disconnected", { $0.close() }),
        ]
        for (name, end) in ends {
            let overlay = OverlayController()
            let s = ClientSession(config: SessionConfig(), overlay: overlay)
            try s.handle(label("Thinking"))
            #expect(overlay.model.taskRunning, "\(name)")
            try s.handle(label("Working"))
            #expect(overlay.model.taskRunning, "\(name)")
            try end(s)
            #expect(!overlay.model.taskRunning, "\(name) sends the cursor home")
        }
    }
}
