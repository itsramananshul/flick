"""Flick Link (docs/link.md): pairing, tasks between nodes, phones' inbox, routing, Bonjour.

Every server here listens on 127.0.0.1 with a random port, and every secret
goes to a MemoryVault: nothing touches the Keychain, DPAPI or the network.
"""

from __future__ import annotations

import asyncio
import uuid

import pytest

from flick.link import codes, mdns
from flick.link.client import Desktop, Local, join
from flick.link.route import route, split, _phrases
from flick.link.runtime import new_notes
from flick.link.server import ORIGIN_SILENT_S, LinkServer, Offline
from flick.link.state import Home
from flick.link.vault import FileVault, MemoryVault
from flick.link.wire import LinkError, allowed_peer, request, serve, server_context


# ------------------------------------------------------------------ helpers
class FakeRunner:
    """Stands in for the brain's app session."""

    def __init__(self):
        self.tasks: dict[int, dict] = {}
        self.current = None
        self.asking: list[dict] = []
        self.answers: list[tuple] = []
        self.offline = False
        self.relays_stopped = 0

    def check(self):
        if self.offline:
            raise Offline

    async def run(self, text):
        self.check()
        if self.current is not None:
            raise ValueError("busy, stop the active task first")
        task_id = len(self.tasks) + 1
        self.tasks[task_id] = dict(task_id=task_id, title=text, state="active", notes=[])
        self.current = task_id
        return task_id

    async def status(self, task_id):
        self.check()
        return dict(self.tasks[task_id])

    def finish(self, task_id, state="done", note="Opened Chrome"):
        self.tasks[task_id]["state"] = state
        self.tasks[task_id]["notes"].append(note)
        self.current = None

    async def stop_task(self, task_id):
        if self.current == task_id:
            self.finish(task_id, "stopped", "Paused")

    async def stop_relays(self):
        self.relays_stopped += 1

    async def confirmations(self):
        return list(self.asking)

    async def confirm(self, cid, approved):
        self.answers.append((cid, approved))
        self.asking = [a for a in self.asking if a["confirm_id"] != cid]


class Clock:
    def __init__(self):
        self.t = 1000.0

    def __call__(self):
        return self.t


class Node:
    """A desktop node: its folder, vault, server and HTTPS listener."""

    def __init__(self, tmp_path, name, kind="mac"):
        self.home = Home(tmp_path / name, MemoryVault())
        with self.home.edit() as st:
            st["node"]["name"] = name
            st["enabled"] = True
        # Kind follows the OS running the test; pretend for the routing tests.
        state = self.home.read()
        state["node"]["kind"] = kind
        self.kind = kind
        self.runner = FakeRunner()
        self.clock = Clock()
        self.server = LinkServer(self.home, self.runner, clock=self.clock)
        self.https = None
        self.port = None

    @property
    def id(self):
        return self.home.load()["node"]["id"]

    async def start(self):
        cert, key, password, _ = self.home.identity()
        self.https = await serve(self.server.handle, "127.0.0.1", 0, server_context(cert, key, password))
        self.port = self.https.sockets[0].getsockname()[1]
        with self.home.edit() as st:
            st["port"] = self.port
        return self

    async def close(self):
        self.https.close()
        await self.https.wait_closed()

    def invite(self):
        from flick.link.__main__ import invite

        return invite(self.home)

    def desktop(self, peer_id):
        return Desktop(self.home, peer_id, self.home.load()["peers"][peer_id], me=self.id)


async def pair(a: Node, b: Node):
    """b joins a's invitation; both are desktops."""
    code = a.invite()["code"]
    return await join(b.home, "127.0.0.1", code, port=a.port, hosts=["127.0.0.1"])


async def phone(tmp_path, a: Node, name="Pixel", kind="android"):
    """A phone node: a Home whose node kind is a phone, joined without serving."""
    home = Home(tmp_path / name, MemoryVault())
    with home.edit() as st:
        st["node"]["name"] = name
    original = home._fill

    def fill(data):
        data = original(data)
        data["node"]["kind"] = kind
        return data

    home._fill = fill
    code = a.invite()["code"]
    await join(home, "127.0.0.1", code, port=a.port, serve=False)
    return home


def call_as(home: Home, peer_id: str):
    st = home.load()
    return Desktop(home, peer_id, st["peers"][peer_id], me=st["node"]["id"])


# -------------------------------------------------------------------- codes
def test_codes_have_80_bits_and_forgive_typing():
    code = codes.new_code()
    assert len(code) == 19 and code.count("-") == 3
    assert codes.normalize(code.lower().replace("-", " ")) == code.replace("-", "")
    assert codes.normalize("o0il-1111-1111-1111") == "0011111111111111"  # O, I, L read as 0, 1, 1
    for bad in ("", "ABCD", "ABCD-EFGH-JKMN-PQRU", "x" * 100):
        with pytest.raises(ValueError):
            codes.normalize(bad)


def test_proofs_bind_the_pin_nonce_and_token():
    k = codes.key("ABCD-EFGH-JKMN-PQRS")
    assert codes.joiner_proof(k, "a" * 64, "n" * 32) != codes.joiner_proof(k, "b" * 64, "n" * 32)
    assert codes.inviter_confirm(k, "a" * 64, "n" * 32, "t1") != codes.inviter_confirm(k, "a" * 64, "n" * 32, "t2")
    assert codes.joiner_proof(k, "a" * 64, "n" * 32) != codes.joiner_proof(codes.key("ABCD-EFGH-JKMN-PQRT"),
                                                                          "a" * 64, "n" * 32)


def test_pair_links_round_trip_and_refuse_other_links():
    url = codes.pair_url("192.168.1.20", 8767, "abcd-efgh-jkmn-pqrs", "f" * 64, "Sam's Mac")
    assert codes.parse_pair_url(url) == dict(host="192.168.1.20", port=8767, code="ABCDEFGHJKMNPQRS",
                                             pin="f" * 64, name="Sam's Mac")
    for bad in ("https://link/pair?h=x", "flick://link/pair?h=x&p=0&c=ABCDEFGHJKMNPQRS&f=" + "f" * 64,
                "flick://link/pair?h=x&p=1&c=ABCDEFGHJKMNPQRS&f=zz"):
        with pytest.raises(ValueError):
            codes.parse_pair_url(bad)


def test_only_private_tailscale_and_loopback_peers_are_served():
    for ip in ("127.0.0.1", "192.168.1.4", "10.1.2.3", "172.20.0.1", "100.101.102.103", "169.254.1.1",
               "::1", "fd7a:115c:a1e0::1", "fe80::1%en0", "::ffff:192.168.1.4"):
        assert allowed_peer(ip), ip
    for ip in ("8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:4860::1", "::ffff:8.8.8.8", "junk", ""):
        assert not allowed_peer(ip), ip


def test_file_vault_is_private(tmp_path):
    v = FileVault(tmp_path / "secrets")
    v.set("out:" + "a" * 32, "secret")
    assert v.get("out:" + "a" * 32) == "secret"
    path = next((tmp_path / "secrets").iterdir())
    import sys

    if sys.platform != "win32":
        assert path.stat().st_mode & 0o077 == 0
    v.delete("out:" + "a" * 32)
    assert v.get("out:" + "a" * 32) is None
    with pytest.raises(ValueError):
        v.set("../escape", "x")


def test_an_unused_link_writes_nothing(tmp_path):
    home = Home(tmp_path / "link", MemoryVault())
    server = LinkServer(home, FakeRunner())
    assert server.state()["enabled"] is False
    assert not (tmp_path / "link").exists()


# ------------------------------------------------------------------ pairing
def test_joining_turns_link_on_here_and_says_so(tmp_path, monkeypatch, capsys):
    import json

    from flick.link import __main__ as cli

    async def joined(home, host, code, *, port, pin=None):
        return dict(id="peer", name="Mac", hosts=[host], port=port)

    home = Home(tmp_path / "pc", MemoryVault())
    monkeypatch.setattr(cli, "Home", lambda: home)
    monkeypatch.setattr(cli, "join", joined)
    assert home.load()["enabled"] is False
    assert cli.main(["join", "192.168.1.5", "ABCD-EFGH"]) == 0
    assert home.load()["enabled"] is True
    assert "Link is on here now" in capsys.readouterr().out
    assert cli.main(["off"]) == 0
    assert cli.main(["--json", "join", "192.168.1.5", "ABCD-EFGH"]) == 0
    assert json.loads(capsys.readouterr().out.splitlines()[-1])["enabled"] is True


def test_two_desktops_pair_both_ways(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "Studio PC", "windows").start()
        try:
            record = await pair(a, b)
            assert record["id"] == a.id and record["pin"] == a.home.pin()
            pa, pb = a.home.load()["peers"], b.home.load()["peers"]
            assert set(pa) == {b.id} and set(pb) == {a.id}
            assert pa[b.id]["role"] == "desktop" and pa[b.id]["pin"] == b.home.pin()
            # Each direction has its own token; state.json only holds hashes.
            ab, ba = a.home.out_token(b.id), b.home.out_token(a.id)
            assert ab and ba and ab != ba
            assert ab not in a.home.path.read_text() and ba not in b.home.path.read_text()
            hello = await b.desktop(a.id).call("hello", {})
            assert hello["node"]["id"] == a.id
            hello = await a.desktop(b.id).call("hello", {})
            assert hello["node"]["id"] == b.id
            # The invitation was used: a second join with the same code fails.
            assert a.home.load()["invite"] is None
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


def test_wrong_codes_close_the_invitation_after_five_tries(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            code = a.invite()["code"]
            wrong = "0000-0000-0000-0000" if code != "0000-0000-0000-0000" else "1111-1111-1111-1111"
            for attempt in range(4):
                with pytest.raises(LinkError) as e:
                    await join(b.home, "127.0.0.1", wrong, port=a.port)
                assert e.value.status == 401
            with pytest.raises(LinkError) as e:
                await join(b.home, "127.0.0.1", wrong, port=a.port)
            assert e.value.status == 429
            with pytest.raises(LinkError) as e:  # even the right code now: closed
                await join(b.home, "127.0.0.1", code, port=a.port)
            assert e.value.status == 404
            assert a.home.load()["peers"] == {} and b.home.load()["peers"] == {}
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


def test_a_relayed_proof_for_another_certificate_is_refused(tmp_path):
    """A man in the middle shows its own certificate: the joiner's proof is
    bound to that pin, so the real inviter rejects it."""

    async def run():
        a = await Node(tmp_path, "Mac").start()
        try:
            code = a.invite()["code"]
            nonce = codes.new_nonce()
            body = dict(v=1, nonce=nonce, proof=codes.joiner_proof(codes.key(code), "e" * 64, nonce),
                        node=dict(id=codes.new_node_id(), name="Evil", kind="mac"))
            with pytest.raises(LinkError) as e:
                await request("127.0.0.1", a.port, "pair", body)
            assert e.value.status == 401
            assert a.home.load()["peers"] == {}
        finally:
            await a.close()

    asyncio.run(run())


def test_a_qr_pin_must_match_the_certificate(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            code = a.invite()["code"]
            with pytest.raises(LinkError) as e:
                await join(b.home, "127.0.0.1", code, port=a.port, pin="0" * 64)
            assert e.value.status == 495
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


def test_unknown_devices_and_wrong_tokens_get_401_and_revoke_works(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            await pair(a, b)
            pin = a.home.pin()
            with pytest.raises(LinkError) as e:
                await request("127.0.0.1", a.port, "hello", {}, pin=pin, token="f" * 64, node=b.id)
            assert e.value.status == 401
            with pytest.raises(LinkError) as e:
                await request("127.0.0.1", a.port, "hello", {}, pin=pin)
            assert e.value.status == 401
            # A changed certificate is refused before anything is sent.
            with pytest.raises(LinkError) as e:
                await request("127.0.0.1", a.port, "hello", {}, pin="1" * 64, token=b.home.out_token(a.id),
                              node=b.id)
            assert e.value.status == 495
            from flick.link.__main__ import remove

            out = await remove(b.home, a.id)
            assert out["told"] is True
            assert a.home.load()["peers"] == {} and b.home.load()["peers"] == {}
            assert a.home.out_token(b.id) is None and b.home.out_token(a.id) is None
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


# -------------------------------------------------------------------- tasks
def test_a_task_runs_on_the_other_desktop_with_progress_confirm_and_result(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            await pair(a, b)
            mac = b.desktop(a.id)
            task = str(uuid.uuid4())
            assert (await mac.call("run", dict(id=task, text="open Chrome")))["state"] == "active"
            local = a.runner.current
            assert a.runner.tasks[local]["title"] == "open Chrome"
            # A second task while busy is refused; the same id is idempotent.
            with pytest.raises(LinkError) as e:
                await mac.call("run", dict(id=str(uuid.uuid4()), text="open Safari"))
            assert e.value.status == 409
            assert (await mac.call("run", dict(id=task, text="open Chrome")))["state"] == "active"
            a.runner.tasks[local]["notes"].append("Opening Chrome")
            a.runner.asking = [dict(confirm_id="c1", summary="press return (send)")]
            st = await mac.call("status", dict(id=task))
            assert st["state"] == "active" and st["notes"] == ["Opening Chrome"]
            assert st["confirm"] == dict(id="c1", summary="press return (send)")
            assert (await mac.call("confirm", dict(id=task, confirm_id="c1", approved=True)))["ok"] is True
            assert a.runner.answers == [("c1", True)]
            a.runner.finish(local, "done", "Chrome is open")
            st = await mac.call("status", dict(id=task))
            assert st["state"] == "done" and st["message"] == "Chrome is open" and st["confirm"] is None
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


def test_only_the_origin_reads_or_answers_and_anyone_paired_can_stop(tmp_path):
    async def run():
        a = await Node(tmp_path, "Mac").start()
        b = await Node(tmp_path, "PC", "windows").start()
        c = await Node(tmp_path, "Linux", "linux").start()
        try:
            await pair(a, b)
            await pair(a, c)
            task = str(uuid.uuid4())
            await b.desktop(a.id).call("run", dict(id=task, text="open Chrome"))
            with pytest.raises(LinkError) as e:
                await c.desktop(a.id).call("status", dict(id=task))
            assert e.value.status == 404
            with pytest.raises(LinkError):
                await c.desktop(a.id).call("confirm", dict(id=task, confirm_id="x", approved=True))
            assert (await c.desktop(a.id).call("stop", dict(all=True)))["state"] == "stopped"
            st = await b.desktop(a.id).call("status", dict(id=task))
            assert st["state"] == "stopped"
            assert a.runner.relays_stopped == 1
        finally:
            for n in (a, b, c):
                await n.close()

    asyncio.run(run())


def test_offline_brain_and_silent_origins(tmp_path):
    async def run():
        a, b = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            await pair(a, b)
            a.runner.offline = True
            with pytest.raises(LinkError) as e:
                await b.desktop(a.id).call("run", dict(id=str(uuid.uuid4()), text="open Chrome"))
            assert e.value.status == 409 and "not open" in e.value.message
            a.runner.offline = False
            task = str(uuid.uuid4())
            await b.desktop(a.id).call("run", dict(id=task, text="open Chrome"))
            a.clock.t += ORIGIN_SILENT_S + 1
            await a.server.sweep()
            assert a.runner.tasks[1]["state"] == "stopped"
            st = await b.desktop(a.id).call("status", dict(id=task))
            assert st["state"] == "stopped" and "stopped checking" in st["message"]
        finally:
            await a.close()
            await b.close()

    asyncio.run(run())


def test_phone_tasks_go_through_the_inbox_both_ways(tmp_path):
    """Windows sends a task to the Pixel, which is paired with the Mac only;
    the Pixel sends one to the Mac. Stop from anywhere reaches the phone."""

    async def run():
        mac, pc = await Node(tmp_path, "Mac").start(), await Node(tmp_path, "PC", "windows").start()
        try:
            await pair(mac, pc)
            pixel = await phone(tmp_path, mac)
            pixel_id = pixel.load()["node"]["id"]
            assert mac.home.load()["peers"][pixel_id]["role"] == "phone"
            assert pixel.out_token(mac.id) and not mac.home.out_token(pixel_id)
            to_mac = call_as(pixel, mac.id)

            # Offline until the phone polls its inbox.
            with pytest.raises(LinkError) as e:
                await pc.desktop(mac.id).call("run", dict(id=str(uuid.uuid4()), text="x", target=pixel_id))
            assert e.value.status == 409 and "offline" in e.value.message
            poll = asyncio.create_task(to_mac.call("inbox", dict(wait=5), timeout=10))
            await asyncio.sleep(0.2)
            hello = await pc.desktop(mac.id).call("hello", {})
            assert hello["peers"] == [dict(id=pixel_id, name="Pixel", kind="android", online=True)]

            task = str(uuid.uuid4())
            await pc.desktop(mac.id).call("run", dict(id=task, text="open Maps", target=pixel_id))
            batch = await poll
            assert batch["tasks"] == [dict(id=task, text="open Maps", origin="PC")]
            await to_mac.call("report", dict(id=task, state="active", notes=["Opening Maps"],
                                             confirm=dict(id="k1", summary="tap Send")))
            st = await pc.desktop(mac.id).call("status", dict(id=task))
            assert st["notes"] == ["Opening Maps"] and st["confirm"]["id"] == "k1"
            await pc.desktop(mac.id).call("confirm", dict(id=task, confirm_id="k1", approved=False))
            batch = await to_mac.call("inbox", dict(wait=0))
            assert batch["confirms"] == [dict(id=task, confirm_id="k1", approved=False)]
            await to_mac.call("report", dict(id=task, state="done", notes=[], message="Maps is open"))
            st = await pc.desktop(mac.id).call("status", dict(id=task))
            assert st == dict(id=task, state="done", notes=[], confirm=None, message="Maps is open")

            # Only the phone a task went to reports on it; desktops cannot use the inbox.
            with pytest.raises(LinkError):
                await pc.desktop(mac.id).call("inbox", dict(wait=0))

            # The phone runs a task on the Mac.
            mine = str(uuid.uuid4())
            await to_mac.call("run", dict(id=mine, text="open Chrome"))
            assert mac.runner.tasks[1]["title"] == "open Chrome"

            # Stop from the PC (stop all) reaches the Mac's task and the phone.
            await pc.desktop(mac.id).call("stop", dict(all=True))
            assert (await to_mac.call("status", dict(id=mine)))["state"] == "stopped"
            batch = await to_mac.call("inbox", dict(wait=0))
            assert "*" in batch["stops"]
        finally:
            await mac.close()
            await pc.close()

    asyncio.run(run())


def test_a_desktop_sends_to_its_own_phone_without_the_network(tmp_path):
    async def run():
        mac = await Node(tmp_path, "Mac").start()
        try:
            pixel = await phone(tmp_path, mac, "iPhone", "iphone")
            pid = pixel.load()["node"]["id"]
            poll = asyncio.create_task(call_as(pixel, mac.id).call("inbox", dict(wait=5), timeout=10))
            await asyncio.sleep(0.2)
            local = Local(mac.server)
            task = str(uuid.uuid4())
            await local.call("run", dict(id=task, text="open Notes", target=pid))
            assert (await poll)["tasks"][0]["origin"] == "Mac"
            assert (await local.call("status", dict(id=task)))["state"] == "active"
        finally:
            await mac.close()

    asyncio.run(run())


# ------------------------------------------------------------------ routing
def _state(kind="mac"):
    me = dict(id="0" * 32, name="Sam's MacBook", kind=kind)
    peers = {
        "1" * 32: dict(name="Studio PC", kind="windows", role="desktop"),
        "2" * 32: dict(name="Pixel 9", kind="android", role="phone"),
        "3" * 32: dict(name="iPhone", kind="iphone", role="phone"),
    }
    return dict(node=me, peers=peers, default_target=None)


@pytest.mark.parametrize(
    "text, target, rest",
    [
        ("On my Mac, open Chrome", None, "open Chrome"),
        ("on windows open notepad", "1" * 32, "open notepad"),
        ("On Studio PC: open Notepad", "1" * 32, "open Notepad"),
        ("open Notepad on the PC.", "1" * 32, "open Notepad"),
        ("on the iPhone, open Notes and search for groceries", "3" * 32, "open Notes and search for groceries"),
        ("On my Android, open Maps", "2" * 32, "open Maps"),
        ("on my pixel 9 open maps", "2" * 32, "open maps"),
        ("open YouTube on my phone", "3" * 32, "open YouTube"),  # the phone seen most recently
    ],
)
def test_device_phrases_pick_the_node(text, target, rest):
    r = route(text, _state(), seen={"3" * 32: 50, "2" * 32: 10})
    assert r.error is None and r.text == rest
    assert (r.target.id if r.target else None) == target


@pytest.mark.parametrize("text", ["open Chrome", "turn on the pc", "switch on the mac", "open the phone app",
                                  "search for iphone cases on amazon", "what's on my calendar"])
def test_plain_requests_stay_here(text):
    r = route(text, _state())
    assert r.local and r.text == text


def test_my_phone_on_a_phone_means_this_phone_and_unpaired_kinds_are_said():
    st = _state("android")
    st["node"]["name"] = "Pixel 9"
    st["peers"] = {"0" * 32: dict(name="Mac", kind="mac", role="desktop")}
    assert route("on my phone, open Maps", st).local
    r = route("on Windows, open Notepad", st)
    assert r.error == "No Windows PC is paired with this device." and r.text == "open Notepad"


def test_default_target_and_phones_of_other_desktops():
    st = _state()
    st["default_target"] = "1" * 32
    r = route("open Notepad", st)
    assert r.target.id == "1" * 32 and r.target.via == "1" * 32 and r.text == "open Notepad"
    assert route("on my Mac, open Chrome", st).local
    st = _state("windows")
    st["peers"] = {"1" * 32: dict(name="Mac", kind="mac", role="desktop")}
    phones = {"3" * 32: dict(name="iPhone", kind="iphone", via="1" * 32)}
    r = route("on the iPhone open Notes", st, phones)
    assert r.target.id == "3" * 32 and r.target.via == "1" * 32
    phone_of_mine = _state()
    r = route("on the iPhone open Notes", phone_of_mine)
    assert r.target.via is None  # this desktop's own inbox


def test_split_prefers_longer_names():
    st = _state()
    st["peers"]["4" * 32] = dict(name="Mac mini", kind="mac", role="desktop")
    assert split("on the mac mini, open Xcode", _phrases(st, {}))[0] == "id:" + "4" * 32


def test_new_notes_follows_a_sliding_window():
    assert new_notes([], ["a"]) == ["a"]
    assert new_notes(["a"], ["a", "b"]) == ["b"]
    assert new_notes(["a", "b"], ["a", "b"]) == []
    assert new_notes(["a", "b", "c"], ["b", "c", "d"]) == ["d"]
    assert new_notes(["x"], ["y"]) == ["y"]


# ------------------------------------------------------------------ bonjour
def test_bonjour_answers_only_for_flick_and_round_trips():
    node = dict(id="a" * 32, name="Sam's MacBook", kind="mac")
    advert = mdns.Advert(node, 8767, ["192.168.1.20", "100.101.1.2"])
    assert advert.answer(mdns.build_query("_airplay._tcp.local")) is None
    reply = advert.answer(mdns.build_query())
    msg = mdns.parse(reply)
    assert msg["response"]
    assert mdns.found(msg["records"]) == [
        dict(id="a" * 32, name="Sam's MacBook", kind="mac", hosts=["192.168.1.20", "100.101.1.2"], port=8767)
    ]
    # Responses never get answered (no loops); goodbye carries TTL 0.
    assert advert.answer(reply) is None
    assert all(ttl == 0 for _, _, ttl, _ in mdns.parse(advert.packet(ttl=0))["records"])
    meta = mdns.parse(advert.answer(mdns.build_query(mdns.META)))
    assert ("_services._dns-sd._udp.local", mdns.PTR, 4500, mdns.SERVICE) in meta["records"]


def test_bonjour_ignores_public_addresses_and_bad_records():
    node = dict(id="b" * 32, name="PC", kind="windows")
    advert = mdns.Advert(node, 8767, ["8.8.8.8"])
    msg = mdns.parse(advert.packet())
    assert mdns.found(msg["records"])[0]["hosts"] == []
    with pytest.raises(ValueError):
        mdns.parse(b"\x00" * 5)
    looped = b"\x00\x00\x84\x00\x00\x00\x00\x01\x00\x00\x00\x00" + b"\xc0\x0c" + b"\x00" * 10
    with pytest.raises((ValueError, Exception)):
        mdns.parse(looped)


def test_bonjour_responder_and_browser_over_loopback(monkeypatch):
    """A responder and a browser on a private port, unicast over loopback."""

    async def run():
        node = dict(id="c" * 32, name="Mac", kind="mac")
        advert = mdns.Advert(node, 8767, ["192.168.1.20"])
        loop = asyncio.get_running_loop()
        import socket

        sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
        sock.setblocking(False)
        responder = mdns.Responder(advert, port=port, group="127.0.0.1")
        transport, responder.proto = await loop.create_datagram_endpoint(
            lambda: mdns._Protocol(responder._packet), sock=sock
        )
        try:
            nodes = await mdns.browse(0.6, port=port, group="127.0.0.1")
        finally:
            transport.close()
        assert [n["id"] for n in nodes] == ["c" * 32]

    asyncio.run(run())
