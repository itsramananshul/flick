//! PulseAudio capture also works with PipeWire's Pulse server. Keep device
//! reads and the output monitor away from the safety/command thread.
use flick_client_core::vad::{self, Vad};
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant},
};

pub struct Mic {
    recorder: Child,
    input: Receiver<Vec<i16>>,
    pub vad: Vad,
    playing: Arc<AtomicBool>,
}
impl Mic {
    pub fn open(device: &str) -> Result<Self, String> {
        let mut cmd = Command::new("parec");
        cmd.args([
            "--raw",
            "--format=s16le",
            "--rate=24000",
            "--channels=1",
            "--latency-msec=40",
            "--client-name=Flick",
        ]);
        if !device.is_empty() {
            cmd.arg(format!("--device={device}"));
        }
        let mut recorder = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| "Couldn’t start the microphone. Check your sound settings.")?;
        let mut stream = recorder.stdout.take().unwrap();
        let (tx, input) = mpsc::sync_channel(150);
        thread::spawn(move || {
            let mut bytes = [0u8; vad::CHUNK_SAMPLES * 2];
            while stream.read_exact(&mut bytes).is_ok() {
                let pcm = bytes
                    .chunks_exact(2)
                    .map(|v| i16::from_le_bytes([v[0], v[1]]))
                    .collect();
                if tx.send(pcm).is_err() {
                    break;
                }
            }
        });
        let playing = Arc::new(AtomicBool::new(true));
        let weak = Arc::downgrade(&playing);
        thread::spawn(move || {
            let mut heard = None;
            while weak.strong_count() > 0 {
                // No information about other audio is treated conservatively.
                let sound = Command::new("pactl")
                    .args(["list", "short", "sink-inputs"])
                    .env("LC_ALL", "C")
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .map_or(true, |r| !r.status.success() || !r.stdout.is_empty());
                if sound {
                    heard = Some(Instant::now());
                }
                if let Some(flag) = weak.upgrade() {
                    flag.store(
                        heard.is_some_and(|t| t.elapsed() < Duration::from_secs(3)),
                        Ordering::Release,
                    )
                }
                thread::sleep(Duration::from_millis(350));
            }
        });
        Ok(Self {
            recorder,
            input,
            vad: Vad::default(),
            playing,
        })
    }
    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }
    pub fn chunks(&mut self) -> Result<Vec<Vec<i16>>, String> {
        if !matches!(self.recorder.try_wait(), Ok(None)) {
            return Err("Microphone unavailable. Choose an input in Voice settings.".into());
        }
        Ok(self.input.try_iter().take(15).collect())
    }
}
impl Drop for Mic {
    fn drop(&mut self) {
        let _ = self.recorder.kill();
        let _ = self.recorder.wait();
    }
}
