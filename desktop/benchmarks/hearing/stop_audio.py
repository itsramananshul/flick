"""Generate clipped Mac voices locally and test the actual recognizer and interruption rule."""
import subprocess
import tempfile
import wave
from pathlib import Path

import numpy as np

from flick import talk
from flick.audio.local_speech import Model


def main():
    recognizer = Model("parakeet:v3")
    rng = np.random.default_rng(127)
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "stop.wav"
        for line in ("Alright, stop.", "Just stop.", "Okay, you can stop now.", "Stop playing.", "Stop."):
            for voice in ("Samantha", "Daniel"):
                subprocess.run(
                    ["say", "-v", voice, "-o", str(path), "--file-format=WAVE", "--data-format=LEI16@16000", line],
                    check=True,
                )
                with wave.open(str(path)) as f:
                    samples = np.frombuffer(f.readframes(f.getnframes()), dtype="<i2")
                for ms in (0, 100, 200, 300):
                    clip = samples[ms * 16:]
                    noisy = np.clip(clip + rng.normal(0, 160, len(clip)), -32768, 32767).astype("<i2")
                    heard = recognizer.transcribe(noisy.tobytes(), 16000)
                    print(line, voice, ms, heard, talk.sort_busy(heard).kind, sep="|", flush=True)


if __name__ == "__main__":
    main()
