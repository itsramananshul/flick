"""WebSocket sessions and an owner-only local control channel.

POSIX uses a unix socket in ~/.flick (0700), or in FLICK_CONTROL_DIR when
the brain was started with one (control_dir). Windows has no asyncio unix
server, so there the control channel is a loopback TCP port; its port and a
random per-run token go to ~/.flick/control-<port>.json, protected by the
user profile's ACLs, and every request must carry that token.
"""

import asyncio
import functools
import hashlib
import hmac
import itertools
import json
import logging
import os
import secrets
import socket
import struct
import sys
import tempfile
from pathlib import Path

from websockets.asyncio.server import serve as listen
from websockets.exceptions import ConnectionClosed, InvalidMessage, InvalidUpgrade

from ..link.runtime import running as link_running
from .dispatch import DryRunOnly, MissingKey
from .session import WARM_VENDORS, Session


# The longest path a unix socket takes is 104 bytes on macOS (sun_path).
SOCKET_PATH_MAX = 100


def control_dir():
    """Where the control channel's file is: ~/.flick, or the folder named by
    FLICK_CONTROL_DIR. Whoever starts the brain sets that: a test copy of the
    app (FLICK_TEST_HOME) does, so that its socket is not in the user's
    ~/.flick beside the installed Flick's. The same checks apply to it.

    A folder too deep for a unix socket's path is replaced by one in the
    temporary folder, named after it, so every process told the same
    FLICK_CONTROL_DIR finds the same socket.
    """
    named = os.environ.get("FLICK_CONTROL_DIR", "").strip()
    if not named:
        return Path.home() / ".flick"
    directory = Path(named).expanduser()
    if not directory.is_absolute():
        raise ValueError("FLICK_CONTROL_DIR must be an absolute path")
    if sys.platform != "win32" and len(os.fsencode(str(directory / "control-65535.sock"))) > SOCKET_PATH_MAX:
        tag = hashlib.sha256(os.fsencode(str(directory))).hexdigest()[:12]
        directory = Path(tempfile.gettempdir()) / f"flick-control-{tag}"
    return directory


def socket_path(port):
    directory = control_dir()
    if sys.platform == "win32":
        directory.mkdir(parents=True, exist_ok=True)
        return directory / f"control-{port}.json"
    directory.parent.mkdir(parents=True, exist_ok=True)
    directory.mkdir(mode=0o700, exist_ok=True)
    info = directory.stat()
    if info.st_uid == os.getuid() and info.st_mode & 0o077 and not info.st_mode & 0o022:
        # Made earlier under the default umask: others could read it but never
        # write to it, so nothing can have been planted and tightening is safe.
        directory.chmod(0o700)
        info = directory.stat()
    if info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise PermissionError(f"{'~/.flick' if directory == Path.home() / '.flick' else directory} must be private (0700)")
    return directory / f"control-{port}.sock"


def prune_dead_control_sockets(keep: Path) -> list[Path]:
    """Removes control sockets left by brains that were killed before they could clean up.

    The app ends its brain with a signal, so the socket file outlives it. A
    socket nothing answers on is dead; one that answers belongs to a running
    brain and stays.
    """
    removed = []
    for candidate in keep.parent.glob("control-*.sock"):
        if candidate == keep:
            continue
        probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        probe.settimeout(0.2)
        try:
            probe.connect(str(candidate))
        except (ConnectionRefusedError, FileNotFoundError):
            candidate.unlink(missing_ok=True)
            removed.append(candidate)
        except OSError:
            pass  # busy or unreadable: leave it alone
        finally:
            probe.close()
    return removed


# The app that starts this brain puts a fresh random token here (public
# #958). Read once and removed from the environment, so programs the brain
# starts never inherit it; never logged, never written anywhere.
OWNER_TOKEN_ENV = "FLICK_OWNER_TOKEN"

# The token itself never crosses the socket. The app sends a fresh nonce and
# HMAC(token, APP_ROLE + nonce); the brain answers HMAC(token, BRAIN_ROLE +
# nonce) in session.created. Each side proves it holds the token, and the
# two labels keep one side's proof from being replayed as the other's.
OWNER_APP_ROLE = b"flick owner app\n"
OWNER_BRAIN_ROLE = b"flick owner brain\n"


def take_owner_token() -> str | None:
    token = os.environ.pop(OWNER_TOKEN_ENV, None)
    return token if token and len(token) >= 32 else None


def owner_proof(token: str, role: bytes, nonce: str) -> str:
    return hmac.new(token.encode(), role + nonce.encode(), hashlib.sha256).hexdigest()


def _valid_nonce(nonce) -> bool:
    return isinstance(nonce, str) and 32 <= len(nonce) <= 128 and nonce.isascii() and nonce.isalnum()


class Hub:
    def __init__(self, cfg, owner_token=None):
        self.cfg = cfg
        self.sessions = set()
        # A session that proves this token in session.create is the app that
        # started the brain: it may set the user's settings (Drive,
        # confirmations, the Live provider). A brain started with a token
        # serves that app only; a brain started by hand (no token) serves any
        # local client, and those can only make settings stricter.
        self._owner_token = owner_token
        # Task ids for every session of this brain: a reconnect starts a new
        # session but never reuses an id, so an MCP client polling an id from
        # before it gets "unknown task", not a newer task (public #1039).
        self.task_ids = functools.partial(next, itertools.count(1))
        self._conversation = None  # the owner app's last session, for its next one (Session.take_up)
        self._nonces = set()  # owner nonces already used: a proof is good once

    @property
    def owner_only(self) -> bool:
        return self._owner_token is not None

    def owner_proof(self, data) -> str | None:
        """The brain's answer when `data` proves the owner token, else None.
        Pops the owner fields so nothing after this sees them."""
        nonce = data.pop("owner_nonce", None)
        presented = data.pop("owner_proof", None)
        data.pop("owner_token", None)  # the old form: the raw token is no longer accepted
        token = self._owner_token
        if token is None or not _valid_nonce(nonce) or not isinstance(presented, str) or nonce in self._nonces:
            return None
        if not hmac.compare_digest(presented.encode(), owner_proof(token, OWNER_APP_ROLE, nonce).encode()):
            return None
        self._nonces.add(nonce)
        return owner_proof(token, OWNER_BRAIN_ROLE, nonce)

    def is_owner(self, data) -> bool:
        return self.owner_proof(data) is not None

    async def websocket(self, ws):
        if ws.request.path != "/v1/session":
            await ws.close(1008, "expected /v1/session")
            return
        s = Session(self.cfg, ws, task_ids=self.task_ids)
        try:
            async with asyncio.timeout(10):
                raw = await ws.recv()
            if not isinstance(raw, str):
                raise ValueError
            first = json.loads(raw)
            if not isinstance(first["data"], dict):
                raise ValueError
            if first["type"] != "session.create":
                raise ValueError
            proof = self.owner_proof(first["data"])  # pops the owner fields before anything sees the data
            if proof is None and self.owner_only:
                # The app's brain: another local process or user gets no
                # session, so no planning on the user's keys and no notes.
                await ws.close(1008, "this brain serves only the app that started it")
                return
            s.owner = proof is not None
            s.owner_proof = proof
            await s.create(first["data"])
            if s.owner:
                before = next((o for o in self.sessions if o.owner), None)
                if conversation := before.conversation() if before else self._conversation:
                    s.take_up(conversation)
            self.sessions.add(s)
            async for msg in ws:
                try:
                    await s.receive(msg)
                except DryRunOnly as exc:
                    await s.emit("error", code="dry_run_only", message=str(exc))
                except MissingKey as exc:
                    await s.emit("error", code="missing_key", message=str(exc))
                except (
                    ValueError,
                    TypeError,
                    KeyError,
                    AttributeError,
                    RecursionError,
                    OverflowError,
                    SyntaxError,
                    struct.error,
                    OSError,
                ):
                    await s.emit(
                        "error",
                        code="bad_event",
                        message="Invalid event or busy session",
                    )
        except (ValueError, TypeError, KeyError, IndexError, RecursionError, TimeoutError):
            await ws.close(1008, "invalid session.create or missing consent")
        except ConnectionClosed:
            pass
        finally:
            if s.owner and s in self.sessions:
                self._conversation = s.conversation()  # before close() clears it
            self.sessions.discard(s)
            await s.close()

    async def control(self, reader, writer, *, token=None):
        try:
            async with asyncio.timeout(5):
                line = await reader.readline()
            req = json.loads(line)
            if token is not None:  # Windows loopback port: anyone local can connect
                presented = req.pop("token", None) if isinstance(req, dict) else None
                if not isinstance(presented, str) or not hmac.compare_digest(presented, token):
                    raise ValueError("unauthorized")
            if not self.sessions:
                result = {"offline": True}
            elif len(self.sessions) > 1:
                raise ValueError("connect only one app for MCP control")
            else:
                result = {"value": await next(iter(self.sessions)).call(**req)}
        except ValueError as exc:
            result = {"error": str(exc)}
        except Exception:
            result = {"error": "control request failed"}
        try:
            writer.write(json.dumps(result).encode() + b"\n")
            await writer.drain()
        finally:
            writer.close()


class _WindowsControl:
    """Loopback control server plus its endpoint file, removed on exit."""

    def __init__(self, server, path):
        self.server = server
        self.path = path

    async def __aenter__(self):
        return self

    async def __aexit__(self, *exc):
        self.path.unlink(missing_ok=True)
        self.server.close()
        await self.server.wait_closed()
        return False


async def _start_windows_control(hub, path):
    token = secrets.token_hex(32)
    server = await asyncio.start_server(lambda r, w: hub.control(r, w, token=token), "127.0.0.1", 0, limit=256 << 10)
    path = Path(path)
    tmp = None
    try:
        fd, name = tempfile.mkstemp(dir=str(path.parent), prefix=path.name + ".", suffix=".tmp")
        tmp = Path(name)
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(json.dumps({"port": server.sockets[0].getsockname()[1], "token": token}))
        os.replace(tmp, path)
    except BaseException:
        if tmp is not None:
            tmp.unlink(missing_ok=True)
        server.close()
        await server.wait_closed()
        raise
    return _WindowsControl(server, path)


class _ProbeFilter(logging.Filter):
    """Drop websockets' "opening handshake failed" traceback when the peer was
    only checking the port: the macOS app connects and closes to see whether a
    brain is listening, and plain HTTP clients send `Connection: close`. Any
    other handshake failure keeps its traceback."""

    def filter(self, record: logging.LogRecord) -> bool:
        if record.getMessage() != "opening handshake failed" or not record.exc_info:
            return True
        exc = record.exc_info[1]
        probe = isinstance(exc, InvalidUpgrade) or (
            isinstance(exc, InvalidMessage) and isinstance(exc.__cause__, EOFError)
        )
        return not probe


def ws_logger() -> logging.Logger:
    log = logging.getLogger("flick.server.ws")
    if not any(isinstance(f, _ProbeFilter) for f in log.filters):
        log.addFilter(_ProbeFilter())
    return log


# How often the brain looks whether the planner's local process still runs,
# and the longest wait between tries when it does not start.
KEEP_READY_S = 20.0
KEEP_READY_MAX_S = 600.0


async def keep_ready(cfg):
    """With a planner that runs as a local process (Codex), start it with the
    brain and start it again when it has gone, so no request waits for that:
    it takes a second on a Mac and up to five on Windows. Nothing about the
    screen is sent. A start that fails (not installed, not signed in) is
    tried less and less often; the first request reports why, as before."""
    from ..providers import chatgpt, get_provider, split_spec

    wait = KEEP_READY_S
    while True:
        try:
            if split_spec(cfg.provider)[0] in WARM_VENDORS and not chatgpt.running():
                await get_provider(cfg.provider, cfg).warm()
            wait = KEEP_READY_S
        except Exception as exc:
            if wait == KEEP_READY_S:
                print(f"planner not ready yet: {type(exc).__name__}", file=sys.stderr, flush=True)
            wait = min(wait * 2, KEEP_READY_MAX_S)
        await asyncio.sleep(wait)


async def serve(host, port, cfg):
    hub = Hub(cfg, owner_token=take_owner_token())
    path = socket_path(port)
    async with listen(hub.websocket, host, port, max_size=8 << 20, origins=[None], logger=ws_logger()):
        if sys.platform == "win32":
            control = await _start_windows_control(hub, path)
        else:
            prune_dead_control_sockets(path)
            control = await asyncio.start_unix_server(hub.control, path)
        try:
            # Flick Link (docs/link.md): serves paired devices only while turned on in Settings.
            async with control, link_running(hub):
                await keep_ready(cfg)
        finally:
            if sys.platform != "win32":
                path.unlink(missing_ok=True)
