import Foundation
import Testing
@testable import FlickCore

/// Drive moves like a hand: a glide of a few hops to a click, and a long
/// scroll as a run of pixel wheel events.
struct DriveGlideTests {
    @Test func aClickGlidesInHopsOfAboutAHundredAndFiftyMs() {
        let click = [OSEvent(.mouseMove, x: 300, y: 200), OSEvent(.mouseDown, x: 300, y: 200), OSEvent(.mouseUp, x: 300, y: 200)]
        let out = EventPlanner.driven(click, from: (x: 100, y: 100))
        let moves = out.filter { $0.kind == .mouseMove }
        #expect(moves.count == 3 && moves.last == click[0])
        // Each hop is closer to the target than the last.
        let d = moves.map { hypot($0.x! - 300, $0.y! - 200) }
        #expect(d[0] > d[1] && d[1] > d[2] && d[2] == 0)
        let ms = out.filter { $0.kind == .sleep }.map(\.ms).reduce(0, +)
        #expect(ms >= 100 && ms <= 180)
        // The click itself is unchanged and comes last.
        #expect(Array(out.suffix(2)) == Array(click.suffix(2)))
    }

    @Test func noGlideWhenThePointerIsAlreadyThereOrUnknown() {
        let click = [OSEvent(.mouseMove, x: 300, y: 200), OSEvent(.mouseDown, x: 300, y: 200), OSEvent(.mouseUp, x: 300, y: 200)]
        #expect(EventPlanner.driven(click, from: (x: 302, y: 199)) == click)
        #expect(EventPlanner.driven(click, from: nil) == click)
        let keys = [OSEvent(.keyDown, key: "a"), OSEvent(.keyUp, key: "a"), OSEvent(.unicode, text: "hello")]
        #expect(EventPlanner.driven(keys, from: (x: 0, y: 0)) == keys)
    }

    @Test func aLongScrollGoesOutAsARunOfPixelEvents() {
        let scroll = [OSEvent(.mouseMove, x: 50, y: 50), OSEvent(.scroll, x: 50, y: 50, dy: -650)]
        let out = EventPlanner.driven(scroll, from: (x: 50, y: 50))
        let wheels = out.filter { $0.kind == .scroll }
        #expect(wheels.count == 4)
        #expect(wheels.map(\.dy).reduce(0, +) == -650)
        #expect(wheels.allSatisfy { abs($0.dy) <= EventPlanner.scrollStepPoints && $0.x == 50 })
        // A short scroll stays one event.
        let short = [OSEvent(.scroll, x: 50, y: 50, dx: 120, dy: 0)]
        #expect(EventPlanner.driven(short, from: nil) == short)
    }
}
