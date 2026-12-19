import AppKit
import ApplicationServices
import FlickCore

/// Native references never leave this process. Titles aren't identifiers.
struct OpenItem: Encodable, Equatable {
    let n: Int
    let kind, app, bundle: String
    let title: String?
    let window: Int
    let active, front: Bool
    let privacy: String
}

struct OpenList: Encodable {
    let revision: String
    let items: [OpenItem]
}

struct OpenTargetRef {
    let item: OpenItem
    let app: NSRunningApplication
    let window: AXNode
    let tab: AXNode?
    let name: String

    func same(as other: Self) -> Bool {
        item == other.item && app == other.app && name == other.name &&
        CFEqual(window.element, other.window.element) &&
        CFEqual((tab ?? window).element, (other.tab ?? other.window).element)
    }
}

enum OpenWindows {
    static func current(_ revision: JSONValue?, _ cached: String) -> Bool {
        !cached.isEmpty && revision == .string(cached)
    }

    static func privacy(_ label: String, explicit: Bool?) -> String {
        let text = label.lowercased()
        if explicit == true || ["incognito", "private browsing", "private window", "inprivate",
                                "password manager", "passwords", "keychain", "vault"].contains(where: text.contains) {
            return "private"
        }
        return explicit == false ? "ordinary" : "unknown"
    }

    static func title(_ text: String, local: Bool, privacy: String) -> String? {
        guard local, privacy != "private", !text.isEmpty,
              !text.contains("://"), !text.lowercased().contains("www.") else { return nil }
        return String(text.prefix(120))
    }

    static func label(_ node: AXNode) -> String {
        let title = node.title
        return title.isEmpty ? node.label : title
    }

    // Walk only window chrome. Never descend into documents or web content.
    static func tabs(_ window: AXNode, until deadline: Date) -> [AXNode] {
        var queue = [window], index = 0
        while index < min(queue.count, 72), Date() < deadline {
            let node = queue[index]
            index += 1
            let role = node.role
            if role == "AXTabGroup" {
                if let tabs = node.attr("AXTabs") as? [AXUIElement], !tabs.isEmpty {
                    return tabs.prefix(32).map(AXNode.init)
                }
                return node.children.prefix(32).filter { ["AXRadioButton", "AXTab"].contains($0.role) }
            }
            if ["AXWindow", "AXGroup", "AXToolbar", "AXSplitGroup"].contains(role) {
                queue += node.children.prefix(72 - queue.count)
            }
        }
        return []
    }

    static func selected(_ tab: AXNode) -> Bool {
        (tab.attr(kAXSelectedAttribute) as? Bool) == true || tab.value == "1"
    }

    static func scan(only: pid_t?, local: Bool, until deadline: Date) -> [OpenTargetRef] {
        guard AXPermission.trusted else { return [] }
        let front = Apps.frontmost?.processIdentifier
        let windows = CGWindowListCopyWindowInfo([.optionAll, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
        let order = windows.compactMap { w -> pid_t? in
            guard w[kCGWindowLayer as String] as? Int == 0 else { return nil }
            return w[kCGWindowOwnerPID as String] as? pid_t
        }
        var result: [OpenTargetRef] = [], seen = Set<pid_t>()
        for pid in order where seen.insert(pid).inserted {
            if result.count >= 32 || Date() >= deadline { break }
            guard pid != ProcessInfo.processInfo.processIdentifier, only == nil || only == pid,
                  let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular,
                  let name = app.localizedName, let bundle = app.bundleIdentifier,
                  privacy(name + " " + bundle, explicit: nil) != "private" else { continue }
            let root = AXNode.application(pid: pid)
            AXUIElementSetMessagingTimeout(root.element, 0.05)
            let focused = root.node(kAXFocusedWindowAttribute)
            for window in root.windows {
                if Date() >= deadline || result.count >= 32 { break }
                let title = window.title
                let privacy = privacy(title + " " + window.label, explicit: window.attr("AXPrivateBrowsing") as? Bool)
                guard privacy != "private", window.subrole == "AXStandardWindow" else { continue }
                let number = result.count + 1
                let foreground = front == pid && focused.map { CFEqual($0.element, window.element) } == true
                func append(_ tab: AXNode?, _ label: String) {
                    let item = OpenItem(n: result.count + 1, kind: tab == nil ? "window" : "tab", app: name,
                                        bundle: bundle, title: Self.title(label, local: local, privacy: privacy),
                                        window: number, active: tab.map(selected) ?? foreground, front: foreground, privacy: privacy)
                    result.append(OpenTargetRef(item: item, app: app, window: window, tab: tab, name: label))
                }
                append(nil, title)
                for tab in tabs(window, until: deadline) {
                    if Date() >= deadline || result.count >= 32 { break }
                    let label = label(tab)
                    if !label.isEmpty, Self.privacy(label, explicit: nil) != "private" { append(tab, label) }
                }
            }
        }
        return result
    }

    static func focus(_ ref: OpenTargetRef, valid: () -> Bool) -> Bool {
        let app = ref.app, w = ref.window
        guard !app.isTerminated, valid() else { return false }
        let root = AXNode.application(pid: app.processIdentifier)
        AXUIElementSetMessagingTimeout(root.element, 0.07)
        guard root.windows.contains(where: { CFEqual($0.element, w.element) }),
              privacy(w.title + " " + w.label, explicit: w.attr("AXPrivateBrowsing") as? Bool) != "private" else { return false }
        if let tab = ref.tab {
            guard label(tab) == ref.name, tabs(w, until: Date().addingTimeInterval(0.2)).contains(where: {
                CFEqual($0.element, tab.element)
            }) else { return false }
        } else if w.title != ref.name { return false }
        guard valid() else { return false }
        if w.attr(kAXMinimizedAttribute) as? Bool == true { _ = w.set(kAXMinimizedAttribute, kCFBooleanFalse) }
        guard valid(), app.activate(options: []), w.perform(kAXRaiseAction) else { return false }
        if let tab = ref.tab, !selected(tab) {
            guard valid(), tab.perform(kAXPressAction) else { return false }
        }
        for _ in 0..<10 {
            guard valid() else { return false }
            if app.isActive, let active = root.node(kAXFocusedWindowAttribute), CFEqual(active.element, w.element),
               ref.tab.map(selected) ?? true { return true }
            Thread.sleep(forTimeInterval: 0.025)
        }
        return false
    }
}
