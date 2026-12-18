import Foundation
import Testing
@testable import FlickCore

/// Pointer tolerance (Settings > Safety): drift just below and just above
/// each tolerance, Standard equal to the rule before the setting existed,
/// and Background always on Standard.
@Suite struct PointerToleranceTests {
    /// `n` motion events spread evenly over `span` seconds, travelling `travel`
    /// points to the right in a straight line. Returns the last decision.
    func drift(_ a: inout InputArbiter, events n: Int, span: Double, travel: Double, start: Double = 10) -> InputArbiter.Decision {
        var last = InputArbiter.Decision.ignore
        for i in 0..<n {
            let k = n > 1 ? Double(i) / Double(n - 1) : 0
            last = a.observe(ObservedInput(kind: .mouseMove, time: start + span * k, x: 500 + travel * k, y: 300), agentBusy: true)
        }
        return last
    }

    func arbiter(_ t: PointerTolerance) -> InputArbiter { InputArbiter(tolerance: t) }

    @Test func restingHandDoesNotTravelWithPostedPointer() {
        for tolerance in [PointerTolerance.standard, .assistive] {
            var a = arbiter(tolerance)
            #expect(a.observe(.init(kind: .mouseMove, time: 0, x: 10, y: 10), agentBusy: true) == .ignore)
            #expect(a.observe(.init(kind: .mouseMove, time: 0.01, x: 11, y: 10), agentBusy: true) == .ignore)
            for (i, kind) in [ObservedInput.Kind.mouseMove, .mouseDrag, .mouseUp].enumerated() {
                let event = ObservedInput(kind: kind, userData: Flick.eventTag, time: 0.02 + Double(i) * 0.01,
                                          x: 300 + Double(i) * 100, y: 400)
                #expect(a.observe(event, agentBusy: true) == .ignore)
            }
            #expect(a.lastUserInput == 0.01)
            #expect(a.observe(.init(kind: .mouseMove, time: 0.05, x: 501, y: 401), agentBusy: true) == .ignore)
            // Count travel on both sides of the glide. Resetting the history would lose this takeover.
            #expect(a.observe(.init(kind: .mouseMove, time: 0.06, x: 499 + a.minTravel, y: 400), agentBusy: true) == .interrupt)
        }
    }

    @Test func standardIsTheDefault() {
        let fresh = InputArbiter()
        let standard = arbiter(.standard)
        #expect(fresh.moveThreshold == 3 && fresh.moveWindow == 0.25 && fresh.minTravel == 6)
        #expect(standard.moveThreshold == fresh.moveThreshold && standard.moveWindow == fresh.moveWindow
                && standard.minTravel == fresh.minTravel)
        #expect(PointerTolerance(rawValue: "standard") == .standard)
    }

    /// A resting hand's jitter (a few points) never stops a task; a real move does.
    @Test func standardNeedsThreeEventsThatTravelAFewPoints() {
        var a = arbiter(.standard)
        #expect(drift(&a, events: 2, span: 0.2, travel: 500) == .ignore)
        a = arbiter(.standard)
        #expect(drift(&a, events: 3, span: 0.2, travel: 3) == .ignore)
        a = arbiter(.standard)
        #expect(drift(&a, events: 3, span: 0.2, travel: 8) == .interrupt)
        // The window: 3 events over 0.26 s are not 3 inside 0.25 s.
        a = arbiter(.standard)
        #expect(drift(&a, events: 3, span: 0.26, travel: 100) == .ignore)
        a = arbiter(.standard)
        #expect(drift(&a, events: 3, span: 0.24, travel: 100) == .interrupt)
    }

    @Test func sensitiveStopsOnTwoEvents() {
        var a = arbiter(.sensitive)
        #expect(drift(&a, events: 1, span: 0, travel: 0) == .ignore)
        a = arbiter(.sensitive)
        #expect(drift(&a, events: 2, span: 0.2, travel: 0) == .interrupt)
        a = arbiter(.sensitive)
        #expect(drift(&a, events: 2, span: 0.26, travel: 50) == .ignore)
    }

    @Test func assistiveIgnoresDriftBelow48Points() {
        // Just below: 47.9 points in 0.45 s, many events (a gamepad drifting).
        var a = arbiter(.assistive)
        #expect(drift(&a, events: 20, span: 0.45, travel: 47.9) == .ignore)
        // Just above: 48.1 points.
        a = arbiter(.assistive)
        #expect(drift(&a, events: 20, span: 0.45, travel: 48.1) == .interrupt)
        // Diagonal travel counts in a straight line: 30 x 40 = 50 points.
        a = arbiter(.assistive)
        var d = InputArbiter.Decision.ignore
        for i in 0..<3 { d = a.observe(.init(kind: .mouseMove, time: 1 + 0.1 * Double(i), x: 15 * Double(i), y: 20 * Double(i)), agentBusy: true) }
        #expect(d == .interrupt)
        // Jitter in place, however long, never stops a task.
        a = arbiter(.assistive)
        var decisions: [InputArbiter.Decision] = []
        for i in 0..<200 {
            let wobble = Double(i % 2 == 0 ? 10 : -10)  // a 28-point wobble, all day
            decisions.append(a.observe(.init(kind: .mouseMove, time: Double(i) * 0.02, x: 400 + wobble, y: 300 - wobble), agentBusy: true))
        }
        #expect(!decisions.contains(.interrupt))
        // Slow drift that never covers 48 points inside 0.5 s never stops it either.
        a = arbiter(.assistive)
        decisions = []
        for i in 0..<300 {  // 90 points a second for 3 seconds
            decisions.append(a.observe(.init(kind: .mouseMove, time: Double(i) * 0.01, x: Double(i) * 0.9, y: 0), agentBusy: true))
        }
        #expect(!decisions.contains(.interrupt))
        // Below the event count, even a big jump does not count as a takeover.
        a = arbiter(.assistive)
        #expect(drift(&a, events: 2, span: 0.1, travel: 400) == .ignore)
    }

    @Test func onlyMotionChangesClicksKeysAndEscStillStop() {
        for t in PointerTolerance.allCases {
            var a = arbiter(t)
            #expect(a.observe(.init(kind: .mouseDown, time: 1, x: 0, y: 0), agentBusy: true) == .interrupt)
            #expect(a.observe(.init(kind: .keyDown, keyCode: 0, time: 2), agentBusy: true) == .interrupt)
            #expect(a.observe(.init(kind: .scroll, time: 3, x: 0, y: 0), agentBusy: true) == .interrupt)
            #expect(a.observe(.init(kind: .mouseDrag, time: 4, x: 0, y: 0), agentBusy: true) == .interrupt)
            let esc = Keys.escapeKeyCode
            _ = a.observe(.init(kind: .keyDown, keyCode: esc, time: 5), agentBusy: false)
            #expect(a.observe(.init(kind: .keyDown, keyCode: esc, time: 5.5), agentBusy: false) == .killAll)
            // Idle: nothing interrupts.
            var idle = arbiter(t)
            #expect(drift(&idle, events: 10, span: 0.1, travel: 300) == .interrupt)
            idle = arbiter(t)
            var d = InputArbiter.Decision.ignore
            for i in 0..<10 { d = idle.observe(.init(kind: .mouseMove, time: Double(i) * 0.01, x: Double(i) * 40, y: 0), agentBusy: false) }
            #expect(d == .ignore)
        }
    }

    @Test func everyModeUsesTheChosenTolerance() {
        for t in PointerTolerance.allCases {
            #expect(t.effective(for: .drive) == t)
            #expect(t.effective(for: .dryRun) == t)
        }
    }
}
