import Foundation

/// What a player's own control says by its name: a button or menu entry named
/// "Pause" means that it is playing now. Read in any app; the words are a
/// language's words for play and pause, never an app's.
public enum PlayerControl: Equatable, Sendable {
    /// It offers to pause: it is playing.
    case pause
    /// It offers to play: it stands still.
    case play
    /// One name for both ("Play/Pause"): it does not say.
    case both

    static let pauseWords: Set<String> = ["pause", "pausar", "pausa", "pausieren", "anhalten", "pauzeren", "pausa", "pauza",
                                          "wstrzymaj", "duraklat", "пауза", "приостановить", "一時停止", "暂停", "暫停", "일시정지", "إيقاف", "रोकें"]
    static let playWords: Set<String> = ["play", "resume", "unpause", "lire", "reproducir", "reproduzir", "wiedergeben", "abspielen",
                                         "riproduci", "afspelen", "odtwórz", "oynat", "воспроизвести", "再生", "播放", "재생", "تشغيل", "चलाएं"]
    static let playing: Set<String> = ["wiedergabe", "lecture"]
    /// What may stand beside the word; anything else names a thing to play
    /// ("Play Slideshow", "Play All", "Play Ed Sheeran").
    static let beside: Set<String> = ["video", "audio", "song", "track", "music", "movie", "clip", "media", "playback", "timeline", "sequence",
                                      "project", "keyboard", "shortcut", "space", "spacebar", "bar", "button", "key", "the", "or", "and"]

    public init?(_ name: String) {
        let words = name.lowercased().split { !($0.isLetter || $0.isNumber) }.map(String.init)
        guard (1...7).contains(words.count) else { return nil }
        let pause = words.contains { Self.pauseWords.contains($0) }
        // "Wiedergabe" alone plays, "Wiedergabe anhalten" pauses.
        let play = words.contains { Self.playWords.contains($0) } || !pause && words.contains { Self.playing.contains($0) }
        guard pause || play, words.allSatisfy({
            Self.pauseWords.contains($0) || Self.playWords.contains($0) || Self.playing.contains($0) || Self.beside.contains($0) || $0.count == 1
        }) else { return nil }
        self = pause && play ? .both : pause ? .pause : .play
    }

    /// The roles a player's button has.
    public static let roles: Set<String> = ["AXButton", "AXCheckBox", "AXMenuButton", "AXRadioButton", "AXImage", "AXLink"]

    /// The one control that says what is going on: one that offers to pause
    /// wins (a list shows "Play" beside every entry); else the only one there is.
    public static func told<T>(_ found: [(PlayerControl, T)]) -> (PlayerControl, T)? {
        if let p = found.first(where: { $0.0 == .pause }) { return p }
        let both = found.filter { $0.0 == .both }, play = found.filter { $0.0 == .play }
        if play.count == 1 { return play[0] }
        return both.count == 1 && play.isEmpty ? both[0] : nil
    }
}
