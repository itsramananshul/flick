import Foundation
import Testing
@testable import FlickCore

@Suite struct SafetyTests {
    @Test func sessionClockPlacesHostTimesOnItsOwnClock() throws {
        // ScreenCaptureKit's displayTime is in host ticks; the brain compares
        // it with a command's `at`, which is this clock.
        let start = DispatchTime.now().uptimeNanoseconds
        let clock = SessionClock(startNanos: start)
        #expect(clock.at(uptimeNanos: start + 1_500_000_000) == 1.5)
        #expect(clock.at(uptimeNanos: start - 1) == nil)
        let before = clock.now()
        let captured = try #require(clock.at(hostTicks: mach_absolute_time()))
        let after = clock.now()
        #expect(captured >= before - 0.001 && captured <= after + 0.001)
    }

    @Test func escapeTwiceWithinOneSecond() {
        var k = KillSwitch()
        let first = k.onEscape(at: 1.0)
        let second = k.onEscape(at: 1.8)
        #expect(!first)
        #expect(second)
        #expect(k.stopped)
        var k2 = KillSwitch()
        let a = k2.onEscape(at: 1.0)
        let b = k2.onEscape(at: 2.5)
        #expect(!a && !b)
        #expect(!k2.stopped)
    }

    /// Feed a sequence of inputs, return the decisions.
    func run(_ a: inout InputArbiter, _ events: [(ObservedInput, Bool)]) -> [InputArbiter.Decision] {
        events.map { a.observe($0.0, agentBusy: $0.1) }
    }

    @Test func arbiterIgnoresOwnTaggedEvents() {
        var a = InputArbiter()
        let d = run(&a, [(ObservedInput(kind: .mouseDown, userData: Flick.eventTag, time: 1), true)])
        #expect(d == [.ignore])
        #expect(a.lastUserInput == nil)
    }

    @Test func arbiterInterruptsOnUserInputOnlyWhenBusy() {
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .keyDown, keyCode: 0, time: 1), false),
            (ObservedInput(kind: .keyDown, keyCode: 0, time: 2), true),
            (ObservedInput(kind: .mouseDown, time: 3), true),
            (ObservedInput(kind: .scroll, time: 4), true),
            (ObservedInput(kind: .keyUp, keyCode: 0, time: 5), true),
        ])
        #expect(d == [.ignore, .interrupt, .interrupt, .interrupt, .ignore])
        #expect(a.idleFor(now: 6) == 1)
    }

    // Karabiner-Elements posts untagged flagsChanged events that repeat the
    // current modifier state when the frontmost app changes (#371).
    @Test func flagsChangedWithoutAStateChangeDoesNotInterrupt() {
        let shift: UInt64 = 0x20000
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .flagsChanged, time: 1, flags: 0), true),
            (ObservedInput(kind: .flagsChanged, time: 1.1, flags: 0), true),
            (ObservedInput(kind: .flagsChanged, time: 2, flags: shift), false),
            (ObservedInput(kind: .flagsChanged, time: 3, flags: shift), true),
        ])
        #expect(d == [.ignore, .ignore, .ignore, .ignore])
        #expect(a.idleFor(now: 3) == 1)
        // A real key still takes over after the noise.
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 0, time: 4), agentBusy: true) == .interrupt)
    }

    /// Modifier keys alone never take over. Live: letting go of the talk
    /// shortcut (⌃⌘) while "open Safari" went out stopped it, and it had to
    /// be said twice.
    @Test func modifiersAloneNeverTakeOver() {
        let shift: UInt64 = 0x20000, command: UInt64 = 0x100000, control: UInt64 = 0x40000
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .flagsChanged, time: 1, flags: control | command), true),  // the talk keys
            (ObservedInput(kind: .flagsChanged, time: 2, flags: 0), true),                  // let go
            (ObservedInput(kind: .flagsChanged, time: 3, flags: shift), true),
            (ObservedInput(kind: .flagsChanged, time: 4), true),                            // state unknown
        ])
        #expect(d == [.ignore, .ignore, .ignore, .ignore])
        #expect(a.idleFor(now: 4) == 0)  // still the user's activity
        // A real key still takes over.
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 0, time: 5), agentBusy: true) == .interrupt)
    }

    @Test func ownTaggedModifierEventsDoNotMoveTheKnownState() {
        let command: UInt64 = 0x100000
        var a = InputArbiter()
        #expect(a.observe(ObservedInput(kind: .flagsChanged, userData: Flick.eventTag, time: 1, flags: command), agentBusy: true) == .ignore)
        #expect(a.lastFlags == 0)
    }

    @Test func flicksOwnShortcutKeysNeverTakeOver() {
        let control: UInt64 = 0x40000
        var a = InputArbiter()
        a.ownShortcuts = [Shortcut(keyCode: 9, modifiers: [.control]), Shortcut(keyCode: 11, modifiers: [.control])]
        // ⌃V (the talk shortcut) down and up: talking to Flick.
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 9, time: 1, flags: control), agentBusy: true) == .ignore)
        #expect(a.observe(ObservedInput(kind: .keyUp, keyCode: 9, time: 1.2, flags: control), agentBusy: true) == .ignore)
        // V alone is typing, and takes over.
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 9, time: 2, flags: 0), agentBusy: true) == .interrupt)
    }

    @Test func whileTheUserSpeaksOnlyThePointerMovingDoesNotTakeOver() {
        var a = InputArbiter()
        a.speaking(true, at: 1)
        for i in 0..<6 {
            let move = ObservedInput(kind: .mouseMove, time: 2 + Double(i) * 0.02, x: Double(i) * 40, y: 0)
            #expect(a.observe(move, agentBusy: true) == .ignore)
        }
        // The microphone also hears a video: keys, clicks and scrolling still take over.
        #expect(a.observe(ObservedInput(kind: .mouseDown, time: 2.5), agentBusy: true) == .interrupt)
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: 0, time: 3), agentBusy: true) == .interrupt)
        #expect(a.observe(ObservedInput(kind: .scroll, time: 3.5), agentBusy: true) == .interrupt)
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 3.8), agentBusy: true) == .interrupt)
        a.speaking(false, at: 4)
        for i in 0..<6 {
            let move = ObservedInput(kind: .mouseMove, time: 4.1 + Double(i) * 0.02, x: Double(i) * 40, y: 0)
            #expect(a.observe(move, agentBusy: true) == .ignore)
        }
        var moved = InputArbiter.Decision.ignore
        for i in 0..<6 {
            let move = ObservedInput(kind: .mouseMove, time: 4.6 + Double(i) * 0.02, x: Double(i) * 40, y: 0)
            if a.observe(move, agentBusy: true) == .interrupt { moved = .interrupt }
        }
        #expect(moved == .interrupt)
        // Esc twice always stops everything, even mid-sentence.
        a.speaking(true, at: 5)
        _ = a.observe(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 5.1), agentBusy: true)
        #expect(a.observe(ObservedInput(kind: .keyDown, keyCode: Keys.escapeKeyCode, time: 5.3), agentBusy: true) == .killAll)
    }

    @Test func smallMouseJitterDoesNotInterrupt() {
        var a = InputArbiter()
        let d = run(&a, [
            (ObservedInput(kind: .mouseMove, time: 1.0), true),
            (ObservedInput(kind: .mouseMove, time: 1.5), true),
            (ObservedInput(kind: .mouseMove, time: 1.55), true),
            (ObservedInput(kind: .mouseMove, time: 1.6), true),
        ])
        #expect(d == [.ignore, .ignore, .ignore, .interrupt])
    }

    @Test func escapeTwiceKillsEvenWhenIdle() {
        var a = InputArbiter()
        let esc = Keys.escapeKeyCode
        let d = run(&a, [
            (ObservedInput(kind: .keyDown, keyCode: esc, time: 1.0), false),
            (ObservedInput(kind: .keyDown, keyCode: esc, time: 1.4), false),
        ])
        #expect(d == [.ignore, .killAll])
    }

    @Test func staleTargets() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: nil)
        h.record(seq: 2, ts: 1.0, changedRect: [0, 0, 100, 100])
        // young command: never stale
        #expect(!h.isStale(seq: 1, now: 1.0))
        // old, and the screen changed since: stale
        #expect(h.isStale(seq: 1, now: 2.0))
        // old, but the change is far from the target: still fresh
        #expect(!h.isStale(seq: 1, now: 2.0, point: (900, 700)))
        #expect(h.isStale(seq: 1, now: 2.0, point: (120, 120)))
        // newest frame, nothing changed since
        #expect(!h.isStale(seq: 2, now: 9.0))
        // unknown seq or none: keep
        #expect(!h.isStale(seq: 99, now: 9.0))
        #expect(!h.isStale(seq: nil, now: 9.0))
    }

    /// A turn scrolls twice at one spot: the first scroll changed the spot,
    /// and that is what the second expects. A change there before the turn
    /// first acted on it still makes the second line stale, and a line at
    /// another spot gets no pass from the first.
    @Test func aSecondLineOnTheSpotOfTheTurnsOwnFirstLineIsNotStale() {
        var h = FrameHistory(staleMs: 1500)
        var spots = TurnSpots()
        h.record(seq: 1, ts: 0.0, changedRect: [0, 0, 1280, 800], grid: grid(), width: 1280, height: 800)
        h.record(seq: 2, ts: 0.5, changedRect: [], width: 1280, height: 800)  // nothing changed while the model thought
        // The turn's first line (written against frame 1) scrolls at 680,660 at t = 3.0 ...
        #expect(!h.isStale(seq: 1, now: 3.0, point: (680, 660)))
        spots.record(seq: 1, point: (680, 660), at: 3.0)
        // ... and the page under it moves.
        h.record(seq: 3, ts: 3.1, changedRect: [0, 0, 1280, 800], grid: grid([(0, 0, 1280, 800)]), width: 1280, height: 800)
        let at = spots.firstActed(seq: 1, near: (680, 660))
        #expect(at == 3.0)
        // Without the pass the second scroll was refused; with it, it runs.
        #expect(h.isStale(seq: 1, now: 3.4, point: (680, 660)))
        #expect(!h.isStale(seq: 1, now: 3.4, point: (680, 660), before: at))
        // Close by counts as the same spot; elsewhere, or another turn, does not.
        #expect(spots.firstActed(seq: 1, near: (700, 640)) == 3.0)
        #expect(spots.firstActed(seq: 1, near: (200, 200)) == nil)
        #expect(spots.firstActed(seq: 2, near: (680, 660)) == nil)
        #expect(spots.firstActed(seq: nil, near: (680, 660)) == nil)

        // The spot changed before the turn acted there (a dialog moved in):
        // still stale, even after the turn's own line.
        var g = FrameHistory(staleMs: 1500)
        g.record(seq: 1, ts: 0.0, changedRect: [0, 0, 1280, 800], grid: grid(), width: 1280, height: 800)
        g.record(seq: 2, ts: 1.0, changedRect: [0, 0, 1280, 800], grid: grid([(500, 500, 400, 300)]), width: 1280, height: 800)
        g.record(seq: 3, ts: 3.1, changedRect: [0, 0, 1280, 800], grid: grid([(0, 0, 1280, 800)]), width: 1280, height: 800)
        #expect(g.isStale(seq: 1, now: 3.4, point: (680, 660), before: 3.0))
    }

    @Test func turnSpotsKeepTheNewest() {
        var spots = TurnSpots(capacity: 2)
        spots.record(seq: 1, point: (10, 10), at: 1)
        spots.record(seq: 2, point: (10, 10), at: 2)
        spots.record(seq: 3, point: (10, 10), at: 3)
        #expect(spots.spots.map(\.seq) == [2, 3])
        #expect(spots.firstActed(seq: 1, near: (10, 10)) == nil)
    }

    @Test func heartbeatsNeverMakeACommandStale() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: [0, 0, 872, 576])
        h.record(seq: 2, ts: 1.0, changedRect: [])  // heartbeat: same picture
        h.record(seq: 3, ts: 2.0, changedRect: [])
        #expect(!h.isStale(seq: 1, now: 3.0, point: (100, 100)))
        h.record(seq: 4, ts: 2.5, changedRect: nil)  // unknown region still counts
        #expect(h.isStale(seq: 1, now: 3.0, point: (100, 100)))
    }

    /// A 1280 x 800 frame's grid with the points inside `rect` (frame pixels) set to `value`.
    func grid(_ rects: [(Int, Int, Int, Int)] = [], value: UInt8 = 200) -> [UInt8] {
        var g = [UInt8](repeating: 20, count: 256 * 160)
        for (x, y, w, h) in rects {
            for r in (y * 160 / 800)..<((y + h) * 160 / 800) {
                for c in (x * 256 / 1280)..<((x + w) * 256 / 1280) { g[r * 256 + c] = value }
            }
        }
        return g
    }

    @Test func aCaretOrSpinnerNearTheTargetDoesNotMakeItStale() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: [0, 0, 1280, 800], grid: grid(), width: 1280, height: 800)
        // A caret beside the button and a spinner across the screen: the
        // changed rect spans the target, but only a few points near it moved.
        h.record(seq: 2, ts: 1.0, changedRect: [600, 5, 400, 700],
                 grid: grid([(610, 690, 4, 20), (980, 5, 20, 20)]), width: 1280, height: 800)
        #expect(!h.isStale(seq: 1, now: 3.0, point: (620, 700)))
    }

    @Test func aRealChangeUnderTheTargetIsStillStale() {
        var h = FrameHistory(staleMs: 1500)
        h.record(seq: 1, ts: 0.0, changedRect: [0, 0, 1280, 800], grid: grid(), width: 1280, height: 800)
        // The page scrolled or a dialog moved: most of the area changed.
        h.record(seq: 2, ts: 1.0, changedRect: [0, 0, 1280, 800],
                 grid: grid([(500, 600, 300, 200)]), width: 1280, height: 800)
        #expect(h.isStale(seq: 1, now: 3.0, point: (620, 700)))
        // A heartbeat keeps the changed grid: still stale against frame 1.
        h.record(seq: 3, ts: 2.0, changedRect: [])
        #expect(h.isStale(seq: 1, now: 3.0, point: (620, 700)))
        // Frames of another size: back to the changed rects.
        h.record(seq: 4, ts: 2.5, changedRect: [0, 0, 10, 10], grid: grid(), width: 640, height: 400)
        #expect(h.isStale(seq: 1, now: 3.0, point: (620, 700)))
    }
}
