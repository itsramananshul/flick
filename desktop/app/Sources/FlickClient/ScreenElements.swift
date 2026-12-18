import AppKit
import ApplicationServices
import FlickCore

/// One node's attributes in a single round trip to its app
/// (`AXUIElementCopyMultipleAttributeValues`), instead of one call each: the
/// walk is about ten times faster for it. The value is not in the batch: it
/// is read afterwards for a listed node only, never for a password field.
enum AXBatch {
    static let names: [String] = [
        kAXRoleAttribute, kAXSubroleAttribute, kAXTitleAttribute, kAXDescriptionAttribute, "AXPlaceholderValue",
        kAXIdentifierAttribute, kAXHelpAttribute, kAXPositionAttribute, kAXSizeAttribute, kAXEnabledAttribute,
        kAXFocusedAttribute, kAXSelectedAttribute, kAXChildrenAttribute, kAXVisibleRowsAttribute, kAXVisibleChildrenAttribute,
    ]
    static let cfNames = names as CFArray
    /// Tables and outlines hold every row, shown or not, and each cell twice
    /// (under its row and its column): only the rows that show are walked.
    static let rowContainers: Set<String> = ["AXTable", "AXOutline"]

    static func read(_ node: AXNode) -> ScanAttrs<AXNode>? {
        var raw: CFArray?
        guard AXUIElementCopyMultipleAttributeValues(node.element, cfNames, AXCopyMultipleAttributeOptions(rawValue: 0), &raw) == .success,
              let v = raw as? [Any], v.count == names.count else { return nil }
        func string(_ i: Int) -> String {
            if let s = v[i] as? String { return s }
            if let n = v[i] as? NSNumber { return n.stringValue }  // as `AXNode.string` reads it
            return ""
        }
        func bool(_ i: Int, _ fallback: Bool) -> Bool { (v[i] as? Bool) ?? fallback }
        func nodes(_ i: Int) -> [AXNode]? { (v[i] as? [AXUIElement])?.map(AXNode.init) }
        var a = ScanAttrs<AXNode>()
        a.role = string(0)
        guard !a.role.isEmpty else { return nil }
        a.subrole = string(1)
        a.title = string(2)
        a.label = string(3)
        a.placeholder = string(4)
        a.identifier = string(5)
        a.help = String(string(6).prefix(ElementContext.nameLimit))
        a.frame = frame(v[7], v[8])
        a.enabled = bool(9, true)
        a.focused = bool(10, false)
        a.selected = bool(11, false)
        if rowContainers.contains(a.role), let rows = nodes(13) {
            a.children = rows
        } else if a.role == "AXList", let shown = nodes(14), !shown.isEmpty {
            a.children = shown
        } else {
            a.children = nodes(12) ?? []
        }
        return a
    }

    static func frame(_ position: Any, _ size: Any) -> CGRect? {
        let p = position as CFTypeRef, s = size as CFTypeRef
        guard CFGetTypeID(p) == AXValueGetTypeID(), CFGetTypeID(s) == AXValueGetTypeID() else { return nil }
        var point = CGPoint.zero
        var sz = CGSize.zero
        guard AXValueGetValue(p as! AXValue, .cgPoint, &point), AXValueGetValue(s as! AXValue, .cgSize, &sz) else { return nil }
        guard point.x.isFinite, point.y.isFinite, sz.width.isFinite, sz.height.isFinite else { return nil }
        return CGRect(origin: point, size: sz)
    }
}

/// The element table of the whole screen: every control the user could act
/// on right now, wherever it is: the app in front (its windows and what is
/// open on top of them: menus, popovers, sheets, dialogs), its menu bar and
/// the Dock. Each with role, name, value, state and bounds, like the phone's
/// table.
///
/// Fast and incremental: nodes are read in one round trip each and a level
/// at a time in parallel; what is off screen is never read; the menu bar and
/// the Dock are read again only when the app in front changes or after
/// `chromeTTL`; the app itself is read again only for a frame that changed.
/// What the model gets is capped by relevance (`ScreenRanking`). Time caps
/// only the page or scroll content (`Limits.contentBudget`): past it the
/// app's own controls and what is open on top are still read.
///
/// Privacy: only what the screenshot of this display shows. Password fields
/// and what is under them are never listed, and their values never read;
/// their bounds go to the frame mask (`SecureFieldMask`). The whole-screen
/// table exists only when the whole screen is shared; Private mode keeps
/// its one-app table (`ElementReader`).
public final class ScreenElementReader: @unchecked Sendable {
    public struct Stats: Sendable {
        public var nodes = 0
        public var listed = 0
        public var capped = false
        /// Page content was cut at the read's content budget (`ElementScan.Limits.contentBudget`).
        public var contentCut = false
        public var ms = 0.0
    }

    /// Seconds the menu bar and Dock tables are kept while the same app is in front.
    public var chromeTTL = 4.0
    public var limits = ElementScan.Limits()
    /// Own pid: Flick's own windows are never listed.
    let own = ProcessInfo.processInfo.processIdentifier
    private let lock = NSLock()
    private var chromeCache: (pid: pid_t, at: Double, display: UInt32, found: [ScanFound<AXNode>])?
    /// Called with the password fields found in the app in front (Quartz
    /// global points) and whether the walk was cut short.
    public var onSecure: (pid_t, [CGRect], Bool) -> Void = { pid, rects, capped in
        SecureFieldMask.shared.record(pid: pid, rects: rects, capped: capped)
    }

    public init() {}

    /// Drop what was cached (a new session, another display).
    public func reset() {
        lock.lock()
        chromeCache = nil
        lock.unlock()
    }

    public func table(front app: NSRunningApplication?, mapping: Mapping?, limit: Int = ScreenRanking.defaultLimit)
        -> (entries: [ElementEntry<AXNode>], truncated: Bool, stats: Stats)
    {
        var stats = Stats()
        guard let m = mapping else { return ([], false, stats) }
        let t0 = ProcessInfo.processInfo.systemUptime
        let display = CGRect(x: m.display.x, y: m.display.y, width: m.display.widthPt, height: m.display.heightPt)
        var found: [ScanFound<AXNode>] = []
        var appResult = ScanResult<AXNode>()
        var chromeFound: [ScanFound<AXNode>] = []
        let pid = app.flatMap { $0.processIdentifier != own ? $0.processIdentifier : nil }
        // The app and the system's own chrome answer from different
        // processes: read them at the same time.
        let group = DispatchGroup()
        let queue = DispatchQueue.global(qos: .userInitiated)
        if let pid {
            group.enter()
            queue.async {
                appResult = self.scanApp(pid: pid, display: display)
                group.leave()
            }
        }
        group.enter()
        queue.async {
            chromeFound = self.chrome(front: pid, display: display, displayID: m.display.id)
            group.leave()
        }
        group.wait()
        if let pid { onSecure(pid, appResult.secure, appResult.capped) }
        found = appResult.found + chromeFound
        stats.nodes = appResult.nodes
        stats.capped = appResult.capped
        stats.contentCut = appResult.contentCut
        var entries: [ElementEntry<AXNode>] = found.compactMap { Self.entry($0, mapping: m) }
        // A prompt of the system can be what is in front, and then its buttons are pressed by their number.
        if let pid, SystemPrompt.owns(pid) {
            Self.markPrompt(&entries, pid: pid, secret: SystemPrompt.authenticates(pid) || !appResult.secure.isEmpty)
        }
        let (numbered, cut) = ScreenRanking.numbered(entries, limit: limit)
        stats.listed = numbered.count
        stats.ms = (ProcessInfo.processInfo.systemUptime - t0) * 1000
        return (numbered, cut || appResult.capped, stats)
    }

    // MARK: - The app in front

    func scanApp(pid: pid_t, display: CGRect) -> ScanResult<AXNode> {
        let root = AXNode.application(pid: pid)
        AXUIElementSetMessagingTimeout(root.element, 0.25)
        AXPresence.ask(root.element, pid: pid)
        let onScreen = ScreenCapturer.windowBounds(pid: pid).map { CGRect(x: $0.x, y: $0.y, width: $0.w, height: $0.h) }
        // Windows the user can see: on this Space and not minimized, front to
        // back as the window server draws them (AX lists a floating panel
        // after the document it covers).
        var seen: [(node: AXNode, frame: CGRect, depth: Int)] = []
        for w in root.allWindows {
            guard let f = w.frame, f.width > 1, f.height > 1, f.intersects(display) else { continue }
            let depth = onScreen.firstIndex { Self.near($0, f) }
            if !onScreen.isEmpty, depth == nil { continue }
            seen.append((w, f, depth ?? seen.count))
        }
        let windows = Self.frontToBack(seen)
        let transient = AXSearch.transientRoots(root, windows: windows.map { $0.node })
        var roots: [ScanRoot<AXNode>] = transient.map {
            ScanRoot($0.node, layer: $0.layer, clip: display, dialog: ElementContext.inheritedDialogText($0.node), isOpenContainer: true)
        }
        let firstWindow = roots.count
        roots += windows.map { ScanRoot($0.node, clip: display) }
        var result = ElementScan.walk(
            roots: roots, limits: limits,
            read: { AXBatch.read($0) },
            value: { n in n.value.map { String($0.prefix(120)) } },
            isOpenContainer: { n in transient.contains { CFEqual($0.node.element, n.element) } },
            dialogText: { n, title in AXSearch.dialogText(n, title: title) })
        // A control under another window of the same app (a window further
        // back, where one in front covers it) is not on screen.
        result.found = result.found.filter { f in
            let k = f.root - firstWindow
            guard k > 0, let frame = f.attrs.frame else { return true }
            let c = CGPoint(x: frame.midX, y: frame.midY)
            return !windows[..<min(k, windows.count)].contains { $0.frame.contains(c) }
        }
        return result
    }

    /// By the window server's depth; AX's own order where that is equal.
    static func frontToBack<N>(_ w: [(node: N, frame: CGRect, depth: Int)]) -> [(node: N, frame: CGRect)] {
        w.enumerated().sorted { ($0.element.depth, $0.offset) < ($1.element.depth, $1.offset) }.map { ($0.element.node, $0.element.frame) }
    }

    /// Two rectangles that are the same window (AX and the window server
    /// round differently).
    static func near(_ a: CGRect, _ b: CGRect) -> Bool {
        abs(a.minX - b.minX) < 4 && abs(a.minY - b.minY) < 4 && abs(a.width - b.width) < 4 && abs(a.height - b.height) < 4
    }

    // MARK: - Menu bar and Dock

    /// The front app's menu bar titles and the Dock's items. They change
    /// rarely: kept while the same app is in front, for `chromeTTL`.
    func chrome(front pid: pid_t?, display: CGRect, displayID: UInt32) -> [ScanFound<AXNode>] {
        let now = ProcessInfo.processInfo.systemUptime
        lock.lock()
        if let c = chromeCache, c.pid == (pid ?? 0), c.display == displayID, now - c.at < chromeTTL {
            lock.unlock()
            return c.found
        }
        lock.unlock()
        var roots: [ScanRoot<AXNode>] = []
        if let pid, let bar = AXNode.application(pid: pid).node(kAXMenuBarAttribute) {
            roots.append(ScanRoot(bar, layer: ElementLayer.menuBar, clip: display))
        }
        if let dock = NSRunningApplication.runningApplications(withBundleIdentifier: "com.apple.dock").first {
            let d = AXNode.application(pid: dock.processIdentifier)
            AXUIElementSetMessagingTimeout(d.element, 0.25)
            for list in d.children where list.role == "AXList" {
                roots.append(ScanRoot(list, layer: ElementLayer.dock, clip: display))
            }
        }
        // An open menu of the menu bar is the app walk's (`transientRoots`);
        // here only the titles: one level under the bar, one under each Dock list.
        let found = ElementScan.walk(
            roots: roots, limits: ElementScan.Limits(maxNodes: 200, deadline: 0.5),
            read: { n in
                guard var a = AXBatch.read(n) else { return nil }
                if a.role == "AXMenuBarItem" || a.role == "AXDockItem" { a.children = [] }
                if a.role == "AXMenuBarItem" { a.selected = false }
                return a
            },
            value: { _ in nil }).found
        lock.lock()
        chromeCache = (pid: pid ?? 0, at: now, display: displayID, found: found)
        lock.unlock()
        return found
    }

    /// The controls of the system's own prompt, as `PointQuery` marks the one under a point.
    static func markPrompt<N>(_ entries: inout [ElementEntry<N>], pid: pid_t, secret: Bool) {
        for i in entries.indices where entries[i].snapshot.pid == pid {
            entries[i].info.system = true
            entries[i].info.secret = secret ? true : nil
        }
    }

    // MARK: - One entry

    /// The wire entry for a found element: its rect is the part that shows,
    /// in the frame's pixels.
    static func entry(_ f: ScanFound<AXNode>, mapping m: Mapping) -> ElementEntry<AXNode>? {
        let a = f.attrs
        guard let frame = a.frame else { return nil }
        let v = f.visible
        guard let p0 = m.toShot(Double(v.minX), Double(v.minY)),
              let p1 = m.toShot(min(Double(v.maxX), m.display.x + m.display.widthPt - 0.5),
                                min(Double(v.maxY), m.display.y + m.display.heightPt - 0.5))
        else { return nil }
        let value = f.value ?? ""
        // The name the control took from the text inside it goes where a
        // title would; its own (empty) names stay what the stale check reads.
        let title = a.title.isEmpty ? f.inner : a.title
        let unnamed = title.isEmpty && a.label.isEmpty && a.placeholder.isEmpty && a.help.isEmpty && a.identifier.isEmpty
        let info = AXElementInfo(
            role: AXSearch.reportedRole(role: a.role, subrole: a.subrole), title: title.nilIfEmpty, label: a.label.nilIfEmpty,
            placeholder: a.placeholder.nilIfEmpty, id: a.identifier.nilIfEmpty, value: value.nilIfEmpty,
            x: p0.x, y: p0.y, w: max(1, p1.x - p0.x), h: max(1, p1.y - p0.y),
            help: a.help.nilIfEmpty, ancestor: unnamed ? f.ancestor.nilIfEmpty : nil, dialog: f.dialog.nilIfEmpty, layer: f.layer,
            focused: a.focused && ElementScan.textRoles.contains(a.role) ? true : nil, selected: a.selected ? true : nil)
        let name = [a.title, a.label, a.placeholder, a.identifier].joined(separator: "\u{1F}")
        let snap = ElementSnapshot(role: a.role, name: name,
                                   frame: [Double(frame.minX), Double(frame.minY), Double(frame.width), Double(frame.height)],
                                   enabled: a.enabled, pid: f.ref.pid)
        return ElementEntry(info: info, actionable: ElementScan.actionable.contains(a.role), snapshot: snap, ref: f.ref)
    }
}
