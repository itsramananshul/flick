"""Maintain the one signed runner selected locally by the iPhone installer.

Link can ask for the same check, never select a device, app, or command.
Device tools discover their own trusted USB and network connections.
"""

from __future__ import annotations

import asyncio
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path


XCODE = "/Applications/Xcode.app/Contents/Developer"
SETUP_FRESH_S = 300.0  # how long an answer from _xcode_ready holds for the same Xcode
_setup: tuple[tuple | None, float, bool] = (None, 0.0, False)  # Xcode asked about, when, ready


def _run(*args: str) -> bytes:
    env = {k: v for k, v in os.environ.items() if not k.startswith("DEVICECTL_CHILD_")}
    env["DEVELOPER_DIR"] = env.get("DEVELOPER_DIR") or XCODE
    return subprocess.run(args, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL, timeout=10, check=True).stdout


def _xcode_ready() -> bool:
    """Whether Xcode is there and its first-launch setup is finished.

    Until it is (after every Xcode update), xcrun asks for the Mac password to
    install Apple's packages. This check only reads the state and never asks.
    A changed Xcode is checked again at once.
    """
    global _setup
    developer = Path(os.environ.get("DEVELOPER_DIR") or XCODE)
    if (developer / "Contents/Developer").is_dir():  # DEVELOPER_DIR may name the app itself
        developer /= "Contents/Developer"
    try:
        version = (developer.parent / "version.plist").stat()
    except OSError:
        return False  # no Xcode here
    xcode = (str(developer), version.st_ino, version.st_mtime_ns, version.st_size)
    known, at, ready = _setup
    if known == xcode and time.monotonic() - at < SETUP_FRESH_S:
        return ready
    try:
        _run(str(developer / "usr/bin/xcodebuild"), "-checkFirstLaunchStatus")
        ready = True
    except (OSError, subprocess.SubprocessError):  # not finished, or no answer in time
        ready = False
    _setup = (xcode, time.monotonic(), ready)
    return ready


def _ensure(udid: str, bundle: str) -> bool:
    if sys.platform == "darwin":
        if not _xcode_ready():
            return False

        def device(group, op, *args):
            raw = _run("/usr/bin/xcrun", "devicectl", "device", group, op, "--device", udid,
                       "--timeout", "8", "--json-output", "-", *args)
            reply = json.loads(raw)
            if reply["info"]["outcome"] != "success":
                raise ValueError("device not ready")
            return reply["result"]

        processes = device("info", "processes", "--search", "iCTRLUITests-Runner")["runningProcesses"]
        if not isinstance(processes, list):
            return False
        if any(p["executable"].endswith("/iCTRLUITests-Runner") for p in processes):
            return True
        device("process", "launch", bundle)
        return True

    # Optional on Windows/Linux. A trusted tunnel and developer image must
    # already be available. The installed runner starts its own test session.
    def dvt(op, *options):
        output = _run("pymobiledevice3", "developer", "dvt", op, "--tunnel", udid, *options, bundle)
        return int(output.strip().removeprefix(b"Process launched with pid "))

    pid = dvt("process-id-for-bundle-id")
    return pid > 0 or (pid == 0 and dvt("launch", "--no-kill-existing") > 0)


class PhoneKeeper:
    def __init__(self, folder: Path):
        self.path = folder / "runner.json"
        self._lock = asyncio.Lock()
        self._last = -float("inf")
        self._ok = False

    async def watch(self):
        while True:
            await self.ensure()
            await asyncio.sleep(30)

    async def ensure(self) -> bool:
        async with self._lock:
            # Coalesce simultaneous Link and periodic checks, including failures.
            if time.monotonic() - self._last < 3:
                return self._ok
            try:
                if not self.path.is_file():
                    return False
                config = json.loads(self.path.read_bytes())
                udid, bundle = config["udid"], config["bundle"]
                if not (re.fullmatch(r"[a-fA-F0-9][a-fA-F0-9-]{15,39}", udid)
                        and re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9.-]*\.ictrl\.uitests\.xctrunner", bundle)):
                    return False
                self._ok = await asyncio.to_thread(_ensure, udid, bundle)
            except (OSError, subprocess.SubprocessError, ValueError, TypeError, KeyError, AttributeError):
                self._ok = False  # offline, locked, expired signing or unknown tool output
            self._last = time.monotonic()
            return self._ok
