import Foundation

/// One entry of an app's menus as the client read it.
public struct MenuEntry: Equatable, Sendable {
    public var path: [String]
    public var enabled: Bool
    public var checked: Bool
    public var key: String?
    /// What the app calls when it is chosen (the menu item's Accessibility identifier), or "".
    public var action: String

    public init(path: [String], enabled: Bool = true, checked: Bool = false, key: String? = nil, action: String = "") {
        self.path = path
        self.enabled = enabled
        self.checked = checked
        self.key = key
        self.action = action
    }
}

/// Tells an app's commands from the user's own things that sit in its menus:
/// open windows, history, bookmarks, recent files, people. By how the entries
/// are built, never by a menu's name or the app's.
public enum MenuCommands {
    public static let limit = 2500

    public static func infos(_ entries: [MenuEntry], windows: [String] = []) -> [MenuEntryInfo] {
        var menus: [String: Set<String>] = [:], count: [String: Int] = [:]
        for e in entries where !e.action.isEmpty {
            menus[e.action, default: []].insert(e.path.first ?? "")
            count[e.action, default: 0] += 1
        }
        // An app whose entries carry no action at all says nothing this way.
        let named = !count.isEmpty
        let titles = windows.filter { !$0.isEmpty }
        return entries.map { e in
            let name = e.path.last ?? ""
            // One action, several neighbours, one menu: a list the app filled in. A general
            // dispatcher ("commandDispatch:") shows up in every menu.
            let listed = count[e.action, default: 0] > 1 && menus[e.action]?.count == 1 && e.key == nil
            let unnamed = named && e.action.isEmpty
            let data = listed || unnamed || looksLikeAFile(name) || titles.contains { $0 == name }
            return MenuEntryInfo(path: e.path, enabled: e.enabled ? nil : false, checked: e.checked ? true : nil,
                                 key: e.key, data: data ? true : nil)
        }
    }

    /// "~/notes", "https://…", "Budget.xlsx", but not "Save As…" or "Black/White".
    static func looksLikeAFile(_ name: String) -> Bool {
        if name.hasPrefix("/") || name.hasPrefix("~") || name.contains("://") { return true }
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else { return false }
        let ext = name[name.index(after: dot)...]
        return (1...5).contains(ext.count) && ext.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber) }
            && ext.contains { $0.isLetter }
    }

    /// "cmd+shift+n" from a menu item's character and modifier bits. The bits count
    /// what is added to Command: 1 shift, 2 option, 4 control, 8 no Command.
    public static func key(_ char: String?, modifiers: Int) -> String? {
        guard let c = char?.trimmingCharacters(in: .whitespaces), c.count == 1, let u = c.unicodeScalars.first,
              u.value > 0x20, u.value < 0x7F else { return nil }
        var keys: [String] = []
        if modifiers & 8 == 0 { keys.append("cmd") }
        if modifiers & 4 != 0 { keys.append("ctrl") }
        if modifiers & 2 != 0 { keys.append("option") }
        if modifiers & 1 != 0 { keys.append("shift") }
        return keys.isEmpty ? nil : (keys + [c.lowercased()]).joined(separator: "+")
    }

    public static let maxPathChars = 400

    /// "File > Export As > PDF…" as its parts.
    public static func path(_ text: String) -> [String] {
        text.components(separatedBy: " > ").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    /// Same entry? Case, spaces and the dots of "Save As…" do not count.
    public static func same(_ a: String, _ b: String) -> Bool { plain(a) == plain(b) }

    static func plain(_ s: String) -> String {
        s.lowercased().replacingOccurrences(of: "…", with: "").replacingOccurrences(of: "...", with: "")
            .split(whereSeparator: \.isWhitespace).joined(separator: " ")
    }
}
