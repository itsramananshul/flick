//! Where speech starts and ends in the open microphone (the Mac's
//! `UtteranceDetector`, HandsFree.swift): energy against a noise floor that
//! is the quietest chunk of the last few seconds. Speech always has gaps, a
//! fan does not, so a steady noise becomes the floor within `FLOOR_MS`, also
//! in the middle of an utterance it started. OS-neutral.

use std::collections::VecDeque;

/// 20 ms of PCM16 at 24 kHz.
pub const CHUNK_SAMPLES: usize = 480;
const CHUNK_MS: u32 = 20;
/// Voiced this long, nearly without a gap, before it is speech (a click is not).
const START_MS: u32 = 160;
/// This much quiet ends an utterance (docs/talk.md).
const END_MS: u32 = 700;
/// Keep a soft opening and gaps between syllables while waiting for the
/// 160 ms start. This is history only, never a wait for future samples.
const PREROLL_MS: u32 = 700;
/// Sound that does not pause is cut here and goes on as the next utterance.
const MAX_MS: u32 = 30_000;
/// Above the noise floor by this much is voice.
const MARGIN_DB: f32 = 10.;
/// Inside an utterance, this much less is still voice.
const HANGOVER_DB: f32 = 4.;
/// Count softer syllables toward a start in a quiet room, but require
/// 80 ms of stronger evidence too. Keep the ordinary end threshold for loud speech.
const MIN_VOICE_DB: f32 = -62.;
const MIN_PEAK_DB: f32 = -56.;
const PEAK_CHUNKS: usize = 4;
const NORMAL_DB: f32 = -50.;
const OPEN_PAD_MS: u32 = 100;
/// Leave 24 dB of headroom. The brain also normalizes after recognition
/// boundaries have been decided.
const QUIET_PEAK: f32 = 2048.;
const MAX_GAIN: f32 = 8.;
/// The floor is the quietest chunk of this long.
const FLOOR_MS: u32 = 5_000;
/// Heard this long before anything counts: the floor has a first measure.
const WARM_UP_MS: u32 = 200;
/// The floor never goes above this, so a long loud stretch cannot deafen it.
const MAX_FLOOR_DB: f32 = -30.;

#[derive(Debug, PartialEq)]
pub enum Event {
    /// An utterance began: send these chunks (pre-roll and the voiced start).
    Start(Vec<Vec<u8>>),
    Speech(Vec<u8>),
    End,
}

pub fn level_db(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return -100.;
    }
    let sum: f64 = samples.iter().map(|&s| (s as f64 / 32768.).powi(2)).sum();
    let rms = (sum / samples.len() as f64).sqrt();
    (20. * rms.max(1e-5).log10()) as f32
}

pub fn bytes(samples: &[i16]) -> Vec<u8> {
    samples.iter().flat_map(|s| s.to_le_bytes()).collect()
}

#[derive(Default)]
pub struct Vad {
    /// The level of every chunk of the floor window, oldest first.
    levels: VecDeque<f32>,
    preroll: VecDeque<Vec<i16>>,
    gain: f32,
    speaking: bool,
    voiced_ms: u32,
    normal_ms: u32,
    quiet_ms: u32,
    talk_ms: u32,
}

impl Vad {
    pub fn speaking(&self) -> bool {
        self.speaking
    }

    /// Forget everything (the microphone went off). Whether an utterance was
    /// under way: it has no `End`.
    pub fn reset(&mut self) -> bool {
        std::mem::take(self).speaking
    }

    fn threshold(&self) -> f32 {
        let floor = self
            .levels
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            .min(MAX_FLOOR_DB);
        (floor + MARGIN_DB).max(MIN_VOICE_DB)
    }

    // Boost only a quiet utterance. Measure before gain so background noise
    // cannot keep the detector open. A louder chunk reduces gain immediately
    // and it never rises again during a pause.
    fn safe_gain(peak: u16) -> f32 {
        (QUIET_PEAK / peak.max(1) as f32).clamp(1., MAX_GAIN)
    }

    fn encode(&mut self, samples: &[i16]) -> Vec<u8> {
        if self.gain > 1. {
            let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
            self.gain = self.gain.min(Self::safe_gain(peak));
        }
        if self.gain == 1. {
            return bytes(samples);
        }
        samples
            .iter()
            .flat_map(|&s| ((s as f32 * self.gain) as i16).to_le_bytes())
            .collect()
    }

    /// Feed one 20 ms chunk.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Event> {
        let db = level_db(samples);
        self.levels.push_back(db);
        if self.levels.len() as u32 * CHUNK_MS > FLOOR_MS {
            self.levels.pop_front();
        }
        let warm = self.levels.len() as u32 * CHUNK_MS >= WARM_UP_MS;
        let threshold = self.threshold();
        let normal = threshold.max(NORMAL_DB);
        // Once enough ordinary speech has arrived, use the original end
        // threshold so faint trailing noise cannot delay a normal request.
        // Wholly quiet speech needs the lower threshold throughout.
        let count = |ms: u32, limit| {
            if warm && db >= limit {
                ms + CHUNK_MS
            } else {
                ms.saturating_sub(CHUNK_MS)
            }
        };
        if self.normal_ms < START_MS {
            self.normal_ms = count(self.normal_ms, normal);
        }
        if self.speaking {
            let threshold = if self.normal_ms >= START_MS { normal } else { threshold };
            let voiced = db >= threshold - HANGOVER_DB;
            self.talk_ms += CHUNK_MS;
            self.quiet_ms = if voiced { 0 } else { self.quiet_ms + CHUNK_MS };
            let mut out = vec![Event::Speech(self.encode(samples))];
            if self.quiet_ms >= END_MS || self.talk_ms >= MAX_MS {
                self.speaking = false;
                self.voiced_ms = 0;
                self.normal_ms = 0;
                out.push(Event::End);
            }
            return out;
        }
        self.preroll.push_back(samples.to_vec());
        while self.preroll.len() as u32 * CHUNK_MS > PREROLL_MS + START_MS {
            self.preroll.pop_front();
        }
        self.voiced_ms = count(self.voiced_ms, threshold);
        if self.voiced_ms < START_MS {
            return Vec::new();
        }
        // Do not promote steady, very faint noise after digital silence.
        if self
            .levels
            .iter()
            .rev()
            .take(self.preroll.len())
            .filter(|&&level| level >= MIN_PEAK_DB)
            .take(PEAK_CHUNKS)
            .count()
            < PEAK_CHUNKS
        {
            self.voiced_ms = START_MS - CHUNK_MS;
            return Vec::new();
        }
        // If speech starts in the first microphone buffer, give the
        // recognizer a quiet leading edge without waiting for more audio.
        if self.levels.len() == self.preroll.len() && self.levels.front().is_some_and(|db| *db > NORMAL_DB) {
            for _ in 0..OPEN_PAD_MS / CHUNK_MS {
                self.preroll.push_front(vec![0; CHUNK_SAMPLES]);
            }
        }
        self.speaking = true;
        self.quiet_ms = 0;
        self.talk_ms = self.preroll.len() as u32 * CHUNK_MS;
        let pre = std::mem::take(&mut self.preroll);
        let peak = pre.iter().flatten().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        self.gain = Self::safe_gain(peak);
        vec![Event::Start(pre.iter().map(|c| self.encode(c)).collect())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32) -> Vec<i16> {
        (0..CHUNK_SAMPLES)
            .map(|i| ((i as f32 * 0.3).sin() * amp * 32767.) as i16)
            .collect()
    }

    fn run(vad: &mut Vad, amp: f32, ms: u32) -> Vec<Event> {
        (0..ms / CHUNK_MS).flat_map(|_| vad.push(&tone(amp))).collect()
    }

    /// Words over a steady noise: 180 ms of voice, 60 ms between syllables.
    fn talk(vad: &mut Vad, amp: f32, noise: f32, ms: u32) -> Vec<Event> {
        (0..ms / CHUNK_MS)
            .flat_map(|i| vad.push(&tone(if i % 12 < 9 { amp } else { noise })))
            .collect()
    }

    fn ends(events: &[Event]) -> usize {
        events.iter().filter(|e| **e == Event::End).count()
    }

    #[test]
    fn speech_opens_streams_and_closes_after_quiet() {
        let mut v = Vad::default();
        assert!(run(&mut v, 0.001, 1000).is_empty(), "room noise is not speech");
        let start = run(&mut v, 0.3, 400);
        match &start[0] {
            Event::Start(pre) => assert!(pre.len() as u32 * CHUNK_MS >= PREROLL_MS, "pre-roll kept"),
            e => panic!("{e:?}"),
        }
        assert!(v.speaking());
        let tail = run(&mut v, 0.001, 1000);
        assert_eq!((ends(&tail), v.speaking()), (1, false));
    }

    #[test]
    fn delayed_start_keeps_the_soft_first_word_and_does_not_wait_longer() {
        let mut v = Vad::default();
        run(&mut v, 0.002, 1000);
        let soft = tone(0.005);
        assert!(run(&mut v, 0.005, 240).is_empty());
        assert!(run(&mut v, 0.002, 200).is_empty());
        let start = run(&mut v, 0.2, START_MS);
        let [Event::Start(pre)] = start.as_slice() else {
            panic!("late start")
        };
        assert!(pre.windows(12).any(|w| w.iter().all(|chunk| *chunk == bytes(&soft))));
        assert_eq!(ends(&run(&mut v, 0.002, END_MS)), 1);
    }

    #[test]
    fn immediate_speech_survives_warm_up_and_a_second_request_has_no_old_audio() {
        let mut v = Vad::default();
        let mut start = run(&mut v, 0.15, 120);
        start.extend(run(&mut v, 0.001, 300));
        start.extend(run(&mut v, 0.3, START_MS));
        let [Event::Start(pre)] = start.as_slice() else {
            panic!("lost speech")
        };
        assert_eq!(pre[(OPEN_PAD_MS / CHUNK_MS) as usize], bytes(&tone(0.15)));
        assert_eq!(ends(&run(&mut v, 0.001, END_MS)), 1);
        let second = run(&mut v, 0.25, START_MS);
        let [Event::Start(pre)] = second.as_slice() else {
            panic!("lost next request")
        };
        assert_eq!(pre.len(), (START_MS / CHUNK_MS) as usize);
        assert!(pre.iter().all(|c| *c == bytes(&tone(0.25))));
    }

    #[test]
    fn quiet_voice_gets_headroom_without_clipping_a_loud_following_word() {
        let mut v = Vad::default();
        run(&mut v, 0.0001, 800);
        assert!(run(&mut v, 0.0016, 1200).is_empty(), "faint steady noise");
        assert!(run(&mut v, 0.5, 60).is_empty(), "a brief click over faint noise");
        run(&mut v, 0.0001, 1000);
        let start = run(&mut v, 0.003, START_MS);
        let [Event::Start(pre)] = start.as_slice() else {
            panic!("missed quiet speech")
        };
        assert_ne!(pre.last().unwrap(), &bytes(&tone(0.003)));
        let loud = [i16::MIN, i16::MAX].repeat(CHUNK_SAMPLES / 2);
        assert_eq!(v.push(&loud), [Event::Speech(bytes(&loud))]);
        assert_eq!(ends(&run(&mut v, 0.0001, END_MS)), 1);
    }

    #[test]
    fn quiet_words_keep_streaming_but_a_normal_request_ends_on_time() {
        let mut v = Vad::default();
        run(&mut v, 0.0001, 800);
        let quiet = run(&mut v, 0.003, 1400);
        assert!(v.speaking() && ends(&quiet) == 0);
        run(&mut v, 0.1, START_MS);
        assert_eq!(ends(&run(&mut v, 0.002, END_MS)), 1);
    }

    #[test]
    fn a_click_is_not_speech() {
        let mut v = Vad::default();
        run(&mut v, 0.001, 600);
        assert!(run(&mut v, 0.5, 60).is_empty());
        assert!(run(&mut v, 0.001, 200).is_empty());
        assert!(!v.speaking());
    }

    #[test]
    fn a_steady_noise_becomes_the_floor_and_stops_counting() {
        let mut v = Vad::default();
        run(&mut v, 0.001, 1000);
        // A fan starts: it is heard once, for as long as the floor takes.
        let fan = run(&mut v, 0.03, 10_000);
        assert_eq!(ends(&fan), 1);
        let heard = fan.iter().position(|e| *e == Event::End).unwrap() as u32 * CHUNK_MS;
        assert!(heard <= FLOOR_MS + END_MS + 100, "{heard} ms");
        assert!(run(&mut v, 0.03, 60_000).is_empty(), "then never again");
        // Words over it still open an utterance and end it.
        let said = talk(&mut v, 0.3, 0.03, 2000);
        assert!(matches!(said[0], Event::Start(_)));
        assert_eq!(ends(&run(&mut v, 0.03, 1000)), 1);
        // The fan stops: the room is quiet again at once.
        assert!(run(&mut v, 0.001, 1000).is_empty());
        talk(&mut v, 0.02, 0.001, 1000);
        assert!(v.speaking(), "a quiet voice counts again");
    }

    #[test]
    fn a_microphone_that_opens_into_noise_hears_none() {
        let mut v = Vad::default();
        assert!(run(&mut v, 0.03, 20_000).is_empty());
    }

    #[test]
    fn long_speech_is_one_utterance_until_the_cut_and_then_goes_on() {
        let mut v = Vad::default();
        run(&mut v, 0.001, 1000);
        assert_eq!(ends(&talk(&mut v, 0.3, 0.001, 25_000)), 0, "no gap of 0.7 s");
        let more = talk(&mut v, 0.3, 0.001, 8_000);
        assert_eq!(ends(&more), 1, "cut at 30 s");
        assert!(v.speaking(), "and the next utterance is under way");
    }

    #[test]
    fn the_microphone_going_off_forgets_the_utterance() {
        let mut v = Vad::default();
        run(&mut v, 0.001, 1000);
        run(&mut v, 0.3, 400);
        assert!(v.reset());
        assert!(!v.speaking() && !v.reset());
    }

    #[test]
    fn pcm_is_little_endian() {
        assert_eq!(bytes(&[1, -2]), vec![1, 0, 0xfe, 0xff]);
        assert!(level_db(&tone(0.5)) > -10. && level_db(&[0; 10]) <= -99.);
    }
}
