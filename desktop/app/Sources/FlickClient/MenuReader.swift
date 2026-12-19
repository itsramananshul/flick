import AppKit
import ApplicationServices
import FlickCore

/// For `flick-client menus`.
public enum MenuProbe {
    public static func read(_ app: NSRunningApplication) -> [MenuEntryInfo] {
        MenuReader.read(MenusQuery(query_id: "probe"), app: app).entries
    }
}

/// Reads an app's menus without opening them, and chooses an entry.
/// Call it off the main thread.
enum MenuReader {
    static let callTimeout: Float = 0.5
    static let readBudget = 1.5
    static let maxDepth = 5
    private static let names = [kAXRoleAttribute, kAXTitleAttribute, kAXEnabledAttribute, kAXMenuItemCmdCharAttribute,
                                kAXMenuItemCmdModifiersAttribute, kAXMenuItemMarkCharAttribute, kAXIdentifierAttribute,
                                kAXChildrenAttribute] as CFArray

    private struct Item {
        var role = "", title = "", enabled = true, char: String?, modifiers = 0, mark: String?, id = ""
        var children: [AXUIElement] = []

        init?(_ e: AXUIElement) {
            var out: CFArray?
            guard AXUIElementCopyMultipleAttributeValues(e, MenuReader.names, AXCopyMultipleAttributeOptions(), &out) == .success,
                  let v = out as? [AnyObject], v.count == 8 else { return nil }
            role = v[0] as? String ?? ""
            title = (v[1] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            enabled = v[2] as? Bool ?? true
            char = v[3] as? String
            modifiers = (v[4] as? NSNumber)?.intValue ?? 0
            mark = v[5] as? String
            id = v[6] as? String ?? ""
            children = v[7] as? [AXUIElement] ?? []
        }
    }

    private static func bar(_ app: NSRunningApplication) -> [AXUIElement] {
        let root = AXNode.application(pid: app.processIdentifier)
        AXUIElementSetMessagingTimeout(root.element, callTimeout)
        // The first one is the system's own menu (Sleep, Shut Down, Log Out).
        return Array((root.node(kAXMenuBarAttribute)?.children ?? []).dropFirst()).map(\.element)
    }

    /// Every entry that does something. `truncated`: the time or the count ran out.
    static func entries(of app: NSRunningApplication, budget: Double = readBudget) -> (entries: [MenuEntry], truncated: Bool) {
        let deadline = Date().addingTimeInterval(budget)
        var out: [MenuEntry] = []
        var stack = bar(app).reversed().map { ($0, [String]()) }
        while let (e, path) = stack.popLast() {
            guard Date() < deadline, out.count < MenuCommands.limit else { return (out, true) }
            guard let i = Item(e) else { continue }
            if i.role == kAXMenuRole {
                stack.append(contentsOf: i.children.reversed().map { ($0, path) })
                continue
            }
            guard !i.title.isEmpty else { continue }
            let here = path + [String(i.title.prefix(120))]
            if i.children.isEmpty {
                guard here.count > 1 else { continue }
                out.append(MenuEntry(path: here, enabled: i.enabled, checked: i.mark?.isEmpty == false,
                                     key: MenuCommands.key(i.char, modifiers: i.modifiers), action: i.id))
            } else if here.count < maxDepth {
                stack.append(contentsOf: i.children.reversed().map { ($0, here) })
            }
        }
        return (out, false)
    }

    static func read(_ q: MenusQuery, app: NSRunningApplication?) -> MenusResult {
        guard let app else { return MenusResult(query_id: q.query_id, entries: []) }
        let (found, cut) = entries(of: app)
        let windows = AXNode.application(pid: app.processIdentifier).windows.map(\.title)
        return MenusResult(query_id: q.query_id, app: app.localizedName, entries: MenuCommands.infos(found, windows: windows),
                           truncated: cut ? true : nil, version: version(of: app))
    }

    private static func version(of app: NSRunningApplication) -> String? {
        let v = app.bundleURL.flatMap { Bundle(url: $0) }?.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String
        return v.map { String($0.prefix(40)) }
    }

    enum Choice: Equatable { case done, notFound, disabled, failed }

    /// Chooses the entry at `path` without opening its menus on screen.
    static func choose(_ path: [String], in app: NSRunningApplication) -> Choice {
        guard path.count > 1 else { return .notFound }
        var level = bar(app)
        for (depth, name) in path.enumerated() {
            let items = level.compactMap { e in Item(e).map { (e, $0) } }.filter { MenuCommands.same($0.1.title, name) }
            // The same name twice (the hidden Option variant): the one that can be chosen.
            guard let (e, item) = items.first(where: { $0.1.enabled }) ?? items.first else { return .notFound }
            if depth == path.count - 1 {
                guard item.children.isEmpty else { return .notFound }
                guard item.enabled else { return .disabled }
                // A command that opens a dialog answers only once that is closed: no answer is not a failure.
                let err = AXUIElementPerformAction(e, kAXPressAction as CFString)
                return err == .success || err == .cannotComplete ? .done : .failed
            }
            level = item.children.flatMap { c -> [AXUIElement] in
                guard let i = Item(c) else { return [] }
                return i.role == kAXMenuRole ? i.children : [c]
            }
        }
        return .notFound
    }
}
