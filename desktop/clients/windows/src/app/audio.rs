//! The microphone: the default capture device through WASAPI, shared mode,
//! converted by Windows to what the brain takes (PCM16, 24 kHz, mono), in
//! 20 ms chunks. Open only while a session is active; the Strip shows it.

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
    /// Start capturing; chunks go to `tx` until the Mic is dropped. Fails
    /// with a sentence for the user (no microphone, or access is off).
    pub fn open(tx: Sender<Vec<i16>>) -> Result<Mic, String> {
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
            while reader.GetNextPacketSize().unwrap_or(0) > 0 {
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
