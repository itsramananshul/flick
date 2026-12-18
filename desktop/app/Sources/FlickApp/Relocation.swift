import AppKit
import FlickCore
import Foundation

/// On launch, a Flick opened outside the Applications folders (a release zip
/// unpacked in Downloads, say) moves itself to /Applications, or to
/// ~/Applications when /Applications can't be written, and starts again from
/// there, with no dialog. An older Flick already there is replaced the way an
/// update replaces it. Rules: `Install.decide`; builds in the repository and
/// FLICK_NO_MOVE=1 stay put.
@MainActor
enum Relocation {
    /// True when Flick handed over to its installed copy and must quit now.
    static func moveIfNeeded(bundle: Bundle = .main) -> Bool {
        let running = bundle.bundleURL
        guard let id = bundle.bundleIdentifier else { return false }
        let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
        // Gatekeeper may run a downloaded app from a read-only copy elsewhere
        // (App Translocation); what counts is where the user put it.
        let origin = originalURL(of: running) ?? running
        let fm = FileManager.default
        let decision = Install.decide(
            app: origin, bundleID: id, version: version, home: fm.homeDirectoryForCurrentUser,
            environment: ProcessInfo.processInfo.environment,
            writable: { folder in
                var dir: ObjCBool = false
                if fm.fileExists(atPath: folder.path, isDirectory: &dir) {
                    return dir.boolValue && fm.isWritableFile(atPath: folder.path)
                }
                // A missing folder (~/Applications) is made in its parent.
                return fm.isWritableFile(atPath: folder.deletingLastPathComponent().path)
            },
            installed: installedApp(at:))
        switch decision {
        case let .stay(why):
            if !why.hasPrefix("installed") { NSLog("install: staying at \(origin.path): \(why)") }
            return false
        case let .openInstalled(app):
            NSLog("install: \(app.path) is the same or newer; opening it instead of \(origin.path)")
            do {
                try Updater.run("/usr/bin/open", [app.path])
                return true
            } catch {
                NSLog("install: couldn't open \(app.path): \(Updater.describe(error))")
                return false
            }
        case let .move(to: destination):
            do {
                try move(running: running, origin: origin, to: destination, bundleID: id)
                NSLog("install: moving \(origin.path) to \(destination.path)")
                return true
            } catch {
                NSLog("install: staying at \(origin.path); couldn't move to \(destination.path): \(Updater.describe(error))")
                return false
            }
        }
    }

    /// Copies this app beside the destination, then hands over to the swap
    /// helper, which waits for this process to quit.
    private static func move(running: URL, origin: URL, to destination: URL, bundleID: String) throws {
        let fm = FileManager.default
        let folder = destination.deletingLastPathComponent()
        // Another Flick running from the destination quits first.
        try quitCopies(at: destination, bundleID: bundleID)
        try fm.createDirectory(at: folder, withIntermediateDirectories: true)
        let staging = folder.appendingPathComponent(".Flick-update", isDirectory: true)
        try? fm.removeItem(at: staging)
        try fm.createDirectory(at: staging, withIntermediateDirectories: true)
        let copy = staging.appendingPathComponent(Install.appName, isDirectory: true)
        do {
            try Updater.run("/usr/bin/ditto", [running.path, copy.path])
            _ = try? Updater.run("/usr/bin/xattr", ["-dr", "com.apple.quarantine", copy.path])
            guard fm.isExecutableFile(atPath: copy.appendingPathComponent("Contents/MacOS/Flick").path) else {
                throw Updates.Problem.notFound("Flick.app/Contents/MacOS/Flick")
            }
            try Updater.handOver(staging: staging, current: destination, new: copy, origin: origin)
        } catch {
            try? fm.removeItem(at: staging)
            throw error
        }
    }

    private static func quitCopies(at app: URL, bundleID: String) throws {
        let target = app.standardizedFileURL.resolvingSymlinksInPath().path
        let others = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID).filter {
            $0.processIdentifier != getpid() && $0.bundleURL?.standardizedFileURL.resolvingSymlinksInPath().path == target
        }
        guard !others.isEmpty else { return }
        others.forEach { $0.terminate() }
        for _ in 0..<100 {
            if others.allSatisfy({ kill($0.processIdentifier, 0) != 0 }) { return }
            Thread.sleep(forTimeInterval: 0.1)
        }
        throw UpdateError("the Flick in \(app.deletingLastPathComponent().path) did not quit")
    }

    static func installedApp(at url: URL) -> Install.Installed? {
        let plist = url.appendingPathComponent("Contents/Info.plist")
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let info = (try? Data(contentsOf: plist))
            .flatMap { try? PropertyListSerialization.propertyList(from: $0, format: nil) as? [String: Any] }
        return Install.Installed(bundleID: info?["CFBundleIdentifier"] as? String ?? "?",
                                 version: info?["CFBundleShortVersionString"] as? String ?? "?")
    }

    /// The app's own place when Gatekeeper translocated it, else nil.
    static func originalURL(of url: URL) -> URL? {
        typealias IsTranslocated = @convention(c) (CFURL, UnsafeMutablePointer<Bool>, UnsafeMutablePointer<Unmanaged<CFError>?>?) -> DarwinBoolean
        typealias Original = @convention(c) (CFURL, UnsafeMutablePointer<Unmanaged<CFError>?>?) -> Unmanaged<CFURL>?
        guard let lib = dlopen("/System/Library/Frameworks/Security.framework/Security", RTLD_LAZY) else { return nil }
        defer { dlclose(lib) }
        guard let isSym = dlsym(lib, "SecTranslocateIsTranslocatedURL"),
              let origSym = dlsym(lib, "SecTranslocateCreateOriginalPathForURL") else { return nil }
        let isTranslocated = unsafeBitCast(isSym, to: IsTranslocated.self)
        let original = unsafeBitCast(origSym, to: Original.self)
        var translocated = false
        guard isTranslocated(url as CFURL, &translocated, nil).boolValue, translocated,
              let out = original(url as CFURL, nil) else { return nil }
        return out.takeRetainedValue() as URL
    }
}
