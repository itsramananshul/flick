"""On Windows the brain server runs on-device speech in a helper process, so
loading the model never stalls the requests the brain is handling."""

import subprocess
import sys
import threading
import time

import pytest

from flick.audio import local_speech

SPEC = "parakeet:v3"


@pytest.fixture
def no_helper():
    yield
    if local_speech._helper and (proc := local_speech._helper[1]):
        proc.stdin.close()  # the helper exits when its input closes
        proc.wait(30)
    local_speech._helper = None


def test_a_helper_that_stopped_is_reported_and_started_again(monkeypatch, no_helper):
    started = []

    def start(spec):
        proc = subprocess.Popen([sys.executable, "-c", "pass"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        proc.wait()
        local_speech._helper = (spec, proc)
        started.append(proc)
        return proc

    monkeypatch.setattr(local_speech, "_start_helper", start)
    monkeypatch.setattr(local_speech, "problem", lambda spec: None)
    start(SPEC)
    for _ in range(2):
        with pytest.raises(local_speech.LocalSpeechError, match="Speech failed"):
            local_speech._run(SPEC, b"\0\0" * 1600)
        assert local_speech._helper == (SPEC, None)
    assert len(started) == 3  # preload, then one fresh start per request


@pytest.mark.skipif(
    sys.platform != "win32" or local_speech.problem(SPEC) is not None, reason="Windows with Parakeet installed"
)
def test_loading_the_model_never_stalls_the_brain(no_helper):
    gaps, done = [], threading.Event()

    def tick():
        last = time.perf_counter()
        while not done.is_set():
            time.sleep(0.005)
            now = time.perf_counter()
            gaps.append(now - last)
            last = now

    ticker = threading.Thread(target=tick)
    ticker.start()
    local_speech.preload(SPEC)
    assert local_speech._helper is not None
    # The first request waits for the load in the helper, not in this process.
    assert local_speech._run(SPEC, b"\0\0" * 16000, 16000) == ""
    done.set()
    ticker.join()
    assert max(gaps) < 0.25, f"the brain stalled {max(gaps) * 1000:.0f} ms"
