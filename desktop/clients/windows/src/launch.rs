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
//!
//! "open a root browser": the kind said after a misheard name narrows the
//! choice to the browsers Windows has registered, so even a short name is
//! found when only one of them is close.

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

/// A browser, as Windows itself knows it: registered for https links
/// (`RegisteredApplications`) or as a browser (`Clients\StartMenuInternet`).
#[derive(Debug, Clone, PartialEq)]
pub struct Browser {
    /// As it names itself: "Google Chrome".
    pub name: String,
    /// Its program file; for a Store app the full name of its package.
    pub program: String,
}

impl Browser {
    /// Is the program file `path` this browser? The registered file, any
    /// file of its package, or a program that calls itself the same
    /// (`called`: the name in a file) in the registered file's folder: some
    /// browsers register a launcher that starts the real one.
    pub fn runs(&self, path: &str, called: impl Fn(&str) -> Option<String>) -> bool {
        let (path_l, program) = (path.to_lowercase(), self.program.to_lowercase());
        let Some(end) = program.rfind('\\') else {
            return !program.is_empty() && path_l.contains(&format!(r"\windowsapps\{program}\"));
        };
        path_l == program
            || path_l.starts_with(&program[..=end])
                && called(&self.program).is_some_and(|name| called(path).as_ref() == Some(&name))
    }
}

/// The full name of the package an app's registered capabilities belong to:
/// `...\AppModel\Repository\Packages\<full name>\App\Capabilities`.
pub fn package_of(capabilities: &str) -> Option<&str> {
    let (_, rest) = capabilities.split_once(r"\AppModel\Repository\Packages\")?;
    rest.split('\\').next().filter(|p| !p.is_empty())
}

/// The program a registered browser's open command starts:
/// `"C:\...\chrome.exe"` or `C:\...\chrome.exe -flag`.
pub fn command_program(command: &str) -> &str {
    let c = command.trim();
    if let Some(quoted) = c.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or(quoted);
    }
    match c.to_ascii_lowercase().find(".exe") {
        Some(end) => &c[..end + 4],
        None => c,
    }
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
///    [`MARGIN`] ahead of the next name, and never for under 5 letters;
/// 5. "X browser": the one of `browsers` called X, or the only one close to
///    it ([`closest_browser`]).
pub fn pick<'a>(apps: &'a [App], browsers: &[Browser], name: &str) -> Option<&'a App> {
    // A path ends in its file's type; an app's own id ("Company.App") has
    // dots but no folders. The ids Windows makes up for shortcuts without
    // one hide what they open, so those stay out.
    let launchable = |a: &&App| {
        let p = a.parsing.to_lowercase();
        !(p.starts_with("http:") || p.starts_with("https:") || p.contains("://"))
            && (p.contains('!')
                || p.ends_with(".exe")
                || !(p.contains('.') && p.contains('\\') || p.starts_with("microsoft.autogenerated.")))
    };
    let apps: Vec<&App> = apps.iter().filter(launchable).collect();
    let want = words(name);
    if want.is_empty() {
        return None;
    }
    let found = named(&apps, &want);
    if found.is_some() {
        return found;
    }
    let kind = want.strip_suffix(" browser")?;
    let apps: Vec<&App> = apps.into_iter().filter(|a| registered(browsers, a)).collect();
    named(&apps, kind).or_else(|| closest_browser(&apps, kind))
}

/// The Start menu entry `a` is one of `browsers`.
fn registered(browsers: &[Browser], a: &App) -> bool {
    let name = words(&a.name);
    browsers
        .iter()
        .any(|b| words(&b.name) == name || words(&b.name).ends_with(&format!(" {name}")))
}

fn named<'a>(apps: &[&'a App], want: &str) -> Option<&'a App> {
    if let Some(a) = apps.iter().find(|a| words(&a.name) == want) {
        return Some(*a);
    }
    if let Some(a) = apps
        .iter()
        .find(|a| a.parsing.to_lowercase().ends_with(".exe") && exe_stem(&a.parsing) == want)
    {
        return Some(*a);
    }
    let suffix = format!(" {want}");
    if let Some(a) = apps
        .iter()
        .filter(|a| words(&a.name).ends_with(&suffix))
        .min_by_key(|a| a.name.chars().count())
    {
        return Some(*a);
    }
    closest(apps, want, 5, ALIKE, MARGIN)
}

/// Among the few browsers a PC has, a name of three letters with one wrong
/// is still clear ("root" for Roo), when no other comes near.
fn closest_browser<'a>(apps: &[&'a App], name: &str) -> Option<&'a App> {
    closest(apps, name, 3, 0.7, 0.25)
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

fn closest<'a>(apps: &[&'a App], name: &str, shortest: usize, alike: f64, margin: f64) -> Option<&'a App> {
    let q = key(name);
    if !(shortest..=40).contains(&q.chars().count()) {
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
    (*best >= alike && best - next >= margin).then_some(*app)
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
        assert_eq!(pick(&a, &[], "calculator").unwrap().name, "Calculator");
        assert_eq!(pick(&a, &[], "NOTEPAD").unwrap().name, "Notepad");
        assert_eq!(pick(&a, &[], "code").unwrap().name, "Visual Studio Code");
        assert_eq!(pick(&a, &[], "wordpad").unwrap().name, "WordPad");
        assert_eq!(pick(&a, &[], "Calc"), None, "no prefix guesses");
        assert_eq!(pick(&a, &[], "Product site"), None, "web links never open");
        assert_eq!(pick(&a, &[], "Read me"), None, "documents never open");
        assert_eq!(pick(&a, &[], "Spotify"), None);
    }

    #[test]
    fn picks_by_the_end_of_a_name() {
        let a = apps();
        assert_eq!(pick(&a, &[], "edge").unwrap().name, "Microsoft Edge");
        assert_eq!(pick(&a, &[], "Chrome").unwrap().name, "Google Chrome");
        assert_eq!(pick(&a, &[], "studio code").unwrap().name, "Visual Studio Code");
        assert_eq!(pick(&a, &[], "site"), None, "web links never open");
        assert_eq!(pick(&a, &[], "soft edge"), None, "whole words only");
    }

    #[test]
    fn picks_a_name_a_letter_or_two_off_only_when_clear() {
        let a = apps();
        assert_eq!(pick(&a, &[], "notpad").unwrap().name, "Notepad");
        assert_eq!(pick(&a, &[], "note pad").unwrap().name, "Notepad");
        assert_eq!(pick(&a, &[], "calculater").unwrap().name, "Calculator");
        assert_eq!(pick(&a, &[], "word pad").unwrap().name, "WordPad");
        assert_eq!(pick(&a, &[], "Pant"), None, "under 5 letters");
        assert_eq!(pick(&a, &[], "Photoshop"), None);
        assert_eq!(pick(&a, &[], "Spotify"), None);
        assert!(similarity("notepad", "notpad") > ALIKE);
        assert_eq!(similarity("", "x"), 0.0);
    }

    #[test]
    fn any_browser_windows_knows_is_one() {
        let b = |program: &str| Browser {
            name: "Some Browser".into(),
            program: program.into(),
        };
        let called = |path: &str| match path.to_lowercase() {
            p if p.contains("updater") => Some("Some Updater".to_string()),
            p if p.contains(r"\some\") => Some("Some Browser".to_string()),
            _ => None,
        };
        let some = b(r"C:\Users\x\AppData\Local\Some\launcher.exe");
        assert!(some.runs(r"c:\users\X\AppData\local\some\Launcher.exe", |_| None));
        assert!(some.runs(r"C:\Users\x\AppData\Local\Some\120.1\some.exe", called), "started by it");
        assert!(!some.runs(r"C:\Users\x\AppData\Local\Some\updater.exe", called));
        assert!(!some.runs(r"C:\Users\x\AppData\Local\Some\noname.exe", |_| None));
        assert!(!some.runs(r"C:\Games\launcher.exe", called), "only a file of the same name");
        let store = b("TheBrowserCompany.Arc_1.2.3.0_x64__ttt1ap7aakyb4");
        assert!(store.runs(
            r"C:\Program Files\WindowsApps\TheBrowserCompany.Arc_1.2.3.0_x64__ttt1ap7aakyb4\Arc.exe",
            |_| None
        ));
        assert!(!store.runs(r"C:\Program Files\WindowsApps\Other_1_x64__abc\Arc.exe", |_| None));
        assert!(!b("").runs(r"C:\Windows\notepad.exe", |_| None));
        assert_eq!(
            package_of(
                r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages\Arc_1_x64__t\App\Capabilities"
            ),
            Some("Arc_1_x64__t")
        );
        assert_eq!(package_of(r"Software\Clients\StartMenuInternet\Some\Capabilities"), None);
    }

    /// Both ways a speech model heard a browser called Roo.
    #[test]
    fn a_misheard_browser_is_one_of_those_installed() {
        let b = |name: &str, exe: &str| Browser {
            name: name.into(),
            program: format!(r"C:\Apps\{exe}.exe"),
        };
        let browsers = [
            b("Google Chrome", "chrome"),
            b("Microsoft Edge", "msedge"),
            b("Brave", "brave"),
            b("Roo", "roo"),
            b("Comet", "comet"),
            b("Internet Explorer", "iexplore"),
        ];
        let mut a = apps();
        a.push(app("Roo", "Roo-Browser.JZJZ.profile.Default"));
        a.push(app("Brave", "Brave"));
        a.push(app("Comet", "Comet.JZJT"));
        a.push(app("Boot", "Boot"));
        assert_eq!(pick(&a, &browsers, "root browser").unwrap().name, "Roo");
        assert_eq!(pick(&a, &browsers, "roo").unwrap().name, "Roo", "spelled out");
        assert_eq!(pick(&a, &browsers, "chrome browser").unwrap().name, "Google Chrome");
        assert_eq!(pick(&a, &browsers, "edge browser").unwrap().name, "Microsoft Edge");
        // Not clearly one of them: asked, never guessed.
        assert_eq!(pick(&a, &browsers, "roue browser"), None);
        assert_eq!(pick(&a, &browsers, "web browser"), None);
        assert_eq!(pick(&a, &browsers, "private browser"), None);
        assert_eq!(pick(&a, &browsers, "root"), None, "no kind said");
        a.push(app("Rook", "Rook"));
        let mut two = browsers.to_vec();
        two.push(b("Rook", "rook"));
        assert_eq!(pick(&a, &two, "root browser"), None, "two are as close");
    }

    #[test]
    fn apps_with_dotted_ids_open_and_made_up_ids_do_not() {
        let a = [
            app("Remote Desktop Connection", "Microsoft.Windows.RemoteDesktop"),
            app("Reload Configuration", "Microsoft.AutoGenerated.{2DA4}"),
            app("Release Notes", r"{6D80}\VLC\NEWS.txt"),
        ];
        assert!(pick(&a, &[], "remote desktop connection").is_some());
        assert_eq!(pick(&a, &[], "reload configuration"), None);
        assert_eq!(pick(&a, &[], "release notes"), None);
    }

    #[test]
    fn the_program_of_an_open_command() {
        assert_eq!(command_program(r#""C:\A b\chrome.exe" --x"#), r"C:\A b\chrome.exe");
        assert_eq!(command_program(r"C:\A b\Roo.EXE -x"), r"C:\A b\Roo.EXE");
        assert_eq!(command_program("thing"), "thing");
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
