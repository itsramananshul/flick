"""Bonjour (mDNS / DNS-SD) for Link on the local network: _flick-link._tcp.

A desktop with Link on answers queries for its service and announces it; any
node can browse for the others. Records:

  PTR  _flick-link._tcp.local        -> <instance>._flick-link._tcp.local
  SRV  <instance>._flick-link._tcp   -> flick-<id8>.local:<port>
  TXT  <instance>._flick-link._tcp   -> v=1 id=<node id> k=<kind> n=<name> p=<port>
  A    flick-<id8>.local             -> this node's private IPv4 addresses

A separate host name keeps clear of the records macOS and Windows keep for
the computer itself. Anyone on the network can advertise anything, so a
discovered address is only a hint: pairing still needs the code, and a paired
node is still checked against its pinned certificate.
"""

from __future__ import annotations

import asyncio
import socket
import struct
import time

from .wire import allowed_peer

SERVICE = "_flick-link._tcp.local"
META = "_services._dns-sd._udp.local"
GROUP = "224.0.0.251"
PORT = 5353
A, PTR, TXT, SRV, ANY = 1, 12, 16, 33, 255
IN = 1
FLUSH = 0x8000


# ------------------------------------------------------------------ codec
def _name(name: str) -> bytes:
    out = b""
    for label in name.rstrip(".").split("."):
        raw = label.encode()[:63]
        out += bytes([len(raw)]) + raw
    return out + b"\x00"


def _read_name(data: bytes, pos: int) -> tuple[str, int]:
    labels, end, jumps = [], None, 0
    while True:
        if pos >= len(data):
            raise ValueError("truncated name")
        n = data[pos]
        if n & 0xC0 == 0xC0:
            if pos + 1 >= len(data) or jumps > 16:
                raise ValueError("bad pointer")
            if end is None:
                end = pos + 2
            pos = ((n & 0x3F) << 8) | data[pos + 1]
            jumps += 1
            continue
        pos += 1
        if n == 0:
            break
        labels.append(data[pos : pos + n].decode("utf-8", "replace"))
        pos += n
    return ".".join(labels), end if end is not None else pos


def _record(name: str, rtype: int, ttl: int, rdata: bytes, flush=False) -> bytes:
    cls = IN | (FLUSH if flush else 0)
    return _name(name) + struct.pack("!HHIH", rtype, cls, ttl, len(rdata)) + rdata


def build_query(name=SERVICE, rtype=PTR) -> bytes:
    return struct.pack("!HHHHHH", 0, 0, 1, 0, 0, 0) + _name(name) + struct.pack("!HH", rtype, IN)


def parse(data: bytes) -> dict:
    """{'response': bool, 'questions': [(name, type)], 'records': [(name, type, ttl, value)]}"""
    if len(data) < 12:
        raise ValueError("short packet")
    _, flags, qd, an, ns, ar = struct.unpack("!HHHHHH", data[:12])
    pos, questions, records = 12, [], []
    for _ in range(qd):
        name, pos = _read_name(data, pos)
        rtype, _cls = struct.unpack("!HH", data[pos : pos + 4])
        pos += 4
        questions.append((name.lower(), rtype))
    for _ in range(an + ns + ar):
        name, pos = _read_name(data, pos)
        rtype, _cls, ttl, length = struct.unpack("!HHIH", data[pos : pos + 10])
        pos += 10
        rdata = data[pos : pos + length]
        if len(rdata) != length:
            raise ValueError("truncated record")
        if rtype == PTR:
            value = _read_name(data, pos)[0]
        elif rtype == SRV:
            _prio, _weight, port = struct.unpack("!HHH", rdata[:6])
            value = (port, _read_name(data, pos + 6)[0])
        elif rtype == TXT:
            value, i = {}, 0
            while i < len(rdata):
                n = rdata[i]
                item = rdata[i + 1 : i + 1 + n].decode("utf-8", "replace")
                i += 1 + n
                if "=" in item:
                    k, v = item.split("=", 1)
                    value[k.lower()] = v
        elif rtype == A and length == 4:
            value = socket.inet_ntoa(rdata)
        else:
            value = None
        pos += length
        records.append((name.lower(), rtype, ttl, value))
    return dict(response=bool(flags & 0x8000), questions=questions, records=records)


def _txt(items: dict) -> bytes:
    out = b""
    for k, v in items.items():
        raw = f"{k}={v}".encode()[:255]
        out += bytes([len(raw)]) + raw
    return out


def _instance_label(name: str, node_id: str) -> str:
    clean = "".join(c for c in name if c.isprintable() and c != ".")[:40].strip() or "Flick"
    return f"{clean} {node_id[:4]}"


class Advert:
    """This node's records, and the answer to a query."""

    def __init__(self, node: dict, port: int, addresses: list[str]):
        self.node, self.port, self.addresses = node, port, addresses
        self.instance = f"{_instance_label(node['name'], node['id'])}.{SERVICE}"
        self.host = f"flick-{node['id'][:8]}.local"

    def records(self, ttl=None) -> list[bytes]:
        long, short = (4500, 120) if ttl is None else (ttl, ttl)
        txt = _txt(dict(v=1, id=self.node["id"], k=self.node["kind"], n=self.node["name"][:40], p=self.port))
        srv = struct.pack("!HHH", 0, 0, self.port) + _name(self.host)
        out = [
            _record(SERVICE, PTR, long, _name(self.instance)),
            _record(self.instance, SRV, short, srv, flush=True),
            _record(self.instance, TXT, long, txt, flush=True),
        ]
        out += [_record(self.host, A, short, socket.inet_aton(ip), flush=True) for ip in self.addresses]
        return out

    def packet(self, ttl=None, meta=False) -> bytes:
        recs = self.records(ttl)
        if meta:
            recs.append(_record(META, PTR, 4500 if ttl is None else ttl, _name(SERVICE)))
        return struct.pack("!HHHHHH", 0, 0x8400, 0, len(recs), 0, 0) + b"".join(recs)

    def answer(self, query: bytes) -> bytes | None:
        """The response to `query`, or None when it does not ask about us."""
        try:
            msg = parse(query)
        except (ValueError, struct.error):
            return None
        if msg["response"]:
            return None
        ours = {SERVICE, self.instance.lower(), self.host.lower()}
        asked = False
        meta = False
        for name, rtype in msg["questions"]:
            if name == META and rtype in (PTR, ANY):
                meta = asked = True
            elif name in ours:
                asked = True
        if not asked:
            return None
        # Known-answer suppression is optional (RFC 6762 §7.1): always answer.
        return self.packet(meta=meta)


def found(records: list) -> list[dict]:
    """Nodes described by a set of records: [{id, name, kind, host, port}]."""
    ptrs = {v for n, t, _, v in records if t == PTR and n == SERVICE}
    srv = {n: v for n, t, _, v in records if t == SRV}
    txt = {n: v for n, t, _, v in records if t == TXT}
    addr: dict[str, list[str]] = {}
    for n, t, _, v in records:
        if t == A and v:
            addr.setdefault(n, []).append(v)
    out = []
    for inst in ptrs | set(srv):
        if not inst.endswith("." + SERVICE) or inst not in srv or inst not in txt:
            continue
        port, target = srv[inst]
        meta = txt[inst]
        node_id = meta.get("id", "")
        if len(node_id) != 32 or meta.get("v") != "1":
            continue
        hosts = [ip for ip in addr.get(target.lower(), []) if allowed_peer(ip)]
        out.append(
            dict(id=node_id, name=meta.get("n", "")[:40], kind=meta.get("k", "")[:10], hosts=hosts, port=port)
        )
    return out


# --------------------------------------------------------------- sockets
def _socket(port=PORT, group=GROUP, interfaces=()) -> socket.socket:
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if hasattr(socket, "SO_REUSEPORT"):
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    sock.bind(("", port))
    for ip in ("0.0.0.0", *interfaces):
        try:
            mreq = struct.pack("4s4s", socket.inet_aton(group), socket.inet_aton(ip))
            sock.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, mreq)
        except OSError:
            pass  # already joined on that interface, or it has no multicast
    sock.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 255)
    sock.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_LOOP, 1)
    sock.setblocking(False)
    return sock


class _Protocol(asyncio.DatagramProtocol):
    def __init__(self, on_packet):
        self.on_packet = on_packet
        self.transport = None

    def connection_made(self, transport):
        self.transport = transport

    def datagram_received(self, data, addr):
        if allowed_peer(addr[0]):
            self.on_packet(data, addr)


class Responder:
    """Answers for this node and announces it; `close()` says goodbye."""

    def __init__(self, advert: Advert, *, port=PORT, group=GROUP):
        self.advert, self.port, self.group = advert, port, group
        self.proto = None

    async def start(self):
        loop = asyncio.get_running_loop()
        sock = _socket(self.port, self.group, self.advert.addresses)
        _, self.proto = await loop.create_datagram_endpoint(lambda: _Protocol(self._packet), sock=sock)
        for delay in (0, 1):
            await asyncio.sleep(delay)
            self._send(self.advert.packet(), (self.group, self.port))
        return self

    def _packet(self, data, addr):
        reply = self.advert.answer(data)
        if reply is None:
            return
        # A legacy (one-shot) querier asks from another port and gets a unicast answer.
        to = (self.group, self.port) if addr[1] == self.port else addr
        self._send(reply, to)

    def _send(self, data, to):
        if self.proto and self.proto.transport:
            try:
                self.proto.transport.sendto(data, to)
            except OSError:
                pass  # no route on this network now; the next query retries

    def close(self):
        if self.proto and self.proto.transport:
            self._send(self.advert.packet(ttl=0), (self.group, self.port))
            self.proto.transport.close()
        self.proto = None


async def browse(seconds=1.5, *, port=PORT, group=GROUP) -> list[dict]:
    """Flick desktops answering on this network now: [{id, name, kind, hosts, port}]."""
    loop = asyncio.get_running_loop()
    records: list = []

    def collect(data, addr):
        try:
            msg = parse(data)
        except (ValueError, struct.error):
            return
        if msg["response"]:
            records.extend(msg["records"])

    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM, socket.IPPROTO_UDP)
    sock.bind(("", 0))  # one-shot querier: answers come back unicast to this port
    sock.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 255)
    sock.setblocking(False)
    transport, _ = await loop.create_datagram_endpoint(lambda: _Protocol(collect), sock=sock)
    try:
        deadline = time.monotonic() + seconds
        for _ in range(2):
            try:
                transport.sendto(build_query(), (group, port))
            except OSError:
                break
            await asyncio.sleep(min(0.5, max(0.0, deadline - time.monotonic())))
        await asyncio.sleep(max(0.0, deadline - time.monotonic()))
    finally:
        transport.close()
    nodes: dict[str, dict] = {}
    for n in found(records):
        known = nodes.setdefault(n["id"], n)
        if known is not n:
            known["hosts"] = list(dict.fromkeys(known["hosts"] + n["hosts"]))
    return list(nodes.values())


def local_addresses() -> list[str]:
    """This computer's private IPv4 addresses (Wi-Fi/LAN first, Tailscale last).
    UDP connect() only picks a route; nothing is sent."""
    seen: list[str] = []
    for probe in ("192.168.255.255", "10.255.255.255", "172.31.255.255", "8.8.8.8", "100.100.100.100"):
        s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            s.connect((probe, 9))
            ip = s.getsockname()[0]
        except OSError:
            continue
        finally:
            s.close()
        if ip not in seen and not ip.startswith("127.") and allowed_peer(ip):
            seen.append(ip)
    seen.sort(key=lambda ip: ip.startswith("100."))  # Tailscale's 100.64/10 last
    return seen
