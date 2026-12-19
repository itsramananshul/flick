"""A killed page client must not leave its disposable browser behind."""

import os
import subprocess
import sys
import time
from pathlib import Path

import pytest


@pytest.mark.skipif(sys.platform == "win32", reason="The disposable browser fixture is a POSIX shell script")
def test_browser_exits_when_client_is_killed(tmp_path):
    owner = Path(__file__).resolve().parents[1] / "benchmarks" / "page_browser.py"
    browser = tmp_path / "browser"
    browser.write_text("#!/bin/sh\necho $$ > \"$2\"\nexec sleep 60\n")
    browser.chmod(0o700)
    pidfile = tmp_path / "pid"
    client = subprocess.Popen(
        [
            sys.executable,
            "-c",
            "import subprocess, sys; p = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE); p.wait()",
            sys.executable,
            str(owner),
            str(browser),
            str(pidfile),
        ],
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        profile = client.stdout.readline().strip()
        assert profile and Path(profile).is_dir()
        for _ in range(100):
            if pidfile.exists() and pidfile.read_text().strip():
                break
            time.sleep(0.02)
        pid = int(pidfile.read_text())
    finally:
        client.kill()
        client.communicate(timeout=15)
    assert not Path(profile).exists()
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return
    raise AssertionError("Browser survived its client")
