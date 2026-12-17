import ApplicationServices
import CoreGraphics
import Foundation
import FlickCore

/// Scrolling a window in the background through accessibility. On macOS 27
/// the window server drops wheel events posted to a process (pixel and line
/// units alike), so Background mode scrolls the scroll area under the point
/// itself: its page actions, else its scroll bar's value, else (web pages,
/// whose scroll area offers neither) by bringing the next element past the
/// edge into view. The real pointer and the front app never change.
public enum AXScroll {
    /// What scrolled, for the step's "observed" fields; nil when nothing
    /// under `point` could be scrolled this way (the caller posts events).
    public static func scroll(pid: pid_t, at point: CGPoint, dx: Int, dy: Int) -> [String: String]? {
        guard AXIsProcessTrusted(), dx != 0 || dy != 0 else { return nil }
        let app = AXNode.application(pid: pid)
        AXUIElementSetMessagingTimeout(app.element, 0.4)
        let debug = ProcessInfo.processInfo.environment["FLICK_AXSCROLL_DEBUG"] != nil
        func trace(_ s: @autoclosure () -> String) { if debug { FileHandle.standardError.write(("axscroll: " + s() + "\n").data(using: .utf8)!) } }
        guard let hit = app.elementOrDeepest(at: point) else { trace("no element at \(point)"); return nil }
        trace("hit \(hit.role) at \(point)")
        // OSEvent wheel amounts: points, positive = up / left (EventPlanner).
        let vertical = dy != 0
        let amount = Double(vertical ? dy : dx)
        let direction: ScrollPick.Direction = vertical ? (amount < 0 ? .down : .up) : (amount < 0 ? .right : .left)
        let pageActions: [String]
        switch direction {
        case .down: pageActions = ["AXScrollDownByPage"]
        case .up: pageActions = ["AXScrollUpByPage"]
        case .right: pageActions = ["AXScrollRightByPage"]
        case .left: pageActions = ["AXScrollLeftByPage"]
        }
        var node: AXNode? = hit
        var container: AXNode?
        var window: AXNode?
        for _ in 0..<12 {
            guard let n = node else { break }
            let role = n.role
            if role == "AXWindow" { window = n }
            trace("  up: \(role) actions=\(n.actions) frame=\(n.frame.map { "\($0)" } ?? "nil")")
            if role == "AXScrollArea" || role == "AXWebArea" {
                if container == nil || role == "AXScrollArea" && container?.role == "AXWebArea" { container = n }
                let extent = n.frame.map { Double(vertical ? $0.height : $0.width) } ?? 600
                let pages = ScrollPick.pages(points: amount, extent: extent)
                let available = Set(n.actions)
                for action in pageActions where available.contains(action) {
                    let before = marker(in: n, viewport: n.frame ?? .zero)
                    var ok = false
                    for _ in 0..<pages where n.perform(action) { ok = true }
                    // A page action can "succeed" and move nothing: then try the next way.
                    if ok, case let didMove = moved(before), didMove != false {
                        return ["ax_scroll": action, "pages": String(pages), "role": role, "moved": didMove == true ? "yes" : "unknown"]
                    }
                }
                // A scroll bar's value is 0...1: a page is about a quarter of a long document.
                let barAttr = vertical ? kAXVerticalScrollBarAttribute : kAXHorizontalScrollBarAttribute
                if let barRef = n.attr(barAttr), CFGetTypeID(barRef) == AXUIElementGetTypeID() {
                    let bar = AXNode(barRef as! AXUIElement)
                    if let cur = bar.attr(kAXValueAttribute) as? NSNumber {
                        let step = 0.25 * Double(pages) * (direction == .down || direction == .right ? 1 : -1)
                        let next = min(1, max(0, cur.doubleValue + step))
                        if next != cur.doubleValue, bar.set(kAXValueAttribute, NSNumber(value: next) as CFTypeRef) {
                            return ["ax_scroll": "scrollbar", "from": String(format: "%.2f", cur.doubleValue),
                                    "to": String(format: "%.2f", next), "role": role]
                        }
                    }
                }
            }
            node = n.parent
        }
        guard var area = container, area.frame != nil else {
            trace("no scroll area above the hit"); return nil
        }
        if nodeCount(area, limit: 24) < 24 {
            // A Chromium or Electron page shows its content to accessibility
            // only once asked (AXManualAccessibility, set back when the
            // session ends): ask, and give it a moment to build the tree.
            SecureFieldMask.enableManualAccessibility(pid: pid, force: true)
            Thread.sleep(forTimeInterval: 0.3)
            // The point can also land in a small page layered over the real
            // one (a browser's popup): scroll the fullest page under it.
            if nodeCount(area, limit: 24) < 24, let w = window, let fuller = fullestWebArea(in: w, at: point) {
                trace("using the fullest web area under the point")
                area = fuller
            }
        }
        guard let viewport = area.frame, viewport.width > 0, viewport.height > 0 else { return nil }
        let pages = ScrollPick.pages(points: amount, extent: Double(vertical ? viewport.height : viewport.width))
        let before = marker(in: area, viewport: viewport)
        var steps = 0
        for _ in 0..<pages {
            guard let target = nextOffscreen(in: area, viewport: viewport, direction: direction),
                  target.perform("AXScrollToVisible") else { break }
            steps += 1
            if pages > 1 { Thread.sleep(forTimeInterval: 0.05) }  // let the frames update before the next page
        }
        guard steps > 0 else { trace("no element past the edge to scroll into view"); return nil }
        let didMove = moved(before)
        trace("AXScrollToVisible x\(steps), moved=\(String(describing: didMove))")
        if didMove == false { return nil }  // nothing moved: the caller posts wheel events
        return ["ax_scroll": "AXScrollToVisible", "pages": String(steps), "role": area.role,
                "moved": didMove == true ? "yes" : "unknown"]
    }

    /// The web area under `point` in `window` with the most content (bounded search).
    static func fullestWebArea(in window: AXNode, at point: CGPoint) -> AXNode? {
        var queue: [(AXNode, Int)] = window.children.map { ($0, 1) }
        var head = 0
        var best: (AXNode, Int)?
        while head < queue.count && head < 600 {
            let (n, depth) = queue[head]
            head += 1
            if n.role == "AXWebArea" {
                if let f = n.frame, f.contains(point) {
                    let size = nodeCount(n, limit: 200)
                    if best == nil || size > best!.1 { best = (n, size) }
                }
                continue  // not into the page itself
            }
            if depth < 14 { queue.append(contentsOf: n.children.map { ($0, depth + 1) }) }
        }
        return best.flatMap { $0.1 >= 24 ? $0.0 : nil }
    }

    /// How many nodes are under `area`, counting up to `limit`.
    static func nodeCount(_ area: AXNode, limit: Int) -> Int {
        var queue = area.children
        var n = 0
        while !queue.isEmpty && n < limit {
            n += 1
            queue.append(contentsOf: queue.removeFirst().children)
        }
        return n
    }

    /// An element of the content inside `area` and where it is now: content
    /// that scrolled moves it. Never one the size of the viewport (the web
    /// area itself, a page-wide wrapper): those stay put while content moves.
    static func marker(in area: AXNode, viewport: CGRect) -> (AXNode, CGRect)? {
        var queue = area.children
        var seen = 0
        while !queue.isEmpty && seen < 80 {
            let n = queue.removeFirst()
            seen += 1
            if let r = n.frame, r.width > 0, r.height > 0, r.height < viewport.height * 0.8,
               r.intersects(viewport), n.role != "AXScrollBar" {
                return (n, r)
            }
            queue.append(contentsOf: n.children)
        }
        return nil
    }

    /// Whether the marker moved: nil when there was none to compare. Web
    /// views update frames a moment after the scroll, so it looks twice.
    static func moved(_ before: (AXNode, CGRect)?) -> Bool? {
        guard let (node, rect) = before else { return nil }
        for wait in [0.05, 0.2] {
            Thread.sleep(forTimeInterval: wait)
            if let now = node.frame, now != rect { return true }
            if node.frame == nil { return true }  // scrolled out of the tree
        }
        return false
    }

    /// Breadth first, bounded: the element whose scrolling into view moves
    /// the content about a page (ScrollPick.pageTarget). Frames only: asking
    /// each node for its actions costs a round trip and ran out the time.
    static func nextOffscreen(in area: AXNode, viewport: CGRect, direction: ScrollPick.Direction) -> AXNode? {
        var queue: [(AXNode, Int)] = area.children.map { ($0, 1) }
        var head = 0
        var nodes: [AXNode] = []
        var rects: [CGRect] = []
        let deadline = Date().addingTimeInterval(1.0)
        while head < queue.count && head < 1500 && Date() < deadline {
            let (n, depth) = queue[head]
            head += 1
            if let r = n.frame, r.width > 0, r.height > 0, r.height < viewport.height {
                nodes.append(n)
                rects.append(r)
            }
            if depth < 24 { queue.append(contentsOf: n.children.map { ($0, depth + 1) }) }
        }
        if ProcessInfo.processInfo.environment["FLICK_AXSCROLL_DEBUG"] != nil {
            let below = rects.filter { $0.minY >= viewport.maxY - 4 }.count
            FileHandle.standardError.write("axscroll: searched \(head) nodes in \(String(format: "%.2f", 1.0 - deadline.timeIntervalSinceNow)) s, \(rects.count) framed, \(below) below the viewport \(viewport)\n".data(using: .utf8)!)
        }
        return ScrollPick.pageTarget(viewport: viewport, candidates: rects, direction: direction).map { nodes[$0] }
    }
}
