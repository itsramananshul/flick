import AppKit
import ApplicationServices
import FlickCore

/// Whole-screen Drive: acting on a listed element (`press #N`, `type #N`,
/// `focus #N`) in the foreground, as a person would. The real pointer glides
/// to the element's centre and clicks; text is typed with the keyboard.
/// Accessibility finds the element, tells whether it took focus and reads
/// the result back. Its own press action is used only where a click cannot
/// reach the element (another app's window covers it) and the app offers it.
extension Executor {
    /// How long a clicked field gets to take keyboard focus.
    static let focusWait = 0.35
    /// How long a typed field gets to show the text when it is read back.
    static let readBackWait = 0.25
    /// The end of a field's text that goes back to the brain after typing.
    static let fieldTail = 200

    /// The process whose element Accessibility finds under `p`: the one a
    /// click there reaches. nil when the system does not say.
    public static func pidUnder(_ p: CGPoint) -> pid_t? {
        var el: AXUIElement?
        guard AXUIElementCopyElementAtPosition(AXUIElementCreateSystemWide(), Float(p.x), Float(p.y), &el) == .success, let el else {
            return nil
        }
        var pid: pid_t = 0
        return AXUIElementGetPid(el, &pid) == .success ? pid : nil
    }

    /// A window of another process lies over the point. Is the click still
    /// `pid`'s? A see-through window that passes clicks on (a screen pen, a
    /// recorder's frame, a second Flick's overlay) is in the window list like
    /// any other, and counting it as a cover refused every element on screen.
    /// What a click reaches is what Accessibility finds at the point: only
    /// when that is `pid`'s own element does the click go ahead.
    static func reachesThroughCover(_ pid: pid_t, at p: CGPoint, under: (CGPoint) -> pid_t? = pidUnder) -> Bool {
        under(p) == pid
    }

    /// Would a click at `p` land in `pid`'s own window? The same window
    /// stack Private Drive checks clicks against (`clickStack`), then, when
    /// another process's window is over the point, what is really under it.
    public static func pointBelongs(to pid: pid_t, at p: CGPoint, own: pid_t) -> Bool {
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return true  // the window list is unavailable: let the click try
        }
        let primary = NSScreen.screens.first?.frame.height ?? 0
        let dock = dockArea(screens: NSScreen.screens.map { ($0.frame, $0.visibleFrame) }, primaryHeight: primary)
        // Flick's own windows (the strip, the overlay, the drawing layer)
        // never count as covering an element: they are see-through, and the
        // parts that take clicks (the pill) let Flick's own input through
        // (`OwnWindows.passThrough`, `ownWindowClear`).
        let others = info.filter { ($0[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value != own }
        let stack = clickStack(others, target: pid, own: own, ownClickThrough: [], dock: dock)
        if stack.first(where: { $0.contains(Double(p.x), Double(p.y)) })?.isTarget ?? false { return true }
        return reachesThroughCover(pid, at: p)
    }

    /// `axOnly` (the brain's fast safety path, text fields only): the field
    /// gets the keyboard through its focus action and is never clicked; when
    /// that fails the line is refused with `ax_focus_failed` and the brain
    /// checks it the normal way before sending it again.
    func driveElement(_ cmd: Command, node: AXNode, now: ElementSnapshot, layer: String?, mapping: Mapping?,
                      axOnly: Bool = false) -> ExecOutcome {
        func fail(_ why: String, _ detail: String? = nil) -> ExecOutcome {
            ExecOutcome(ok: false, error: why, via: "none", observed: detail.map { ["detail": $0] } ?? [:])
        }
        let pid = now.pid
        guard let c = now.center, let m = mapping else { return fail("no_frame_mapping") }
        let point = CGPoint(x: c.x, y: c.y)
        let shot = m.toShot(c.x, c.y)
        // The menu bar and the Dock are drawn by the system over every app:
        // a click on them always lands.
        let systemLayer = layer == ElementLayer.menuBar || layer == ElementLayer.dock
        let hittable = shot != nil && (systemLayer || (hitCheck ?? { Self.pointBelongs(to: $0, at: $1, own: self.ownPID) })(pid, point))
        let t = clock.now()

        func click() -> ExecOutcome {
            guard let shot else { return fail("stale_target", "element is off screen") }
            var out = execute(.click(x: shot.x, y: shot.y, button: .left, count: 1), mapping: m)
            out.cursor = point
            return out
        }
        func axFocus() -> Bool {
            guard node.set(kAXFocusedAttribute, kCFBooleanTrue) else { return false }
            lastFocused = node
            return true
        }
        func isFocused() -> Bool { (node.attr(kAXFocusedAttribute) as? Bool) == true }
        /// Click the field (or use its focus action when a click cannot reach
        /// it) and wait until it has the keyboard.
        func focusField() -> ExecOutcome? {
            if frontmostPID() == pid, isFocused() {
                lastFocused = node
                return nil
            }
            if axOnly {
                guard frontmostPID() == pid, axFocus() else { return Self.axFocusFailed }
                let deadline = Date().addingTimeInterval(Self.focusWait)
                while !isFocused(), Date() < deadline { usleep(15_000) }
                return isFocused() ? nil : Self.axFocusFailed
            }
            if hittable {
                let out = click()
                guard out.ok else { return out }
            } else if !axFocus() {
                return fail("covered_target", "another window covers the field and it refused focus")
            }
            let deadline = Date().addingTimeInterval(Self.focusWait)
            while !isFocused(), Date() < deadline { usleep(15_000) }
            if !isFocused() { _ = axFocus() }
            lastFocused = node
            return nil
        }

        if axOnly && !node.isText { return Self.axFocusFailed }
        switch cmd {
        case .pressElement:
            if node.isText {
                if let failed = focusField() { return failed }
                return ExecOutcome(ok: true, via: hittable && !axOnly ? "hid-events" : "ax-focus", postedAt: t, observed: node.summary,
                                   cursor: point)
            }
            switch ElementAct.press(hittable: hittable, hasPressAction: node.actions.contains(kAXPressAction)) {
            case .pointer:
                var out = click()
                if out.ok { out.observed.merge(node.summary) { a, _ in a } }
                return out
            case .axPress:
                guard node.perform(kAXPressAction) else { return fail("covered_target", "another window covers it and its press action failed") }
                return ExecOutcome(ok: true, via: "ax-press", postedAt: t, observed: node.summary, cursor: point)
            case .unreachable:
                return fail("covered_target", "another window covers it; bring its window forward first")
            }
        case .focusElement:
            if node.isText || hittable {
                if node.isText {
                    if let failed = focusField() { return failed }
                } else {
                    let out = click()
                    guard out.ok else { return out }
                }
                return ExecOutcome(ok: true, via: "hid-events", postedAt: t, observed: node.summary, cursor: point)
            }
            if axFocus() { return ExecOutcome(ok: true, via: "ax-focus", postedAt: t, observed: node.summary, cursor: point) }
            return fail("covered_target", "another window covers it and it refused focus")
        case .setElement(_, let value):
            return setValue(value, of: node, frame: now.frame, mapping: m, clicks: hittable)
        case .typeElement(_, let text):
            if let failed = focusField() { return failed }
            // Keys go to the app in front and to whatever has the keyboard
            // there: it must be this app, and a text field.
            guard waitFrontmost(pid) else {
                return fail("off_target_element", "its app did not come to the front; nothing was typed")
            }
            // A wrapper (a search box) may hand the keyboard to the field inside it.
            var field = node
            if !isFocused() {
                guard !axOnly, let f = AXNode.application(pid: pid).focused, f.isText, !f.isSecure else {
                    if axOnly { return Self.axFocusFailed }
                    return fail("not_focused", "the field did not take the keyboard; nothing was typed")
                }
                field = f
            }
            let handle = AXTextField(field)
            let before = handle.readValue() ?? ""
            let length = (before as NSString).length
            if length > 0 {
                if ElementAct.replacesContent(role: now.role) {
                    // Select what the field holds, so the text replaces it.
                    if !(handle.setRange(NSRange(location: 0, length: length)) && handle.readRange()?.length == length) {
                        let all = execute(.press(keys: ["cmd", "a"]), mapping: m)
                        guard all.ok else { return all }
                    }
                } else if !(handle.setRange(NSRange(location: length, length: 0)) && handle.readRange()?.location == length) {
                    let end = execute(.press(keys: ["cmd", "down"]), mapping: m)
                    guard end.ok else { return end }
                }
            }
            var out = execute(.type(text: text), mapping: m)
            guard out.ok else { return out }
            out.cursor = point
            // Read the field back, so the brain knows what it holds now.
            let want = Self.normalizeAXText(text)
            let deadline = Date().addingTimeInterval(Self.readBackWait)
            var after = handle.readValue() ?? ""
            while !Self.normalizeAXText(after).contains(want), Date() < deadline {
                usleep(15_000)
                after = handle.readValue() ?? ""
            }
            out.observed["role"] = now.role
            out.observed["value"] = String(after.suffix(Self.fieldTail))
            // The name the brain reads (server/dispatch.py): the typed text and a little before it.
            out.observed["field_value"] = String(after.suffix(min(2000, text.count + Self.fieldTail)))
            if !Self.normalizeAXText(after).contains(want) { out.observed["read_back"] = "the field does not show the typed text" }
            return out
        default:
            return fail("bad_command: not an element command")
        }
    }
}
