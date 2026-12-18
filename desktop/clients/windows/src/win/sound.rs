//! Is another app playing sound on this PC? The microphone hears it too, so
//! the brain is told (`client.state` `sound_playing`, docs/talk.md). Windows
//! lists each output's audio sessions with their process and whether sound
//! is running; no sound is read.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2, IMMDevice,
    IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::Foundation::S_OK;
use windows::core::{Interface, Result};

/// "Right after": a pause in a video, the gap between two songs.
const HOLD: Duration = Duration::from_secs(3);
const READ_EVERY: Duration = Duration::from_millis(400);

/// Readings over time: playing, and for `HOLD` after.
#[derive(Default)]
struct Held {
    heard: Option<Instant>,
}

impl Held {
    /// None: Windows did not say.
    fn after(&mut self, reading: Option<bool>, now: Instant) -> Option<bool> {
        if reading? {
            self.heard = Some(now);
        }
        Some(self.heard.is_some_and(|t| now.duration_since(t) < HOLD))
    }
}

/// Watches from a thread of its own while it lives.
pub struct SoundWatch {
    stop: Arc<AtomicBool>,
    now: Arc<AtomicU8>,
}

const UNKNOWN: u8 = 2;

impl SoundWatch {
    pub fn start() -> Self {
        let (stop, now) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU8::new(UNKNOWN)));
        let (halt, out) = (stop.clone(), now.clone());
        let _ = std::thread::Builder::new().name("flick-sound".into()).spawn(move || {
            // SAFETY: COM for this thread only, undone at the end.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let mut held = Held::default();
            while !halt.load(Ordering::Acquire) {
                let playing = held.after(others_playing().ok(), Instant::now());
                out.store(playing.map_or(UNKNOWN, u8::from), Ordering::Release);
                std::thread::sleep(READ_EVERY);
            }
            if com {
                // SAFETY: balances the CoInitializeEx above; every COM object is gone.
                unsafe { CoUninitialize() };
            }
        });
        Self { stop, now }
    }

    /// Another app plays sound, or did in the last 3 s. None: unknown.
    pub fn playing(&self) -> Option<bool> {
        match self.now.load(Ordering::Acquire) {
            UNKNOWN => None,
            on => Some(on == 1),
        }
    }
}

impl Drop for SoundWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Any process but this one with sound going out of an output that is not
/// muted. Windows' own short sounds (a ding) do not count.
fn others_playing() -> Result<bool> {
    // SAFETY: COM calls on objects owned by this function.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..outputs.GetCount()? {
            // One output that does not answer (just unplugged) says nothing.
            if outputs.Item(i).and_then(|d| plays(&d)).unwrap_or(false) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// # Safety
/// COM is initialised on this thread.
unsafe fn plays(output: &IMMDevice) -> Result<bool> {
    // SAFETY: as above.
    unsafe {
        let volume: IAudioEndpointVolume = output.Activate(CLSCTX_ALL, None)?;
        if volume.GetMute()?.as_bool() {
            return Ok(false);
        }
        let manager: IAudioSessionManager2 = output.Activate(CLSCTX_ALL, None)?;
        let sessions = manager.GetSessionEnumerator()?;
        for i in 0..sessions.GetCount()? {
            let Ok(session) = sessions.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            let running = session.GetState().is_ok_and(|s| s == AudioSessionStateActive);
            if running
                && session.IsSystemSoundsSession() != S_OK
                && session.GetProcessId().is_ok_and(|pid| pid != std::process::id())
                && !session.cast::<ISimpleAudioVolume>().and_then(|v| v.GetMute()).is_ok_and(|m| m.as_bool())
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_counts_for_three_seconds_after_it_ends() {
        let (mut h, t) = (Held::default(), Instant::now());
        let at = |s: f32| t + Duration::from_secs_f32(s);
        assert_eq!(h.after(None, at(0.)), None);
        assert_eq!(h.after(Some(false), at(0.)), Some(false));
        assert_eq!(h.after(Some(true), at(1.)), Some(true));
        assert_eq!(h.after(Some(false), at(3.9)), Some(true), "a pause in a video");
        assert_eq!(h.after(None, at(3.9)), None);
        assert_eq!(h.after(Some(false), at(4.1)), Some(false));
    }
}
