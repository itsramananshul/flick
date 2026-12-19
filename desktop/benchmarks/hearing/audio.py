"""On macOS, write synthetic noisy transcripts to stdout for score.py audio."""
import subprocess
import tempfile
import wave
from pathlib import Path

import numpy as np

from flick.audio.local_speech import Model

TASKS = (
    "scroll down", "scroll up", "open Safari", "open Calculator", "open Notes", "go to YouTube",
    "zoom in", "select all", "volume up", "go back", "next tab", "open Firefox",
)


def main():
    recognizer = Model("parakeet:v3")
    rng = np.random.default_rng(127)
    with tempfile.TemporaryDirectory() as folder:
        path = Path(folder) / "sample.wav"
        for goal in TASKS:
            for voice in ("Samantha", "Daniel"):
                subprocess.run(
                    ["say", "-v", voice, "-o", str(path), "--file-format=WAVE", "--data-format=LEI16@16000", "can you " + goal],
                    check=True,
                )
                with wave.open(str(path)) as f:
                    samples = np.frombuffer(f.readframes(f.getnframes()), dtype="<i2")
                for ms in (100, 200, 300):
                    clip = samples[ms * 16:]
                    noisy = np.clip(clip + rng.normal(0, 160, len(clip)), -32768, 32767).astype("<i2")
                    print(goal, voice, ms, recognizer.transcribe(noisy.tobytes(), 16000), sep="|", flush=True)


if __name__ == "__main__":
    main()
