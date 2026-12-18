import CoreGraphics
import Foundation
import Testing
@testable import FlickCore

/// The whole-screen element walk, on a fake tree: what shows is listed, what
/// is scrolled away or behind a password field is never read, and a full
/// table is cut by relevance.
@Suite struct ElementScanTests {
    /// Nodes by id, and which of them the walk read.
    final class Tree: @unchecked Sendable {
        var nodes: [Int: ScanAttrs<Int>] = [:]
        var values: [Int: String] = [:]
        private var readIDs: [Int] = []
        private var valueIDs: [Int] = []
        private let lock = NSLock()

        func add(_ id: Int, _ role: String, _ frame: CGRect?, _ title: String = "", children: [Int] = [],
                 _ edit: (inout ScanAttrs<Int>) -> Void = { _ in }) {
            var a = ScanAttrs<Int>()
            a.role = role
            a.title = title
            a.frame = frame
            a.children = children
            edit(&a)
            nodes[id] = a
        }

        func read(_ id: Int) -> ScanAttrs<Int>? {
            lock.lock()
            readIDs.append(id)
            lock.unlock()
            return nodes[id]
        }

        func value(_ id: Int) -> String? {
            lock.lock()
            valueIDs.append(id)
            lock.unlock()
            return values[id]
        }

        var reads: Set<Int> { lock.lock(); defer { lock.unlock() }; return Set(readIDs) }
        var valueReads: Set<Int> { lock.lock(); defer { lock.unlock() }; return Set(valueIDs) }
    }

    let screen = CGRect(x: 0, y: 0, width: 1000, height: 800)

    func rect(_ x: Double, _ y: Double, _ w: Double, _ h: Double) -> CGRect { CGRect(x: x, y: y, width: w, height: h) }

    /// One level after the other on this thread, so the order is the tree's.
    func scan(_ t: Tree, roots: [ScanRoot<Int>]? = nil, limits: ElementScan.Limits = .init()) -> ScanResult<Int> {
        ElementScan.walk(roots: roots ?? [ScanRoot(1, clip: screen)], limits: limits,
                         read: { t.read($0) }, value: { t.value($0) },
                         parallel: { n, body in for i in 0..<n { body(i) } })
    }

    func names(_ r: ScanResult<Int>) -> [String] {
        r.found.map { $0.attrs.title.isEmpty ? $0.inner : $0.attrs.title }
    }

    @Test func listsWhatShowsAndNeverReadsWhatIsScrolledAway() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Notes", children: [2, 3])
        t.add(2, "AXButton", rect(10, 10, 80, 30), "Save")
        t.add(3, "AXScrollArea", rect(0, 100, 1000, 400), children: [4, 5, 6])
        t.add(4, "AXLink", rect(10, 150, 100, 20), "Visible")
        t.add(5, "AXLink", rect(10, 900, 100, 20), "Below the fold")
        t.add(6, "AXGroup", rect(10, 600, 100, 100), children: [7])
        t.add(7, "AXButton", rect(20, 610, 50, 20), "Hidden")
        let r = scan(t)
        #expect(names(r) == ["Save", "Visible"])
        #expect(!r.capped && r.secure.isEmpty)
        // The group is outside its scroll area: nothing under it was asked for.
        #expect(!t.reads.contains(7))
        // What shows of an element is cut to what it sits in.
        #expect(r.found[1].visible == rect(10, 150, 100, 20))
    }

    @Test func anElementCutByItsScrollAreaIsListedOnlyWhileItsCentreShows() {
        let t = Tree()
        t.add(1, "AXScrollArea", rect(0, 0, 400, 100), children: [2, 3])
        t.add(2, "AXButton", rect(10, 70, 80, 40), "Half out")  // centre at y 90: shows
        t.add(3, "AXButton", rect(110, 95, 80, 40), "Mostly out")  // centre at y 115: a click would miss
        let r = scan(t)
        #expect(names(r) == ["Half out"])
        #expect(r.found[0].visible == rect(10, 70, 80, 30))
    }

    @Test func aPasswordFieldIsNeverListedAndNothingUnderItIsRead() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Sign in", children: [2, 3, 5])
        t.add(2, "AXTextField", rect(10, 10, 200, 24), "User")
        t.add(3, "AXTextField", rect(10, 50, 200, 24), "Password", children: [4]) { $0.subrole = "AXSecureTextField" }
        t.add(4, "AXStaticText", rect(12, 52, 80, 20), "typed")
        t.add(5, "AXButton", rect(10, 90, 80, 30), "Sign in")
        t.values = [2: "sam", 3: "hunter2"]
        let r = scan(t)
        #expect(names(r) == ["User", "Sign in"])
        #expect(r.found[0].value == "sam")
        #expect(r.secure == [rect(10, 50, 200, 24)])  // the mask covers it
        #expect(!t.reads.contains(4))
        #expect(!t.valueReads.contains(3))  // its value is never asked for
    }

    @Test func anUnnamedControlTakesTheTextInsideIt() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Shop", children: [2, 4, 5])
        t.add(2, "AXButton", rect(10, 10, 120, 30), children: [3])
        t.add(3, "AXStaticText", rect(20, 15, 80, 20), "Checkout")
        t.add(4, "AXButton", rect(200, 10, 30, 30))  // no name and nothing in it: not listed
        t.add(5, "AXButton", rect(300, 10, 80, 30), "Help", children: [6])
        t.add(6, "AXStaticText", rect(310, 15, 40, 20), "Help")
        let r = scan(t)
        #expect(r.found.map(\.attrs.role) == ["AXButton", "AXButton"])
        #expect(names(r) == ["Checkout", "Help"])
        #expect(r.found.map(\.order) == [0, 1])
        // A named button's children repeat its name: they are not read.
        #expect(!t.reads.contains(6))
    }

    @Test func aMenuIsWalkedOnlyWhileItIsOpen() {
        func bar(open: Bool) -> Tree {
            let t = Tree()
            t.add(1, "AXMenuBar", rect(0, 0, 1000, 24), children: [2, 5])
            t.add(2, "AXMenuBarItem", rect(40, 0, 40, 24), "File", children: [3]) { $0.selected = open }
            t.add(3, "AXMenu", open ? rect(40, 24, 200, 300) : nil, children: [4])
            t.add(4, "AXMenuItem", rect(40, 30, 200, 20), "New Window")
            t.add(5, "AXMenuBarItem", rect(80, 0, 40, 24), "Edit")
            return t
        }
        let root = [ScanRoot(1, layer: ElementLayer.menuBar, clip: screen)]
        let closed = bar(open: false)
        let shut = scan(closed, roots: root)
        #expect(names(shut) == ["File", "Edit"])
        #expect(shut.found.allSatisfy { $0.layer == ElementLayer.menuBar })
        #expect(!closed.reads.contains(3))
        let opened = scan(bar(open: true), roots: root)
        #expect(names(opened) == ["File", "Edit", "New Window"])
        #expect(opened.found[2].layer == "menu")  // on top: listed first
        #expect(opened.found[0].attrs.selected)
    }

    @Test func aBrokenTreeStopsAtTheNodeLimit() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Many", children: Array(2...60))
        for i in 2...60 { t.add(i, "AXButton", rect(Double(i) * 10, 10, 8, 8), "b\(i)") }
        let r = scan(t, limits: .init(maxNodes: 10, deadline: 5))
        #expect(r.capped && r.nodes == 10 && r.found.count == 9)
        let whole = scan(t)
        #expect(!whole.capped && whole.found.count == 59)
    }

    @Test func theDeadlineStopsAnAppThatDoesNotAnswer() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Slow", children: [2])
        t.add(2, "AXButton", rect(10, 10, 80, 30), "Late")
        var clock = 0.0
        let r = ElementScan.walk(roots: [ScanRoot(1, clip: screen)], limits: .init(maxNodes: 100, deadline: 1),
                                 read: { t.read($0) }, value: { t.value($0) },
                                 now: { clock += 0.6; return clock },
                                 parallel: { n, body in for i in 0..<n { body(i) } })
        #expect(r.capped && r.found.isEmpty)  // the window was read, its button was not
        #expect(!t.reads.contains(2))
    }

    /// A very long page on a busy Mac: past the content budget the page is
    /// no longer read, but the app's own controls around it (a toolbar
    /// button deeper than the page's first links) and an open menu still are.
    @Test func aLongPageIsCutAtItsBudgetAndTheAppsControlsStay() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Browser", children: [2, 3, 4])
        t.add(2, "AXToolbar", rect(0, 0, 1000, 40), children: [5])
        t.add(5, "AXGroup", rect(0, 0, 1000, 40), children: [6])
        t.add(6, "AXGroup", rect(0, 0, 1000, 40), children: [7])
        t.add(7, "AXButton", rect(10, 10, 20, 20), "Reload")
        t.add(3, "AXScrollArea", rect(0, 40, 1000, 760), children: [8])
        t.add(8, "AXWebArea", rect(0, 40, 1000, 760), "Page", children: Array(100..<700))
        for i in 100..<700 { t.add(i, "AXLink", rect(Double(i % 40) * 25, 50 + Double(i / 40) * 40, 20, 20), "link\(i)") }
        t.add(4, "AXMenu", rect(300, 100, 200, 300), children: [9])
        t.add(9, "AXMenuItem", rect(310, 110, 180, 20), "Copy")
        // Each look at the clock is 0.1 s later: the budget ends while the
        // page's links are read, a chunk at a time.
        var clock = 0.0
        let r = ElementScan.walk(roots: [ScanRoot(1, clip: screen)], limits: .init(contentBudget: 0.55, chunk: 100),
                                 read: { t.read($0) }, value: { t.value($0) },
                                 now: { clock += 0.1; return clock },
                                 parallel: { n, body in for i in 0..<n { body(i) } })
        let listed = Set(names(r))
        #expect(r.contentCut && r.capped)
        #expect(listed.contains("Reload") && listed.contains("Copy"))
        let links = listed.filter { $0.hasPrefix("link") }
        #expect(!links.isEmpty && links.count < 600)
        #expect(links.contains("link100"))  // the top of the page was read first
        #expect(!t.reads.contains(699))
        // With time to spare the whole page is listed and nothing is cut.
        let whole = scan(t)
        #expect(!whole.contentCut && !whole.capped && Set(names(whole)).filter { $0.hasPrefix("link") }.count == 600)
    }

    @Test func levelsReadInParallelGiveTheSameList() {
        let t = Tree()
        t.add(1, "AXWindow", screen, "Wide", children: Array(2...200))
        for i in 2...200 { t.add(i, "AXButton", rect(Double(i % 50) * 20, Double(i / 50) * 40 + 10, 18, 18), "b\(i)") }
        let serial = scan(t)
        let parallel = ElementScan.walk(roots: [ScanRoot(1, clip: screen)], read: { t.read($0) }, value: { t.value($0) })
        #expect(names(parallel) == names(serial) && parallel.found.count == 199)
    }

    // ------------------------------------------------------------- ranking

    func entry(_ name: String, role: String = "AXButton", x: Int = 0, y: Int = 0, layer: String? = nil,
               enabled: Bool = true, focused: Bool = false) -> ElementEntry<Int> {
        let info = AXElementInfo(role: role, title: name, x: x, y: y, w: 10, h: 10, layer: layer, focused: focused ? true : nil)
        let snap = ElementSnapshot(role: role, name: name, frame: [Double(x), Double(y), 10, 10], enabled: enabled, pid: 1)
        return ElementEntry(info: info, actionable: ElementScan.actionable.contains(role), snapshot: snap, ref: 0)
    }

    @Test func whatIsOnTopComesFirstAndTextLast() {
        let items = [
            entry("Welcome", role: "AXStaticText", y: 0),
            entry("Notes", role: "AXDockItem", y: 700, layer: ElementLayer.dock),
            entry("File", role: "AXMenuBarItem", layer: ElementLayer.menuBar),
            entry("Later", y: 40, enabled: false),
            entry("Save", y: 80),
            entry("Search", role: "AXTextField", y: 120, focused: true),
            entry("Delete", y: 300, layer: "dialog"),
        ]
        let (out, cut) = ScreenRanking.numbered(items)
        #expect(out.map { $0.info.title ?? "" } == ["Delete", "Search", "Save", "File", "Notes", "Later", "Welcome"])
        #expect(out.map { $0.info.n ?? 0 } == Array(1...7) && !cut)
        #expect(out[5].info.enabled == false && out[0].info.enabled == nil)
    }

    @Test func aFullTableKeepsTheMenuBarAndTheDockAndCutsText() {
        var items: [ElementEntry<Int>] = []
        for i in 0..<200 { items.append(entry("b\(i)", x: i, y: 100)) }
        for i in 0..<100 { items.append(entry("t\(i)", role: "AXStaticText", x: i, y: 200)) }
        for i in 0..<20 { items.append(entry("m\(i)", role: "AXMenuBarItem", x: i, layer: ElementLayer.menuBar)) }
        for i in 0..<30 { items.append(entry("d\(i)", role: "AXDockItem", x: i, y: 700, layer: ElementLayer.dock)) }
        let (out, cut) = ScreenRanking.numbered(items)
        func count(_ prefix: String) -> Int { out.filter { ($0.info.title ?? "").hasPrefix(prefix) }.count }
        #expect(cut && out.count == ScreenRanking.defaultLimit)
        #expect(count("m") == ScreenRanking.menuBarReserve && count("d") == ScreenRanking.dockReserve)
        #expect(count("b") == ScreenRanking.defaultLimit - ScreenRanking.menuBarReserve - ScreenRanking.dockReserve)
        #expect(count("t") == 0)
        // Few controls: text fills the room, up to its share.
        let few = Array(items[0..<20]) + Array(items[200..<300]) + Array(items[300...])
        let (thin, _) = ScreenRanking.numbered(few)
        let texts = thin.filter { $0.info.role == "AXStaticText" }.count
        #expect(texts == Int(Double(ScreenRanking.defaultLimit) * ScreenRanking.textShare))
        #expect(thin.filter { $0.info.role == "AXButton" }.count == 20)
    }

    // ---------------------------------------------------------------- acting

    @Test func aPressIsARealClickUnlessTheElementCannotBeReached() {
        #expect(ElementAct.press(hittable: true, hasPressAction: true) == .pointer)
        #expect(ElementAct.press(hittable: true, hasPressAction: false) == .pointer)
        #expect(ElementAct.press(hittable: false, hasPressAction: true) == .axPress)
        #expect(ElementAct.press(hittable: false, hasPressAction: false) == .unreachable)
    }

    @Test func typingReplacesAOneLineFieldAndAppendsToATextArea() {
        #expect(ElementAct.replacesContent(role: "AXTextField"))
        #expect(ElementAct.replacesContent(role: "AXSearchField"))
        #expect(ElementAct.replacesContent(role: "AXComboBox"))
        #expect(!ElementAct.replacesContent(role: "AXTextArea"))
    }

    @Test func aMovedElementIsStillItselfOnlyWithANameOfItsOwn() {
        func snap(_ name: String, y: Double, role: String = "AXLink", pid: Int32 = 7) -> ElementSnapshot {
            ElementSnapshot(role: role, name: name, frame: [10, y, 80, 20], enabled: true, pid: pid)
        }
        #expect(ElementAct.sameElementMoved(snap("Docs", y: 100), snap("Docs", y: 420)))  // the page scrolled
        #expect(!ElementAct.sameElementMoved(snap("Docs", y: 100), snap("Blog", y: 420)))
        #expect(!ElementAct.sameElementMoved(snap("Docs", y: 100), snap("Docs", y: 420, role: "AXButton")))
        #expect(!ElementAct.sameElementMoved(snap("Docs", y: 100), snap("Docs", y: 420, pid: 8)))
        #expect(!ElementAct.sameElementMoved(snap("", y: 100), snap("", y: 420)))  // unnamed: could be anything
    }
}
