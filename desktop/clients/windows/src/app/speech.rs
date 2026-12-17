//! On-device speech (Settings > Voice): Parakeet v3, run by the brain on
//! this PC (`flick/audio/local_speech.py`), as on the Mac. The model is
//! downloaded once by the bundled brain (`flick speech-model install`, every
//! file checked against its pinned SHA-256); after that the brain starts with
//! `--stt parakeet:v3` and nothing said leaves the PC.

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};

use flick_windows::brain;

pub const MODEL: &str = "parakeet:v3";
/// The folder and files `local_speech.MODELS["parakeet:v3"]` writes, with
/// their sizes (what `installed` checks there too).
const FOLDER: &str = "parakeet-tdt-0.6b-v3-int8";
const FILES: [(&str, u64); 4] = [
    ("config.json", 131),
    ("vocab.txt", 93_939),
    ("decoder_joint-model.int8.onnx", 18_202_004),
    ("encoder-model.int8.onnx", 652_183_999),
];
pub const SIZE: &str = "670 MB";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Where the brain keeps speech models: FLICK_MODELS_DIR, else
/// %USERPROFILE%\.flick\models (`local_speech.models_root`).
fn models_root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("FLICK_MODELS_DIR").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(d));
    }
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join(".flick").join("models"))
}

fn installed_in(folder: &Path) -> bool {
    FILES
        .iter()
        .all(|(name, size)| std::fs::metadata(folder.join(name)).is_ok_and(|m| m.is_file() && m.len() == *size))
}

/// The model is on this PC.
pub fn installed() -> bool {
    models_root().is_some_and(|r| installed_in(&r.join(FOLDER)))
}

/// A `speech-model install` output line: progress (0..1), done, or why not.
#[derive(Debug, PartialEq)]
enum Line {
    Progress(f32),
    Ready,
    Error(String),
    Other,
}

fn parse(line: &str) -> Line {
    let line = line.trim();
    if let Some(p) = line.strip_prefix("progress ") {
        return p.parse().map_or(Line::Other, Line::Progress);
    }
    if line == "ready" {
        return Line::Ready;
    }
    match line.strip_prefix("error ") {
        Some(why) => Line::Error(why.to_string()),
        None => Line::Other,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Missing,
    Downloading(f32),
    Ready,
    Failed(String),
}

#[derive(Clone)]
pub struct Speech {
    shared: Arc<Mutex<(State, u64)>>,
}

impl Speech {
    pub fn new() -> Self {
        Self::fixed(if installed() { State::Ready } else { State::Missing })
    }

    pub fn fixed(state: State) -> Self {
        Self {
            shared: Arc::new(Mutex::new((state, 0))),
        }
    }

    fn lock(&self) -> MutexGuard<'_, (State, u64)> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().0.clone()
    }

    /// Bumped on every change (Settings redraws).
    pub fn seq(&self) -> u64 {
        self.lock().1
    }

    fn set(&self, s: State) {
        let mut g = self.lock();
        g.0 = s;
        g.1 += 1;
    }

    /// Download the model with the bundled brain, on a thread of its own.
    pub fn download(&self) {
        if matches!(self.state(), State::Downloading(_) | State::Ready) {
            return;
        }
        self.set(State::Downloading(0.));
        let me = self.clone();
        std::thread::spawn(move || {
            let result = me.run();
            me.set(match result {
                Ok(()) if installed() => State::Ready,
                Ok(()) => State::Failed("The download did not finish.".into()),
                Err(e) => State::Failed(e),
            });
        });
    }

    fn run(&self) -> Result<(), String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let python = brain::bundled_python(&exe).ok_or("The bundled brain is missing.")?;
        let mut child = Command::new(&python)
            .args(["-I", "-B", "-m", "flick.cli", "speech-model", "install", MODEL])
            .current_dir(python.parent().unwrap_or(&python))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("Could not start the download: {e}"))?;
        let mut outcome = Err("The download stopped.".to_string());
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                match parse(&line) {
                    Line::Progress(p) => self.set(State::Downloading(p.clamp(0., 1.))),
                    Line::Ready => outcome = Ok(()),
                    Line::Error(why) => outcome = Err(why),
                    Line::Other => {}
                }
            }
        }
        let _ = child.wait();
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_install_lines_are_read() {
        assert_eq!(parse("progress 0.42"), Line::Progress(0.42));
        assert_eq!(parse("ready\r\n"), Line::Ready);
        assert_eq!(parse("error Download failed"), Line::Error("Download failed".into()));
        assert_eq!(parse("something else"), Line::Other);
    }

    #[test]
    fn installed_means_every_file_at_its_size() {
        let dir = std::env::temp_dir().join(format!("flick-speech-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!installed_in(&dir));
        for (name, size) in FILES {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_len(size).unwrap();
        }
        assert!(installed_in(&dir));
        std::fs::File::create(dir.join("vocab.txt"))
            .unwrap()
            .set_len(10)
            .unwrap();
        assert!(!installed_in(&dir), "a short file is not installed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
