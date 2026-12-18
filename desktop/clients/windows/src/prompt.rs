//! Windows' own prompts (SmartScreen, the Windows installer, Windows
//! Security, sign-in), told by the program that shows them and the folder it
//! runs from, never by a title or text: a page or an app can write
//! anything, but nobody puts a program into Windows' folder without an
//! administrator. The brain asks before it presses a button of one, or
//! names it to the user afterwards (docs/any-app.md).
//!
//! A list, not "anything of Windows": the Command Prompt, Task Manager and
//! Explorer run from the same folder and are ordinary apps. Nothing that
//! runs an app's own code (rundll32, dllhost) is on it.

/// The administrator's question (User Account Control).
pub const ADMINISTRATOR: &str = "consent.exe";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prompt {
    /// Open, allow, install: a button answers it.
    Asks,
    /// It wants what only the user has: a password, a PIN, Windows Hello, a
    /// passkey, an administrator's yes.
    Secret,
}

/// Programs in System32 (and its 32-bit twin).
const SYSTEM32: [(&str, Prompt); 9] = [
    ("smartscreen.exe", Prompt::Asks),
    ("msiexec.exe", Prompt::Asks),
    ("securityhealthhost.exe", Prompt::Asks),
    // The administrator's question, where it is not on a screen of its own.
    (ADMINISTRATOR, Prompt::Secret),
    ("credentialuibroker.exe", Prompt::Secret),
    ("logonui.exe", Prompt::Secret),
    ("authhost.exe", Prompt::Secret),
    ("fveprompt.exe", Prompt::Secret),
    ("approvechildrequest.exe", Prompt::Secret),
];

/// Packages in SystemApps, without the publisher after the name.
const PACKAGES: [(&str, Prompt); 6] = [
    ("microsoft.windows.apprep.chxapp", Prompt::Asks),
    ("microsoft.windows.capturepicker", Prompt::Asks),
    ("microsoft.creddialoghost", Prompt::Secret),
    ("microsoft.aad.brokerplugin", Prompt::Secret),
    ("microsoft.accountscontrol", Prompt::Secret),
    ("microsoft.bioenrollment", Prompt::Secret),
];

/// What the program at `path` shows, `windows` being Windows' own folder.
pub fn of(path: &str, windows: &str) -> Option<Prompt> {
    let (path, windows) = (path.to_lowercase(), windows.to_lowercase());
    let inside = path.strip_prefix(windows.trim_end_matches('\\'))?.strip_prefix('\\')?;
    let find = |list: &[(&str, Prompt)], name: &str| list.iter().find(|(n, _)| *n == name).map(|(_, p)| *p);
    match inside.split('\\').collect::<Vec<_>>()[..] {
        ["system32" | "syswow64", exe] => find(&SYSTEM32, exe),
        ["systemapps", package, _] => find(&PACKAGES, package.split('_').next()?),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prompt_is_told_by_its_program_and_folder() {
        let of = |p| of(p, r"C:\WINDOWS");
        assert_eq!(of(r"C:\Windows\System32\smartscreen.exe"), Some(Prompt::Asks));
        assert_eq!(of(r"C:\Windows\SysWOW64\msiexec.exe"), Some(Prompt::Asks));
        assert_eq!(of(r"C:\Windows\System32\CredentialUIBroker.exe"), Some(Prompt::Secret));
        assert_eq!(of(r"C:\Windows\System32\consent.exe"), Some(Prompt::Secret));
        let app = r"C:\Windows\SystemApps\microsoft.creddialoghost_cw5n1h2txyewy\CredDialogHost.exe";
        assert_eq!(of(app), Some(Prompt::Secret));
        // Anyone can give a file that name, not put it there.
        for other in [
            r"C:\Users\me\Downloads\smartscreen.exe",
            r"C:\Users\me\Windows\System32\smartscreen.exe",
            r"C:\Windows\Temp\smartscreen.exe",
            r"C:\Windows\System32\spool\drivers\consent.exe",
            r"C:\WindowsFake\System32\consent.exe",
            // Ordinary apps that live there, and what runs anybody's code.
            r"C:\Windows\System32\cmd.exe",
            r"C:\Windows\explorer.exe",
            r"C:\Windows\System32\rundll32.exe",
            // The dialogs to open or save a file: the app's own.
            r"C:\Windows\System32\PickerHost.exe",
            r"C:\Windows\System32\OpenWith.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            "",
        ] {
            assert_eq!(of(other), None, "{other}");
        }
    }
}
