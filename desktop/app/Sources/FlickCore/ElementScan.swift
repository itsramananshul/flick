import CoreGraphics
import Foundation

/// What one accessibility node says about itself, read in one round trip to
/// its app. Its value is not here: a value is read afterwards, only for a
/// node that is listed, and never for a password field.
public struct ScanAttrs<Ref> {
    public var role = ""
    public var subrole = ""
    public var title = ""
    public var label = ""
    public var placeholder = ""
    public var identifier = ""
    public var help = ""
    /// Quartz global points; nil when the node reports no position or size.
    public var frame: CGRect?
    public var enabled = true
    public var focused = false
    public var selected = false
    public var children: [Ref] = []

    public init() {}
}

/// Where a walk starts: a window, an open menu, the menu bar, the Dock.
public struct ScanRoot<Ref> {
    public var ref: Ref
    /// The layer every element under it is in (`ElementLayer`), or nil for
    /// the app's own windows.
    public var layer: String?
    /// Only what shows inside this rectangle is listed (the display).
    public var clip: CGRect
    /// The dialog text the root inherits (an open popover in a dialog).
    public var dialog: String
    /// An open container walked from its own entry: when the walk from its
    /// window reaches it again, it is skipped there.
    public var isOpenContainer: Bool

    public init(_ ref: Ref, layer: String? = nil, clip: CGRect, dialog: String = "", isOpenContainer: Bool = false) {
        self.ref = ref
        self.layer = layer
        self.clip = clip
        self.dialog = dialog
        self.isOpenContainer = isOpenContainer
    }
}

/// One element the walk lists.
public struct ScanFound<Ref> {
    public var ref: Ref
    public var attrs: ScanAttrs<Ref>
    public var value: String?
    /// The nearest named ancestor, for an element without a name of its own.
    public var ancestor: String
    public var dialog: String
    public var layer: String?
    /// The part of its frame that shows (its frame cut to the clip).
    public var visible: CGRect
    /// Discovery order: parents before children, siblings in the app's order.
    public var order: Int
    /// Which root it was found under (an index into the walk's `roots`).
    public var root: Int = 0
    /// For a control with no name of its own: the text inside it (a link's
    /// words, a row's label), which is then not listed a second time.
    public var inner: String = ""
    /// The unnamed control this text sits in (an index into `found`).
    var owner: Int?
    /// Listed only if it ends up with a name (`inner`).
    var needsName = false
}

public struct ScanResult<Ref> {
    public var found: [ScanFound<Ref>] = []
    /// Password fields seen on the way (Quartz global points), for the frame mask.
    public var secure: [CGRect] = []
    public var nodes = 0
    /// The walk stopped at its node budget or deadline: there may be more.
    public var capped = false
    /// The page or scroll content was cut at `Limits.contentBudget`; the
    /// app's own controls around it were still read.
    public var contentCut = false

    public init() {}
}

/// The layers of a whole-screen element table besides an open menu, popover,
/// sheet or dialog (`ElementContext.layer`).
public enum ElementLayer {
    public static let menuBar = "menubar"
    public static let dock = "dock"
    /// On top of the app: listed first, never cut by the cap.
    public static let onTop: Set<String> = ["menu", "popover", "sheet", "dialog"]
}

/// The walk behind the element table: breadth first, one level at a time,
/// every node of a level read at once (`parallel`), each node in one round
/// trip (`read`). What cannot show on screen is never read: a subtree whose
/// frame lies outside the display or outside the scroll area, page or
/// window it is in, a closed menu, what is under a password field.
///
/// Pure: the Accessibility API is behind `read` and `value`, so the rules
/// are tested on a small fake tree.
public enum ElementScan {
    /// Roles that are listed.
    public static let textRoles: Set<String> = ["AXTextField", "AXTextArea", "AXSearchField", "AXComboBox"]
    public static let pressRoles: Set<String> = [
        "AXButton", "AXCheckBox", "AXRadioButton", "AXMenuItem", "AXMenuButton", "AXPopUpButton",
        "AXLink", "AXDisclosureTriangle", "AXMenuBarItem", "AXTab", "AXDockItem", "AXSwitch", "AXToggle",
    ]
    public static let adjustRoles: Set<String> = ["AXSlider", "AXIncrementor", "AXColorWell", "AXStepper"]
    public static let rowRoles: Set<String> = ["AXCell", "AXRow"]
    public static let readRoles: Set<String> = ["AXStaticText", "AXImage", "AXHeading"]
    public static let listed: Set<String> = textRoles.union(pressRoles).union(adjustRoles).union(rowRoles).union(readRoles)
    /// Roles the model acts on directly (ranked before text and images).
    public static let actionable: Set<String> = textRoles.union(pressRoles).union(adjustRoles).union(rowRoles)
    /// Roles whose value says something (a field's text, a checkbox's state,
    /// a label's text). Others are not asked for one.
    public static let valueRoles: Set<String> = textRoles.union(adjustRoles).union([
        "AXStaticText", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXSwitch", "AXToggle",
        "AXCell", "AXHeading",
    ])
    /// What scrolls or crops its content: children outside it do not show.
    static let clipRoles: Set<String> = [
        "AXWindow", "AXScrollArea", "AXWebArea", "AXTable", "AXOutline", "AXList", "AXBrowser", "AXSheet", "AXDrawer",
    ]
    /// A named control of these roles is complete: its children only repeat
    /// its name (the text inside a button, the image inside a link). Not the
    /// roles a menu can hang off (a menu item's submenu, a pop-up's menu).
    static let leafWhenNamed: Set<String> = [
        "AXButton", "AXCheckBox", "AXRadioButton", "AXLink", "AXDisclosureTriangle", "AXTab", "AXSwitch", "AXToggle",
    ]
    /// Unnamed controls of these roles take the text inside them as their name.
    static let namedByContent: Set<String> = pressRoles.union(rowRoles)
    /// How many texts an unnamed control takes its name from.
    static let innerTexts = 3

    public struct Limits: Sendable {
        /// Nodes read at most; the walk then stops and says so (`capped`).
        public var maxNodes: Int
        /// Seconds at most. A safety net for an app that answers slowly, not
        /// the cap that decides what is listed (the ranking does that).
        public var deadline: Double
        /// Seconds the content of a web page or scroll area is read for. A
        /// very long page on a busy Mac took 400 to 800 ms; past this the
        /// walk reads only what is outside such content (the app's toolbar,
        /// tabs, address bar, sidebar buttons) and what is open on top (a
        /// menu, a dialog), and says the table was cut (`contentCut`). What
        /// it has read first is the top of the page, breadth first.
        public var contentBudget: Double
        /// Nodes read at once; the clock is checked between chunks, so one
        /// huge level cannot run past the budget.
        public var chunk: Int
        public init(maxNodes: Int = 6000, deadline: Double = 1.2, contentBudget: Double = 0.25, chunk: Int = 192) {
            self.maxNodes = maxNodes
            self.deadline = deadline
            self.contentBudget = contentBudget
            self.chunk = max(1, chunk)
        }
    }

    /// Roles whose descendants are page or scroll content (`contentBudget`).
    static let contentRoles: Set<String> = ["AXWebArea", "AXScrollArea"]

    struct Pending<Ref> {
        var ref: Ref
        var ancestor: String
        var dialog: String
        var layer: String?
        var clip: CGRect
        var isRoot: Bool
        var owner: Int?
        var root: Int
        /// Inside a web page or scroll area, and not in an open menu or dialog.
        var content = false
    }

    /// - Parameters:
    ///   - read: one node's attributes, or nil when it is gone or its app did not answer.
    ///   - value: a listed node's value (never called for a password field).
    ///   - isOpenContainer: true for a node that is also a root marked `isOpenContainer`.
    ///   - dialogText: the title and text of a dialog node, for the safety gate.
    ///   - parallel: runs `body(0..<n)` at once and returns when all are done.
    public static func walk<Ref>(
        roots: [ScanRoot<Ref>],
        limits: Limits = Limits(),
        read: @escaping (Ref) -> ScanAttrs<Ref>?,
        value: @escaping (Ref) -> String?,
        isOpenContainer: (Ref) -> Bool = { _ in false },
        dialogText: (Ref, String) -> String = { _, title in title },
        now: () -> Double = { ProcessInfo.processInfo.systemUptime },
        parallel: (Int, @escaping (Int) -> Void) -> Void = { n, body in DispatchQueue.concurrentPerform(iterations: n, execute: body) }
    ) -> ScanResult<Ref> {
        var out = ScanResult<Ref>()
        var level = roots.enumerated().map { i, r in
            Pending(ref: r.ref, ancestor: "", dialog: r.dialog, layer: r.layer, clip: r.clip, isRoot: r.isOpenContainer, owner: nil, root: i)
        }
        let start = now()
        let end = start + limits.deadline
        let contentEnd = start + limits.contentBudget
        /// Past the content budget: drop page content still to be read.
        func cutContent(_ pending: [Pending<Ref>]) -> [Pending<Ref>] {
            let kept = pending.filter { !$0.content }
            if kept.count < pending.count {
                out.capped = true
                out.contentCut = true
            }
            return kept
        }
        while !level.isEmpty {
            let room = limits.maxNodes - out.nodes
            let t = now()
            if room <= 0 || t >= end {
                out.capped = true
                break
            }
            if t >= contentEnd {
                level = cutContent(level)
                if level.isEmpty { break }
            }
            if level.count > room {
                out.capped = true
                level = Array(level.prefix(room))
            }
            // Read in chunks, the clock checked between them.
            var batch: [Pending<Ref>] = []
            var results: [(ScanAttrs<Ref>, String?)?] = []
            var rest = level[...]
            while !rest.isEmpty {
                var chunk = Array(rest.prefix(limits.chunk))
                rest = rest.dropFirst(chunk.count)
                if !batch.isEmpty {
                    let t = now()
                    if t >= end {
                        out.capped = true
                        break
                    }
                    if t >= contentEnd {
                        chunk = cutContent(chunk)
                        rest = cutContent(Array(rest))[...]
                        if chunk.isEmpty { continue }
                    }
                }
                let slots = Slots<(ScanAttrs<Ref>, String?)>(chunk.count)
                let part = chunk
                parallel(part.count) { i in
                    guard let a = read(part[i].ref) else { return }
                    var v: String?
                    if valueRoles.contains(a.role), !ElementContext.isSecure(role: a.role, subrole: a.subrole) { v = value(part[i].ref) }
                    slots.set(i, (a, v))
                }
                batch += part
                results += (0..<part.count).map { slots.get($0) }
            }
            out.nodes += batch.count
            var next: [Pending<Ref>] = []
            for (i, p) in batch.enumerated() {
                guard let (a, v) = results[i] else { continue }
                // An open container is walked once, from its own entry.
                if !p.isRoot, isOpenContainer(p.ref) { continue }
                if ElementContext.isSecure(role: a.role, subrole: a.subrole) {
                    if let f = a.frame, f.width > 1, f.height > 1 { out.secure.append(f) }
                    continue  // never listed, and nothing under it is read
                }
                var visible: CGRect?
                if let f = a.frame, f.width > 1, f.height > 1 {
                    let cut = f.intersection(p.clip)
                    // Off screen, or scrolled out of what it sits in: it and
                    // what is under it do not show.
                    if cut.isNull || cut.width < 1 || cut.height < 1 { continue }
                    visible = cut
                } else if a.role == "AXMenu" {
                    continue  // a closed menu has no frame: its items are not on screen
                }
                let layer = ElementContext.layer(role: a.role, subrole: a.subrole) ?? p.layer
                let own = a.title.isEmpty ? a.label : a.title
                let named = !(a.title.isEmpty && a.label.isEmpty && a.identifier.isEmpty && a.placeholder.isEmpty && (v ?? "").isEmpty)
                // A control with no words of its own is named by the text in it.
                let wordless = a.title.isEmpty && a.label.isEmpty && a.placeholder.isEmpty && (v ?? "").isEmpty
                var owner = p.owner
                if listed.contains(a.role), let visible, centreShows(a.frame, in: p.clip) {
                    let lists = named || ElementContext.listsUnnamed(pressable: pressRoles.contains(a.role), help: a.help, ancestor: p.ancestor)
                    let adopts = wordless && namedByContent.contains(a.role)
                    if lists || adopts {
                        var f = ScanFound(ref: p.ref, attrs: a, value: v, ancestor: p.ancestor, dialog: p.dialog, layer: layer,
                                          visible: visible, order: out.found.count)
                        f.needsName = !lists
                        f.root = p.root
                        if readRoles.contains(a.role) { f.owner = p.owner }
                        out.found.append(f)
                        if adopts { owner = out.found.count - 1 }
                    }
                }
                // Text fields hold no controls; a named button's children repeat its name.
                if textRoles.contains(a.role) || readRoles.contains(a.role) { continue }
                if leafWhenNamed.contains(a.role), !own.isEmpty { continue }
                // A menu bar item's menu is walked only while it is open.
                if a.role == "AXMenuBarItem", !a.selected { continue }
                if a.children.isEmpty { continue }
                let childAncestor = ElementContext.ancestor(role: a.role, ownName: own, inherited: p.ancestor)
                let childDialog = ElementContext.isDialog(role: a.role, subrole: a.subrole, title: own) ? dialogText(p.ref, own) : p.dialog
                var clip = p.clip
                if clipRoles.contains(a.role), let f = a.frame, f.width > 1, f.height > 1 { clip = clip.intersection(f) }
                if clip.isNull { continue }
                // What is open on top (a menu, a dialog) is never page content.
                let onTop = layer.map { ElementLayer.onTop.contains($0) } ?? false
                let content = !onTop && (p.content || contentRoles.contains(a.role))
                for c in a.children {
                    next.append(Pending(ref: c, ancestor: childAncestor, dialog: childDialog, layer: layer, clip: clip, isRoot: false,
                                        owner: owner, root: p.root, content: content))
                }
            }
            level = next
        }
        out.found = named(out.found)
        return out
    }

    /// Give each unnamed control the text inside it, and drop that text as
    /// a row of its own; drop a control that stayed without any name.
    static func named<Ref>(_ found: [ScanFound<Ref>]) -> [ScanFound<Ref>] {
        var found = found
        var texts: [Int: [String]] = [:]
        var taken = Set<Int>()
        for (i, f) in found.enumerated() {
            guard let o = f.owner, found.indices.contains(o) else { continue }
            let text = [f.attrs.title, f.attrs.label, f.value ?? ""].first { !$0.trimmingCharacters(in: .whitespaces).isEmpty } ?? ""
            guard !text.isEmpty, texts[o, default: []].count < innerTexts else { continue }
            texts[o, default: []].append(text)
            taken.insert(i)
        }
        for (o, parts) in texts {
            found[o].inner = String(parts.joined(separator: " ").prefix(ElementContext.nameLimit))
        }
        var out: [ScanFound<Ref>] = []
        for (i, f) in found.enumerated() where !taken.contains(i) {
            if f.needsName && f.inner.isEmpty { continue }
            var f = f
            f.order = out.count
            out.append(f)
        }
        return out
    }

    /// The point Flick would click (the frame's centre) is inside the clip.
    static func centreShows(_ frame: CGRect?, in clip: CGRect) -> Bool {
        guard let f = frame else { return false }
        return clip.contains(CGPoint(x: f.midX, y: f.midY))
    }

    /// One result per index, written from several threads.
    final class Slots<T>: @unchecked Sendable {
        private var items: [T?]
        private let lock = NSLock()
        init(_ n: Int) { items = Array(repeating: nil, count: n) }
        func set(_ i: Int, _ v: T) {
            lock.lock()
            items[i] = v
            lock.unlock()
        }
        func get(_ i: Int) -> T? {
            lock.lock()
            defer { lock.unlock() }
            return items[i]
        }
    }
}

/// Which elements of a whole-screen walk the model gets, and in what order,
/// when there are more than the table holds. The cap is by relevance: what
/// is on top first, then what the user can act on in the app in front, the
/// menu bar and the Dock, and text and images last. Never by how long the
/// read took.
public enum ScreenRanking {
    public static let defaultLimit = 150
    /// Rows kept for the menu bar and the Dock when the app alone would fill the table.
    public static let menuBarReserve = 14
    public static let dockReserve = 24
    /// Text and images are context: at most this share of a full table.
    public static let textShare = 0.4

    /// 0 on top, 1 the focused element, 2 controls of the app, 3 the menu
    /// bar, 4 the Dock, 5 disabled controls, 6 text and images.
    public static func group(layer: String?, actionable: Bool, enabled: Bool, focused: Bool) -> Int {
        if let l = layer, ElementLayer.onTop.contains(l) { return actionable ? 0 : 6 }
        if layer == ElementLayer.menuBar { return 3 }
        if layer == ElementLayer.dock { return 4 }
        if !actionable { return 6 }
        if focused { return 1 }
        return enabled ? 2 : 5
    }

    /// The entries to list, numbered from 1, and whether any were cut.
    /// Within a group: reading order (top to bottom in rows of 8 px, left to
    /// right), then discovery order.
    public static func numbered<Ref>(_ items: [ElementEntry<Ref>], limit: Int = defaultLimit) -> ([ElementEntry<Ref>], Bool) {
        func group(_ e: ElementEntry<Ref>) -> Int {
            Self.group(layer: e.info.layer, actionable: e.actionable, enabled: e.snapshot.enabled, focused: e.info.focused == true)
        }
        let sorted = items.enumerated().sorted { a, b in
            let ka = (group(a.element), a.element.info.y / 8, a.element.info.x, a.offset)
            let kb = (group(b.element), b.element.info.y / 8, b.element.info.x, b.offset)
            return ka < kb
        }.map(\.element)
        let limit = max(0, limit)
        var out: [ElementEntry<Ref>]
        if sorted.count <= limit {
            out = sorted
        } else {
            // More than fits: the menu bar and the Dock keep their rows, the
            // app's controls take the rest, and text fills what is left.
            var byGroup: [Int: [ElementEntry<Ref>]] = [:]
            for e in sorted { byGroup[group(e), default: []].append(e) }
            let bar = Array((byGroup[3] ?? []).prefix(menuBarReserve))
            let dock = Array((byGroup[4] ?? []).prefix(dockReserve))
            var room = limit - bar.count - dock.count
            var picked: [Int: [ElementEntry<Ref>]] = [3: bar, 4: dock]
            for g in [0, 1, 2, 5] {
                let take = Array((byGroup[g] ?? []).prefix(max(0, room)))
                picked[g] = take
                room -= take.count
            }
            picked[6] = Array((byGroup[6] ?? []).prefix(max(0, min(room, Int(Double(limit) * textShare)))))
            out = [0, 1, 2, 3, 4, 5, 6].flatMap { picked[$0] ?? [] }
        }
        for i in out.indices {
            out[i].info.n = i + 1
            out[i].info.enabled = out[i].snapshot.enabled ? nil : false
        }
        return (out, items.count > out.count)
    }
}

/// How Flick acts on a listed element in the foreground. Pure rules, so the
/// choice is tested without the Accessibility API.
public enum ElementAct {
    public enum Press: Equatable, Sendable {
        /// The real pointer glides to the element's centre and clicks.
        case pointer
        /// The element's own press action: used only where a click cannot
        /// reach it (covered or cut off) and the app offers the action.
        case axPress
        /// Neither can reach it.
        case unreachable
    }

    /// `hittable`: the point Flick would click is on screen and the element
    /// (or something inside it) is what a click there would hit.
    public static func press(hittable: Bool, hasPressAction: Bool) -> Press {
        if hittable { return .pointer }
        return hasPressAction ? .axPress : .unreachable
    }

    /// `type #N` replaces what a one-line field holds (a search box, an
    /// address bar): typing into the middle of old text is never what was
    /// asked. A multi-line text area keeps its text and gets the caret at
    /// its end.
    public static func replacesContent(role: String) -> Bool {
        role == "AXTextField" || role == "AXSearchField" || role == "AXComboBox"
    }

    /// May the element be acted on at where it is now although it moved
    /// since the table was read? Only when it kept its role and a name of
    /// its own: the page scrolled or the window moved under it, and the
    /// handle is still that element. An unnamed element that moved could be
    /// anything.
    public static func sameElementMoved(_ then: ElementSnapshot, _ now: ElementSnapshot) -> Bool {
        now.pid == then.pid && now.role == then.role && now.name == then.name
            && !then.name.replacingOccurrences(of: "\u{1F}", with: "").isEmpty
    }
}
