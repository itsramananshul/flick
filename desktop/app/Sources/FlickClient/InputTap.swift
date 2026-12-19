import AppKit
import CoreGraphics
import Foundation
import FlickCore

/// Listen-only CGEventTap: tells the session when the user touches the mouse
/// or keyboard (stop, NACK) and when Esc is pressed twice (stop everything).
/// It never modifies or blocks events. Events Flick posts carry
/// `Flick.eventTag` and are ignored.
public final class UserInputTap {
    public var onDecision: ((InputArbiter.Decision, ObservedInput) -> Void)?
    /// Every Esc the user presses (not ours): stops speech and clears ink.
    public var onEscape: (() -> Void)?
    /// Whether the session is planning or running a command the user can interrupt.
    public var agentBusy: () -> Bool = { false }
    // Installed with the main-run-loop tap. Tests can supply window ownership
    // without installing a global tap or posting events.
    var ownsKeyboard: () -> Bool = { false }
    var ownsPoint: (CGPoint) -> Bool = { _ in false }
    public private(set) var arbiter = InputArbiter()
    public private(set) var error: String?
    let clock: SessionClock
    var tap: CFMachPort?
    var source: CFRunLoopSource?

    public init(clock: SessionClock) { self.clock = clock }

    public static let mask: CGEventMask = {
        let types: [CGEventType] = [.keyDown, .keyUp, .flagsChanged, .leftMouseDown, .rightMouseDown, .otherMouseDown,
                                    .leftMouseUp, .mouseMoved, .leftMouseDragged, .rightMouseDragged, .scrollWheel]
        return types.reduce(CGEventMask(0)) { $0 | (CGEventMask(1) << $1.rawValue) }
    }()

    /// Reduce a CGEvent to what the arbiter needs. Pure; tests feed synthetic events.
    public static func observe(_ type: CGEventType, _ event: CGEvent, time: Double) -> ObservedInput? {
        let kind: ObservedInput.Kind
        switch type {
        case .keyDown: kind = .keyDown
        case .keyUp: kind = .keyUp
        case .flagsChanged: kind = .flagsChanged
        case .leftMouseDown, .rightMouseDown, .otherMouseDown: kind = .mouseDown
        case .leftMouseUp, .rightMouseUp, .otherMouseUp: kind = .mouseUp
        case .mouseMoved: kind = .mouseMove
        case .leftMouseDragged, .rightMouseDragged, .otherMouseDragged: kind = .mouseDrag
        case .scrollWheel: kind = .scroll
        default: return nil
        }
        let isKey = kind == .keyDown || kind == .keyUp || kind == .flagsChanged
        let code = (kind == .keyDown || kind == .keyUp) ? UInt16(event.getIntegerValueField(.keyboardEventKeycode)) : nil
        let p = isKey ? nil : Optional(event.location)
        let flags = isKey ? Optional(event.flags.rawValue & modifierMask) : nil
        return ObservedInput(kind: kind, keyCode: code, userData: event.getIntegerValueField(.eventSourceUserData), time: time,
                             x: p.map { Double($0.x) }, y: p.map { Double($0.y) }, flags: flags)
    }

    /// The device-independent modifier bits: caps lock, shift, control,
    /// option, command and fn. Side (left/right) and coalescing bits are left
    /// out, so a remapper's virtual keyboard reporting the same modifiers
    /// counts as the same state (#371).
    public static let modifierMask: UInt64 = (CGEventFlags.maskAlphaShift.rawValue | CGEventFlags.maskShift.rawValue
        | CGEventFlags.maskControl.rawValue | CGEventFlags.maskAlternate.rawValue | CGEventFlags.maskCommand.rawValue
        | CGEventFlags.maskSecondaryFn.rawValue)

    /// How much pointer motion counts as the user taking over.
    public var tolerance: PointerTolerance = .standard {
        didSet { arbiter.apply(tolerance) }
    }

    /// Feed one event through the arbiter (also used by tests).
    @discardableResult
    public func handle(_ input: ObservedInput) -> InputArbiter.Decision {
        if !input.isOurs {
            switch input.kind {
            case .keyDown:
                if input.keyCode == Keys.escapeKeyCode { onEscape?() }
                else if ownsKeyboard() { return .ignore }
            case .mouseDown, .scroll:
                if let x = input.x, let y = input.y, ownsPoint(CGPoint(x: x, y: y)) { return .ignore }
            default: break
            }
        }
        let d = arbiter.observe(input, agentBusy: agentBusy())
        if d != .ignore { onDecision?(d, input) }
        return d
    }

    public func resetKillSwitch() { arbiter.killSwitch.reset() }

    /// The user started or stopped speaking to Flick (`InputArbiter.speaking`).
    public func speaking(_ on: Bool) { arbiter.speaking(on, at: clock.now()) }

    /// Flick's own shortcuts: their keys never count as taking over.
    public var ownShortcuts: Set<Shortcut> {
        get { arbiter.ownShortcuts }
        set { arbiter.ownShortcuts = newValue }
    }

    func useAppWindows() {
        // The strip is a nonactivating panel. It can have the keyboard
        // while a different application is still frontmost.
        ownsKeyboard = {
            MainActor.assumeIsolated {
                NSApp?.windows.contains { $0.isKeyWindow && $0.isVisible } == true
            }
        }
        ownsPoint = { point in
            MainActor.assumeIsolated {
                guard let app = NSApp else { return false }
                // Quartz counts down from the primary display's top edge.
                let at = NSPoint(x: point.x, y: CGDisplayBounds(CGMainDisplayID()).height - point.y)
                let number = NSWindow.windowNumber(at: at, belowWindowWithWindowNumber: 0)
                guard number > 0, let window = app.window(withWindowNumber: number),
                      window.isVisible, !window.ignoresMouseEvents else { return false }
                if let strip = window as? StripPanel {
                    return StripPanel.takesMouse(pointer: point, hitRect: strip.hitRect, flickPosting: OwnWindows.passThrough)
                }
                return true
            }
        }
    }

    /// Install on the main run loop. Needs Accessibility or Input Monitoring;
    /// returns false (and sets `error`) when the system refuses.
    @discardableResult
    public func start() -> Bool {
        useAppWindows()
        let ref = Unmanaged.passUnretained(self).toOpaque()
        let cb: CGEventTapCallBack = { _, type, event, refcon in
            guard let refcon else { return Unmanaged.passUnretained(event) }
            let me = Unmanaged<UserInputTap>.fromOpaque(refcon).takeUnretainedValue()
            if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
                if let t = me.tap { CGEvent.tapEnable(tap: t, enable: true) }
            } else if let o = UserInputTap.observe(type, event, time: me.clock.now()) {
                me.handle(o)
            }
            return Unmanaged.passUnretained(event)
        }
        guard let t = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap, options: .listenOnly,
                                        eventsOfInterest: Self.mask, callback: cb, userInfo: ref)
        else {
            error = "cannot create the input tap (grant Accessibility or Input Monitoring)"
            return false
        }
        tap = t
        source = CFMachPortCreateRunLoopSource(nil, t, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: t, enable: true)
        return true
    }

    public func stop() {
        if let t = tap { CGEvent.tapEnable(tap: t, enable: false) }
        if let s = source { CFRunLoopRemoveSource(CFRunLoopGetMain(), s, .commonModes) }
        tap = nil
        source = nil
    }
}
