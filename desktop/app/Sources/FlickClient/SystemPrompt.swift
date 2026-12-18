import AppKit
import Darwin

/// Prompts of macOS itself ("is an app downloaded from the Internet", "would
/// like to access", a password or installer question) are shown by helpers of
/// the system, not by the app they are about.
enum SystemPrompt {
    /// Helpers of the system that show something other than prompts.
    static let surfaces: Set<String> = [
        "Dock", "SystemUIServer", "ControlCenter", "NotificationCenter", "Spotlight", "WindowManager",
        "TextInputMenuAgent", "TextInputSwitcher", "loginwindow", "WallpaperAgent",
    ]

    static func owns(_ pid: pid_t) -> Bool {
        isPrompter(path: path(of: pid), regularApp: NSRunningApplication(processIdentifier: pid)?.activationPolicy == .regular)
    }

    /// A part of the system that is not an app with a Dock icon, nor one of
    /// `surfaces`. A helper nobody listed counts: the click then asks.
    static func isPrompter(path: String, regularApp: Bool) -> Bool {
        guard !regularApp, path.hasPrefix("/System/") || path.hasPrefix("/usr/libexec/") else { return false }
        // A web page's own process is not a prompt, wherever the browser lives.
        guard !path.contains("/WebKit.framework/") else { return false }
        return !surfaces.contains((path as NSString).lastPathComponent)
    }

    private static func path(of pid: pid_t) -> String {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 else { return "" }
        return String(cString: buffer)
    }
}
