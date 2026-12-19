import AppKit
import ApplicationServices
import FlickCore

/// Answers `ax.query` with `at`: the one element a click at a point would
/// press, read now. Call it off the main thread.
enum PointQuery {
    /// How long one Accessibility call to the app may take. The brain waits
    /// a second for the answer and then checks the click without it.
    static let callTimeout: Float = 0.15
    /// Time for looking below a window or group the hit test stopped at.
    static let refineBudget = 0.1
    static let containers: Set<String> = [
        "AXApplication", "AXWindow", "AXGroup", "AXToolbar", "AXTabGroup", "AXScrollArea", "AXSplitGroup", "AXLayoutArea",
    ]

    /// `only`: answer only an element of this process (a session with a
    /// target app). Flick's own windows never count: its clicks pass through them.
    static func element(at p: CGPoint, mapping m: Mapping, only: pid_t?,
                        own: pid_t = ProcessInfo.processInfo.processIdentifier) -> AXElementInfo? {
        guard let hit = hit(at: p, own: own), only == nil || hit.pid == only else { return nil }
        guard let n = PointTarget.pick(from: refine(hit, at: p)) else { return nil }
        let role = n.role, subrole = n.subrole, title = n.title
        let f = (n.frame ?? CGRect(x: p.x, y: p.y, width: 1, height: 1))
            .intersection(CGRect(x: m.display.x, y: m.display.y, width: m.display.widthPt, height: m.display.heightPt))
        guard !f.isNull, let a = m.toShot(f.minX, f.minY), let b = m.toShot(max(f.minX, f.maxX - 0.5), max(f.minY, f.maxY - 0.5))
        else { return nil }
        let help = String((n.string(kAXHelpAttribute) ?? "").prefix(ElementContext.nameLimit))
        var info = AXElementInfo(role: AXSearch.reportedRole(role: role, subrole: subrole), title: title.nilIfEmpty,
                             label: PointTarget.label(n.label, title: title, subrole: subrole).nilIfEmpty,
                             id: n.identifier.nilIfEmpty, x: a.x, y: a.y, w: max(1, b.x - a.x), h: max(1, b.y - a.y),
                             enabled: n.enabled ? nil : false, help: help.nilIfEmpty,
                             dialog: ElementContext.inheritedDialogText(n).nilIfEmpty)
        if ["AXTextField", "AXTextArea", "AXSearchField"].contains(role), n.enabled,
           !AXSearch.isSecure(role: role, subrole: subrole),
           Apps.frontmost?.processIdentifier == hit.pid,
           let focused = AXNode.application(pid: hit.pid).focused, CFEqual(focused.element, n.element) {
            info.focused = true
        }
        if SystemPrompt.owns(hit.pid) {
            info.system = true
            if SystemPrompt.asksForSecret(n, pid: hit.pid) { info.secret = true }
        }
        return info
    }

    /// The element a click reaches: what the system finds at the point, or,
    /// when that is Flick's own window, what the app below it finds there.
    static func hit(at p: CGPoint, own: pid_t) -> AXNode? {
        if let pid = Executor.pidUnder(p), pid != own { return inApp(pid, at: p) }
        return Apps.pidAt(p, excluding: [own]).flatMap { inApp($0, at: p) }
    }

    private static func inApp(_ pid: pid_t, at p: CGPoint) -> AXNode? {
        let app = AXNode.application(pid: pid)
        AXUIElementSetMessagingTimeout(app.element, callTimeout)
        return app.element(at: p)
    }

    /// Some apps answer with a window or group: walk down to the smallest
    /// element that holds the point, within `refineBudget`.
    static func refine(_ hit: AXNode, at p: CGPoint) -> AXNode {
        guard containers.contains(hit.role) else { return hit }
        let deadline = Date().addingTimeInterval(refineBudget)
        var best = hit, area = CGFloat.infinity
        var stack = [hit]
        while let n = stack.popLast(), Date() < deadline {
            for c in n.children where c.frame?.contains(p) ?? false {
                let f = c.frame ?? .zero
                if f.width * f.height <= area { (best, area) = (c, f.width * f.height) }
                stack.append(c)
            }
        }
        return best
    }
}
