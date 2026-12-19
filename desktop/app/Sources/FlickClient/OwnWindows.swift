import CoreGraphics
import Foundation

/// Flick's own windows as the drive-mode click check sees them. AppKit
/// state lives on the main thread, but commands run on the input queue, and
/// `ClientSession.halt` waits on that queue from main, so the check cannot
/// ask main. The overlay publishes here instead and the check reads a copy.
public enum OwnWindows {
    private static let lock = NSLock()
    // The input queue cannot synchronously ask AppKit which window is key.
    private static var keyWindow: ObjectIdentifier?

    public static func setKey(_ window: ObjectIdentifier, active: Bool) {
        lock.lock()
        defer { lock.unlock() }
        if active { keyWindow = window }
        else if keyWindow == window { keyWindow = nil }
    }

    static var ownsKeyboard: Bool {
        lock.lock()
        defer { lock.unlock() }
        return keyWindow != nil
    }

    private static var clickThrough: Set<Int> = []
    private static var takingClicks: [String: [CGRect]] = [:]

    /// Record whether window `number` ignores mouse events right now.
    public static func set(_ number: Int, ignoresMouseEvents: Bool) {
        guard number > 0 else { return }
        lock.lock()
        defer { lock.unlock() }
        if ignoresMouseEvents { clickThrough.insert(number) } else { clickThrough.remove(number) }
    }

    /// Parts of click-through windows that still take clicks (Quartz global
    /// points), e.g. the overlay's pill, which turns mouse events on as soon
    /// as the pointer reaches it. Each `source` (the pill, the drawings)
    /// keeps its own list.
    public static func setTakingClicks(_ rects: [CGRect], source: String = "pill") {
        lock.lock()
        defer { lock.unlock() }
        takingClicks[source] = rects
    }

    /// Click-taking surfaces (by `source`) whose window takes mouse events
    /// right now: the pill while the pointer is over it.
    private static var live: Set<String> = []

    /// Record whether `source`'s window takes mouse events right now.
    public static func setLive(_ source: String, _ taking: Bool) {
        lock.lock()
        defer { lock.unlock() }
        if taking { live.insert(source) } else { live.remove(source) }
    }

    /// Flick is posting input. Its click-taking surfaces (the strip, the
    /// question at the cursor, the drawings) then let every event through,
    /// so a click Flick aims at an element under the pill lands on the
    /// element, never on the pill.
    public static var passThrough: Bool { InjectedInput.shared.posting }

    /// Would one of Flick's own windows take a click at `p` now?
    public static func takesClick(at p: CGPoint) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return live.contains { takingClicks[$0]?.contains { $0.contains(p) } ?? false }
    }

    /// Wait until none of Flick's windows would take a click at `p`. While
    /// Flick posts input they turn click-through on their next 60 Hz frame
    /// (`passThrough`); a window that was taking clicks because the pointer
    /// rested on it needs that frame. False when one still would after `timeout`.
    public static func waitClear(at p: CGPoint, timeout: Double = 0.3, takes: (CGPoint) -> Bool = takesClick) -> Bool {
        let deadline = Date().addingTimeInterval(timeout)
        while takes(p) {
            if !(Date() < deadline) { return false }
            usleep(4_000)
        }
        return true
    }

    public static func snapshot() -> (clickThrough: Set<Int>, takingClicks: [CGRect]) {
        lock.lock()
        defer { lock.unlock() }
        return (clickThrough, takingClicks.keys.sorted().flatMap { takingClicks[$0] ?? [] })
    }

    /// The drawing layer's windows and whether frames may show them
    /// (Settings > Drawings: "Let the model see its drawings"). Read by the
    /// capture filter.
    private static var drawWindows: [UInt32] = []
    private static var drawVisible = true

    public static func setDrawWindows(_ ids: [UInt32], visible: Bool) {
        lock.lock()
        defer { lock.unlock() }
        drawWindows = ids
        drawVisible = visible
    }

    public static func drawLayer() -> (ids: [UInt32], visible: Bool) {
        lock.lock()
        defer { lock.unlock() }
        return (drawWindows, drawVisible)
    }
}
