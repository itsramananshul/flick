"""heard.log: what the speech recognizer heard, on this computer only.

One JSON line per utterance in <data_dir>/logs/heard.log (mode 600): the
transcript, the corrected request, the model's confidence when it reports
one, and the timing. It is never uploaded and never sent to a model; it
exists so a misheard request can be looked up afterwards. The file is cut
to its newer half when it passes MAX_BYTES.
"""

from __future__ import annotations

import json
import os
import time
from pathlib import Path

MAX_BYTES = 2 * 1024 * 1024


def path(data_dir: str | os.PathLike) -> Path:
    return Path(data_dir).expanduser() / "logs" / "heard.log"


def write(data_dir: str | os.PathLike, **record) -> None:
    """Append one record. Never raises: the log must not cost a request."""
    try:
        p = path(data_dir)
        p.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        line = json.dumps({"at": time.strftime("%Y-%m-%dT%H:%M:%S"), **record}, ensure_ascii=False) + "\n"
        fd = os.open(p, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o600)
        with os.fdopen(fd, "a", encoding="utf-8") as f:
            f.write(line)
        if p.stat().st_size > MAX_BYTES:
            data = p.read_bytes()
            keep = data[len(data) // 2 :]
            keep = keep[keep.find(b"\n") + 1 :]
            fd = os.open(p, os.O_WRONLY | os.O_TRUNC | os.O_CREAT, 0o600)
            with os.fdopen(fd, "wb") as f:
                f.write(keep)
    except Exception:
        pass
