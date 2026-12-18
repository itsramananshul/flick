//! `open "App"` on Windows: which installed app a name means, and whether a
//! window is that app's. OS-neutral; the launch itself is in `win::launch`.
//!
//! An app is opened by its name only, as the Start menu lists it (the shell's
//! Apps folder: Start-menu shortcuts, App Paths programs and Store apps such
//! as Notepad and Calculator). Never a path, a folder or arguments (a web
//! address is checked in `flick_client_core::link` and goes to the default
//! browser, never through here):
//! the name must be an Apps folder entry's (case aside), the file name of a
//! program the Start menu points to (`notepad` for
//! C:\Windows\System32\notepad.exe), the end of an entry's name ("edge"), or
//! one clearly a letter or two off (see [`pick`]).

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

/// Browsers by program file, the Windows names of the brain's list
/// (`flick/instant.py`, `_BROWSER_NAMES`).
pub fn is_browser(exe: &str) -> bool {
    const BROWSERS: [&str; 16] = [
        "chrome",
        "chromium",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc",
        "zen",
        "librewolf",
        "waterfox",
        "floorp",
        "dia",
        "comet",
        "thorium",
        "whale",
    ];
    BROWSERS.contains(&exe)
}

/// The browser window an opened address landed in: `before` and `now` are
/// the browser's windows as (handle, title), topmost first. A new window,
/// else the one whose title changed (a new tab is a new title).
pub fn landed(before: &[(isize, String)], now: &[(isize, String)]) -> Option<isize> {
    let new = now.iter().find(|(h, _)| !before.iter().any(|(b, _)| b == h));
    new.or_else(|| now.iter().find(|w| !before.contains(w)))
        .map(|(h, _)| *h)
}

/// The app `name` means, among the entries that are programs (never web
/// links or documents), in this order:
/// 1. the entry named `name` (case aside);
/// 2. the program `name`.exe (`notepad`);
/// 3. the shortest entry whose name ends in `name` ("edge" for Microsoft
///    Edge, "chrome" for Google Chrome);
/// 4. a name a letter or two off, as speech often hears it ("notpad",
///    "calculater"): only a clear winner, at least [`ALIKE`] alike and
///    [`MARGIN`] ahead of the next name, and never for under 5 letters.
pub fn pick<'a>(apps: &'a [App], name: &str) -> Option<&'a App> {
    let launchable = |a: &&App| {
        let p = a.parsing.to_lowercase();
        !(p.starts_with("http:") || p.starts_with("https:") || p.contains("://"))
            && (p.contains('!') || p.ends_with(".exe") || !p.contains('.'))
    };
    let apps: Vec<&App> = apps.iter().filter(launchable).collect();
    let want = words(name);
    if want.is_empty() {
        return None;
    }
    if let Some(a) = apps.iter().find(|a| words(&a.name) == want) {
        return Some(a);
    }
    if let Some(a) = apps
        .iter()
        .find(|a| a.parsing.to_lowercase().ends_with(".exe") && exe_stem(&a.parsing) == want)
    {
        return Some(a);
    }
    let suffix = format!(" {want}");
    if let Some(a) = apps
        .iter()
        .filter(|a| words(&a.name).ends_with(&suffix))
        .min_by_key(|a| a.name.chars().count())
    {
        return Some(a);
    }
    closest(&apps, name)
}

/// How alike a fuzzily matched name must be (1 - edits / length).
pub const ALIKE: f64 = 0.8;
/// How far the best fuzzy name must be ahead of the next one.
pub const MARGIN: f64 = 0.08;

/// Lowercase words separated by single spaces.
fn words(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Letters and digits only, lowercased: "Whats app" and "WhatsApp" agree.
fn key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn closest<'a>(apps: &[&'a App], name: &str) -> Option<&'a App> {
    let q = key(name);
    if !(5..=40).contains(&q.chars().count()) {
        return None;
    }
    // Best score per distinct name: the same app listed twice is no rival.
    let mut scored: Vec<(f64, String, &'a App)> = Vec::new();
    for a in apps {
        let k = key(&a.name);
        if scored.iter().any(|(_, seen, _)| *seen == k) {
            continue;
        }
        scored.push((similarity(&q, &k), k, a));
    }
    scored.sort_by(|x, y| y.0.total_cmp(&x.0));
    let (best, _, app) = scored.first()?;
    let next = scored.get(1).map_or(0.0, |s| s.0);
    (*best >= ALIKE && best - next >= MARGIN).then_some(*app)
}

/// 1 - edit distance / the longer length.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b {
        return 1.0;
    }
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut prev = row[0];
        row[0] = i;
        for j in 1..=b.len() {
            let cur = row[j];
            row[j] = (row[j] + 1)
                .min(row[j - 1] + 1)
                .min(prev + usize::from(a[i - 1] != b[j - 1]));
            prev = cur;
        }
    }
    1.0 - row[b.len()] as f64 / a.len().max(b.len()) as f64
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
            app("Microsoft Edge", "MSEdge"),
            app("Google Chrome", "Chrome"),
            app("Xfce Terminal (Ubuntu)", "Microsoft.AutoGenerated.{938D29D8}"),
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
    fn an_address_landed_in_the_new_or_the_changed_window() {
        let w = |h: isize, t: &str| (h, t.to_string());
        let before = [w(1, "Inbox"), w(2, "News")];
        assert_eq!(landed(&before, &before), None, "nothing happened yet");
        assert_eq!(landed(&before, &[w(1, "Inbox"), w(2, "Wikipedia")]), Some(2));
        assert_eq!(
            landed(&before, &[w(1, "Inbox (1)"), w(3, "Wikipedia"), w(2, "News")]),
            Some(3)
        );
        assert_eq!(landed(&[], &[w(4, "Wikipedia")]), Some(4));
        assert_eq!(landed(&before, &[w(1, "Inbox")]), None, "a closed window is not it");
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
    fn picks_by_the_end_of_a_name() {
        let a = apps();
        assert_eq!(pick(&a, "edge").unwrap().name, "Microsoft Edge");
        assert_eq!(pick(&a, "Chrome").unwrap().name, "Google Chrome");
        assert_eq!(pick(&a, "studio code").unwrap().name, "Visual Studio Code");
        assert_eq!(pick(&a, "site"), None, "web links never open");
        assert_eq!(pick(&a, "soft edge"), None, "whole words only");
    }

    #[test]
    fn picks_a_name_a_letter_or_two_off_only_when_clear() {
        let a = apps();
        assert_eq!(pick(&a, "notpad").unwrap().name, "Notepad");
        assert_eq!(pick(&a, "note pad").unwrap().name, "Notepad");
        assert_eq!(pick(&a, "calculater").unwrap().name, "Calculator");
        assert_eq!(pick(&a, "word pad").unwrap().name, "WordPad");
        assert_eq!(pick(&a, "Pant"), None, "under 5 letters");
        assert_eq!(pick(&a, "Photoshop"), None);
        assert_eq!(pick(&a, "Spotify"), None);
        assert!(similarity("notepad", "notpad") > ALIKE);
        assert_eq!(similarity("", "x"), 0.0);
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
