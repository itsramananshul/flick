import Foundation

/// Lines for `~/.flick/logs/flick-app.log`. Started from a terminal or by the
/// updater, the app's own stderr is that file; opened from the Dock it is
/// not, and the line is added to the file here.
enum AppLog {
    static let file = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".flick/logs/flick-app.log")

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
