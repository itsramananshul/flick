//! Where speech starts and ends in the open microphone, so Flick can act on
//! one request while the mic stays open for the next (and for "stop").
//! Energy against a tracked noise floor; OS-neutral.

use std::collections::VecDeque;

/// 20 ms of PCM16 at 24 kHz.
pub const CHUNK_SAMPLES: usize = 480;
const CHUNK_MS: u32 = 20;
/// Speech must last this long to open an utterance (a click is not speech).
const START_MS: u32 = 80;
/// This much quiet ends it.
const END_MS: u32 = 700;
/// Audio kept from before the start, so the first syllable is not cut.
const PREROLL_MS: u32 = 300;
/// The brain refuses longer push-to-talk audio; end before that.
const MAX_MS: u32 = 28_000;
/// Above the noise floor by this much is voiced.
const MARGIN_DB: f32 = 12.;
/// Never voiced below this, however quiet the room.
const FLOOR_DB: f32 = -52.;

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

pub struct Vad {
    noise_db: f32,
    speaking: bool,
    voiced_ms: u32,
    quiet_ms: u32,
    talk_ms: u32,
    preroll: VecDeque<Vec<u8>>,
}

impl Default for Vad {
    fn default() -> Self {
        Self { noise_db: -60., speaking: false, voiced_ms: 0, quiet_ms: 0, talk_ms: 0, preroll: VecDeque::new() }
    }
}

impl Vad {
    pub fn speaking(&self) -> bool {
        self.speaking
    }

    /// End the current utterance now (the talk key was let go).
    pub fn cut(&mut self) -> Option<Event> {
        if !self.speaking {
            return None;
        }
        self.speaking = false;
        self.quiet_ms = 0;
        self.voiced_ms = 0;
        self.talk_ms = 0;
        Some(Event::End)
    }

    /// Feed one 20 ms chunk. `held`: the talk key is down, so everything is
    /// speech until it is let go.
    pub fn push(&mut self, samples: &[i16], held: bool) -> Vec<Event> {
        let db = level_db(samples);
        let chunk = bytes(samples);
        let voiced = held || (db > self.noise_db + MARGIN_DB && db > FLOOR_DB);
        // The floor follows quiet quickly and noise slowly.
        if !self.speaking && !voiced {
            let rate = if db < self.noise_db { 0.3 } else { 0.02 };
            self.noise_db += (db - self.noise_db) * rate;
        }
        let mut out = Vec::new();
        if !self.speaking {
            self.preroll.push_back(chunk);
            while self.preroll.len() as u32 * CHUNK_MS > PREROLL_MS {
                self.preroll.pop_front();
            }
            self.voiced_ms = if voiced { self.voiced_ms + CHUNK_MS } else { 0 };
            if self.voiced_ms >= START_MS || held {
                self.speaking = true;
                self.quiet_ms = 0;
                self.talk_ms = self.preroll.len() as u32 * CHUNK_MS;
                out.push(Event::Start(self.preroll.drain(..).collect()));
            }
            return out;
        }
        self.talk_ms += CHUNK_MS;
        self.quiet_ms = if voiced { 0 } else { self.quiet_ms + CHUNK_MS };
        out.push(Event::Speech(chunk));
        if (!held && self.quiet_ms >= END_MS) || self.talk_ms >= MAX_MS {
            out.extend(self.cut());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32) -> Vec<i16> {
        (0..CHUNK_SAMPLES).map(|i| ((i as f32 * 0.3).sin() * amp * 32767.) as i16).collect()
    }

    fn run(vad: &mut Vad, amp: f32, ms: u32, held: bool) -> Vec<Event> {
        (0..ms / CHUNK_MS).flat_map(|_| vad.push(&tone(amp), held)).collect()
    }

    #[test]
    fn speech_opens_streams_and_closes_after_quiet() {
        let mut v = Vad::default();
        assert!(run(&mut v, 0.001, 1000, false).is_empty(), "room noise is not speech");
        let start = run(&mut v, 0.3, 400, false);
        match &start[0] {
            Event::Start(pre) => assert!(pre.len() >= 4, "pre-roll kept"),
            e => panic!("{e:?}"),
        }
        assert!(v.speaking());
        let tail = run(&mut v, 0.001, 1000, false);
        assert_eq!(tail.iter().filter(|e| **e == Event::End).count(), 1);
        assert!(!v.speaking());
    }

    #[test]
    fn a_click_is_not_speech() {
        let mut v = Vad::default();
        run(&mut v, 0.001, 600, false);
        assert!(v.push(&tone(0.5), false).is_empty());
        assert!(run(&mut v, 0.001, 200, false).is_empty());
        assert!(!v.speaking());
    }

    #[test]
    fn the_talk_key_forces_speech_and_its_release_ends_it() {
        let mut v = Vad::default();
        let e = run(&mut v, 0.0, 100, true);
        assert!(matches!(e[0], Event::Start(_)), "held: silence still counts");
        assert!(run(&mut v, 0.0, 2000, true).iter().all(|e| matches!(e, Event::Speech(_))));
        assert_eq!(v.cut(), Some(Event::End));
        assert_eq!(v.cut(), None);
    }

    #[test]
    fn very_long_speech_is_cut_before_the_brains_limit() {
        let mut v = Vad::default();
        let e = run(&mut v, 0.3, MAX_MS + 1000, false);
        assert!(e.contains(&Event::End));
    }

    #[test]
    fn pcm_is_little_endian() {
        assert_eq!(bytes(&[1, -2]), vec![1, 0, 0xfe, 0xff]);
        assert!(level_db(&tone(0.5)) > -10. && level_db(&[0; 10]) <= -99.);
    }
}
