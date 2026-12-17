"""What the on-device speech model hears (local_speech.prepare): 16 kHz
without aliasing, the words' edges kept, a steady level, silence at both ends."""

import numpy as np
import pytest

from flick.audio.local_speech import EDGE_KEEP_S, MAX_GAIN, PAD_S, RATE, prepare


def _tone(seconds, hz, level, rate=24000):
    t = np.arange(int(seconds * rate)) / rate
    return (np.sin(2 * np.pi * hz * t) * level).astype(np.float32)


def test_resampled_to_16_khz_without_folding_high_sound_into_speech():
    rate = 24000
    # 10 kHz is above what 16 kHz can hold: it must go, not fold to 6 kHz.
    wave = np.concatenate([np.zeros(rate // 2, np.float32), _tone(1.0, 10000, 0.3) + _tone(1.0, 500, 0.3)])
    out = prepare(np, wave, rate)
    spectrum = np.abs(np.fft.rfft(out))
    freqs = np.fft.rfftfreq(len(out), 1 / RATE)
    near = lambda f: spectrum[(freqs > f - 50) & (freqs < f + 50)].max()
    assert near(6000) < near(500) / 100


def test_long_quiet_is_trimmed_but_the_edges_of_words_stay():
    rate = 24000
    quiet = np.random.default_rng(1).normal(0, 1e-4, rate * 2).astype(np.float32)
    wave = np.concatenate([quiet, _tone(0.5, 300, 0.2), quiet])
    out = prepare(np, wave, rate)
    expected = 0.5 + 2 * EDGE_KEEP_S + 2 * PAD_S
    assert abs(len(out) / RATE - expected) < 0.1


def test_a_quiet_voice_is_brought_up_and_a_loud_one_never_clips():
    rate = 24000
    soft = prepare(np, np.concatenate([np.zeros(rate // 4, np.float32), _tone(0.5, 300, 0.01)]), rate)
    assert 0.05 < np.abs(soft).max() <= 0.01 * MAX_GAIN * 1.01
    loud = prepare(np, np.concatenate([np.zeros(rate // 4, np.float32), _tone(0.5, 300, 0.99)]), rate)
    assert np.abs(loud).max() <= 0.98


@pytest.mark.parametrize("n", [0, 10, 1000])
def test_tiny_inputs_do_not_fail(n):
    out = prepare(np, np.zeros(n, np.float32), 24000)
    assert out.dtype == np.float32
