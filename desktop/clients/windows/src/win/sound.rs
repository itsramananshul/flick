//! Is another app playing sound that the microphone can hear? It hears a
//! video or a song too, so the brain is told (`client.state`
//! `sound_playing`, docs/talk.md). Windows lists each output's audio
//! sessions with their process, and says how loud each is at this moment
//! (the bar in the volume mixer): an app that keeps its output open in
//! silence is not playing. Only that one number is read, only while the
//! microphone is on; no sound is recorded and nothing but yes or no leaves
//! this file.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{PROPERTYKEY, S_OK};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioMeterInformation};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, AudioSessionStateExpired, DEVICE_STATE_ACTIVE, Headphones, Headset, IAudioSessionControl2,
    IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ,
};
use windows::core::{GUID, Interface, Result};

/// Sound counts for as long as it lasted after it ends (a pause in a video,
/// the gap between two songs), within these.
const SHORTEST_HOLD: Duration = Duration::from_secs(1);
const LONGEST_HOLD: Duration = Duration::from_secs(3);
/// Which apps have an output open, and whether it can be heard.
const LIST_EVERY: Duration = Duration::from_millis(400);
/// How loud they are: often, since speech is full of short gaps.
const READ_EVERY: Duration = Duration::from_millis(50);
/// -60 dB of full scale. An open output nothing plays on reads exactly 0.
const SILENCE: f32 = 0.001;

/// PKEY_AudioEndpoint_FormFactor and PKEY_Device_EnumeratorName.
const FORM: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x1da5d803_d492_4edd_8c23_e0c0ffee7f0e),
    pid: 0,
};
const BUS: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 24,
};

/// Can the room, and so the microphone, hear this output? None: it does not
/// say, and then it counts as heard. Bluetooth and USB ones call a
/// loudspeaker headphones too, so only the PC's own jack is believed.
fn heard(muted: Option<bool>, volume: Option<f32>, headphones: bool, bus: &str) -> bool {
    let bus = bus.to_ascii_uppercase();
    let jack = headphones && !bus.is_empty() && !bus.starts_with("BTH") && !bus.starts_with("USB");
    muted != Some(true) && volume.is_none_or(|v| v > 0.) && !jack
}

/// Tests only (FLICK_TEST_SOUND=heard): every output counts as heard, so the
/// rule can be tried on a muted PC without unmuting it.
fn everything_heard() -> bool {
    std::env::var("FLICK_TEST_SOUND").is_ok_and(|v| v == "heard")
}

/// Readings over time: playing, and for the hold after.
#[derive(Default)]
struct Held {
    /// When this sound began, and when it was last heard.
    sound: Option<(Instant, Instant)>,
}

impl Held {
    /// None: Windows did not say.
    fn after(&mut self, reading: Option<bool>, now: Instant) -> Option<bool> {
        let holds = self.sound.filter(|(since, last)| {
            now.duration_since(*last) < last.duration_since(*since).clamp(SHORTEST_HOLD, LONGEST_HOLD)
        });
        if reading? {
            // Sound again inside the hold is the same sound going on.
            self.sound = Some((holds.map_or(now, |(since, _)| since), now));
            return Some(true);
        }
        Some(holds.is_some())
    }
}

/// Watches from a thread of its own while it lives, and only while the
/// microphone is on (`listen`).
pub struct SoundWatch {
    stop: Arc<AtomicBool>,
    on: Arc<AtomicBool>,
    now: Arc<AtomicU8>,
}

const UNKNOWN: u8 = 2;

impl SoundWatch {
    pub fn start() -> Self {
        let (stop, on) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let now = Arc::new(AtomicU8::new(UNKNOWN));
        let (halt, listen, out) = (stop.clone(), on.clone(), now.clone());
        let _ = std::thread::Builder::new().name("flick-sound".into()).spawn(move || {
            // SAFETY: COM for this thread only, undone at the end.
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            watch(&halt, &listen, &out);
            if com {
                // SAFETY: balances the CoInitializeEx above; every COM object is gone.
                unsafe { CoUninitialize() };
            }
        });
        Self { stop, on, now }
    }

    /// The microphone is on, or not: then nothing is read.
    pub fn listen(&self, on: bool) {
        self.on.store(on, Ordering::Release);
    }

    /// Another app plays sound, or just did. None: unknown, or not listening.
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

fn watch(halt: &AtomicBool, listen: &AtomicBool, out: &AtomicU8) {
    let mut held = Held::default();
    let mut apps: Result<Vec<Playing>> = Ok(Vec::new());
    let mut listed: Option<Instant> = None;
    while !halt.load(Ordering::Acquire) {
        if listen.load(Ordering::Acquire) {
            if listed.is_none_or(|t| t.elapsed() >= LIST_EVERY) {
                apps = others();
                listed = Some(Instant::now());
            }
            let loud = apps.as_ref().ok().map(|a| a.iter().any(Playing::loud));
            let playing = held.after(loud, Instant::now());
            out.store(playing.map_or(UNKNOWN, u8::from), Ordering::Release);
        } else if listed.take().is_some() {
            (held, apps) = (Held::default(), Ok(Vec::new()));
            out.store(UNKNOWN, Ordering::Release);
        }
        std::thread::sleep(READ_EVERY);
    }
}

/// Another app's open sound on an output that can be heard.
struct Playing {
    session: IAudioSessionControl2,
    meter: Option<IAudioMeterInformation>,
}

impl Playing {
    fn loud(&self) -> bool {
        // SAFETY: COM calls on objects this owns.
        unsafe {
            match self.meter.as_ref().and_then(|m| m.GetPeakValue().ok()) {
                Some(peak) => peak >= SILENCE,
                // It does not say how loud: an open output counts.
                None => self.session.GetState().is_ok_and(|s| s == AudioSessionStateActive),
            }
        }
    }
}

/// Every process but this one with a sound session on an output that can be
/// heard. Windows' own short sounds (a ding) do not count.
fn others() -> Result<Vec<Playing>> {
    let mut out = Vec::new();
    // SAFETY: COM calls on objects owned by this function.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..outputs.GetCount()? {
            // One output that does not answer (just unplugged) says nothing.
            let _ = outputs.Item(i).and_then(|d| sessions(&d, &mut out));
        }
    }
    Ok(out)
}

/// # Safety
/// COM is initialised on this thread.
unsafe fn sessions(output: &IMMDevice, out: &mut Vec<Playing>) -> Result<()> {
    // SAFETY: as above.
    unsafe {
        let volume: Option<IAudioEndpointVolume> = output.Activate(CLSCTX_ALL, None).ok();
        let muted = volume.as_ref().and_then(|v| v.GetMute().ok()).map(|m| m.as_bool());
        let level = volume.as_ref().and_then(|v| v.GetMasterVolumeLevelScalar().ok());
        let about = output.OpenPropertyStore(STGM_READ).ok();
        let says = |key| about.as_ref().and_then(|a| a.GetValue(key).ok()).map_or(String::new(), |v| v.to_string());
        let form = says(&FORM).parse::<i32>().ok();
        let headphones = form == Some(Headphones.0) || form == Some(Headset.0);
        if !heard(muted, level, headphones, &says(&BUS)) && !everything_heard() {
            return Ok(());
        }
        let manager: IAudioSessionManager2 = output.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(session) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            let own = session.cast::<ISimpleAudioVolume>();
            let off = own.is_ok_and(|v| {
                v.GetMute().is_ok_and(|m| m.as_bool()) || v.GetMasterVolume().is_ok_and(|level| level <= 0.)
            });
            if !off
                && session.IsSystemSoundsSession() != S_OK
                && session.GetState().is_ok_and(|s| s != AudioSessionStateExpired)
                && session.GetProcessId().is_ok_and(|pid| pid != std::process::id())
            {
                let meter = session.cast().ok();
                out.push(Playing { session, meter });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_counts_for_as_long_as_it_lasted_after_it_ends() {
        let (mut h, t) = (Held::default(), Instant::now());
        let at = |s: f32| t + Duration::from_secs_f32(s);
        assert_eq!(h.after(None, at(0.)), None);
        assert_eq!(h.after(Some(false), at(0.)), Some(false));
        // A beep: one second.
        assert_eq!(h.after(Some(true), at(1.)), Some(true));
        assert_eq!(h.after(Some(false), at(1.9)), Some(true));
        assert_eq!(h.after(None, at(1.9)), None);
        assert_eq!(h.after(Some(false), at(2.1)), Some(false));
        // Two seconds of sound: two. Again inside them: the same sound.
        h.after(Some(true), at(10.));
        h.after(Some(true), at(10.9));
        h.after(Some(true), at(11.8));
        assert_eq!(h.after(Some(false), at(13.5)), Some(true));
        assert_eq!(h.after(Some(true), at(13.5)), Some(true));
        // It has gone on for 3.5 s: never more than three.
        assert_eq!(h.after(Some(false), at(16.4)), Some(true), "a pause in a video");
        assert_eq!(h.after(Some(false), at(16.6)), Some(false));
        // A new sound starts short again.
        h.after(Some(true), at(20.));
        assert_eq!(h.after(Some(false), at(21.1)), Some(false));
    }

    #[test]
    fn only_an_output_the_room_hears_counts() {
        assert!(heard(Some(false), Some(0.5), false, "HDAUDIO"));
        assert!(heard(None, None, false, ""), "it does not say");
        assert!(!heard(Some(true), Some(0.5), false, "HDAUDIO"), "muted");
        assert!(!heard(Some(false), Some(0.), false, "HDAUDIO"), "turned down to nothing");
        assert!(!heard(Some(false), Some(0.5), true, "INTELAUDIO"), "the PC's headphone jack");
        for bus in ["BTHENUM", "BTHHFENUM", "USB", ""] {
            assert!(heard(Some(false), Some(0.5), true, bus), "perhaps a loudspeaker: {bus}");
        }
    }
}
