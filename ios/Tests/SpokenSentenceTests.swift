import AgentLoop
import StardiveProtocol
import XCTest
@testable import Flick

/// A fake recognizer driven the way `Voice` drives `SpokenSentence`: each word is a partial of
/// the current recognition request, a piece ends once the words stop changing (900 ms, or
/// 1200 ms for fewer than three words) and a fresh request hears the next piece. The joiner's
/// timer fires exactly when it asks to be checked. Times are seconds.
private struct FakeEars {
    var sentence = SpokenSentence()
    private(set) var now: TimeInterval = 0
    /// What the open recognition request has heard so far.
    private var request = ""
    private var lastChange: TimeInterval = 0
    /// What would be acted on, in order, and when.
    private(set) var instructions: [(text: String, at: TimeInterval)] = []
    private(set) var caption = ""

    /// Says `words` one every `wordEvery` seconds from `start`; returns when the last one was said.
    @discardableResult
    mutating func say(_ words: String, at start: TimeInterval, wordEvery: TimeInterval = 0.25) -> TimeInterval {
        var t = start
        for word in words.split(separator: " ") {
            advance(to: t)
            request = request.isEmpty ? String(word) : request + " " + word
            lastChange = t
            caption = sentence.partial(request, at: t)
            t += wordEvery
        }
        return t - wordEvery
    }

    /// A recognizer that only reports finished pieces.
    mutating func final(_ words: String, at t: TimeInterval) {
        advance(to: t)
        if let text = sentence.final(words, at: t) { instructions.append((text, t)) }
    }

    mutating func advance(to t: TimeInterval) {
        while true {
            let pieceEnd = request.isEmpty ? nil : lastChange + (request.split(separator: " ").count < 3 ? 1.2 : 0.9)
            let check = sentence.nextCheckAt
            guard let next = [pieceEnd, check].compactMap({ $0 }).min(), next <= t else { break }
            now = max(now, next)
            if next == pieceEnd {
                let text = request
                request = ""
                if let done = sentence.final(text, at: now) { instructions.append((done, now)) }
            } else if let done = sentence.due(at: now) {
                instructions.append((done, now))
            }
        }
        now = max(now, t)
    }
}

/// The sum the calculator would show for "… type 8 plus 7 plus … plus one"; nil if the
/// numbers after "type" do not alternate with "plus".
private func spokenSum(_ instruction: String) -> Int? {
    let numbers = ["zero": 0, "one": 1, "two": 2, "three": 3, "four": 4, "five": 5, "six": 6, "seven": 7,
                   "eight": 8, "nine": 9, "ten": 10]
    guard let range = instruction.range(of: "type ") else { return nil }
    let tokens = instruction[range.upperBound...].split(whereSeparator: \.isWhitespace).map { $0.lowercased() }
    var sum = 0
    for (i, token) in tokens.enumerated() {
        if i % 2 == 1 {
            guard token == "plus" || token == "+" else { return nil }
        } else {
            guard let n = Int(token) ?? numbers[token] else { return nil }
            sum += n
        }
    }
    return tokens.count % 2 == 1 ? sum : nil
}

final class SpokenSentenceTests: XCTestCase {
    private let pieces = ["open calculator and type 8 plus 7 plus", "6 plus 4 plus", "3 plus 2 plus one"]

    func testArithmeticSaidInPiecesWithPausesIsOneInstruction() {
        // Every pause from 600 to 900 ms between the pieces: always one instruction, never
        // "3 plus 2 plus one" on its own.
        for gapMs in stride(from: 600, through: 900, by: 50) {
            let gap = Double(gapMs) / 1000
            var ears = FakeEars()
            var t = 0.0
            for piece in pieces {
                t = ears.say(piece, at: t) + gap
            }
            let lastWord = t - gap
            ears.advance(to: lastWord + 1.1)
            XCTAssertTrue(ears.instructions.isEmpty, "gap \(gapMs) ms: acted on too soon")
            ears.advance(to: lastWord + 30)
            XCTAssertEqual(ears.instructions.map(\.text),
                           ["open calculator and type 8 plus 7 plus 6 plus 4 plus 3 plus 2 plus one"],
                           "gap \(gapMs) ms")
            XCTAssertEqual(ears.instructions.first.flatMap { spokenSum($0.text) }, 31, "gap \(gapMs) ms")
            XCTAssertEqual(ears.caption, "open calculator and type 8 plus 7 plus 6 plus 4 plus 3 plus 2 plus one",
                           "the caption shows the whole sentence so far")
        }
    }

    func testPausesWithinThePiecesAsWell() {
        // Pauses after "and", after a number and after "plus", 600–900 ms each: every break
        // the recognizer may take is one the sentence survives.
        var ears = FakeEars()
        var t = ears.say("open calculator and", at: 0) + 0.9
        t = ears.say("type 8 plus 7", at: t) + 0.6
        t = ears.say("plus 6 plus 4 plus", at: t) + 0.8
        t = ears.say("3 plus 2", at: t) + 0.7
        t = ears.say("plus one", at: t)
        ears.advance(to: t + 30)
        XCTAssertEqual(ears.instructions.count, 1)
        XCTAssertEqual(ears.instructions.first.flatMap { spokenSum($0.text) }, 31)
    }

    func testFinishedPiecesFromAFinalOnlyRecognizerJoin() {
        var ears = FakeEars()
        ears.final("open calculator and type eight plus seven plus", at: 1.0)
        ears.final("six plus four plus three plus", at: 2.6)
        ears.final("two plus one", at: 4.2)
        ears.advance(to: 20)
        XCTAssertEqual(ears.instructions.map(\.text),
                       ["open calculator and type eight plus seven plus six plus four plus three plus two plus one"])
        XCTAssertEqual(ears.instructions.first.flatMap { spokenSum($0.text) }, 31)
    }

    func testCompleteSentenceWaitsOnlyTheBaseSilence() {
        var ears = FakeEars()
        let last = ears.say("open maps", at: 0)
        ears.advance(to: last + 1.19)
        XCTAssertTrue(ears.instructions.isEmpty)
        ears.advance(to: last + 1.2)
        XCTAssertEqual(ears.instructions.map(\.text), ["open maps"])
    }

    func testWordsThatGoOnWaitLonger() {
        var ears = FakeEars()
        let last = ears.say("open calculator and type 8 plus", at: 0)
        // 1.3 s of quiet: more than the base 1.2 s, but the words end on "plus".
        ears.advance(to: last + 1.3)
        XCTAssertTrue(ears.instructions.isEmpty)
        ears.advance(to: last + 2.2)
        XCTAssertEqual(ears.instructions.map(\.text), ["open calculator and type 8 plus"])
    }

    func testStopIsImmediateAndDropsTheWordsBeforeIt() {
        var ears = FakeEars()
        ears.final("open calculator and type eight plus", at: 1.0)
        ears.final("Stop!", at: 1.6)
        XCTAssertEqual(ears.instructions.map(\.text), ["Stop!"])
        XCTAssertEqual(ears.instructions.first?.at, 1.6)
        XCTAssertFalse(ears.sentence.isHolding)
        ears.advance(to: 60)
        XCTAssertEqual(ears.instructions.count, 1)
    }

    func testLongSentenceIsActedOnAtTheCap() {
        var ears = FakeEars()
        var t = 0.0
        while t < 40 {
            ears.final("8 plus", at: t)
            t += 1.5
        }
        XCTAssertFalse(ears.instructions.isEmpty)
        XCTAssertLessThanOrEqual(ears.instructions[0].at, 30)
    }

    func testWhatTheWordsSay() {
        for words in ["8 plus", "type 8 +", "eight plus seven", "open notes and", "and then", "add 3,", "say 12.",
                      "multiplied by", "type twenty"] {
            XCTAssertTrue(SpokenSentence.goesOn(words), words)
        }
        for words in ["open maps", "what time is it?", "", "stand", "open the thesaurus"] {
            XCTAssertFalse(SpokenSentence.goesOn(words), words)
        }
        for words in ["close Safari", "now open Mail", "hey Flick, open Settings", "Type hello"] {
            XCTAssertTrue(SpokenSentence.isNewInstruction(words), words)
        }
        for words in ["plus 3 plus 2 plus one", "and faster", "the second one", "no, the blue one", "open", "then send it"] {
            XCTAssertFalse(SpokenSentence.isNewInstruction(words), words)
        }
        for words in ["Stop!", "cancel that", "never mind", "Stop Flick."] {
            XCTAssertTrue(SpokenSentence.isStopWord(words), words)
        }
        XCTAssertFalse(SpokenSentence.isStopWord("stop the timer"))
        // The recognizer dropped what came before a pause, or only revised it.
        XCTAssertTrue(SpokenSentence.startsOver(from: "open calculator and type 8 plus 7 plus 6 plus 4", to: "plus 3"))
        XCTAssertTrue(SpokenSentence.startsOver(from: "type eight plus seven", to: "six"))
        XCTAssertFalse(SpokenSentence.startsOver(from: "open calculator and type 8", to: "open calculator and type 8 plus"))
        XCTAssertFalse(SpokenSentence.startsOver(from: "open calculator and type", to: "open calculate"))
        XCTAssertFalse(SpokenSentence.startsOver(from: "hope calc", to: "open calculator"))
        XCTAssertFalse(SpokenSentence.startsOver(from: "", to: "open"))
        XCTAssertTrue(SpokenSentence.isFragment("S."))
        XCTAssertTrue(SpokenSentence.isFragment("uh"))
        XCTAssertFalse(SpokenSentence.isFragment("plus one"))
    }
}

// MARK: - A piece said after the task started

/// Records each instruction the model is asked about. Every reply hangs until cancelled, so
/// the task keeps running.
private actor InstructionLog {
    var instructions: [String] = []
    func add(_ text: String) { instructions.append(text) }
}

private struct HangingModel: ActionModel {
    let name = "Test"
    let log: InstructionLog
    func actions(for request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let log = log
        let instruction = request.instruction
        return AsyncThrowingStream { _ in Task { await log.add(instruction) } }
    }
}

private actor StillPhone: PhoneControl {
    func observe(includeImage: Bool) async throws -> Observation {
        .init(jpeg: nil, width: 390, height: 850, elements: [
            .init(index: 1, kind: "Button", label: "Calculator", x: 10, y: 90, width: 100, height: 44)
        ])
    }
    func perform(_ action: Action, decidedFrom observation: Observation) async throws {}
}

extension SpokenSentenceTests {
    @MainActor
    private func waitFor(_ log: InstructionLog, count: Int) async throws -> [String] {
        for _ in 0..<200 {
            let seen = await log.instructions
            if seen.count >= count { return seen }
            try await Task.sleep(for: .milliseconds(10))
        }
        let seen = await log.instructions
        XCTFail("model asked \(seen.count) times, expected \(count): \(seen)")
        return seen
    }

    @MainActor
    func testPieceAfterTheTaskStartedFoldsIntoIt() async throws {
        let log = InstructionLog()
        let voice = TestVoice()
        let app = Assistant(remote: nil, voice: voice) { _, _, _ in
            AgentLoop(phone: StillPhone(), model: HangingModel(log: log), config: Access.auto.config)
        }
        app.start()
        voice.command("open calculator and type 8 plus 7 plus 6 plus 4")
        _ = try await waitFor(log, count: 1)
        // The rest of the sentence arrives after the task started: it never stops the task
        // and becomes part of its instruction.
        voice.preview("plus 3")
        voice.preview("plus 3 plus 2 plus one")
        XCTAssertTrue(app.working)
        voice.command("plus 3 plus 2 plus one")
        let asked = try await waitFor(log, count: 2)
        XCTAssertEqual(asked.last, "open calculator and type 8 plus 7 plus 6 plus 4\nplus 3 plus 2 plus one")
        XCTAssertEqual(spokenSum(asked.last!.replacingOccurrences(of: "\n", with: " ")), 31)

        // A command of its own replaces the task instead.
        voice.preview("close")
        voice.preview("close Safari")
        voice.command("close Safari")
        let replaced = try await waitFor(log, count: 3)
        XCTAssertEqual(replaced.last, "close Safari")
        app.end()
    }
}
