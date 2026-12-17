"""Calling other nodes: joining an invitation, and ops on a paired desktop."""

from __future__ import annotations

import asyncio
import time

from . import codes, mdns
from .state import KINDS, clean_name
from .wire import LinkError, probe_pin, request, valid_host


async def join(home, host: str, code: str, *, port: int, pin: str | None = None, serve: bool = True,
               hosts: list[str] | None = None) -> dict:
    """Pair this node with the desktop at host:port that shows `code`.

    `pin`, from a QR code, must match the certificate seen. A desktop joiner
    (`serve`) also gives the inviter its own endpoint and a token to call it
    back, so both desktops are paired at once. Returns the inviter's record."""
    if not valid_host(host):
        raise LinkError(400, "invalid address")
    k = codes.key(code)
    state = home.load()
    me = state["node"]
    nonce = codes.new_nonce()

    # The proof needs the pin seen, which only the handshake gives: connect
    # once without sending anything that matters to learn it, then send the
    # proof pinned to that certificate.
    seen = await probe_pin(host, port)
    if pin is not None and seen != pin:
        raise LinkError(495, "that address shows a different device than the QR code")
    body = dict(v=1, nonce=nonce, proof=codes.joiner_proof(k, seen, nonce), node=dict(me))
    _, answer = await request(host, port, "pair", body, pin=seen)
    node, token, confirm = answer.get("node"), answer.get("token"), answer.get("confirm")
    if (
        not isinstance(node, dict)
        or not codes.is_node_id(node.get("id"))
        or node.get("kind") not in KINDS
        or not codes.is_hex64(token)
        or not codes.same(confirm, codes.inviter_confirm(k, seen, nonce, token))
    ):
        raise LinkError(401, "the other device did not prove it shows this code")
    endpoint, back = None, None
    if serve:
        back = codes.new_token()
        own_hosts = [h for h in (hosts or mdns.local_addresses()) if valid_host(h)][:7]
        endpoint = dict(hosts=own_hosts, port=state["port"], pin=home.pin())
    await request(host, port, "pair/finish", dict(endpoint=endpoint, token=back), pin=seen, token=token,
                  node=me["id"])
    peer = dict(
        name=clean_name(node.get("name")) or "Flick",
        kind=node["kind"],
        role="desktop",
        hosts=[host],
        port=port,
        pin=seen,
        paired_at=int(time.time()),
        token_hash=codes.token_hash(back) if back else "",
    )
    home.vault.set("out:" + node["id"], token)
    with home.edit() as st:
        st["peers"][node["id"]] = peer
    return dict(id=node["id"], **peer)



class Desktop:
    """A paired desktop. Tries its known addresses, then ones found on the network."""

    def __init__(self, home, peer_id: str, peer: dict, *, me: str, found=None, last=None):
        self.home, self.id, self.peer, self.me = home, peer_id, peer, me
        self.found = found or (lambda _id: [])
        self.last = last  # address it last called from, if any
        self.name = peer.get("name", "")

    def hosts(self) -> list[str]:
        hosts = list(self.peer.get("hosts") or [])
        if self.last:
            hosts.append(self.last)
        hosts += self.found(self.id)
        return list(dict.fromkeys(h for h in hosts if valid_host(h)))

    async def call(self, op: str, body: dict, timeout: float = 8.0) -> dict:
        token = self.home.out_token(self.id)
        if token is None:
            raise LinkError(401, f"{self.name} is not paired with this device")
        error = None
        for host in self.hosts():
            try:
                _, answer = await request(host, self.peer["port"], op, body, pin=self.peer["pin"], token=token,
                                          node=self.me, timeout=timeout)
                return answer
            except (OSError, TimeoutError, asyncio.IncompleteReadError) as exc:
                error = exc  # not there: try the next address
            except LinkError as exc:
                if exc.status == 495:
                    error = exc  # someone else at this address now: try the next
                    continue
                raise
        if isinstance(error, LinkError):
            raise error
        raise LinkError(503, f"{self.name} is not reachable")


class Local:
    """This desktop's own link server, for tasks it sends to its own phones."""

    def __init__(self, server):
        self.server = server
        self.name = server.me()["name"]

    async def call(self, op: str, body: dict, timeout: float = 8.0) -> dict:
        return await self.server.call(op, self.server.me()["id"], body)
