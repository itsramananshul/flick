import AppKit
import ApplicationServices
import FlickCore

/// Answers `context.query`: what a request like "add this picture" or "make
/// it bold" may mean. The window in front, what is selected there, files
/// selected in the file manager, and what kind of thing is on the clipboard.
/// Call it off the main thread.
///
/// Privacy: the brain asks only for a request that points at something.
/// Password fields are never read, the clipboard's contents never leave (only
/// "a picture"), and a session with a target app answers about that app only.
enum ContextReader {
    static let callTimeout: Float = 0.15
    static let textLimit = 400
    static let itemLimit = 10
    /// Time for looking for selected files in a window.
    static let searchBudget = 0.25
    /// Their entries are read through the selection, never walked.
    static let lists: Set<String> = ["AXList", "AXOutline", "AXTable", "AXMenuBar"]

    static func read(_ q: ContextQuery, app: NSRunningApplication?, targeted: Bool) -> ContextResult {
        var out = ContextResult(query_id: q.query_id)
        if let app {
            let root = node(app)
            out.app = app.localizedName
            let window = root.node(kAXFocusedWindowAttribute) ?? root.node(kAXMainWindowAttribute)
            out.window = window?.title.nilIfEmpty.map { String($0.prefix(200)) }
            out.document = window?.string(kAXDocumentAttribute).flatMap(path)
            out.selection = root.focused.flatMap(selection)
        }
        // The file manager may be behind: a picture is picked there, then the request is about another app.
        let manager = targeted ? app : NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.finder").first
        for a in [app, manager].compactMap({ $0 }) where out.files == nil {
            let paths = selectedFiles(in: node(a))
            if !paths.isEmpty { out.files = .init(app: a.localizedName, paths: paths) }
        }
        out.clipboard = targeted ? nil : clipboard(NSPasteboard.general.types ?? [])
        return out
    }

    private static func node(_ app: NSRunningApplication) -> AXNode {
        let n = AXNode.application(pid: app.processIdentifier)
        AXUIElementSetMessagingTimeout(n.element, callTimeout)
        return n
    }

    /// The selected text or entries of the focused element. Nil with nothing selected.
    static func selection(_ n: AXNode) -> ContextSelection? {
        guard !n.isSecure else { return nil }
        if let text = n.string(kAXSelectedTextAttribute)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty {
            return .init(role: n.role, text: String(text.prefix(textLimit)))
        }
        let names = selected(n).prefix(itemLimit).compactMap { e -> String? in
            [e.title, e.label, e.string("AXFilename") ?? "", e.value ?? ""].first { !$0.isEmpty }.map { String($0.prefix(100)) }
        }
        return names.isEmpty ? nil : .init(role: n.role, items: Array(names))
    }

    static func selected(_ n: AXNode) -> [AXNode] {
        for name in [kAXSelectedRowsAttribute, kAXSelectedChildrenAttribute] {
            if let found = n.attr(name) as? [AXUIElement], !found.isEmpty { return found.map(AXNode.init) }
        }
        return []
    }

    /// Files selected in the app's front window: entries that carry a file
    /// name and an address, whatever the app and the view.
    static func selectedFiles(in app: AXNode) -> [String] {
        guard let window = app.node(kAXFocusedWindowAttribute) ?? app.node(kAXMainWindowAttribute) ?? app.windows.first else { return [] }
        let deadline = Date().addingTimeInterval(searchBudget)
        var stack = [window], found: [URL] = []
        while let n = stack.popLast(), Date() < deadline {
            guard lists.contains(n.role) else {
                stack.append(contentsOf: n.children)
                continue
            }
            for entry in selected(n).prefix(itemLimit) {
                let named = entry.first(maxNodes: 40) { $0.string("AXFilename") != nil && $0.attr(kAXURLAttribute) != nil }
                if let u = named?.attr(kAXURLAttribute) as? URL, u.isFileURL {
                    found.append((u as NSURL).filePathURL ?? u)
                }
            }
        }
        return files(found)
    }

    /// Column view selects every folder on the way to the file: those go.
    static func files(_ urls: [URL]) -> [String] {
        let paths = urls.map { $0.standardizedFileURL.path }
        var out: [String] = []
        for p in paths where !paths.contains(where: { $0 != p && $0.hasPrefix(p == "/" ? p : p + "/") }) && !out.contains(shown(p)) {
            out.append(shown(p))
        }
        return Array(out.prefix(itemLimit))
    }

    static func path(_ document: String) -> String? {
        guard let u = URL(string: document), u.isFileURL else { return nil }
        return shown(u.standardizedFileURL.path)
    }

    /// "~/Pictures/a.png": file dialogs take it, and the user's account name stays here.
    static func shown(_ path: String, home: String = NSHomeDirectory()) -> String {
        path == home || path.hasPrefix(home + "/") ? "~" + path.dropFirst(home.count) : path
    }

    /// The kind only, from the types on offer: the contents are not read.
    static func clipboard(_ types: [NSPasteboard.PasteboardType]) -> String? {
        if types.contains(.fileURL) { return "files" }
        if types.contains(where: { [.png, .tiff].contains($0) || $0.rawValue == "public.jpeg" }) { return "picture" }
        if types.contains(.string) { return "text" }
        return types.isEmpty ? nil : "other"
    }
}
