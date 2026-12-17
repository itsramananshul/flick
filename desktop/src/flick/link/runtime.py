"""Link inside the brain: the server, Bonjour, and the session hooks.

`serve()` (server/__init__.py) keeps one LinkRuntime while the brain runs. It
starts the HTTPS server and the Bonjour responder when Link is turned on in
state.json and stops them when it is turned off, without a restart.

The session calls three functions here, all no-ops while Link is off:
- `route(text)` before it starts a task the user asked for;
- `start_remote(session, route, mode)` when that task belongs to another node;
- `user_stopped()` when the user said stop or pressed Esc twice.
"""

from __future__ import annotations

import asyncio
import contextlib
import json
import logging
import os
import time
import uuid

from . import mdns
from .client import Desktop, Local
from .route import Route, route as pick_route
from .server import LinkServer, Offline
from .state import Home
from .wire import LinkError, serve as serve_https, server_context

log = logging.getLogger("flick.link")

POLL_S = 0.7
SUPERVISE_S = 2.0
ROSTER_S = 30.0
_current: LinkRuntime | None = None


class BrainRunner:
    """Runs link tasks in the brain's one app session (like the MCP control channel)."""

    def __init__(self, hub):
        self.hub = hub
        self.relays: set[int] = set()  # local task ids that are outbound relays

    def session(self):
        sessions = list(self.hub.sessions)
        if len(sessions) != 1:
            raise Offline
        return sessions[0]

    async def run(self, text: str) -> int:
        return (await self.session().call("run_task", text=text))["task_id"]

    async def status(self, task_id: int) -> dict:
        return await self.session().call("task_status", id=task_id)

    async def stop_task(self, task_id: int) -> None:
        s = self.session()
        if s.current == task_id:
            await s.call("stop")

    async def stop_relays(self) -> None:
        s = self.session()
        if s.current is not None and s.current in self.relays:
            await s.call("stop")

    async def confirmations(self) -> list:
        return await self.session().call("confirmations")

    async def confirm(self, confirm_id: str, approved: bool) -> None:
        await self.session().call("confirm", confirm_id=confirm_id, approved=approved)


class LinkRuntime:
    def __init__(self, hub, home: Home | None = None, *, host=None, browse_s=1.5, mdns_port=mdns.PORT,
                 bonjour=True):
        self.home = home or Home()
        self.runner = BrainRunner(hub)
        self.server = LinkServer(self.home, self.runner)
        self.host = host  # None: every interface (the peer filter keeps it private)
        self.browse_s = browse_s
        self.mdns_port = mdns_port
        self.bonjour = bonjour
        self.https = None
        self.responder = None
        self.discovered: dict[str, dict] = {}  # node id -> Bonjour record
        self.rosters: dict[str, dict] = {}  # phone id -> {name, kind, via}
        self.tasks: set[asyncio.Task] = set()
        self._enabled = False
        self._roster_at = 0.0
        self._presence: dict = {}

    # ------------------------------------------------------- lifecycle
    @property
    def enabled(self) -> bool:
        return self._enabled and self.https is not None

    async def supervise(self):
        while True:
            try:
                await self.sync()
                if self.enabled:
                    await self.server.sweep()
                    self.write_presence()
                    if time.monotonic() - self._roster_at > ROSTER_S:
                        self._roster_at = time.monotonic()
                        self.spawn(self.refresh())
            except Exception as exc:  # never take the brain down
                log.warning("link: %s", type(exc).__name__)
            await asyncio.sleep(SUPERVISE_S)

    async def sync(self):
        state = self.server.state()
        want = state["enabled"]
        if want and self.https is None:
            cert, key, password, _ = self.home.identity()
            self.https = await serve_https(self.server.handle, self.host, state["port"],
                                           server_context(cert, key, password))
            self._enabled = True
            try:
                if not self.bonjour:
                    raise OSError("Bonjour off")
                advert = mdns.Advert(state["node"], state["port"], mdns.local_addresses())
                self.responder = await mdns.Responder(advert, port=self.mdns_port).start()
            except OSError:
                self.responder = None  # no multicast here: manual addresses still work
            self._roster_at = 0.0
        elif not want and self.https is not None:
            await self.close()

    async def close(self):
        self._enabled = False
        if self.responder:
            self.responder.close()
            self.responder = None
        if self.https:
            self.https.close()
            with contextlib.suppress(Exception):
                await self.https.wait_closed()
            self.https = None

    def write_presence(self):
        """When each paired device was last heard from, for Settings (public data)."""
        now_m, now = time.monotonic(), time.time()
        seen = dict(self.server.seen)
        for phone_id, inbox in self.server.inboxes.items():
            seen[phone_id] = max(seen.get(phone_id, 0), inbox.polled)
        presence = {k: int(now - (now_m - v)) for k, v in seen.items() if v}
        if presence != self._presence:
            self._presence = presence
            path = self.home.folder / "presence.json"
            tmp = path.with_suffix(".tmp")
            with contextlib.suppress(OSError):
                tmp.write_text(json.dumps(presence))
                os.replace(tmp, path)

    def spawn(self, coro):
        task = asyncio.create_task(coro)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)
        return task

    # ------------------------------------------------------- discovery
    def found(self, node_id: str) -> list[str]:
        return list(self.discovered.get(node_id, {}).get("hosts", []))

    def desktop(self, peer_id: str) -> Desktop:
        peer = self.server.peer(peer_id)
        if peer is None or peer.get("role") != "desktop":
            raise LinkError(404, "that device is no longer paired")
        return Desktop(self.home, peer_id, peer, me=self.server.me()["id"], found=self.found,
                       last=self.server.addresses.get(peer_id))

    async def refresh(self):
        """Bonjour for moved desktops, then each desktop's phones (for phone-to-phone)."""
        if self.bonjour:
            with contextlib.suppress(OSError):
                for n in await mdns.browse(self.browse_s, port=self.mdns_port):
                    self.discovered[n["id"]] = n
        rosters = {}
        for peer_id, peer in self.server.state()["peers"].items():
            if peer.get("role") != "desktop":
                continue
            try:
                hello = await self.desktop(peer_id).call("hello", {}, timeout=4)
                self.server.seen[peer_id] = time.monotonic()
            except (LinkError, OSError, TimeoutError):
                continue
            for p in hello.get("peers") or []:
                if isinstance(p, dict) and isinstance(p.get("id"), str) and p.get("online"):
                    rosters[p["id"]] = dict(name=str(p.get("name", ""))[:40], kind=str(p.get("kind", "")), via=peer_id)
        self.rosters = rosters

    # -------------------------------------------------- session hooks
    def route(self, text: str) -> Route | None:
        if not self.enabled:
            return None
        seen = dict(self.server.seen)
        for phone_id, inbox in self.server.inboxes.items():
            seen[phone_id] = inbox.polled
        r = pick_route(text, self.server.state(), self.rosters, seen)
        return None if r.local and r.text == text else r

    def via(self, r: Route):
        if r.target.via is None:
            return Local(self.server)
        return self.desktop(r.target.via)

    def user_stopped(self):
        if not self.enabled:
            return
        for peer_id, peer in self.server.state()["peers"].items():
            if peer.get("role") == "desktop":
                self.spawn(self._stop_all(peer_id))
        for inbox in self.server.inboxes.values():
            inbox.put("stops", "*")

    async def _stop_all(self, peer_id):
        with contextlib.suppress(LinkError, OSError, TimeoutError):
            await self.desktop(peer_id).call("stop", {"all": True}, timeout=3)


# ------------------------------------------------------------ module API
def current() -> LinkRuntime | None:
    return _current


@contextlib.asynccontextmanager
async def running(hub, home: Home | None = None, **kwargs):
    """Keep Link in step with its setting while the brain serves."""
    global _current
    rt = LinkRuntime(hub, home, **kwargs)
    _current = rt
    supervisor = asyncio.create_task(rt.supervise())
    rt.spawn(rt.server.keeper.watch())  # local USB/Wi-Fi checks also work with Link off
    try:
        yield rt
    finally:
        supervisor.cancel()
        with contextlib.suppress(asyncio.CancelledError):
            await supervisor
        for t in list(rt.tasks):
            t.cancel()
        await rt.close()
        if _current is rt:
            _current = None


def route(text: str) -> Route | None:
    rt = _current
    if rt is None:
        return None
    try:
        return rt.route(text)
    except Exception:
        return None  # never block a local task on Link trouble


def user_stopped() -> None:
    rt = _current
    if rt is not None:
        with contextlib.suppress(Exception):
            rt.user_stopped()


def start_remote(session, r: Route, mode=None) -> dict:
    """Start a session task that runs `r` on another node and mirrors it here."""
    rt = _current
    t = session.tasks.add(r.text, activate=True)
    session.user_tasks.add(t.id)
    session.stopped.discard(t.id)
    session.current = t.id
    if rt is not None:
        rt.runner.relays.add(t.id)
    session.job = asyncio.create_task(relay(session, t, r, rt))
    return session.describe(t)


async def relay(session, t, r: Route, rt: LinkRuntime | None):
    from .wire import LinkError

    name = r.target.name if r.target else ""
    task_id = str(uuid.uuid4())
    started = False
    asking: dict[str, asyncio.Task] = {}
    via = None
    try:
        await session.publish_tasks()
        if r.error or rt is None:
            raise LinkError(404, r.error or "Flick Link is off.")
        await session.label("Working")
        via = rt.via(r)
        await via.call("run", dict(id=task_id, text=r.text, target=r.target.id))
        started = True
        shown: list[str] = []
        while True:
            await asyncio.sleep(POLL_S)
            st = await via.call("status", dict(id=task_id))
            notes = [n for n in st.get("notes") or [] if isinstance(n, str)]
            fresh = new_notes(shown, notes)
            for note in fresh:
                session.tasks.note(f"On {name}: {note}"[:600], t.id)
            shown = notes
            if fresh:
                await session.publish_tasks()
            confirm = st.get("confirm")
            if isinstance(confirm, dict) and isinstance(confirm.get("id"), str) and confirm["id"] not in asking:
                asking[confirm["id"]] = asyncio.create_task(
                    _ask(session, via, task_id, confirm["id"], f"On {name}: {confirm.get('summary', '')}"[:300])
                )
            for cid, job in list(asking.items()):
                if not job.done() and (not isinstance(confirm, dict) or confirm.get("id") != cid):
                    job.cancel()  # answered on the other device
            if st.get("state") != "active":
                break
        state = st.get("state")
        message = str(st.get("message") or "")[:1000]
        if state == "done":
            reply = message or "Done"
            session.tasks.note(reply, t.id)
            await session.emit("say", text=reply)
        else:
            session.stopped.add(t.id)
            reply = f"Stopped on {name}." + (f" {message}" if message else "")
            session.tasks.note(reply, t.id)
            await session.emit("error", code="link", message=reply[:300])
    except asyncio.CancelledError:
        if started and via is not None:
            # Stop it over there too; the call has its own 3 s limit, and a
            # second cancel here must not drop it half sent.
            stopping = asyncio.ensure_future(via.call("stop", dict(id=task_id), timeout=3))
            with contextlib.suppress(Exception, asyncio.CancelledError):
                await asyncio.shield(stopping)
        await session._cancelled_job(t)
        raise
    except (LinkError, OSError, TimeoutError) as exc:
        message = exc.message if isinstance(exc, LinkError) else f"{name or 'That device'} is not reachable."
        session.stopped.add(t.id)
        session.tasks.note(message, t.id)
        await session.emit("error", code="link", message=message[:300])
    finally:
        for job in asking.values():
            job.cancel()
        if rt is not None:
            rt.runner.relays.discard(t.id)
    session.tasks.done(t.id)
    session.current = None
    await session.publish_tasks()
    await session.label("Listening")


def new_notes(before: list[str], now: list[str]) -> list[str]:
    """Notes in `now` not shown yet. The runner sends its newest notes only,
    so the window can slide: match the longest end of `before` that starts `now`."""
    for k in range(min(len(before), len(now)), 0, -1):
        if before[-k:] == now[:k]:
            return now[k:]
    return now


async def _ask(session, via, task_id, confirm_id, summary):
    key = uuid.uuid4().hex
    approved = await session.request(key, "confirm.request", 60, confirm_id=key, cmd_id=None, summary=summary,
                                     countdown_s=60)
    with contextlib.suppress(Exception):
        await via.call("confirm", dict(id=task_id, confirm_id=confirm_id, approved=approved is True))
