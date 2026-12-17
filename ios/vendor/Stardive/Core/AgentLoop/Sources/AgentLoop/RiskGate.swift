// Modified for Flick: include sign-out, submit keys, destructive Return and multiline typing.
import StardiveProtocol

/// The deterministic check, outside the model, for actions that send, post, pay, buy or delete.
/// The loop runs a cancellable countdown before any action this gate flags, whether or not the
/// model asked for one with `confirm`.
///
/// Taps are judged by every listed element under the point touched (the centre of the element
/// for `tap`), because a tap on the price text inside a "Pay" button presses the button. An
/// element's label and identifier are split into words, so "sendButton" and "Place Order" match
/// and "Posts" or "Payments" do not. The gate ignores ordinary keys (the keyboard's and
/// Calculator's "Delete" erase a character) but checks submit keys. It also ignores
/// text fields (tapping "Reply" or "Message" only focuses it) and switches. A label longer than
/// `longestControlName` words is content, such as a mail preview that happens to say "confirm",
/// and only its identifier is checked.
///
/// `enter` has no target element, and whether Return sends depends on the app. It is flagged
/// when the observed screen looks like a place where Return commits something: a control named
/// for sending or paying is visible (including a keyboard Return key that reads "Send"), or a
/// text field is named like a message box ("Message", "iMessage", "Reply", "Add a comment").
/// A text field's label is read whatever its length, because a phone client may append the
/// field's contents to its name ("Message (the draft so far)").
/// A search field on a screen with none of those is not flagged, so ordinary searches run
/// without a countdown. Where Return only adds a line (iMessage) the countdown is a false alarm
/// that costs three seconds; that is the side this gate errs on.
enum RiskGate {
    /// What is about to happen, when `action` needs a countdown; nil when it does not.
    static func risk(of action: Action, in observation: Observation) -> String? {
        // Without a tree the screenshot cannot tell this gate what a tap
        // or Return will commit. Keep Auto cancellable in vision-only turns.
        if observation.jpeg != nil && observation.elements.isEmpty {
            switch action {
            case .tapPoint: return "Tap without a control label"
            case .enter: return "Press Return without a control label"
            default: break
            }
        }
        switch action {
        case .tap, .tapPoint:
            guard let target = observation.target(of: action), !isNeverRisky(target),
                  let point = observation.point(of: action),
                  let risky = observation.elements(atX: point.x, y: point.y).first(where: { element in
                      !isNeverRisky(element)
                          && names(of: element).contains { mentions($0, committing) || mentions($0, deleting) }
                  })
            else { return nil }
            return "Tap \(risky.label.isEmpty ? risky.identifier : risky.label)"
        case .type(let text) where text.contains(where: { $0.isNewline }):
            return "Type multiple lines"
        case .enter:
            return commitsOnReturn(observation) ? "Send with the Return key" : nil
        default:
            return nil
        }
    }

    static let longestControlName = 6

    /// Words and phrases that name sending, posting, paying or buying.
    private static let committing: [[String]] = [
        ["send"], ["resend"], ["post"], ["repost"], ["reply"], ["tweet"], ["retweet"], ["publish"], ["submit"],
        ["pay"], ["buy"], ["purchase"], ["subscribe"], ["donate"], ["checkout"], ["transfer"], ["confirm"],
        ["sign", "out"], ["log", "out"], ["logout"], ["signout"], ["place", "order"], ["order", "now"], ["complete", "order"],
    ]

    /// Words that name destroying something.
    private static let deleting: [[String]] = [["delete"], ["remove"], ["erase"], ["trash"]]

    /// Words in a text field's name that mark it as a message or comment box.
    private static let messaging: [[String]] = [
        ["message"], ["imessage"], ["reply"], ["comment"], ["chat"], ["send"], ["post"], ["tweet"],
    ]

    private static func isNeverRisky(_ element: ScreenElement) -> Bool {
        (element.isKey && !names(of: element).contains { mentions($0, committing) }) || element.isTextInput || element.isToggle
    }

    private static func commitsOnReturn(_ observation: Observation) -> Bool {
        let searching = observation.elements.contains { $0.kind == "SearchField" }
        return observation.elements.contains { element in
            if element.isKey && isNeverRisky(element) { return false }
            let vocabulary = element.isTextInput ? messaging : (searching ? committing : committing + deleting)
            return !element.isToggle && names(of: element).contains { mentions($0, vocabulary) }
        }
    }

    /// The word lists that name an element: its label, unless that is long enough to be
    /// content and the element is not a text field, and its identifier.
    private static func names(of element: ScreenElement) -> [[String]] {
        let label = words(in: element.label)
        let labelIsAName = label.count <= longestControlName || element.isTextInput
        return [labelIsAName ? label : [], words(in: element.identifier)]
    }

    /// Whether `words` contains one of `phrases` as consecutive whole words.
    private static func mentions(_ words: [String], _ phrases: [[String]]) -> Bool {
        phrases.contains { phrase in
            guard words.count >= phrase.count else { return false }
            return (0...(words.count - phrase.count)).contains { Array(words[$0..<($0 + phrase.count)]) == phrase }
        }
    }

    /// Lower-case words of a label or identifier, split at punctuation, spaces and camel-case
    /// humps: "sendButton" gives ["send", "button"].
    static func words(in text: String) -> [String] {
        var words: [String] = []
        var current = ""
        var previousWasLowercase = false
        for character in text {
            let isWordCharacter = character.isLetter || character.isNumber
            if !current.isEmpty, !isWordCharacter || (character.isUppercase && previousWasLowercase) {
                words.append(current)
                current = ""
            }
            if isWordCharacter { current += character.lowercased() }
            previousWasLowercase = character.isLowercase
        }
        if !current.isEmpty { words.append(current) }
        return words
    }
}
