import Foundation

/// Companion settings: shortcuts, microphone, memory. Stored as one JSON
/// value in UserDefaults so a new field never breaks older saved settings.
/// Launch at login is not stored here: SMAppService is the source of truth.
public struct CompanionSettings: Codable, Equatable, Sendable {
    /// The microphone's shortcut: press once to turn it on, again to turn it
    /// off (default ⌃⌘). The one mode there is: a saved "pushToTalk" from
    /// before 0.2.6 is not read, and loads as this.
    public var start = Shortcut.defaultStart
    /// The hold-to-talk shortcut of versions before 0.2.6. Not registered
    /// any more, so its keys go to the app in front again; kept in the saved
    /// settings so an older version finds it.
    public var talk = Shortcut.defaultTalk
    /// An extra stop shortcut. Esc twice always stops too and cannot be turned off.
    public var stop: Shortcut?
    /// Opens Flick from any app (default ⌥⇧Space; nil = none). It
    /// is how the box opens when the menu-bar icon hides behind the notch.
    public var open: Shortcut? = Shortcut.defaultOpen
    /// Core Audio device UID of the chosen microphone; nil = system default.
    public var microphoneUID: String?
    /// Remember recent tasks and stated preferences (~/.flick/memory.json).
    public var memoryEnabled = true

    public init() {}

    public static let defaultsKey = "companion"

    public static func load(from d: UserDefaults) -> CompanionSettings {
        guard let data = d.data(forKey: defaultsKey) else { return CompanionSettings() }
        return (try? JSONDecoder().decode(CompanionSettings.self, from: data)) ?? CompanionSettings()
    }

    /// Set once this Mac was told that the microphone has one mode now.
    public static let oneMicKey = "toldOneMicrophoneMode"

    /// True once, for settings saved with push to talk chosen: the app then
    /// says that the microphone is one switch now. Call before the settings
    /// are saved again (saving writes the one mode).
    public static func movedToOneMic(in d: UserDefaults) -> Bool {
        guard !d.bool(forKey: oneMicKey) else { return false }
        d.set(true, forKey: oneMicKey)
        guard let data = d.data(forKey: defaultsKey),
              let saved = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else { return false }
        return saved["listening"] as? String == "pushToTalk"
    }

    /// What the strip says once after that.
    public func oneMicNote() -> String {
        "The microphone is one switch now: click it or press \(start.display) and just talk, until you turn it off. \(talk.display) is no longer a Flick shortcut."
    }

    /// Set once a saved ⌥Space open shortcut was moved, so a user who then
    /// picks ⌥Space on purpose keeps it.
    public static let openMovedKey = "openMovedOffOptionSpace"

    /// ⌥Space, the open default before 0.9, is taken by the Gemini and
    /// ChatGPT apps, Raycast and Alfred: a saved ⌥Space becomes the new
    /// default once. True when it was changed (the app says so).
    public static func moveLegacyOpen(in d: UserDefaults) -> Bool {
        guard !d.bool(forKey: openMovedKey) else { return false }
        d.set(true, forKey: openMovedKey)
        var s = load(from: d)
        guard d.data(forKey: defaultsKey) != nil, s.open == Shortcut.legacyOpen,
              ShortcutRules.allowed(Shortcut.defaultOpen, others: [s.start, s.stop].compactMap { $0 })
        else { return false }
        s.open = Shortcut.defaultOpen
        s.save(to: d)
        return true
    }

    public static func openMovedNote(to new: Shortcut = Shortcut.defaultOpen) -> String {
        "Open Flick is now \(new.display): other apps, such as Gemini, take \(Shortcut.legacyOpen.display). Change it in Settings > Shortcuts."
    }

    /// Every Flick shortcut but the one being changed, for the conflict rules.
    public var all: [Shortcut] { [start, stop, open].compactMap { $0 } }

    public func save(to d: UserDefaults) {
        if let data = try? JSONEncoder().encode(self) { d.set(data, forKey: Self.defaultsKey) }
    }

    enum CodingKeys: String, CodingKey { case listening, start, talk, stop, open, microphoneUID, memoryEnabled }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        start = (try? c.decodeIfPresent(Shortcut.self, forKey: .start)) ?? Shortcut.defaultStart
        talk = (try? c.decodeIfPresent(Shortcut.self, forKey: .talk)) ?? Shortcut.defaultTalk
        stop = try? c.decodeIfPresent(Shortcut.self, forKey: .stop)
        // Settings saved before the open shortcut existed get the default;
        // an explicit "none" (null) stays none.
        open = c.contains(.open) ? (try? c.decodeIfPresent(Shortcut.self, forKey: .open)) ?? nil : Shortcut.defaultOpen
        microphoneUID = try? c.decodeIfPresent(String.self, forKey: .microphoneUID)
        memoryEnabled = (try? c.decodeIfPresent(Bool.self, forKey: .memoryEnabled)) ?? true
        // A saved shortcut that became unsafe (rules tightened) falls back.
        if !ShortcutRules.allowed(talk) { talk = Shortcut.defaultTalk }
        if !ShortcutRules.allowed(start) { start = Shortcut.defaultStart }
        if let s = stop, !ShortcutRules.allowed(s) || s == start { stop = nil }
        if let o = open, !ShortcutRules.allowed(o, others: [start, stop].compactMap { $0 }) { open = nil }
    }

    public func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode("always", forKey: .listening)  // read by versions before 0.2.6
        try c.encode(start, forKey: .start)
        try c.encode(talk, forKey: .talk)
        try c.encodeIfPresent(stop, forKey: .stop)
        try c.encode(open, forKey: .open)  // null when turned off, so it is not reset to the default
        try c.encodeIfPresent(microphoneUID, forKey: .microphoneUID)
        try c.encode(memoryEnabled, forKey: .memoryEnabled)
    }
}

/// One audio input device as Core Audio lists it. Listing devices never opens one.
public struct AudioInputDevice: Equatable, Sendable, Identifiable {
    public var id: UInt32  // AudioDeviceID
    public var uid: String
    public var name: String
    public init(id: UInt32, uid: String, name: String) {
        self.id = id
        self.uid = uid
        self.name = name
    }
}

public enum MicrophoneChoice {
    /// The device to open: the saved one when it is connected, else nil (system default).
    public static func resolve(uid: String?, in devices: [AudioInputDevice]) -> AudioInputDevice? {
        guard let uid else { return nil }
        return devices.first { $0.uid == uid }
    }

    /// What Settings shows for the saved choice.
    public static func label(uid: String?, in devices: [AudioInputDevice]) -> String {
        guard let uid else { return "System default" }
        return resolve(uid: uid, in: devices)?.name ?? "Not connected, using the system default"
    }
}

extension String {
    /// At most `n` Unicode scalars. The brain counts Python code points, which
    /// are Unicode scalars; Swift's `count` counts grapheme clusters, so an
    /// emoji-heavy text of 2000 Characters can be far over 2000 code points.
    public func prefixScalars(_ n: Int) -> String {
        guard unicodeScalars.count > n else { return self }
        var v = String.UnicodeScalarView()
        v.append(contentsOf: unicodeScalars.prefix(n))
        return String(v)
    }
}

/// Wire limits shared with the brain (Python), in Unicode scalars.
public enum WireLimits {
    /// `memory.set` text (MAX_MEMORY_CHARS in server/session.py).
    public static let memoryChars = 2_000
    /// `answer.insert` text and one `type` line (MAX_TYPE_CHARS in commands.py).
    public static let typeChars = CommandParser.maxTypeChars
}

/// The answer Flick gave in words, made ready to copy or insert.
public enum AnswerText {
    /// What Insert types: one line, so typing never presses Return (which
    /// sends in chat apps), whitespace collapsed, and Unicode control and
    /// format characters (bidi overrides, zero-width marks, escapes) removed.
    /// Copy keeps the exact text. The brain applies the same rule.
    public static func forInsert(_ text: String) -> String? {
        let words = text.components(separatedBy: .whitespacesAndNewlines).map { w -> String in
            var s = String.UnicodeScalarView()
            s.append(contentsOf: w.unicodeScalars.filter {
                $0.properties.generalCategory != .control && $0.properties.generalCategory != .format
            })
            return String(s)
        }
        let t = words.filter { !$0.isEmpty }.joined(separator: " ")
        guard !t.isEmpty else { return nil }
        return t.prefixScalars(CommandParser.maxTypeChars)
    }

    /// The command line the brain runs for Insert (same quoting as the parser reads).
    public static func typeLine(_ text: String) -> String? {
        guard let t = forInsert(text) else { return nil }
        let q = t.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        return "type \"\(q)\""
    }
}
