import ApplicationServices
import AppKit
import CoreGraphics
import Foundation
import FlickCore

/// Where OS events go.
public enum PostTarget: Hashable, Sendable {
    /// The HID event stream (drive mode): moves the real pointer.
    case system
    /// One process (background mode): the real pointer does not move.
    case process(pid_t)
}

public protocol EventPoster: AnyObject {
    func post(_ e: OSEvent, to target: PostTarget) throws
}

public enum PostError: Error, CustomStringConvertible, Equatable {
    case createFailed(String)
    case noPostAccess
    public var description: String {
        switch self {
        case .createFailed(let k): return "could not create \(k) event"
        case .noPostAccess: return "no permission to post events (Accessibility)"
        }
    }
}

/// Records events instead of posting them (dry-run and tests).
public final class RecordingPoster: EventPoster {
    public private(set) var log: [(OSEvent, PostTarget)] = []
    public init() {}
    public func post(_ e: OSEvent, to target: PostTarget) throws { log.append((e, target)) }
    public func clear() { log.removeAll() }
}

/// Builds CGEvents tagged with `Flick.eventTag` and posts them.
public final class CGEventPoster: EventPoster {
    let source: CGEventSource?
    /// Last position we sent to each target, used for button events without coordinates.
    var lastPoint: [PostTarget: CGPoint] = [:]

    public init() {
        source = CGEventSource(stateID: .privateState)
        source?.userData = Flick.eventTag
        // Let our events through right after real user input.
        source?.localEventsSuppressionInterval = 0
    }

    public static var canPost: Bool { CGPreflightPostEventAccess() }

    /// kCGMouseEventWindowUnderMousePointer(ThatCanHandleThisEvent).
    static let windowUnderPointer = CGEventField(rawValue: 91)!
    static let windowThatCanHandle = CGEventField(rawValue: 92)!

    /// The target app's on-screen window under `p`, else its frontmost normal window.
    public static func windowID(pid: pid_t, at p: CGPoint) -> CGWindowID? { window(pid: pid, at: p)?.id }

    /// Like windowID, with the window's bounds (global points, top-left origin).
    public static func window(pid: pid_t, at p: CGPoint) -> (id: CGWindowID, bounds: CGRect)? {
        guard let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
            return nil
        }
        var fallback: (id: CGWindowID, bounds: CGRect)?
        for w in info {
            guard (w[kCGWindowOwnerPID as String] as? pid_t) == pid, (w[kCGWindowLayer as String] as? Int) == 0,
                let id = w[kCGWindowNumber as String] as? CGWindowID,
                let b = w[kCGWindowBounds as String] as? [String: CGFloat]
            else { continue }
            let r = CGRect(x: b["X"] ?? 0, y: b["Y"] ?? 0, width: b["Width"] ?? 0, height: b["Height"] ?? 0)
            if r.contains(p) { return (id, r) }
            if fallback == nil { fallback = (id, r) }
        }
        return fallback
    }

    /// The NSEvent location that a process receiving the event by pid reads
    /// as `locationInWindow == (local.x, windowHeight - local.y)`: AppKit
    /// rebuilds it from the primary screen's height, not the window's.
    public static func windowEventLocation(local: CGPoint, primaryHeight: CGFloat) -> CGPoint {
        CGPoint(x: local.x, y: primaryHeight - local.y)
    }

    static func nsType(_ t: CGEventType) -> NSEvent.EventType? {
        switch t {
        case .mouseMoved: return .mouseMoved
        case .leftMouseDown: return .leftMouseDown
        case .leftMouseUp: return .leftMouseUp
        case .leftMouseDragged: return .leftMouseDragged
        case .rightMouseDown: return .rightMouseDown
        case .rightMouseUp: return .rightMouseUp
        case .rightMouseDragged: return .rightMouseDragged
        case .otherMouseDown: return .otherMouseDown
        case .otherMouseUp: return .otherMouseUp
        case .otherMouseDragged: return .otherMouseDragged
        default: return nil
        }
    }

    private var eventNumber = 1000

    /// A mouse event for a background app, addressed to its window: built
    /// as an NSEvent with the window number (field 51) and fields 91/92, the
    /// way AppKit's own events arrive. On macOS 27 a pid-posted CGEvent with
    /// only fields 91/92 often never reaches the control. nil: no window of
    /// that app, or AppKit would not build the event (the caller falls back).
    func windowMouseEvent(_ type: CGEventType, pid: pid_t, at point: CGPoint, clickState: Int) -> CGEvent? {
        guard let nsType = Self.nsType(type), let win = Self.window(pid: pid, at: point) else { return nil }
        let local = CGPoint(x: point.x - win.bounds.minX, y: point.y - win.bounds.minY)
        let primary = CGDisplayBounds(CGMainDisplayID()).height
        if type == .leftMouseDown || type == .rightMouseDown || type == .otherMouseDown { eventNumber += 1 }
        let pressed = type == .leftMouseDown || type == .rightMouseDown || type == .otherMouseDown
            || type == .leftMouseDragged || type == .rightMouseDragged || type == .otherMouseDragged
        guard let ns = NSEvent.mouseEvent(
            with: nsType, location: Self.windowEventLocation(local: local, primaryHeight: primary > 0 ? primary : 1440),
            modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: Int(win.id),
            context: nil, eventNumber: type == .mouseMoved ? 0 : eventNumber, clickCount: clickState,
            pressure: pressed ? 1 : 0),
            let ev = ns.cgEvent
        else { return nil }
        ev.setIntegerValueField(.eventTargetUnixProcessID, value: Int64(pid))
        ev.setIntegerValueField(Self.windowUnderPointer, value: Int64(win.id))
        ev.setIntegerValueField(Self.windowThatCanHandle, value: Int64(win.id))
        return ev
    }

    /// Events posted to a process skip the window server's hit test; without
    /// a window number AppKit cannot route a click or a wheel event to the
    /// window under `point`. The real pointer is not involved.
    func route(_ ev: CGEvent, to target: PostTarget, at point: CGPoint) {
        guard case .process(let pid) = target, let wid = Self.windowID(pid: pid, at: point) else { return }
        ev.setIntegerValueField(Self.windowUnderPointer, value: Int64(wid))
        ev.setIntegerValueField(Self.windowThatCanHandle, value: Int64(wid))
    }

    func tag(_ ev: CGEvent, flags: UInt64) {
        ev.setIntegerValueField(.eventSourceUserData, value: Flick.eventTag)
        ev.flags = CGEventFlags(rawValue: flags)
    }

    func deliver(_ ev: CGEvent, _ target: PostTarget) {
        switch target {
        case .system: ev.post(tap: .cghidEventTap)
        case .process(let pid): ev.postToPid(pid)
        }
    }

    func mouseTypes(_ b: MouseButton) -> (down: CGEventType, up: CGEventType, drag: CGEventType, cg: CGMouseButton) {
        switch b {
        case .left: return (.leftMouseDown, .leftMouseUp, .leftMouseDragged, .left)
        case .right: return (.rightMouseDown, .rightMouseUp, .rightMouseDragged, .right)
        case .middle: return (.otherMouseDown, .otherMouseUp, .otherMouseDragged, .center)
        }
    }

    func currentPoint(_ target: PostTarget) -> CGPoint {
        if let p = lastPoint[target] { return p }
        return CGEvent(source: nil)?.location ?? .zero
    }

    private var downStrokes: [String: KeyStroke] = [:]

    public func post(_ e: OSEvent, to target: PostTarget) throws {
        let point = (e.x != nil && e.y != nil) ? CGPoint(x: e.x!, y: e.y!) : currentPoint(target)
        switch e.kind {
        case .sleep:
            if e.ms > 0 { usleep(useconds_t(e.ms) * 1000) }
        case .mouseMove, .mouseDown, .mouseUp, .mouseDrag:
            let t = mouseTypes(e.button)
            let type: CGEventType
            switch e.kind {
            case .mouseMove: type = .mouseMoved
            case .mouseDown: type = t.down
            case .mouseUp: type = t.up
            default: type = t.drag
            }
            if case .process(let pid) = target,
               let ev = windowMouseEvent(type, pid: pid, at: point, clickState: e.kind == .mouseMove ? 0 : e.clickState)
            {
                tag(ev, flags: e.flags)
                deliver(ev, target)
                lastPoint[target] = point
                return
            }
            guard let ev = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: t.cg) else {
                throw PostError.createFailed(e.kind.rawValue)
            }
            if e.kind == .mouseDown || e.kind == .mouseUp {
                ev.setIntegerValueField(.mouseEventClickState, value: Int64(e.clickState))
            }
            route(ev, to: target, at: point)
            tag(ev, flags: e.flags)
            deliver(ev, target)
            lastPoint[target] = point
        case .keyDown, .keyUp:
            // Character keys follow the user's layout (AZERTY code 0 is "q").
            guard let key = e.key, let stroke = downStrokes[key] ?? KeyboardLayout.shared.resolveStroke(key),
                let ev = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(stroke.code), keyDown: e.kind == .keyDown)
            else { throw PostError.createFailed(e.kind.rawValue) }
            tag(ev, flags: e.flags | stroke.flags)
            deliver(ev, target)
            downStrokes[key] = e.kind == .keyDown ? stroke : nil
        case .unicode:
            let units = Array((e.text ?? "").utf16)
            for down in [true, false] {
                guard let ev = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down) else {
                    throw PostError.createFailed("unicode")
                }
                units.withUnsafeBufferPointer { ev.keyboardSetUnicodeString(stringLength: units.count, unicodeString: $0.baseAddress) }
                tag(ev, flags: e.flags)
                deliver(ev, target)
            }
        case .scroll:
            guard let ev = CGEvent(scrollWheelEvent2Source: source, units: .pixel, wheelCount: 2, wheel1: Int32(e.dy), wheel2: Int32(e.dx), wheel3: 0) else {
                throw PostError.createFailed("scroll")
            }
            ev.location = point
            // Like a click: without the window number a background app
            // (Safari, any WebKit view) drops the wheel event, and the page
            // never moves although the post "succeeded".
            route(ev, to: target, at: point)
            tag(ev, flags: e.flags)
            deliver(ev, target)
        }
    }
}
