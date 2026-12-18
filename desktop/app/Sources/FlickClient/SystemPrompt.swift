import AppKit
import Darwin
import FlickCore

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

    /// The prompt on screen is answered with something only the user has: a
    /// password, a fingerprint, a passkey. One of the system's helpers for
    /// that shows it, or it holds a password field.
    static func asksForSecret(_ button: AXNode, pid: pid_t) -> Bool {
        authenticates(path: path(of: pid)) || holdsSecureField(near: button)
    }

    static func authenticates(_ pid: pid_t) -> Bool { authenticates(path: path(of: pid)) }

    static func authenticates(path: String) -> Bool {
        ["/SecurityAgent", "LocalAuthentication", "coreauth", "AuthenticationServices", "/AuthKit"].contains { path.contains($0) }
    }

    /// Looks through the button's window, within `PointQuery.refineBudget`.
    private static func holdsSecureField(near button: AXNode) -> Bool {
        let deadline = Date().addingTimeInterval(PointQuery.refineBudget)
        var top = button
        while let up = top.parent, up.role != "AXApplication", Date() < deadline { top = up }
        var stack = [top]
        while let n = stack.popLast(), Date() < deadline {
            if ElementContext.isSecure(role: n.role, subrole: n.subrole) { return true }
            stack.append(contentsOf: n.children)
        }
        return false
    }

    private static func path(of pid: pid_t) -> String {
        var buffer = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
        guard proc_pidpath(pid, &buffer, UInt32(buffer.count)) > 0 else { return "" }
        return String(cString: buffer)
    }
}
