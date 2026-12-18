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
/// Audio kept from before the start, so the first syllable is not cut.
const PREROLL_MS: u32 = 300;
/// Sound that does not pause is cut here and goes on as the next utterance.
const MAX_MS: u32 = 30_000;
/// Above the noise floor by this much is voice.
const MARGIN_DB: f32 = 10.;
/// Inside an utterance, this much less is still voice.
const HANGOVER_DB: f32 = 4.;
/// Never voice below this, however quiet the room.
const MIN_VOICE_DB: f32 = -50.;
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
    preroll: VecDeque<Vec<u8>>,
    speaking: bool,
    voiced_ms: u32,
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
        let floor = self.levels.iter().copied().fold(f32::INFINITY, f32::min).min(MAX_FLOOR_DB);
        (floor + MARGIN_DB).max(MIN_VOICE_DB)
    }

    /// Feed one 20 ms chunk.
    pub fn push(&mut self, samples: &[i16]) -> Vec<Event> {
        let db = level_db(samples);
        self.levels.push_back(db);
        if self.levels.len() as u32 * CHUNK_MS > FLOOR_MS {
            self.levels.pop_front();
        }
        let chunk = bytes(samples);
        if self.speaking {
            let voiced = db >= self.threshold() - HANGOVER_DB;
            self.talk_ms += CHUNK_MS;
            self.quiet_ms = if voiced { 0 } else { self.quiet_ms + CHUNK_MS };
            let mut out = vec![Event::Speech(chunk)];
            if self.quiet_ms >= END_MS || self.talk_ms >= MAX_MS {
                self.speaking = false;
                self.voiced_ms = 0;
                out.push(Event::End);
            }
            return out;
        }
        self.preroll.push_back(chunk);
        while self.preroll.len() as u32 * CHUNK_MS > PREROLL_MS + START_MS {
            self.preroll.pop_front();
        }
        let warm = self.levels.len() as u32 * CHUNK_MS >= WARM_UP_MS;
        // One quiet chunk inside a start is a gap between sounds, not the end.
        self.voiced_ms = if warm && db >= self.threshold() {
            self.voiced_ms + CHUNK_MS
        } else {
            self.voiced_ms.saturating_sub(CHUNK_MS)
        };
        if self.voiced_ms < START_MS {
            return Vec::new();
        }
        self.speaking = true;
        self.quiet_ms = 0;
        self.talk_ms = self.preroll.len() as u32 * CHUNK_MS;
        vec![Event::Start(self.preroll.drain(..).collect())]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32) -> Vec<i16> {
        (0..CHUNK_SAMPLES).map(|i| ((i as f32 * 0.3).sin() * amp * 32767.) as i16).collect()
    }

    fn run(vad: &mut Vad, amp: f32, ms: u32) -> Vec<Event> {
        (0..ms / CHUNK_MS).flat_map(|_| vad.push(&tone(amp))).collect()
    }

    /// Words over a steady noise: 180 ms of voice, 60 ms between syllables.
    fn talk(vad: &mut Vad, amp: f32, noise: f32, ms: u32) -> Vec<Event> {
        (0..ms / CHUNK_MS).flat_map(|i| vad.push(&tone(if i % 12 < 9 { amp } else { noise }))).collect()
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
