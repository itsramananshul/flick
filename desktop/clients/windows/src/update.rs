//! Updates from GitHub Releases: what to install and how the folders swap.
//!
//! Flick for Windows is portable: one per-user folder (`<root>\bin`,
//! `<root>\brain`), no installer and no prompts. The app asks GitHub for
//! the latest release (drafts and prereleases are never offered), compares
//! its `vMAJOR.MINOR.PATCH` tag with its own version, downloads
//! `Flick-windows-<ver>.zip`, checks it against the release's
//! `SHA256SUMS.txt` and unpacks it next to the root (`<root>.new`). Then
//! `flick-updater` waits for Flick to exit, moves the root aside
//! (`<root>.old`), moves the new folder in, starts Flick and removes the old
//! folder once the new one runs; when it does not, the old folder comes back.
//!
//! Pure: the network, the hash and the process are the caller's
//! (`win::update`, `bin/updater.rs`); tested on any OS.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The latest published release (GitHub leaves out drafts and prereleases).
/// When it has no complete Windows build, the newest one that has is taken
/// from the list of all releases (`list_url`).
pub const LATEST_URL: &str = match TEST_FEED {
    Some(url) => url,
    None => "https://api.github.com/repos/itsramananshul/flick/releases/latest",
};
/// A test build's own release, on this PC: set FLICK_UPDATE_FEED while
/// building. A released Flick has none, and nothing can give it one.
pub const TEST_FEED: Option<&str> = option_env!("FLICK_UPDATE_FEED");
/// Releases on one page of the list, the most GitHub gives.
pub const PER_PAGE: usize = 100;

/// One page of all releases, beside `LATEST_URL`.
pub fn list_url(page: usize) -> String {
    let base = LATEST_URL.rsplit_once('/').map_or(LATEST_URL, |(base, _)| base);
    format!("{base}?per_page={PER_PAGE}&page={page}")
}

/// The release's checksums: one `<sha256>  <asset>` line per asset.
pub const SUMS: &str = "SHA256SUMS.txt";
/// Checked at launch and then this often, plus up to `CHECK_SPREAD`, so
/// copies that start together do not all ask at the same moment.
pub const CHECK_EVERY: Duration = Duration::from_secs(60 * 60);
pub const CHECK_SPREAD: Duration = Duration::from_secs(10 * 60);
/// The app in the root, and the updater that comes with it.
pub const APP_EXE: &str = r"bin\flick-windows-app.exe";
pub const UPDATER_EXE: &str = r"bin\flick-updater.exe";

/// `MAJOR.MINOR.PATCH`, compared as numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// `0.2.1` or `v0.2.1`; anything else (a suffix, a fourth part) is None.
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut parts = s.split('.');
        let mut next = || -> Option<u32> {
            let p = parts.next()?;
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
                return None;
            }
            p.parse().ok()
        };
        let v = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The Windows download for a version.
pub fn zip_name(v: Version) -> String {
    format!("Flick-windows-{v}.zip")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// What a release means for the running version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    UpToDate,
    /// Newer, but without a complete Windows build: not offered, and not
    /// called up to date either.
    NotForWindows(Version),
    Available { version: Version, zip: Asset, sums: Asset },
}

const UNREADABLE: &str = "GitHub sent an answer Flick cannot read";

/// Read GitHub's answer for the latest release. A draft, a prerelease or a
/// tag that is not `vMAJOR.MINOR.PATCH` is never offered. Neither is a newer
/// release without the Windows zip or the checksums: those files may come
/// later, or never.
pub fn decide(running: Version, json: &str) -> Result<Found, String> {
    let r: serde_json::Value = serde_json::from_str(json).map_err(|_| UNREADABLE)?;
    Ok(judge(running, &r))
}

/// One page of the list of releases: how many it holds, and the newer ones
/// with a Windows build, each with its notes.
pub fn page(running: Version, json: &str) -> Result<(usize, Vec<(Found, String)>), String> {
    let all: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|_| UNREADABLE)?;
    let builds = all
        .iter()
        .map(|r| (judge(running, r), r["body"].as_str().unwrap_or_default().to_string()))
        .filter(|(found, _)| matches!(found, Found::Available { .. }))
        .collect();
    Ok((all.len(), builds))
}

/// Newest version first; GitHub lists by date.
pub fn newest_first(builds: &mut [(Found, String)]) {
    builds.sort_by_key(|(found, _)| match found {
        Found::Available { version, .. } => std::cmp::Reverse(Some(*version)),
        _ => std::cmp::Reverse(None),
    });
}

fn judge(running: Version, r: &serde_json::Value) -> Found {
    if r["draft"].as_bool() != Some(false) || r["prerelease"].as_bool() != Some(false) {
        return Found::UpToDate;
    }
    let Some(version) = r["tag_name"].as_str().and_then(Version::parse) else {
        return Found::UpToDate;
    };
    if version <= running {
        return Found::UpToDate;
    }
    let asset = |name: &str| {
        r["assets"].as_array()?.iter().find_map(|a| {
            (a["name"].as_str()? == name).then(|| Asset {
                name: name.to_string(),
                url: a["browser_download_url"].as_str().unwrap_or_default().to_string(),
                size: a["size"].as_u64().unwrap_or(0),
            })
        })
    };
    let https = |a: Option<Asset>| a.filter(|a| a.url.starts_with("https://") || TEST_FEED.is_some());
    let (Some(zip), Some(sums)) = (https(asset(&zip_name(version))), https(asset(SUMS))) else {
        return Found::NotForWindows(version);
    };
    Found::Available { version, zip, sums }
}

/// An available release is offered only once its checksums (`sums`, the
/// file's text) list its zip.
pub fn offered(found: Found, sums: &str) -> Found {
    match &found {
        Found::Available { version, zip, .. } if listed_sum(sums, &zip.name).is_none() => Found::NotForWindows(*version),
        _ => found,
    }
}

/// One HTTP answer, as `curl --include` prints it.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub etag: Option<String>,
    pub body: String,
}

/// The last answer in `out`: a proxy's and any redirect's headers come first.
pub fn last_answer(out: &str) -> Option<Answer> {
    let mut rest = out;
    let mut last = None;
    while rest.starts_with("HTTP/") {
        let (head, body) = rest.split_once("\r\n\r\n")?;
        let mut lines = head.lines();
        let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
        let etag = lines.find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("etag").then(|| value.trim().to_string())
        });
        last = Some(Answer { status, etag, body: String::new() });
        rest = body;
    }
    last.map(|a| Answer { body: rest.to_string(), ..a })
}

/// The SHA-256 the sums file lists for `name` (`<hex>  <name>` or
/// `<hex> *<name>`), lower case.
pub fn listed_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hex, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start();
        let file = file.strip_prefix('*').unwrap_or(file);
        (file == name && hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
            .then(|| hex.to_ascii_lowercase())
    })
}

/// The download matches its listed checksum.
pub fn verify(sums: &str, name: &str, actual: &str) -> Result<(), String> {
    match listed_sum(sums, name) {
        None => Err(format!("{name} is not in {SUMS}, so Flick will not install it")),
        Some(want) if want == actual.to_ascii_lowercase() => Ok(()),
        Some(_) => Err(format!(
            "{name} does not match its checksum, so Flick did not install it"
        )),
    }
}

/// What keeps a checked update from restarting Flick by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// Waited for as long as it takes.
    Task(&'static str),
    /// Over within `STUCK_AFTER`, or taken as stuck (a television the
    /// microphone hears all evening).
    Passing(&'static str),
}

/// How long nobody may have used the PC, or Flick by voice, before an update
/// restarts Flick by itself (as on the Mac).
pub const AWAY_FOR: Duration = Duration::from_secs(2 * 60);
pub const STUCK_AFTER: Duration = Duration::from_secs(10 * 60);

/// Why the restart waits, or nothing. `busy`: what Flick does now and for
/// how long; `unused`: since the keyboard, the pointer or Flick was used.
pub fn waits_for(busy: Option<(Busy, Duration)>, unused: Duration) -> Option<&'static str> {
    match busy {
        Some((Busy::Task(why), _)) => Some(why),
        Some((Busy::Passing(why), since)) if since < STUCK_AFTER => Some(why),
        _ if unused < AWAY_FOR => Some("the PC is in use"),
        _ => None,
    }
}

/// What Flick was doing when it quit for an update (`update.json`), so the
/// one that starts next goes on the same way.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Handover {
    /// The version it quit for.
    pub to: String,
    /// When, in seconds since 1970.
    pub at: u64,
    /// The microphone was on.
    pub mic: bool,
    /// Guide mode, not Drive.
    pub guide: bool,
    /// The app Flick was summoned in (private mode shares only that one).
    pub front: Option<String>,
    /// The page Settings was open on.
    pub settings: Option<usize>,
    /// Set by the updater: another program held Flick's folder, so the old
    /// version was started again. The new one itself was never tried.
    pub blocked: bool,
}

/// Older than this it is no restart for an update any more.
const HANDOVER_FOR: u64 = 5 * 60;

impl Handover {
    /// It was written a moment ago: go on as it says.
    pub fn fresh(&self, now: u64) -> bool {
        self.at <= now && now - self.at < HANDOVER_FOR
    }

    /// The version that should run now and does not: it did not start, and
    /// the old one came back. Installed again only when the user asks.
    pub fn failed(&self, running: Version) -> Option<Version> {
        Version::parse(&self.to).filter(|to| *to > running)
    }
}

/// The install root for the app at `exe` (`<root>\bin\flick-windows-app.exe`),
/// when it is in a per-user folder (`per_user`: %LOCALAPPDATA%, the profile).
/// Anywhere else (Program Files, a build folder) Flick does not update
/// itself.
pub fn install_root(exe: &Path, per_user: &[PathBuf]) -> Option<PathBuf> {
    let bin = exe.parent()?;
    if !bin.file_name()?.to_str()?.eq_ignore_ascii_case("bin") {
        return None;
    }
    let root = bin.parent()?;
    let low = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    let r = low(root);
    let program_files = r.contains("\\program files");
    let inside = per_user
        .iter()
        .map(|d| low(d))
        .filter(|d| !d.is_empty())
        .any(|d| r.starts_with(&(d + "\\")));
    (inside && !program_files).then(|| root.to_path_buf())
}

/// The folders of one update, side by side with the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub root: PathBuf,
    /// The new version, unpacked.
    pub staged: PathBuf,
    /// The running version, kept until the new one starts.
    pub backup: PathBuf,
    /// A new version that did not start, moved out of the way.
    pub failed: PathBuf,
    /// The download.
    pub zip: PathBuf,
}

pub fn folders(root: &Path) -> Folders {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "app".into());
    let side = |suffix: &str| root.with_file_name(format!("{name}{suffix}"));
    Folders {
        root: root.to_path_buf(),
        staged: side(".new"),
        backup: side(".old"),
        failed: side(".failed"),
        zip: side(".download.zip"),
    }
}

/// Move the running version aside and the new one in. When the new one
/// cannot move in, the old one goes back and the error is returned.
pub fn swap(f: &Folders, rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>) -> Result<(), String> {
    rename(&f.root, &f.backup).map_err(|e| format!("could not move {} aside: {e}", f.root.display()))?;
    if let Err(e) = rename(&f.staged, &f.root) {
        rename(&f.backup, &f.root).map_err(|e2| format!("could not put the old version back: {e2} (after: {e})"))?;
        return Err(format!("could not move the new version in: {e}"));
    }
    Ok(())
}

/// The new version did not start: it goes to `failed` and the old one back.
pub fn roll_back(f: &Folders, rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>) -> Result<(), String> {
    rename(&f.root, &f.failed).map_err(|e| format!("could not move the new version out: {e}"))?;
    rename(&f.backup, &f.root).map_err(|e| format!("could not put the old version back: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn release(tag: &str, draft: bool, pre: bool, assets: &[&str]) -> String {
        let assets: Vec<_> = assets
            .iter()
            .map(|n| serde_json::json!({"name": n, "size": 10, "browser_download_url": format!("https://github.com/itsramananshul/flick/releases/download/{tag}/{n}")}))
            .collect();
        serde_json::json!({"tag_name": tag, "draft": draft, "prerelease": pre, "assets": assets}).to_string()
    }

    #[test]
    fn versions_compare_as_numbers() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("0.2.10") > v("0.2.9"));
        assert!(v("v1.0.0") > v("0.99.99"));
        assert_eq!(v("v0.2.1"), v("0.2.1"));
        assert_eq!(v("0.2.1").to_string(), "0.2.1");
        for bad in ["0.2", "0.2.1.4", "0.2.1-beta", "v", "", "0.02.1", "a.b.c", "0.2.-1"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_last_answer_counts_and_keeps_its_etag() {
        let out = "HTTP/1.1 200 Connection established\r\n\r\nHTTP/2 301 \r\nlocation: https://api.github.com/x\r\netag: \"old\"\r\n\r\nHTTP/2 200 \r\ncontent-type: application/json\r\nETag: W/\"abc\"\r\n\r\n{\"a\":\"x\\r\\n\"}";
        let a = last_answer(out).unwrap();
        assert_eq!((a.status, a.etag.as_deref(), a.body.as_str()), (200, Some("W/\"abc\""), "{\"a\":\"x\\r\\n\"}"));
        let a = last_answer("HTTP/2 304 \r\netag: \"abc\"\r\n\r\n").unwrap();
        assert_eq!((a.status, a.body.as_str()), (304, ""));
        assert_eq!(last_answer("{}"), None);
        assert_eq!(last_answer("HTTP/2 200 \r\ncut"), None);
    }

    #[test]
    fn a_newer_release_offers_the_windows_zip_and_its_checksums() {
        let json = release(
            "v0.2.1",
            false,
            false,
            &["Flick-mac-0.2.1.zip", "Flick-windows-0.2.1.zip", SUMS],
        );
        let Found::Available { version, zip, sums } = decide(Version(0, 2, 0), &json).unwrap() else {
            panic!("not offered")
        };
        assert_eq!(version, Version(0, 2, 1));
        assert_eq!(zip.name, "Flick-windows-0.2.1.zip");
        assert!(zip.url.ends_with("/v0.2.1/Flick-windows-0.2.1.zip"));
        assert_eq!(sums.name, SUMS);
    }

    #[test]
    fn the_same_or_an_older_release_is_up_to_date() {
        let all = ["Flick-windows-0.2.0.zip", SUMS];
        assert_eq!(
            decide(Version(0, 2, 0), &release("v0.2.0", false, false, &all)).unwrap(),
            Found::UpToDate
        );
        assert_eq!(
            decide(Version(0, 3, 0), &release("v0.2.0", false, false, &all)).unwrap(),
            Found::UpToDate
        );
    }

    #[test]
    fn drafts_prereleases_and_odd_tags_are_never_offered() {
        let all = ["Flick-windows-0.9.0.zip", SUMS];
        for json in [
            release("v0.9.0", true, false, &all),
            release("v0.9.0", false, true, &all),
            release("nightly", false, false, &all),
            release("v0.9.0-rc1", false, false, &all),
        ] {
            assert_eq!(decide(Version(0, 2, 0), &json).unwrap(), Found::UpToDate, "{json}");
        }
    }

    #[test]
    fn a_release_without_the_windows_zip_or_checksums_is_not_called_up_to_date() {
        let mac_only = release("v0.2.1", false, false, &["Flick-mac-0.2.1.zip", SUMS]);
        let no_sums = release("v0.2.1", false, false, &["Flick-windows-0.2.1.zip"]);
        // The zip of another version does not count.
        let other = release("v0.2.1", false, false, &["Flick-windows-0.2.0.zip", SUMS]);
        let empty = release("v0.2.1", false, false, &[]);
        for json in [mac_only, no_sums, other, empty] {
            assert_eq!(decide(Version(0, 2, 0), &json).unwrap(), Found::NotForWindows(Version(0, 2, 1)), "{json}");
            assert_eq!(decide(Version(0, 2, 1), &json).unwrap(), Found::UpToDate, "{json}");
        }
        assert!(decide(Version(0, 2, 0), "not json").is_err());
    }

    #[test]
    fn a_release_is_offered_only_once_its_checksums_list_the_windows_zip() {
        let json = release(
            "v0.2.1",
            false,
            false,
            &["Flick-mac-0.2.1.zip", "Flick-windows-0.2.1.zip", SUMS],
        );
        let found = decide(Version(0, 2, 0), &json).unwrap();
        let mac_line = format!("{}  Flick-mac-0.2.1.zip\n", "a".repeat(64));
        let both = format!("{mac_line}{}  Flick-windows-0.2.1.zip\n", "b".repeat(64));
        assert_eq!(offered(found.clone(), &mac_line), Found::NotForWindows(Version(0, 2, 1)));
        assert_eq!(offered(found.clone(), &both), found);
        assert_eq!(offered(Found::UpToDate, &both), Found::UpToDate);
    }

    /// A release for the Mac alone once hid every Windows build before it.
    #[test]
    fn the_newest_release_with_a_windows_build_is_found_in_the_list() {
        let list = format!(
            "[{}]",
            [
                release("v0.3.0", false, false, &["Flick-windows-0.3.0.zip", SUMS]),
                release("v0.3.2", false, false, &["Flick-mac-0.3.2.zip", SUMS]),
                release("v0.3.10", true, false, &["Flick-windows-0.3.10.zip", SUMS]),
                release("v0.3.1", false, false, &["Flick-windows-0.3.1.zip", SUMS]),
                release("v0.2.9", false, false, &["Flick-windows-0.2.9.zip", SUMS]),
            ]
            .join(",")
        );
        let versions = |running| {
            let (all, mut builds) = page(running, &list).unwrap();
            assert_eq!(all, 5);
            newest_first(&mut builds);
            builds
                .iter()
                .map(|(f, _)| match f {
                    Found::Available { version, .. } => *version,
                    other => panic!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(versions(Version(0, 2, 9)), [Version(0, 3, 1), Version(0, 3, 0)]);
        assert_eq!(versions(Version(0, 3, 1)), []);
        assert!(page(Version(0, 2, 9), "{}").is_err());
        assert!(list_url(2).ends_with("?per_page=100&page=2"));
    }

    /// A release also holds copies whose names never change, for the download
    /// links on the front page, and the phone app. They come first here, with
    /// other checksums, so picking one by accident would show.
    #[test]
    fn files_with_fixed_names_are_not_taken_for_the_update() {
        let extra = [
            "Flick-mac.zip",
            "Flick-windows.zip",
            "Flick-android.apk",
            "Flick-android-0.2.1.apk",
        ];
        let mut names = extra.to_vec();
        names.extend(["Flick-mac-0.2.1.zip", "Flick-windows-0.2.1.zip", SUMS]);
        let found = decide(Version(0, 2, 0), &release("v0.2.1", false, false, &names)).unwrap();
        let Found::Available { zip, .. } = &found else {
            panic!("not offered")
        };
        assert_eq!(zip.name, "Flick-windows-0.2.1.zip");
        let copies = format!("{0}  Flick-windows.zip\n{0}  Flick-android.apk\n", "a".repeat(64));
        let all = format!("{copies}{}  Flick-windows-0.2.1.zip\n", "b".repeat(64));
        assert_eq!(listed_sum(&all, "Flick-windows-0.2.1.zip"), Some("b".repeat(64)));
        assert_eq!(offered(found.clone(), &all), found);
        // Alone they are no Windows build and no checksum for one.
        assert_eq!(offered(found, &copies), Found::NotForWindows(Version(0, 2, 1)));
        let mut only = extra.to_vec();
        only.push(SUMS);
        let json = release("v0.2.1", false, false, &only);
        assert_eq!(decide(Version(0, 2, 0), &json).unwrap(), Found::NotForWindows(Version(0, 2, 1)));
    }

    #[test]
    fn the_checksum_must_be_listed_and_match() {
        let a = "a".repeat(64);
        let b = "B".repeat(64);
        let sums = format!("{a}  Flick-mac-0.2.1.zip\n{b} *Flick-windows-0.2.1.zip\n");
        assert_eq!(listed_sum(&sums, "Flick-windows-0.2.1.zip"), Some("b".repeat(64)));
        assert!(verify(&sums, "Flick-windows-0.2.1.zip", &"b".repeat(64)).is_ok());
        let wrong = verify(&sums, "Flick-windows-0.2.1.zip", &"c".repeat(64)).unwrap_err();
        assert!(wrong.contains("does not match"), "{wrong}");
        assert!(
            verify(&sums, "Flick-windows-0.2.2.zip", &"b".repeat(64))
                .unwrap_err()
                .contains("not in")
        );
        assert!(verify("short  Flick-windows-0.2.1.zip", "Flick-windows-0.2.1.zip", "short").is_err());
    }

    #[test]
    #[cfg_attr(not(windows), ignore = "Path reads a backslash as a separator only on Windows")]
    fn only_a_per_user_folder_updates_itself() {
        let local = PathBuf::from(r"C:\Users\sam\AppData\Local");
        let users = [local.clone(), PathBuf::from(r"C:\Users\sam")];
        let app = Path::new(r"C:\Users\sam\AppData\Local\Flick\app\bin\flick-windows-app.exe");
        assert_eq!(
            install_root(app, &users),
            Some(PathBuf::from(r"C:\Users\sam\AppData\Local\Flick\app"))
        );
        let pf = Path::new(r"C:\Program Files\Flick\bin\flick-windows-app.exe");
        assert_eq!(install_root(pf, &users), None);
        let build = Path::new(r"D:\src\flick\target\release\flick-windows-app.exe");
        assert_eq!(install_root(build, &users), None);
        let other_user = Path::new(r"C:\Users\samuel\Flick\bin\flick-windows-app.exe");
        assert_eq!(install_root(other_user, &users[1..]), None);
        let no_bin = Path::new(r"C:\Users\sam\AppData\Local\Flick\flick-windows-app.exe");
        assert_eq!(install_root(no_bin, &users), None);
    }

    #[test]
    fn the_update_folders_sit_beside_the_root() {
        let f = folders(Path::new(r"C:\Users\sam\AppData\Local\Flick\app"));
        assert_eq!(f.staged, PathBuf::from(r"C:\Users\sam\AppData\Local\Flick\app.new"));
        assert_eq!(f.backup, PathBuf::from(r"C:\Users\sam\AppData\Local\Flick\app.old"));
        assert_eq!(f.failed, PathBuf::from(r"C:\Users\sam\AppData\Local\Flick\app.failed"));
        assert_eq!(
            f.zip,
            PathBuf::from(r"C:\Users\sam\AppData\Local\Flick\app.download.zip")
        );
    }

    fn tree(base: &Path) -> Folders {
        let f = folders(&base.join("app"));
        fs::create_dir_all(f.root.join("bin")).unwrap();
        fs::write(f.root.join("bin").join("version"), "0.2.0").unwrap();
        fs::create_dir_all(f.staged.join("bin")).unwrap();
        fs::write(f.staged.join("bin").join("version"), "0.2.1").unwrap();
        f
    }

    fn version_in(p: &Path) -> String {
        fs::read_to_string(p.join("bin").join("version")).unwrap()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flick-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_swap_moves_the_new_version_in_and_keeps_the_old_one() {
        let d = tmp("swap");
        let f = tree(&d);
        swap(&f, &mut |a, b| fs::rename(a, b)).unwrap();
        assert_eq!(version_in(&f.root), "0.2.1");
        assert_eq!(version_in(&f.backup), "0.2.0");
        assert!(!f.staged.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_failed_swap_puts_the_old_version_back() {
        let d = tmp("swap-fails");
        let f = tree(&d);
        let mut calls = 0;
        let err = swap(&f, &mut |a, b| {
            calls += 1;
            if calls == 2 {
                Err(io::Error::other("locked"))
            } else {
                fs::rename(a, b)
            }
        })
        .unwrap_err();
        assert!(err.contains("locked"), "{err}");
        assert_eq!(version_in(&f.root), "0.2.0");
        assert!(!f.backup.exists());
        assert_eq!(version_in(&f.staged), "0.2.1");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_version_that_does_not_start_is_rolled_back() {
        let d = tmp("rollback");
        let f = tree(&d);
        swap(&f, &mut |a, b| fs::rename(a, b)).unwrap();
        roll_back(&f, &mut |a, b| fs::rename(a, b)).unwrap();
        assert_eq!(version_in(&f.root), "0.2.0");
        assert_eq!(version_in(&f.failed), "0.2.1");
        assert!(!f.backup.exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn an_update_restarts_flick_only_when_nobody_needs_it() {
        let min = |m: u64| Duration::from_secs(m * 60);
        assert_eq!(waits_for(None, min(3)), None);
        assert!(waits_for(None, Duration::from_secs(119)).is_some(), "somebody was just here");
        // A task, queued or running, is waited for however long it takes.
        assert_eq!(waits_for(Some((Busy::Task("a task"), min(90))), min(90)), Some("a task"));
        // Sound is waited for, but not a whole evening of it.
        assert_eq!(waits_for(Some((Busy::Passing("sound"), min(9))), min(90)), Some("sound"));
        assert_eq!(waits_for(Some((Busy::Passing("sound"), min(10))), min(90)), None);
        assert!(waits_for(Some((Busy::Passing("sound"), min(10))), min(1)).is_some());
    }

    #[test]
    fn the_next_flick_goes_on_as_this_one_was() {
        let h = Handover { to: "9.9.9".into(), at: 1000, mic: true, settings: Some(6), ..Handover::default() };
        let back: Handover = serde_json::from_str(&serde_json::to_string(&h).unwrap()).unwrap();
        assert_eq!(back, h);
        assert!(h.fresh(1000) && h.fresh(1299) && !h.fresh(1300) && !h.fresh(999));
        // The new one runs, or the old one came back.
        assert_eq!(h.failed(Version(9, 9, 9)), None);
        assert_eq!(h.failed(Version(9, 9, 8)), Some(Version(9, 9, 9)));
        assert_eq!(Handover::default().failed(Version(0, 0, 1)), None);
    }

    #[test]
    fn a_released_flick_asks_github() {
        assert!(TEST_FEED.is_some() || LATEST_URL.starts_with("https://api.github.com/"));
    }
}
