import AppKit
import FlickCore
import Foundation

/// `quit "App"`: quits a running app the way its Quit menu or the Dock does
/// (`NSRunningApplication.terminate`, a quit Apple Event), so every window
/// closes, in the background too. A synthesized cmd+q needs the app in front
/// (and some browsers want it held). Never launches the app and never
/// force-quits: an app that asks first (unsaved changes) stays running with
/// its dialog, and the outcome says so; the brain then presses Escape once
/// and tells the user.
enum AppQuit {
    /// Processes the user's session needs: never quit.
    static let refused: Set<String> = [
        "com.apple.finder", "com.apple.dock", "com.apple.loginwindow", "com.apple.systemuiserver",
        "com.apple.controlcenter", "com.apple.notificationcenterui", "com.apple.windowmanager",
    ]

    /// The running app the user means by `query` (name, bundle id or
    /// executable), best instance first; nil when none runs.
    static func findRunning(_ query: String) -> NSRunningApplication? {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let stripped = q.hasSuffix(".app") ? String(q.dropLast(4)) : q
        let apps = NSWorkspace.shared.runningApplications.filter {
            $0.bundleIdentifier?.lowercased() == stripped || $0.localizedName?.lowercased() == stripped
                || $0.executableURL?.lastPathComponent.lowercased() == stripped
        }
        guard !apps.isEmpty else { return nil }
        let onScreen = Set(
            ((CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]]) ?? [])
                .compactMap { $0[kCGWindowOwnerPID as String] as? pid_t })
        let picks = apps.map {
            InstanceCandidate(pid: $0.processIdentifier, regular: $0.activationPolicy == .regular,
                              hasWindow: onScreen.contains($0.processIdentifier), hidden: $0.isHidden)
        }
        return InstancePick.best(picks).map { apps[$0] }
    }

    /// Whether the process is gone. The process table as well: isTerminated
    /// changes on the main run loop, and an app that exited stays a zombie
    /// (kill(pid, 0) still succeeds) until launchd reaps it.
    static func gone(_ app: NSRunningApplication) -> Bool {
        if app.isTerminated { return true }
        let pid = app.processIdentifier
        if kill(pid, 0) != 0 && errno == ESRCH { return true }
        var info = kinfo_proc()
        var size = MemoryLayout<kinfo_proc>.stride
        var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
        guard sysctl(&mib, 4, &info, &size, nil, 0) == 0, size > 0 else { return true }
        return info.kp_proc.p_stat == SZOMB
    }
}

extension Executor {
    /// `quit "name"`. Dry-run resolves and reports only. A session with a
    /// target app quits only that app. Waits up to `quitWaitS` for the app
    /// to exit; still running then means it is asking something.
    func quit(_ name: String) -> ExecOutcome {
        func fail(_ why: String, _ observed: [String: String]? = nil) -> ExecOutcome {
            ExecOutcome(ok: false, error: why, via: "none", observed: observed ?? [:])
        }
        if mode == .guide { return fail(Self.guideRefusal) }
        guard let app = AppQuit.findRunning(name) else {
            // Nothing to quit: what the user wanted is already true.
            return ExecOutcome(ok: true, via: "quit", postedAt: clock.now(), observed: ["quit": "not-running"])
        }
        let id = app.bundleIdentifier?.lowercased() ?? ""
        let shown = app.localizedName ?? name
        if AppQuit.refused.contains(id) || app.processIdentifier == ownPID {
            return fail("quit_refused: \(shown) is part of macOS or Flick and is not quit")
        }
        if let path = app.bundleURL?.path, !isTargetApp(path) { return fail("off_target_app") }
        if mode == .dryRun {
            return ExecOutcome(ok: true, via: "dry-run", postedAt: clock.now(), observed: ["quit": "would-quit", "app": shown])
        }
        if !app.terminate() && !AppQuit.gone(app) {
            return fail("quit_refused: \(shown) refused to quit", ["quit": "running", "app": shown])
        }
        let deadline = Date().addingTimeInterval(Self.quitWaitS)
        while !AppQuit.gone(app), Date() < deadline { Thread.sleep(forTimeInterval: 0.1) }
        if AppQuit.gone(app) {
            return ExecOutcome(ok: true, via: "quit", postedAt: clock.now(), observed: ["quit": "quit", "app": shown])
        }
        // It asked something (unsaved changes): Escape once dismisses the
        // dialog and keeps the work. Never "don't save", never forced.
        let esc = [OSEvent(.keyDown, key: "escape"), OSEvent(.keyUp, key: "escape")]
        let escaped = (try? postAll(esc, to: .process(app.processIdentifier))) != nil
        return fail("quit_blocked: \(shown) is still open, most likely asking about unsaved changes"
                    + (escaped ? "; Flick pressed Escape once and left it open" : ""),
                    ["quit": "running", "app": shown, "escape": escaped ? "pressed" : "not sent"])
    }

    static let quitWaitS: TimeInterval = 5
}
