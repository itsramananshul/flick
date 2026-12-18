import ApplicationServices
import FlickCore
import Foundation

/// Tells an app that a program is reading its accessibility tree.
///
/// Web engines build the tree of a page only once they are asked, and what
/// counts as asking is the role of the application element itself (the
/// question Apple names for it). Reading the windows, as a table read does,
/// is not: a new browser window then listed its toolbar and nothing of the
/// page, however often it was read. One question per read, for every app; an
/// app that builds its tree anyway answers it and nothing changes.
public enum AXPresence {
    /// When each process was first asked with an answer, by instance: a pid
    /// used again is a new app.
    struct Ledger {
        var first: [ProcessIdentity: Double] = [:]

        mutating func record(_ id: ProcessIdentity, now: Double) {
            guard first[id] == nil else { return }
            if first.count >= 256 { first.removeAll() }
            first[id] = now
        }
    }

    /// The tree arrives a moment after the question and changes no pixel, so
    /// no frame brings the next read: read again this many seconds later.
    static let followUps = [0.3, 1.0]
    /// A first question this recent may still be waiting for its tree.
    static let recent = 0.3

    private static let lock = NSLock()
    nonisolated(unsafe) private static var ledger = Ledger()

    /// Ask, and remember the first time it was answered. Safe on any thread.
    static func ask(_ app: AXUIElement, pid: pid_t) {
        var role: CFTypeRef?
        guard AXUIElementCopyAttributeValue(app, kAXRoleAttribute as CFString, &role) == .success,
              let id = ProcessIdentity.of(pid) else { return }  // still starting: the next read asks again
        let now = ProcessInfo.processInfo.systemUptime
        lock.lock()
        ledger.record(id, now: now)
        lock.unlock()
    }

    /// When this process first answered, nil when it never did.
    static func firstAsked(_ pid: pid_t) -> Double? {
        guard let id = ProcessIdentity.of(pid) else { return nil }
        lock.lock()
        defer { lock.unlock() }
        return ledger.first[id]
    }

    /// Should a read that started at `readAt` be followed by another? Yes when
    /// the app was first asked during it or just before.
    static func treeMayFollow(firstAsked: Double?, readAt: Double) -> Bool {
        firstAsked.map { $0 >= readAt - recent } ?? false
    }
}
