//! The microphone: the default capture device through WASAPI, shared mode,
//! converted by Windows to what the brain takes (PCM16, 24 kHz, mono), in
//! 20 ms chunks. Open only while the user has it on; the strip shows it.

use super::vad::CHUNK_SAMPLES;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread::JoinHandle,
    time::Duration,
};
use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eConsole,
    },
    System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize},
};

pub const RATE: u32 = 24_000;

pub struct Mic {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for Mic {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Mic {
    /// It stopped by itself: the device is gone.
    pub fn ended(&self) -> bool {
        self.join.as_ref().is_none_or(|j| j.is_finished())
    }

    /// Start capturing; chunks go to `tx` until the Mic is dropped. Fails
    /// with a sentence for the user (no microphone, or access is off).
    pub fn open(tx: Sender<Vec<i16>>) -> Result<Mic, String> {
        if let Some(path) = test_audio() {
            return Mic::recorded(&path, tx);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (ready, started) = mpsc::channel();
        let halt = stop.clone();
        let join = std::thread::Builder::new()
            .name("flick-mic".into())
            .spawn(move || {
                // SAFETY: COM for this thread only, undone at the end.
                let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
                let result = capture(&halt, &tx, &ready);
                if let Err(e) = result {
                    let _ = ready.send(Err(e));
                }
                if com {
                    unsafe { CoUninitialize() };
                }
            })
            .map_err(|e| e.to_string())?;
        let mic = Mic { stop, join: Some(join) };
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(mic),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("The microphone did not start.".into()),
        }
    }
}

fn capture(stop: &AtomicBool, tx: &Sender<Vec<i16>>, ready: &Sender<Result<(), String>>) -> Result<(), String> {
    let no_mic = |e: windows::core::Error| {
        format!(
            "Flick cannot use the microphone ({}). Check that one is connected and that \
             microphone access for desktop apps is on.",
            e.message()
        )
    };
    // SAFETY: COM calls on objects owned by this thread; the buffer from
    // GetBuffer is read only before ReleaseBuffer.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(no_mic)?;
        let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole).map_err(no_mic)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(no_mic)?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        client
            .Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000, // 200 ms buffer
                0,
                &format,
                None,
            )
            .map_err(no_mic)?;
        let reader: IAudioCaptureClient = client.GetService().map_err(no_mic)?;
        client.Start().map_err(no_mic)?;
        let _ = ready.send(Ok(()));
        let mut pending: Vec<i16> = Vec::with_capacity(CHUNK_SAMPLES * 4);
        while !stop.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(10));
            // An error: unplugged, or Windows took the device back.
            while reader.GetNextPacketSize().map_err(no_mic)? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                if reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                    break;
                }
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    pending.extend(std::iter::repeat_n(0, frames as usize));
                } else {
                    pending.extend_from_slice(std::slice::from_raw_parts(data.cast::<i16>(), frames as usize));
                }
                let _ = reader.ReleaseBuffer(frames);
            }
            while pending.len() >= CHUNK_SAMPLES {
                let chunk: Vec<i16> = pending.drain(..CHUNK_SAMPLES).collect();
                if tx.send(chunk).is_err() {
                    let _ = client.Stop();
                    return Ok(());
                }
            }
        }
        let _ = client.Stop();
    }
    Ok(())
}

/// `FLICK_TEST_AUDIO`: a WAV file (PCM16, 24 kHz, mono) heard in place of
/// the microphone, for timing tests with recorded speech. Unset in use.
pub fn test_audio() -> Option<std::path::PathBuf> {
    std::env::var_os("FLICK_TEST_AUDIO").map(Into::into)
}

impl Mic {
    /// The recorded speech at `path`, in 20 ms chunks at the pace a
    /// microphone delivers them, then silence until the Mic is dropped.
    fn recorded(path: &std::path::Path, tx: Sender<Vec<i16>>) -> Result<Mic, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("test audio {}: {e}", path.display()))?;
        let samples = wav_pcm16(&bytes).ok_or("test audio: not a 24 kHz mono PCM16 WAV")?;
        let stop = Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let join = std::thread::Builder::new()
            .name("flick-test-audio".into())
            .spawn(move || {
                let chunk = Duration::from_millis(1000 * CHUNK_SAMPLES as u64 / RATE as u64);
                let start = std::time::Instant::now();
                super::app::log("test audio: playing");
                let silence = vec![0i16; CHUNK_SAMPLES];
                let mut chunks = samples.chunks(CHUNK_SAMPLES);
                for n in 1u32.. {
                    if halt.load(Ordering::Acquire) {
                        return;
                    }
                    let mut c = chunks.next().unwrap_or(&silence).to_vec();
                    c.resize(CHUNK_SAMPLES, 0);
                    if tx.send(c).is_err() {
                        return;
                    }
                    if let Some(wait) = (start + chunk * n).checked_duration_since(std::time::Instant::now()) {
                        std::thread::sleep(wait);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Mic { stop, join: Some(join) })
    }
}

/// The samples of a PCM16, 24 kHz, mono WAV file.
fn wav_pcm16(b: &[u8]) -> Option<Vec<i16>> {
    let u16_at = |i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    if b.get(0..4)? != b"RIFF" || b.get(8..12)? != b"WAVE" {
        return None;
    }
    let (mut i, mut format_ok) = (12, false);
    while i + 8 <= b.len() {
        let (id, len) = (b.get(i..i + 4)?, u32_at(i + 4)? as usize);
        let body = i + 8;
        match id {
            b"fmt " => {
                format_ok = u16_at(body)? == 1 && u16_at(body + 2)? == 1 && u32_at(body + 4)? == RATE && u16_at(body + 14)? == 16
            }
            b"data" if format_ok => {
                let data = b.get(body..(body + len).min(b.len()))?;
                return Some(data.chunks_exact(2).map(|p| i16::from_le_bytes([p[0], p[1]])).collect());
            }
            _ => {}
        }
        i = body + len + (len & 1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut b = b"RIFF".to_vec();
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2 * channels as u32).to_le_bytes());
        b.extend((2 * channels).to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    #[test]
    fn reads_only_the_wav_the_microphone_would_give() {
        assert_eq!(wav_pcm16(&wav(RATE, 1, &[1, -2, 300])), Some(vec![1, -2, 300]));
        assert_eq!(wav_pcm16(&wav(16_000, 1, &[1])), None);
        assert_eq!(wav_pcm16(&wav(RATE, 2, &[1, 2])), None);
        assert_eq!(wav_pcm16(b"RIFF"), None);
    }
}
