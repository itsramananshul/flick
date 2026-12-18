import ApplicationServices
import AppKit
import CoreGraphics
import Foundation
import FlickCore

/// Where OS events go.
public enum PostTarget: Hashable, Sendable {
    /// The HID event stream (drive mode): moves the real pointer.
    case system
    /// One process: keys for the shared app in Private Drive, after a check
    /// that it is in front.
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
            guard let ev = CGEvent(mouseEventSource: source, mouseType: type, mouseCursorPosition: point, mouseButton: t.cg) else {
                throw PostError.createFailed(e.kind.rawValue)
            }
            if e.kind == .mouseDown || e.kind == .mouseUp {
                ev.setIntegerValueField(.mouseEventClickState, value: Int64(e.clickState))
            }
            tag(ev, flags: e.flags)
            deliver(ev, target)
            lastPoint[target] = point
        case .keyDown, .keyUp:
            if let key = e.key, let media = MediaKey(key) {
                // The volume keys are not keyboard events: a key code 72/73
                // event changes nothing. They are system-defined events, the
                // ones the keyboard's own volume keys send, and they act on
                // the whole Mac whatever app is in front, so they go to the
                // system in both modes and never move the pointer.
                guard let ev = media.event(down: e.kind == .keyDown) else { throw PostError.createFailed("media key") }
                ev.setIntegerValueField(.eventSourceUserData, value: Flick.eventTag)
                ev.post(tap: .cghidEventTap)
                return
            }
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
            tag(ev, flags: e.flags)
            deliver(ev, target)
        }
    }
}

/// A media key (volume, mute, play or pause) as the keyboard sends it: an NSEvent of type
/// system-defined, subtype 8, with the key type and its down or up state in data1.
public struct MediaKey: Equatable {
    /// NX_KEYTYPE_SOUND_UP, NX_KEYTYPE_SOUND_DOWN, NX_KEYTYPE_MUTE, NX_KEYTYPE_PLAY.
    public let keyType: Int

    public init?(_ key: String) {
        switch key {
        case "volumeup": keyType = 0
        case "volumedown": keyType = 1
        case "mute": keyType = 7
        case "playpause": keyType = 16
        default: return nil
        }
    }

    /// data1: key type in the high 16 bits, 0xA (down) or 0xB (up) in bits 8-15.
    public func data1(down: Bool) -> Int { (keyType << 16) | ((down ? 0xA : 0xB) << 8) }

    public func event(down: Bool) -> CGEvent? {
        NSEvent.otherEvent(
            with: .systemDefined, location: .zero,
            modifierFlags: NSEvent.ModifierFlags(rawValue: down ? 0xA00 : 0xB00),
            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: 0, context: nil,
            subtype: 8, data1: data1(down: down), data2: -1)?.cgEvent
    }
}
