import Foundation

/// Always listening: keeps a sentence said with natural pauses as one instruction.
///
/// The recognizer's words stop changing at the first short pause, so "open calculator and
/// type 8 plus 7 plus" … "6 plus 4 plus 3" … "plus 2 plus one" arrives in pieces. Each
/// finished piece is held until the user has been quiet for `baseSilence` after their last
/// words, or `continuingSilence` while the words so far end on an operator, "and", "then", a
/// comma or a number. Words heard before then join the same sentence, so a later piece never
/// replaces an earlier one. Stop words are never held, and a stop drops the held words.
///
/// The same rules as the Mac (1.2 s of quiet, 1.0 s more mid-sentence) and Android apps.
/// Time is supplied by the caller (monotonic seconds), so tests drive it without waiting.
struct SpokenSentence {
    var baseSilence: TimeInterval = 1.2
    /// The Mac's 1.2 s plus the brain's 1.0 s hold after "plus", "and", a number …
    var continuingSilence: TimeInterval = 2.2
    /// However the pieces keep coming, what is held is acted on after this.
    var maxSentence: TimeInterval = 30
    /// Words that stop changing mid-piece this long: the recognizer stalled.
    var stalled: TimeInterval = 5
    var isStop: (String) -> Bool = SpokenSentence.isStopWord

    private var parts: [String] = []
    private var startedAt: TimeInterval = 0
    private var lastWordsAt: TimeInterval = 0
    /// The newest partial of a piece still being heard ("" between pieces).
    private var hearing = ""

    var isHolding: Bool { !parts.isEmpty }
    /// The held pieces and the one being heard, for the caption.
    var text: String { Self.joined(parts + [hearing]) }

    /// The words so far of the piece being heard. Returns the whole sentence so far.
    @discardableResult
    mutating func partial(_ words: String, at now: TimeInterval) -> String {
        let heard = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !heard.isEmpty else { return Self.joined(parts) }
        if parts.isEmpty && hearing.isEmpty { startedAt = now }
        if heard != hearing {
            hearing = heard
            lastWordsAt = now
        }
        return Self.joined(parts + [heard])
    }

    /// A piece is finished. Returns the text to act on now, or nil while the sentence may go on.
    mutating func final(_ words: String, at now: TimeInterval) -> String? {
        let heard = words.trimmingCharacters(in: .whitespacesAndNewlines)
        let hadPartial = !hearing.isEmpty
        hearing = ""
        if !heard.isEmpty && isStop(heard) {
            clear()
            return heard
        }
        if heard.isEmpty { return nil }
        if parts.isEmpty && !hadPartial { startedAt = now }
        if !hadPartial { lastWordsAt = now }
        parts.append(heard)
        return nil
    }

    /// When to call `due(at:)` next; nil when nothing is held.
    var nextCheckAt: TimeInterval? {
        guard !parts.isEmpty else { return nil }
        let cap = startedAt + maxSentence
        if !hearing.isEmpty { return min(cap, lastWordsAt + stalled) }
        let quiet = Self.goesOn(Self.joined(parts)) ? continuingSilence : baseSilence
        return min(cap, lastWordsAt + quiet)
    }

    /// The whole sentence once the user is done; nil while it may go on.
    mutating func due(at now: TimeInterval) -> String? {
        guard let at = nextCheckAt, now >= at else { return nil }
        return take()
    }

    /// What is held, now.
    mutating func take() -> String {
        let sentence = Self.joined(parts)
        clear()
        return sentence
    }

    mutating func clear() {
        parts.removeAll()
        hearing = ""
    }

    private static func joined(_ pieces: [String]) -> String {
        pieces.filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.joined(separator: " ")
    }
}

// MARK: - What the words say

extension SpokenSentence {
    private static let numberWords = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
        "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
        "hundred", "thousand", "million", "billion", "point",
    ]
    private static let goesOnPattern = try! NSRegularExpression(
        pattern: "(?:[+\\-−–×*/÷,]|\\d|\\b(?:plus|minus|times|multiplied by|divided by|and|then|"
            + numberWords.joined(separator: "|") + "))$",
        options: [.caseInsensitive])

    /// True when `words` end on an operator, "and", "then", a comma or a number: the user is
    /// most likely pausing inside a sentence, not done.
    static func goesOn(_ words: String) -> Bool {
        let trimmed = words.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: ".!?… "))
        guard !trimmed.isEmpty else { return false }
        let range = NSRange(trimmed.startIndex..., in: trimmed)
        return goesOnPattern.firstMatch(in: trimmed, range: range) != nil
    }

    /// The recognizer started over: after a pause, some recognizers report only the words since
    /// the pause in place of the whole transcript. `next` then is much shorter than `previous`
    /// and does not begin the same way, so `previous` is a finished piece, not a revision of it.
    static func startsOver(from previous: String, to next: String) -> Bool {
        let before = normalized(previous).split(separator: " ")
        let after = normalized(next).split(separator: " ")
        guard before.count >= 2, !after.isEmpty, after.count * 2 <= before.count else { return false }
        return after.first != before.first
    }

    /// Lower case, punctuation (other than ' and -) as spaces, single spaces.
    static func normalized(_ text: String) -> String {
        let folded = text.replacingOccurrences(of: "’", with: "'").lowercased()
            .folding(options: .diacriticInsensitive, locale: nil)
        let spaced = String(folded.map { $0.isPunctuation && $0 != "'" && $0 != "-" ? " " : $0 })
        return spaced.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            .trimmingCharacters(in: CharacterSet(charactersIn: " '-"))
    }

    private static let stopWords: Set<String> = [
        "stop", "stop it", "stop now", "stop that", "stop stop", "cancel", "cancel that", "cancel it",
        "abort", "halt", "never mind", "nevermind", "stop flick", "flick stop", "please stop", "stop please",
    ]

    /// The whole piece is a stop word ("Stop!", "cancel that"): never held.
    static func isStopWord(_ text: String) -> Bool { stopWords.contains(normalized(text)) }

    private static let fillerSounds: Set<String> = ["uh", "um", "hm", "hmm", "er", "ah", "oh", "mm", "huh"]

    /// A lone letter or a filler sound ("S.", "uh"): never an instruction.
    static func isFragment(_ text: String) -> Bool {
        let s = normalized(text)
        return s.replacingOccurrences(of: " ", with: "").count <= 1 || fillerSounds.contains(s)
    }

    private static let commandVerbs = Set((
        "open close quit exit launch start go search find google play pause resume show hide "
            + "type write send reply forward click press select scroll switch create make delete remove call "
            + "read tell turn set put take copy paste save download upload check log sign buy order book "
            + "navigate visit watch compose email text message mute unmute minimize maximize zoom shut lock"
    ).split(separator: " ").map(String.init))
    private static let leadFiller: Set<String> = [
        "hey", "hi", "ok", "okay", "now", "please", "flick", "so", "alright", "right", "actually", "instead",
    ]
    private static let additive = try! NSRegularExpression(
        pattern: "^(?:and|also|then|too|plus|but|after that|or|no|not|don't|dont)\\b")

    /// Said while a task runs: a command of its own ("close Safari", "now open Mail") replaces
    /// that task. Additions, corrections and anything not verb-led ("plus 3 plus 2", "and
    /// faster", "the second one") are folded into it.
    static func isNewInstruction(_ text: String) -> Bool {
        let s = normalized(text)
        if additive.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) != nil { return false }
        let words = s.split(separator: " ").map(String.init).drop { leadFiller.contains($0) }
        // "open" or "close" alone is too little to replace a task.
        guard words.count >= 2, let verb = words.first else { return false }
        return commandVerbs.contains(verb)
    }
}
