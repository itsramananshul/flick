"""`python -m flick.link`: Link settings for the Mac and Windows apps (and people).

  status                         this node, paired devices, default target
  on | off                       turn Link on or off (the running brain follows)
  invite                         open an invitation: code, addresses, QR link
  cancel                         close the open invitation
  join HOST CODE [--port N]      pair with the desktop at HOST that shows CODE, and
                                 turn Link on here
  join-link URL                  the same from a flick://link/pair link
  nearby                         Flick desktops on this network (Bonjour)
  remove ID                      forget a paired device (and tell it)
  default ID|local               where requests go when they name no device
  rename NAME                    this device's name
  send ID TEXT                   run TEXT on a paired desktop and wait (testing)

Add --json for machine-readable output. Errors exit with status 1 and one
line on stderr (or {"error": ...} with --json). Nothing printed holds a token.
"""

from __future__ import annotations

import argparse
import asyncio
import json
import sys
import time
import uuid

from . import codes, mdns
from .client import Desktop, join
from .state import Home, clean_name, public_peer
from .wire import LinkError

INVITE_S = 600


def status(home: Home) -> dict:
    st = home.load()
    invite = st["invite"]
    if invite and invite.get("expires", 0) < time.time():
        invite = None
    presence = {}
    try:
        presence = json.loads((home.folder / "presence.json").read_text())
    except (OSError, ValueError):
        pass
    peers = []
    for k, v in st["peers"].items():
        p = public_peer(k, v)
        p["last_seen"] = presence.get(k)
        peers.append(p)
    return dict(
        node=st["node"],
        enabled=st["enabled"],
        port=st["port"],
        addresses=mdns.local_addresses(),
        default_target=st["default_target"],
        peers=peers,
        invite=dict(expires=invite["expires"]) if invite else None,
    )


def invite(home: Home) -> dict:
    code = codes.new_code()
    pin = home.pin()
    addresses = mdns.local_addresses()
    with home.edit() as st:
        st["enabled"] = True
        st["invite"] = dict(expires=time.time() + INVITE_S, attempts=0)
        node, port = st["node"], st["port"]
    home.vault.set("invite-code", codes.normalize(code))
    host = addresses[0] if addresses else ""
    return dict(
        code=code,
        port=port,
        addresses=addresses,
        pin=pin,
        name=node["name"],
        expires=int(time.time() + INVITE_S),
        link=codes.pair_url(host, port, code, pin, node["name"]) if host else None,
    )


def cancel(home: Home) -> dict:
    with home.edit() as st:
        st["invite"] = None
    home.vault.delete("invite-code")
    return dict(ok=True)


def set_enabled(home: Home, on: bool) -> dict:
    with home.edit() as st:
        st["enabled"] = on
        if not on:
            st["invite"] = None
    if not on:
        home.vault.delete("invite-code")
    return dict(enabled=on)


async def remove(home: Home, peer_id: str) -> dict:
    st = home.load()
    peer = st["peers"].get(peer_id)
    if peer is None:
        raise LinkError(404, "no paired device with that id")
    told = False
    if peer.get("role") == "desktop" and home.out_token(peer_id):
        try:
            await Desktop(home, peer_id, peer, me=st["node"]["id"]).call("unpair", {}, timeout=4)
            told = True
        except (LinkError, OSError, TimeoutError):
            pass
    with home.edit() as st:
        st["peers"].pop(peer_id, None)
        if st["default_target"] == peer_id:
            st["default_target"] = None
    home.forget_peer_secrets(peer_id)
    return dict(ok=True, told=told)


def set_default(home: Home, target: str) -> dict:
    with home.edit() as st:
        if target in ("local", "", "none"):
            st["default_target"] = None
        elif target in st["peers"]:
            st["default_target"] = target
        else:
            raise LinkError(404, "no paired device with that id")
        return dict(default_target=st["default_target"])


def rename(home: Home, name: str) -> dict:
    name = clean_name(name)
    if not name:
        raise LinkError(400, "enter a name")
    with home.edit() as st:
        st["node"]["name"] = name
    return dict(name=name)


async def send(home: Home, peer_id: str, text: str) -> dict:
    st = home.load()
    peer = st["peers"].get(peer_id)
    if peer is None or peer.get("role") != "desktop":
        raise LinkError(404, "no paired desktop with that id")
    d = Desktop(home, peer_id, peer, me=st["node"]["id"])
    task_id = str(uuid.uuid4())
    await d.call("run", dict(id=task_id, text=text))
    try:
        while True:
            await asyncio.sleep(0.7)
            s = await d.call("status", dict(id=task_id))
            if s["state"] != "active":
                return s
    except (asyncio.CancelledError, KeyboardInterrupt):
        await d.call("stop", dict(id=task_id), timeout=3)
        raise


def main(argv=None) -> int:
    p = argparse.ArgumentParser(prog="python -m flick.link", description="Flick Link settings")
    p.add_argument("--json", action="store_true")
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("status")
    sub.add_parser("on")
    sub.add_parser("off")
    sub.add_parser("invite")
    sub.add_parser("cancel")
    j = sub.add_parser("join")
    j.add_argument("host")
    j.add_argument("code")
    j.add_argument("--port", type=int, default=None)
    j.add_argument("--pin", default=None)
    jl = sub.add_parser("join-link")
    jl.add_argument("url")
    sub.add_parser("nearby")
    r = sub.add_parser("remove")
    r.add_argument("id")
    d = sub.add_parser("default")
    d.add_argument("id")
    n = sub.add_parser("rename")
    n.add_argument("name")
    s = sub.add_parser("send")
    s.add_argument("id")
    s.add_argument("text")
    args = p.parse_args(argv)
    home = Home()
    try:
        match args.cmd:
            case "status":
                out = status(home)
            case "on" | "off":
                out = set_enabled(home, args.cmd == "on")
            case "invite":
                out = invite(home)
            case "cancel":
                out = cancel(home)
            case "join":
                port = args.port or home.load()["port"]
                out = asyncio.run(join(home, args.host.strip(), args.code, port=port, pin=args.pin))
                out |= set_enabled(home, True)
            case "join-link":
                info = codes.parse_pair_url(args.url)
                out = asyncio.run(join(home, info["host"], info["code"], port=info["port"], pin=info["pin"]))
                out |= set_enabled(home, True)
            case "nearby":
                me = home.load()["node"]["id"]
                out = dict(nodes=[n for n in asyncio.run(mdns.browse()) if n["id"] != me])
            case "remove":
                out = asyncio.run(remove(home, args.id))
            case "default":
                out = set_default(home, args.id)
            case "rename":
                out = rename(home, args.name)
            case "send":
                out = asyncio.run(send(home, args.id, args.text))
    except (LinkError, ValueError, OSError, TimeoutError) as exc:
        message = exc.message if isinstance(exc, LinkError) else (str(exc) or type(exc).__name__)
        if isinstance(exc, (OSError, TimeoutError)) and not isinstance(exc, LinkError):
            message = "Could not reach that device. Check the address and that Link is on there."
        if args.json:
            print(json.dumps(dict(error=message)))
        else:
            print(message, file=sys.stderr)
        return 1
    if args.json:
        print(json.dumps(out))
    else:
        _print(args.cmd, out)
    return 0


def _print(cmd, out):
    if cmd == "invite":
        print(f"Pairing code: {out['code']}  (valid 10 minutes, used once)")
        print(f"Address: {', '.join(out['addresses']) or 'none found'}  port {out['port']}")
        if out["link"]:
            print(f"Link: {out['link']}")
    elif cmd == "status":
        print(f"{out['node']['name']} ({out['node']['kind']}), Link {'on' if out['enabled'] else 'off'}")
        print(f"Addresses: {', '.join(out['addresses']) or 'none'}  port {out['port']}")
        for peer in out["peers"]:
            mark = " (default)" if peer["id"] == out["default_target"] else ""
            print(f"  {peer['id']}  {peer['name']}  {peer['kind']}{mark}")
    else:
        print(json.dumps(out, indent=1))
        if cmd in ("join", "join-link"):
            print("Link is on here now: your paired devices can reach this computer while Flick runs.")


if __name__ == "__main__":
    sys.exit(main())
