import Foundation

/// Where Flick lives on a Mac, and whether a copy that was just opened moves
/// itself there. A Flick unzipped in Downloads (or anywhere else) copies
/// itself to /Applications on its first launch, so Finder, Spotlight and
/// Launchpad list it like any other app; ~/Applications when /Applications
/// can't be written. Developers' builds never move. No files are touched
/// here, so every rule can be tested.
public enum Install {
    public static let appName = "Flick.app"
    public static let systemApplications = URL(fileURLWithPath: "/Applications", isDirectory: true)
    /// FLICK_NO_MOVE=1: this copy stays where it is.
    public static let noMoveVariable = "FLICK_NO_MOVE"
    /// FLICK_INSTALL_DIR=DIR: move into DIR instead of /Applications (tests).
    public static let installDirVariable = "FLICK_INSTALL_DIR"
    /// Path parts that mark a build made from the repository: these copies
    /// run where they were built, so an agent's or a developer's build never
    /// replaces the installed Flick.
    public static let developmentMarkers = [
        "/desktop/app/build/", "/desktop/app/build.noindex/",
        "/build/release-mac/", "/build.noindex/release-mac/",
        "/.build/",
    ]

    /// An app already at the destination: its bundle id and version.
    public struct Installed: Equatable, Sendable {
        public let bundleID: String
        public let version: String
        public init(bundleID: String, version: String) {
            (self.bundleID, self.version) = (bundleID, version)
        }
    }

    public enum Decision: Equatable, Sendable {
        /// Keep running from here; the reason goes to the log.
        case stay(String)
        /// Copy this app to `to` (an older Flick there is replaced the way an
        /// update replaces it) and start it from there.
        case move(to: URL)
        /// The same or a newer Flick is already installed there: start that
        /// one and quit, leaving both copies alone.
        case openInstalled(URL)
    }

    /// True for a copy built in the repository (see `developmentMarkers`).
    public static func isDevelopmentBuild(_ app: URL) -> Bool {
        let path = app.standardizedFileURL.path + "/"
        return developmentMarkers.contains { path.contains($0) }
    }

    /// True when `app` is inside `folder` (at any depth).
    static func isInside(_ app: URL, _ folder: URL) -> Bool {
        let a = app.standardizedFileURL.resolvingSymlinksInPath().path
        let f = folder.standardizedFileURL.resolvingSymlinksInPath().path
        return a.hasPrefix(f.hasSuffix("/") ? f : f + "/")
    }

    /// What the copy at `app` (its original place, not a translocated one)
    /// does when it starts.
    ///
    /// - `bundleID`, `version`: this copy's.
    /// - `home`: the user's home folder (for ~/Applications).
    /// - `writable`: whether a folder can take the app (a missing
    ///   ~/Applications counts as writable; it is created).
    /// - `installed`: the app at a destination, nil when there is none.
    public static func decide(app: URL, bundleID: String, version: String, home: URL,
                              environment: [String: String],
                              writable: (URL) -> Bool,
                              installed: (URL) -> Installed?) -> Decision {
        if environment[noMoveVariable] == "1" { return .stay("\(noMoveVariable)=1") }
        guard app.pathExtension == "app" else { return .stay("not an app bundle") }
        if isDevelopmentBuild(app) { return .stay("a development build") }
        let userApplications = home.appendingPathComponent("Applications", isDirectory: true)
        var folders = [systemApplications, userApplications]
        if let dir = environment[installDirVariable], !dir.isEmpty {
            folders = [URL(fileURLWithPath: dir, isDirectory: true)]
        }
        if let home = folders.first(where: { isInside(app, $0) }) { return .stay("installed in \(home.path)") }
        guard let folder = folders.first(where: writable) else {
            return .stay("no Applications folder can be written")
        }
        let destination = folder.appendingPathComponent(appName, isDirectory: true)
        guard let there = installed(destination) else { return .move(to: destination) }
        guard there.bundleID == bundleID else {
            return .stay("\(destination.path) is another app (\(there.bundleID))")
        }
        guard let mine = ReleaseVersion(version) else { return .stay("this copy's version \(version) is unreadable") }
        if let theirs = ReleaseVersion(there.version), theirs >= mine { return .openInstalled(destination) }
        return .move(to: destination)
    }
}
