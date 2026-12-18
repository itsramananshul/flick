import AppKit
import UniformTypeIdentifiers

/// Which installed apps are web browsers, by what they registered with the
/// system: an app that opens https and http addresses and shows web pages
/// (HTML). No list of names: a browser Flick has never heard of counts, and
/// a download manager that only claims the links does not.
public final class Browsers: @unchecked Sendable {
    public static let shared = Browsers()

    /// The registered apps change only when one is installed or removed.
    static let keepFor: TimeInterval = 60

    private let registered: () -> Set<String>
    private let now: () -> TimeInterval
    private let lock = NSLock()
    private var ids: Set<String>?
    private var readAt: TimeInterval = 0
    private var reading = false

    init(registered: @escaping () -> Set<String> = Browsers.registeredWithSystem,
         now: @escaping () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }) {
        self.registered = registered
        self.now = now
    }

    /// nil for an app without a bundle id: nothing is known about it.
    /// The first call asks the system; later ones answer from what it said
    /// and ask again in the background once that is old.
    public func isBrowser(_ bundleID: String?) -> Bool? {
        guard let id = bundleID?.lowercased(), !id.isEmpty else { return nil }
        lock.lock()
        let known = ids
        let stale = known != nil && now() - readAt > Self.keepFor && !reading
        if stale { reading = true }
        lock.unlock()
        if stale { DispatchQueue.global(qos: .utility).async { _ = self.read() } }
        return (known ?? read()).contains(id)
    }

    private func read() -> Set<String> {
        let fresh = registered()
        lock.lock()
        defer { lock.unlock() }
        ids = fresh
        readAt = now()
        reading = false
        return fresh
    }

    static func registeredWithSystem() -> Set<String> {
        let workspace = NSWorkspace.shared
        func ids(_ urls: [URL]) -> Set<String> {
            Set(urls.compactMap { Bundle(url: $0)?.bundleIdentifier?.lowercased() })
        }
        guard let secure = URL(string: "https://example.com"), let plain = URL(string: "http://example.com") else { return [] }
        return ids(workspace.urlsForApplications(toOpen: secure))
            .intersection(ids(workspace.urlsForApplications(toOpen: plain)))
            .intersection(ids(workspace.urlsForApplications(toOpen: .html)))
    }
}
