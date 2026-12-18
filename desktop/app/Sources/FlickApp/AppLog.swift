import FlickCore
import Foundation

/// Lines for `~/.flick/logs/flick-app.log`. Started from a terminal or by the
/// updater, the app's own stderr is that file; opened from the Dock it is
/// not, and the line is added to the file here.
enum AppLog {
    static var file = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".flick/logs/flick-app.log")

    static func write(_ line: String) {
        NSLog("Flick: %@", line)
        guard Bundle.main.bundleIdentifier == "dev.flick.desktop" else { return }  // tests have no say in the user's log
        var out = stat(), log = stat()
        if fstat(STDERR_FILENO, &out) == 0, stat(file.path, &log) == 0, out.st_ino == log.st_ino, out.st_dev == log.st_dev { return }
        // The folder is the brain's; none yet means there is no log to add to.
        let fd = open(file.path, O_WRONLY | O_APPEND | O_CREAT, 0o600)
        guard fd >= 0 else { return }
        defer { close(fd) }
        let text = "\(Date().formatted(.iso8601)) Flick: \(line)\n"
        _ = text.withCString { Foundation.write(fd, $0, strlen($0)) }
    }
}

/// `FLICK_TEST_HOME=DIR`, only for a copy built in the repository: settings
/// (the `dev.flick.desktop.test` domain), history, memory, the log and its
/// brain's control socket are the test's own. Such a copy has the installed Flick's bundle id, and a task
/// cut off in a test once stayed "running" in the user's history.
enum TestHome {
    static let suite = "dev.flick.desktop.test"

    static func use(bundle: URL = Bundle.main.bundleURL, environment: [String: String] = ProcessInfo.processInfo.environment) {
        guard Install.isDevelopmentBuild(bundle), let dir = environment["FLICK_TEST_HOME"], !dir.isEmpty,
              let store = UserDefaults(suiteName: suite) else { return }
        let home = URL(fileURLWithPath: dir, isDirectory: true)
        try? FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        AppState.store = store
        AppState.memoryDirectory = home
        HistoryStore.folder = home
        AppLog.file = home.appendingPathComponent("flick-app.log")
        // The brain this copy starts inherits these (a value already set wins).
        for (name, value) in brainEnvironment(home: home) { setenv(name, value, 0) }
    }

    /// What the test copy's brain is told: its control socket is in the test
    /// home, not in the user's ~/.flick beside the installed Flick's.
    static func brainEnvironment(home: URL) -> [String: String] {
        ["FLICK_CONTROL_DIR": home.appendingPathComponent("brain").path]
    }
}
