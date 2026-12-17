//! `open "App"` on Windows: which installed app a name means, and whether a
//! window is that app's. OS-neutral; the launch itself is in `win::launch`.
//!
//! An app is opened by its name only, as the Start menu lists it (the shell's
//! Apps folder: Start-menu shortcuts, App Paths programs and Store apps such
//! as Notepad and Calculator). Never a path, a URL, a folder or arguments:
//! the name must match an Apps folder entry exactly (case aside), or the
//! file name of a program the Start menu points to (`notepad` for
//! C:\Windows\System32\notepad.exe).

/// One entry of the shell's Apps folder.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// As the Start menu shows it: "Notepad", "Calculator".
    pub name: String,
    /// Its parsing name: a Store app's AppUserModelID
    /// (`Microsoft.WindowsCalculator_8wekyb3d8bbwe!App`), a program's path,
    /// or a known-folder path (`{1AC14E77-...}\notepad.exe`).
    pub parsing: String,
}

/// The longest app name accepted.
pub const MAX_NAME: usize = 100;

/// The name, trimmed, when it can only be an app's name: not empty, not too
/// long, no control characters and nothing a path, URL, shell or argument
/// list needs (`\ / : * ? " < > | %`, a leading `.` or `-`).
pub fn valid_name(name: &str) -> Result<&str, String> {
    let n = name.trim();
    let bad = n.is_empty()
        || n.chars().count() > MAX_NAME
        || n.starts_with(['.', '-'])
        || n.chars()
            .any(|c| c.is_control() || matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%'));
    if bad {
        return Err(format!(
            "open_not_found: {n:?} is not an app name (open takes the name the Start menu shows)"
        ));
    }
    Ok(n)
}

/// The file name of a path without `.exe`, lowercased.
pub fn exe_stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase();
    file.strip_suffix(".exe").unwrap_or(&file).to_string()
}

/// The app `name` means: an entry whose name is `name` (case aside), else
/// one whose program file is `name`.exe. Entries that are web links or
/// documents are never picked.
pub fn pick<'a>(apps: &'a [App], name: &str) -> Option<&'a App> {
    let launchable = |a: &&App| {
        let p = a.parsing.to_lowercase();
        !(p.starts_with("http:") || p.starts_with("https:") || p.contains("://"))
            && (p.contains('!') || p.ends_with(".exe") || !p.contains('.'))
    };
    let want = name.to_lowercase();
    apps.iter()
        .filter(launchable)
        .find(|a| a.name.to_lowercase() == want)
        .or_else(|| {
            apps.iter()
                .filter(launchable)
                .find(|a| a.parsing.to_lowercase().ends_with(".exe") && exe_stem(&a.parsing) == want)
        })
}

/// A window titled for the app `name`: "Calculator", "Flick test.txt -
/// Notepad", "Notepad".
pub fn titled(title: &str, name: &str) -> bool {
    let (t, n) = (title.trim().to_lowercase(), name.trim().to_lowercase());
    !n.is_empty()
        && (t == n
            || [" - ", " \u{2013} ", " \u{2014} "]
                .iter()
                .any(|sep| t.ends_with(&format!("{sep}{n}"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, parsing: &str) -> App {
        App {
            name: name.into(),
            parsing: parsing.into(),
        }
    }

    fn apps() -> Vec<App> {
        vec![
            app("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            app("Notepad", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
            app("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"),
            app(
                "Visual Studio Code",
                r"C:\Users\x\AppData\Local\Programs\Microsoft VS Code\Code.exe",
            ),
            app(
                "WordPad",
                r"{6D809377-6AF0-444B-8957-A3773F02200E}\Windows NT\Accessories\wordpad.exe",
            ),
            app("Product site", "https://example.com/"),
            app("Read me", r"C:\Program Files\X\readme.txt"),
        ]
    }

    #[test]
    fn names_only() {
        assert_eq!(valid_name("  Notepad "), Ok("Notepad"));
        assert_eq!(valid_name("Visual Studio Code"), Ok("Visual Studio Code"));
        for bad in [
            "",
            "   ",
            r"C:\Windows\notepad.exe",
            "notepad.exe /p x",
            "https://example.com",
            "..",
            "-x",
            "a\nb",
            "%COMSPEC%",
            "cmd | x",
            "\"Notepad\"",
        ] {
            assert!(
                valid_name(bad).is_err_and(|e| e.starts_with("open_not_found")),
                "{bad:?}"
            );
        }
        assert!(valid_name(&"a".repeat(MAX_NAME + 1)).is_err());
    }

    #[test]
    fn picks_by_start_menu_name_then_program_file() {
        let a = apps();
        assert_eq!(pick(&a, "calculator").unwrap().name, "Calculator");
        assert_eq!(pick(&a, "NOTEPAD").unwrap().name, "Notepad");
        assert_eq!(pick(&a, "code").unwrap().name, "Visual Studio Code");
        assert_eq!(pick(&a, "wordpad").unwrap().name, "WordPad");
        assert_eq!(pick(&a, "Calc"), None, "no prefix guesses");
        assert_eq!(pick(&a, "Product site"), None, "web links never open");
        assert_eq!(pick(&a, "Read me"), None, "documents never open");
        assert_eq!(pick(&a, "Spotify"), None);
    }

    #[test]
    fn windows_titled_for_an_app() {
        assert!(titled("Calculator", "calculator"));
        assert!(titled("Flick test.txt - Notepad", "Notepad"));
        assert!(titled("Untitled \u{2014} Notepad", "notepad"));
        assert!(!titled("Notepad tips.txt - Notepad++", "Notepad"));
        assert!(!titled("Calculator notes - Notepad", "Calculator"));
        assert!(!titled("Anything", ""));
    }

    #[test]
    fn exe_stems() {
        assert_eq!(exe_stem(r"C:\Windows\System32\NOTEPAD.EXE"), "notepad");
        assert_eq!(exe_stem("CalculatorApp.exe"), "calculatorapp");
    }
}
