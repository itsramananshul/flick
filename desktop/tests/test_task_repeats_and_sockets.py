"""A request asked again closes its earlier unfinished copies; dead control sockets are cleared."""

import socket
import sys
import tempfile
from contextlib import closing
from pathlib import Path

import pytest

from flick.server import prune_dead_control_sockets
from flick.tasks import TaskStore


def test_asking_again_closes_unfinished_copies_only():
    with closing(TaskStore()) as store:
        store.add("open Calculator and add 47 and 38", activate=True)
        store.add("Open  calculator and add 47 and 38", activate=True)
        finished = store.add("open Calculator and add 47 and 38", activate=True)
        store.done(finished.id)
        store.add("something else")
        assert store.retire_repeats("open calculator and add 47 and 38") == [1, 2]
        request = store.add("open calculator and add 47 and 38", activate=True)
        assert store.summary() == f"#4 [queued] something else\n#{request.id} [active] open calculator and add 47 and 38"


@pytest.mark.skipif(sys.platform == "win32", reason="unix control sockets only")
def test_dead_control_sockets_are_removed_and_live_ones_kept():
    # A short directory: unix socket paths are limited to about 100 bytes.
    with tempfile.TemporaryDirectory(prefix="fk", dir="/tmp") as directory:
        folder = Path(directory)
        own_path, live_path, dead_path = (folder / f"control-{port}.sock" for port in (1, 2, 3))
        own_path.touch()
        with closing(socket.socket(socket.AF_UNIX)) as dead:
            dead.bind(str(dead_path))  # bound, then gone: what a killed brain leaves behind
        with closing(socket.socket(socket.AF_UNIX)) as live:
            live.bind(str(live_path))
            live.listen()
            assert prune_dead_control_sockets(own_path) == [dead_path]
            assert own_path.exists() and live_path.exists() and not dead_path.exists()
