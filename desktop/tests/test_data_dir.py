"""~/.flick holds the brain's control socket, so it must stay private (0700)."""

import pytest

from flick.server import socket_path
from flick.tasks import TaskStore


def mode(path):
    return path.stat().st_mode & 0o777


@pytest.fixture
def home(tmp_path, monkeypatch):
    monkeypatch.setenv("HOME", str(tmp_path))
    return tmp_path


def test_task_store_creates_a_private_data_dir(home):
    TaskStore(home / ".flick" / "tasks.sqlite").close()
    assert mode(home / ".flick") == 0o700


def test_cli_then_brain_works_on_a_fresh_home(home):
    TaskStore(home / ".flick" / "tasks.sqlite").close()
    assert socket_path(8765) == home / ".flick" / "control-8765.sock"


def test_brain_tightens_a_dir_others_could_only_read(home):
    (home / ".flick").mkdir(mode=0o755)
    (home / ".flick").chmod(0o755)
    socket_path(8765)
    assert mode(home / ".flick") == 0o700


@pytest.mark.parametrize("unsafe", [0o775, 0o777, 0o757])
def test_brain_still_refuses_a_dir_others_could_write(home, unsafe):
    (home / ".flick").mkdir()
    (home / ".flick").chmod(unsafe)
    with pytest.raises(PermissionError):
        socket_path(8765)
    assert mode(home / ".flick") == unsafe


def test_a_brain_started_with_a_control_folder_keeps_its_socket_there(home, monkeypatch, request):
    """A test copy of the app left control-8791.sock in the user's ~/.flick,
    beside the installed Flick's socket."""
    import shutil
    import sys
    import tempfile
    from pathlib import Path

    if sys.platform == "win32":
        pytest.skip("the folder checks are POSIX's")
    short = tempfile.mkdtemp(prefix="fk", dir="/tmp")  # pytest's own folder is too deep for a socket
    request.addfinalizer(lambda: shutil.rmtree(short, ignore_errors=True))
    own = (Path(short) / "testhome" / "brain").resolve()
    monkeypatch.setenv("FLICK_CONTROL_DIR", str(own))
    assert socket_path(8791) == own / "control-8791.sock"
    assert mode(own) == 0o700
    assert not (home / ".flick").exists(), "nothing of the test's is in the user's folder"
    # The same checks as for ~/.flick.
    own.chmod(0o777)
    with pytest.raises(PermissionError):
        socket_path(8791)
    monkeypatch.setenv("FLICK_CONTROL_DIR", "relative/dir")
    with pytest.raises(ValueError):
        socket_path(8791)
    monkeypatch.setenv("FLICK_CONTROL_DIR", "")
    assert socket_path(8765) == home / ".flick" / "control-8765.sock"


def test_a_control_folder_too_deep_for_a_socket_gets_a_short_one_every_process_finds(home, monkeypatch):
    import os
    import sys

    if sys.platform == "win32":
        pytest.skip("no unix socket on Windows")
    deep = home / ("d" * 60) / ("e" * 60) / "brain"
    monkeypatch.setenv("FLICK_CONTROL_DIR", str(deep))
    path = socket_path(8791)
    assert len(os.fsencode(str(path))) <= 104 and path.name == "control-8791.sock"
    assert path.parent.name.startswith("flick-control-") and mode(path.parent) == 0o700
    assert socket_path(8791) == path, "the MCP server, told the same folder, finds the same socket"
    assert not deep.exists()
    path.parent.rmdir()
