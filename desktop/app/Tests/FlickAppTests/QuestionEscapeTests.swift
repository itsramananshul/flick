import Foundation
import Testing

@testable import FlickApp
@testable import FlickClient

/// Esc is Flick's only while a question is open. No real hotkey is registered.
@MainActor @Suite struct QuestionEscapeTests {
    final class Token {}
    final class Keys {
        weak var token: Token?
        var registered = 0
        var down: () -> Void = {}
        var up: () -> Void = {}
    }

    func make(longestHold: Double = 30) -> (FlickModel, QuestionEscape, Keys) {
        let m = FlickModel()
        let k = Keys()
        let e = QuestionEscape(model: m, longestHold: longestHold) { down, up in
            let t = Token()
            (k.token, k.down, k.up) = (t, down, up)
            k.registered += 1
            return t
        }
        return (m, e, k)
    }

    @Test func escBelongsToFlickOnlyWhileAQuestionIsOpen() {
        let (m, e, k) = make()
        #expect(k.registered == 0)
        m.requestConfirm(id: "c1", summary: "Press Send", countdown: 10)
        #expect(k.registered == 1 && k.token != nil)
        m.answerConfirm(false)  // a click on Cancel
        #expect(k.token == nil)
        withExtendedLifetime(e) {}
    }

    @Test func escAnswersNoAndIsGivenBackWhenReleased() async throws {
        let (m, e, k) = make()
        var answers: [Bool] = []
        m.onConfirm = { answers.append($1) }
        m.requestConfirm(id: "c1", summary: "Press Send", countdown: 10)
        k.down()
        #expect(m.confirm == nil && answers == [false])
        #expect(k.token != nil, "still held: a repeat must not reach the app in front")
        k.up()
        for _ in 0..<100 where k.token != nil { try await Task.sleep(for: .milliseconds(5)) }
        #expect(k.token == nil)
        withExtendedLifetime(e) {}
    }

    @Test func escIsGivenBackEvenIfItsReleaseIsNeverHeard() async throws {
        let (m, e, k) = make(longestHold: 0.02)
        m.requestConfirm(id: "c1", summary: "Press Send", countdown: 10)
        k.down()
        for _ in 0..<200 where k.token != nil { try await Task.sleep(for: .milliseconds(5)) }
        #expect(k.token == nil)
        withExtendedLifetime(e) {}
    }
}
