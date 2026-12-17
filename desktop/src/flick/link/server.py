"""The link server a desktop node runs (docs/link.md, Operations).

`handle` is the HTTPS entry point: it authenticates the caller and runs the
op. `call` runs an op for this node itself (a task this desktop sends to a
phone in its own inbox) without a token. Tasks run here go through the
`runner` (the brain's one app session); tasks for a phone wait in its inbox.
"""

from __future__ import annotations

import asyncio
import time
import uuid
from dataclasses import dataclass, field

from . import VERSION, codes
from .keeper import PhoneKeeper
from .state import KINDS, MAX_PEERS, PHONES, clean_name
from .wire import LinkError, valid_host

MAX_TEXT = 2000
MAX_NOTES = 20
NOTE_CHARS = 500
KEEP_ENDED_S = 600
ORIGIN_SILENT_S = 30  # an origin that stops polling for this long gets its task stopped
PHONE_ONLINE_S = 40  # a phone that polled its inbox this recently is online
UNSTARTED_S = 20  # a phone task with no report this long after delivery failed
INVITE_ATTEMPTS = 5
PENDING_S = 120
INBOX_WAIT_S = 25


class Offline(Exception):
    """The brain has no app session (or more than one) to run tasks in."""


@dataclass
class LinkTask:
    id: str
    origin: str
    target: str
    text: str
    state: str = "active"
    notes: list = field(default_factory=list)
    confirm: dict | None = None
    message: str = ""
    local_id: int | None = None
    polled: float = 0.0
    delivered: float | None = None
    reported: bool = False
    ended: float | None = None

    def view(self) -> dict:
        return dict(id=self.id, state=self.state, notes=list(self.notes), confirm=self.confirm, message=self.message)


class Inbox:
    def __init__(self):
        self.items = dict(tasks=[], stops=[], confirms=[])
        self.event = asyncio.Event()
        self.polled = 0.0

    def put(self, kind: str, item) -> None:
        self.items[kind].append(item)
        self.event.set()

    def empty(self) -> bool:
        return not any(self.items.values())

    async def take(self, wait: float) -> dict:
        if self.empty():
            self.event.clear()
            try:
                async with asyncio.timeout(wait):
                    await self.event.wait()
            except TimeoutError:
                pass
        batch, self.items = self.items, dict(tasks=[], stops=[], confirms=[])
        return batch


def _uuid(value) -> str:
    if not isinstance(value, str) or len(value) != 36 or str(uuid.UUID(value)) != value.lower():
        raise LinkError(400, "invalid task id")
    return value.lower()


def _text(value, limit, what) -> str:
    if not isinstance(value, str) or len(value) > limit:
        raise LinkError(400, f"invalid {what}")
    return value


def _notes(value) -> list:
    if not isinstance(value, list) or len(value) > 200:
        raise LinkError(400, "invalid notes")
    return [_text(n, 4000, "note")[:NOTE_CHARS] for n in value][-MAX_NOTES:]


def _confirm(value) -> dict | None:
    if value is None:
        return None
    if not isinstance(value, dict):
        raise LinkError(400, "invalid confirm")
    cid = _text(value.get("id"), 64, "confirm id")
    if not cid:
        raise LinkError(400, "invalid confirm id")
    return dict(id=cid, summary=_text(value.get("summary", ""), 2000, "summary")[:300])


def public_node(node: dict) -> dict:
    return dict(id=node["id"], name=node["name"], kind=node["kind"], version=VERSION)


class LinkServer:
    def __init__(self, home, runner, *, clock=time.monotonic, wall=time.time):
        self.home = home
        self.keeper = PhoneKeeper(home.folder)
        self.runner = runner
        self.clock = clock
        self.wall = wall
        self.tasks: dict[str, LinkTask] = {}
        self.inboxes: dict[str, Inbox] = {}
        self.seen: dict[str, float] = {}
        self.addresses: dict[str, str] = {}
        self._state = None
        self._mtime = None

    # ------------------------------------------------------------ state
    def state(self) -> dict:
        mtime = self.home.mtime()
        if self._state is None or mtime != self._mtime:
            # Nothing is written until Link is used: a brain that never paired
            # reads defaults (Link off) and leaves ~/.flick/link alone.
            self._state = self.home.load() if mtime else self.home.read()
            self._mtime = self.home.mtime()
        return self._state

    def me(self) -> dict:
        return self.state()["node"]

    def peer(self, peer_id) -> dict | None:
        return self.state()["peers"].get(peer_id)

    def phones(self) -> dict:
        return {k: v for k, v in self.state()["peers"].items() if v.get("role") == "phone"}

    def online(self, phone_id: str) -> bool:
        inbox = self.inboxes.get(phone_id)
        return inbox is not None and self.clock() - inbox.polled <= PHONE_ONLINE_S

    def roster(self) -> list[dict]:
        return [
            dict(id=k, name=v.get("name", ""), kind=v.get("kind", ""), online=self.online(k))
            for k, v in self.phones().items()
        ]

    # ------------------------------------------------------------- entry
    async def handle(self, op: str, headers: dict, body: dict, ip: str) -> dict:
        if op == "pair":
            return self.pair(body)
        sender = headers.get("x-flick-node", "")
        auth = headers.get("authorization", "")
        token = auth[7:] if auth.startswith("Bearer ") else ""
        if op == "pair/finish":
            return self.pair_finish(sender, token, body, ip)
        peer = self.peer(sender) if codes.is_node_id(sender) else None
        if peer is None or not codes.same(codes.token_hash(token), peer.get("token_hash", "")):
            raise LinkError(401, "unknown device")
        self.seen[sender] = self.clock()
        self.addresses[sender] = ip
        return await self.call(op, sender, body, peer)

    async def call(self, op: str, sender: str, body: dict, peer: dict | None = None) -> dict:
        """Run an op as `sender` (already authenticated, or this node itself)."""
        own = sender == self.me()["id"]
        role = "desktop" if own else (peer or {}).get("role")
        match op:
            case "hello":
                return dict(node=public_node(self.me()), busy=self.busy(), peers=self.roster())
            case "run":
                return await self.run(sender, body)
            case "status":
                return await self.status(sender, body)
            case "stop":
                return await self.stop(body)
            case "confirm":
                return await self.confirm(sender, body)
            case "runner/start" if role == "phone" and peer.get("kind") == "iphone":
                if body:
                    raise LinkError(400, "runner/start takes no arguments")
                # A Link node ID is not a device UDID. Never guess which of
                # multiple paired iPhones owns the locally configured runner.
                if sum(p.get("kind") == "iphone" for p in self.phones().values()) != 1:
                    raise LinkError(409, "ambiguous iPhone")
                return dict(ok=await self.keeper.ensure())
            case "inbox" if role == "phone":
                return await self.inbox(sender, body)
            case "report" if role == "phone":
                return self.report(sender, body)
            case "unpair" if not own:
                self.forget(sender)
                return dict(ok=True)
        raise LinkError(404, "unknown operation")

    # ----------------------------------------------------------- pairing
    def pair(self, body: dict) -> dict:
        nonce, proof, node = body.get("nonce"), body.get("proof"), body.get("node")
        if body.get("v") != 1 or not isinstance(node, dict) or not codes.is_hex64(proof):
            raise LinkError(400, "invalid pairing request")
        if not isinstance(nonce, str) or len(nonce) != 32 or not all(c in "0123456789abcdef" for c in nonce):
            raise LinkError(400, "invalid pairing request")
        node_id, name, kind = node.get("id"), clean_name(node.get("name")), node.get("kind")
        if not codes.is_node_id(node_id) or not name or kind not in KINDS:
            raise LinkError(400, "invalid device")
        vault = self.home.vault
        failure = None
        with self.home.edit() as st:
            invite = st["invite"]
            code = vault.get("invite-code")
            if invite is None or code is None or invite.get("expires", 0) < self.wall():
                failure = LinkError(404, "no open invitation: choose Pair new device again")
            elif node_id == st["node"]["id"]:
                failure = LinkError(400, "a device cannot pair with itself")
            elif len(st["peers"]) >= MAX_PEERS and node_id not in st["peers"]:
                failure = LinkError(409, "too many paired devices")
            else:
                k = codes.key(code)
                pin = self.home.pin()
                if not codes.same(proof, codes.joiner_proof(k, pin, nonce)):
                    invite["attempts"] = invite.get("attempts", 0) + 1
                    if invite["attempts"] >= INVITE_ATTEMPTS:
                        st["invite"] = None
                        vault.delete("invite-code")
                        failure = LinkError(429, "too many wrong codes: the invitation is closed")
                    else:
                        failure = LinkError(401, "wrong pairing code")
                else:
                    token = codes.new_token()
                    st["pending"] = {
                        k2: v for k2, v in st["pending"].items() if v.get("expires", 0) > self.wall()
                    }
                    st["pending"][node_id] = dict(
                        name=name, kind=kind, token_hash=codes.token_hash(token), expires=self.wall() + PENDING_S
                    )
                    st["invite"] = None  # used once
                    vault.delete("invite-code")
                    me = dict(st["node"])
        if failure:
            raise failure
        return dict(node=public_node(me), token=token, confirm=codes.inviter_confirm(k, pin, nonce, token))

    def pair_finish(self, sender, token, body, ip) -> dict:
        endpoint, out_token = body.get("endpoint"), body.get("token")
        if endpoint is not None:
            if not isinstance(endpoint, dict):
                raise LinkError(400, "invalid endpoint")
            hosts, port, pin = endpoint.get("hosts"), endpoint.get("port"), endpoint.get("pin")
            if (
                not isinstance(hosts, list)
                or len(hosts) > 8
                or not all(valid_host(h) for h in hosts)
                or not isinstance(port, int)
                or not 0 < port < 65536
                or not codes.is_hex64(pin)
                or not codes.is_hex64(out_token)
            ):
                raise LinkError(400, "invalid endpoint")
        elif out_token is not None:
            raise LinkError(400, "a token needs an endpoint")
        with self.home.edit() as st:
            pending = st["pending"].get(sender) if codes.is_node_id(sender) else None
            ok = (
                pending is not None
                and pending.get("expires", 0) > self.wall()
                and codes.same(codes.token_hash(token), pending.get("token_hash", ""))
            )
            if ok:
                del st["pending"][sender]
                peer = dict(
                    name=pending["name"],
                    kind=pending["kind"],
                    token_hash=pending["token_hash"],
                    role="phone",
                    paired_at=int(self.wall()),
                )
                if endpoint is not None:
                    peer.update(role="desktop", hosts=list(dict.fromkeys([*hosts, ip])), port=port, pin=pin)
                    self.home.vault.set("out:" + sender, out_token)
                else:
                    self.home.forget_peer_secrets(sender)
                st["peers"][sender] = peer
        if not ok:
            raise LinkError(401, "pairing expired: pair again")
        return dict(ok=True)

    def forget(self, peer_id: str) -> None:
        with self.home.edit() as st:
            st["peers"].pop(peer_id, None)
            if st["default_target"] == peer_id:
                st["default_target"] = None
        self.home.forget_peer_secrets(peer_id)
        self.inboxes.pop(peer_id, None)
        for t in self.tasks.values():
            if t.state == "active" and peer_id in (t.target, t.origin):
                self._end(t, "stopped", "That device was removed.")

    # ------------------------------------------------------------- tasks
    def busy(self) -> bool:
        return any(t.state == "active" and t.target == self.me()["id"] for t in self.tasks.values())

    async def run(self, sender: str, body: dict) -> dict:
        task_id = _uuid(body.get("id"))
        text = _text(body.get("text"), MAX_TEXT, "text").strip()
        if not text:
            raise LinkError(400, "empty task")
        me = self.me()["id"]
        target = body.get("target") or me
        known = self.tasks.get(task_id)
        if known is not None:
            if known.origin != sender:
                raise LinkError(409, "task id in use")
            return dict(state=known.state)
        task = LinkTask(task_id, sender, target, text, polled=self.clock())
        if target == me:
            if self.busy():
                raise LinkError(409, f"{self.me()['name']} is busy with another task")
            try:
                task.local_id = await self.runner.run(text)
            except Offline:
                raise LinkError(409, f"Flick is not open on {self.me()['name']}") from None
            except ValueError as exc:
                raise LinkError(409, str(exc)[:200]) from None
        elif target in self.phones():
            if target == sender:
                raise LinkError(400, "a phone cannot send a task to itself through the link")
            name = self.phones()[target].get("name", "the phone")
            if not self.online(target):
                raise LinkError(409, f"{name} is offline: turn Flick on there")
            if any(t.state == "active" and t.target == target for t in self.tasks.values()):
                raise LinkError(409, f"{name} is busy with another task")
            origin = self.me() if sender == me else self.peer(sender) or {}
            self.inboxes[target].put("tasks", dict(id=task_id, text=text, origin=origin.get("name", "")))
            task.delivered = self.clock()
        else:
            raise LinkError(404, "unknown device")
        self.tasks[task_id] = task
        return dict(state="active")

    def _end(self, t: LinkTask, state: str, message: str = "") -> None:
        if t.state == "active":
            t.state = state
            t.confirm = None
            t.ended = self.clock()
            if message:
                t.message = message[:1000]

    async def _refresh(self, t: LinkTask) -> None:
        if t.state != "active" or t.local_id is None:
            return
        try:
            d = await self.runner.status(t.local_id)
        except (Offline, ValueError):
            self._end(t, "failed", f"Flick closed on {self.me()['name']}")
            return
        notes = [n for n in d.get("notes") or [] if isinstance(n, str)]
        t.notes = [n[:NOTE_CHARS] for n in notes if not n.startswith("instant:")][-MAX_NOTES:]
        state = d.get("state")
        if state == "active":
            try:
                asking = await self.runner.confirmations()
            except (Offline, ValueError):
                asking = []
            t.confirm = dict(id=asking[0]["confirm_id"], summary=asking[0]["summary"][:300]) if asking else None
        elif state in ("done", "stopped"):
            last = notes[-1] if notes else ""
            message = "" if last.startswith("instant:") else last
            self._end(t, state, message or ("Done" if state == "done" else ""))

    async def status(self, sender: str, body: dict) -> dict:
        t = self.tasks.get(_uuid(body.get("id")))
        if t is None or t.origin != sender:
            raise LinkError(404, "unknown task")
        t.polled = self.clock()
        await self._refresh(t)
        return t.view()

    async def _stop_task(self, t: LinkTask) -> None:
        if t.state != "active":
            return
        if t.local_id is not None:
            try:
                await self.runner.stop_task(t.local_id)
            except (Offline, ValueError):
                pass
            await self._refresh(t)
            self._end(t, "stopped")
        else:
            inbox = self.inboxes.get(t.target)
            if inbox:
                inbox.put("stops", t.id)
            self._end(t, "stopped")

    async def stop(self, body: dict) -> dict:
        if body.get("all") is True:
            for t in list(self.tasks.values()):
                await self._stop_task(t)
            for inbox in self.inboxes.values():
                inbox.put("stops", "*")
            try:
                await self.runner.stop_relays()
            except (Offline, ValueError):
                pass
            return dict(state="stopped")
        t = self.tasks.get(_uuid(body.get("id")))
        if t is None:
            raise LinkError(404, "unknown task")
        await self._stop_task(t)
        return dict(state=t.state)

    async def confirm(self, sender: str, body: dict) -> dict:
        t = self.tasks.get(_uuid(body.get("id")))
        cid = body.get("confirm_id")
        approved = body.get("approved")
        if t is None or t.origin != sender:
            raise LinkError(404, "unknown task")
        if not isinstance(cid, str) or not isinstance(approved, bool):
            raise LinkError(400, "invalid answer")
        if t.state != "active" or t.confirm is None or t.confirm["id"] != cid:
            return dict(ok=False)
        if t.local_id is not None:
            await self.runner.confirm(cid, approved)
        elif (inbox := self.inboxes.get(t.target)) is not None:
            inbox.put("confirms", dict(id=t.id, confirm_id=cid, approved=approved))
        t.confirm = None
        return dict(ok=True)

    # ------------------------------------------------------------ phones
    async def inbox(self, sender: str, body: dict) -> dict:
        wait = body.get("wait", INBOX_WAIT_S)
        if not isinstance(wait, (int, float)) or isinstance(wait, bool):
            raise LinkError(400, "invalid wait")
        inbox = self.inboxes.setdefault(sender, Inbox())
        inbox.polled = self.clock()
        batch = await inbox.take(max(0.0, min(float(wait), INBOX_WAIT_S)))
        inbox.polled = self.clock()
        return batch

    def report(self, sender: str, body: dict) -> dict:
        t = self.tasks.get(_uuid(body.get("id")))
        if t is None or t.target != sender:
            raise LinkError(404, "unknown task")
        state = body.get("state")
        if state not in ("active", "done", "stopped", "failed"):
            raise LinkError(400, "invalid state")
        notes = _notes(body.get("notes", []))
        confirm = _confirm(body.get("confirm"))
        message = _text(body.get("message", ""), 4000, "message")[:1000]
        t.reported = True
        if t.state != "active":
            return dict(ok=True)  # stopped here first: the phone's late report changes nothing
        t.notes = notes
        if state == "active":
            t.confirm = confirm
        else:
            self._end(t, state, message or ("Done" if state == "done" else ""))
        return dict(ok=True)

    # ------------------------------------------------------------ upkeep
    async def sweep(self) -> None:
        now = self.clock()
        for t in list(self.tasks.values()):
            if t.state == "active" and now - t.polled > ORIGIN_SILENT_S:
                await self._stop_task(t)
                t.message = "Stopped: the device that asked stopped checking on it."
            elif (
                t.state == "active"
                and t.delivered is not None
                and not t.reported
                and now - t.delivered > UNSTARTED_S
            ):
                self._end(t, "failed", "The phone did not start the task.")
            elif t.state == "active" and t.local_id is None and not self.online(t.target):
                self._end(t, "failed", "The phone went offline.")
            elif t.ended is not None and now - t.ended > KEEP_ENDED_S:
                del self.tasks[t.id]
