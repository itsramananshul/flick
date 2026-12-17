"""HTTPS for Link: one JSON request per connection, pinned certificates.

The server drops any peer outside loopback, private, Tailscale (100.64/10),
link-local and unique-local IPv6 addresses before the TLS handshake. The
client checks the server certificate's SHA-256 against the stored pin before
it sends a byte of the request.
"""

from __future__ import annotations

import asyncio
import hashlib
import ipaddress
import json
import ssl

MAX_BODY = 64 << 10
MAX_HEAD = 8 << 10
ALLOWED = [
    ipaddress.ip_network(n)
    for n in (
        "127.0.0.0/8",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "100.64.0.0/10",
        "169.254.0.0/16",
        "::1/128",
        "fc00::/7",
        "fe80::/10",
    )
]
REASONS = {
    200: "OK",
    400: "Bad Request",
    401: "Unauthorized",
    403: "Forbidden",
    404: "Not Found",
    409: "Conflict",
    429: "Too Many Requests",
    500: "Internal Server Error",
}


class LinkError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status
        self.message = message


def allowed_peer(ip: str) -> bool:
    try:
        address = ipaddress.ip_address(ip.split("%", 1)[0])
    except ValueError:
        return False
    if isinstance(address, ipaddress.IPv6Address) and address.ipv4_mapped:
        address = address.ipv4_mapped
    return any(address.version == n.version and address in n for n in ALLOWED)


def server_context(cert, key, password) -> ssl.SSLContext:
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.load_cert_chain(cert, key, password=password)
    return ctx


def client_context() -> ssl.SSLContext:
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE  # the pin below is the check
    return ctx


async def _read_head(reader) -> tuple[str, dict]:
    head = await reader.readuntil(b"\r\n\r\n")
    if len(head) > MAX_HEAD:
        raise LinkError(400, "headers too large")
    lines = head.decode("latin-1").split("\r\n")
    headers = {}
    for line in lines[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    return lines[0], headers


async def _read_body(reader, headers) -> bytes:
    try:
        length = int(headers.get("content-length", "0"))
    except ValueError:
        raise LinkError(400, "bad length") from None
    if not 0 <= length <= MAX_BODY:
        raise LinkError(400, "body too large")
    return await reader.readexactly(length) if length else b""


def _response(status: int, payload: dict) -> bytes:
    body = json.dumps(payload).encode()
    head = (
        f"HTTP/1.1 {status} {REASONS.get(status, 'Error')}\r\n"
        "Content-Type: application/json\r\n"
        f"Content-Length: {len(body)}\r\n"
        "Cache-Control: no-store\r\n"
        "Connection: close\r\n\r\n"
    )
    return head.encode() + body


async def serve(handler, host, port, ctx, *, allow=allowed_peer):
    """Start the server. `handler(op, headers, body: dict, ip) -> dict` may raise LinkError."""

    async def connection(reader, writer):
        try:
            peer = writer.get_extra_info("peername")
            ip = peer[0] if peer else ""
            if not allow(ip):
                return  # closed before the handshake: no certificate, no answer
            try:
                async with asyncio.timeout(10):
                    await writer.start_tls(ctx)
                    request_line, headers = await _read_head(reader)
                    raw = await _read_body(reader, headers)
            except (TimeoutError, ssl.SSLError, asyncio.IncompleteReadError, asyncio.LimitOverrunError, OSError):
                return
            try:
                parts = request_line.split(" ")
                if len(parts) != 3 or parts[0] != "POST" or not parts[1].startswith("/v1/link/"):
                    raise LinkError(404, "not found")
                op = parts[1][len("/v1/link/") :]
                try:
                    body = json.loads(raw or b"{}")
                except ValueError:
                    raise LinkError(400, "invalid JSON") from None
                if not isinstance(body, dict):
                    raise LinkError(400, "invalid JSON")
                status, payload = 200, await handler(op, headers, body, ip)
            except LinkError as exc:
                status, payload = exc.status, {"error": exc.message}
            except Exception:
                status, payload = 500, {"error": "link request failed"}
            writer.write(_response(status, payload))
            await writer.drain()
        except (OSError, ssl.SSLError):
            pass
        finally:
            writer.close()
            try:
                await writer.wait_closed()
            except (OSError, ssl.SSLError):
                pass

    return await asyncio.start_server(connection, host, port, limit=MAX_HEAD * 2)


async def request(host, port, op, body, *, pin=None, token=None, node=None, timeout=8.0):
    """POST /v1/link/<op> to one address. Returns (pin seen, answer).

    With a pin, a different certificate fails before anything is sent. Without
    one (first contact while pairing) the caller must check the returned pin."""
    payload = json.dumps(body).encode()
    async with asyncio.timeout(timeout):
        reader, writer = await asyncio.open_connection(
            host, port, ssl=client_context(), server_hostname=None if _is_ip(host) else host, limit=MAX_BODY * 2
        )
        try:
            der = writer.get_extra_info("ssl_object").getpeercert(binary_form=True)
            seen = hashlib.sha256(der).hexdigest()
            if pin is not None and seen != pin:
                raise LinkError(495, "certificate does not match the paired device")
            head = [
                f"POST /v1/link/{op} HTTP/1.1",
                f"Host: {host}",
                "Content-Type: application/json",
                f"Content-Length: {len(payload)}",
                "Connection: close",
            ]
            if token:
                head.append(f"Authorization: Bearer {token}")
            if node:
                head.append(f"X-Flick-Node: {node}")
            writer.write(("\r\n".join(head) + "\r\n\r\n").encode() + payload)
            await writer.drain()
            status_line, headers = await _read_head(reader)
            raw = await _read_body(reader, headers)
        finally:
            writer.close()
            try:
                await writer.wait_closed()
            except (OSError, ssl.SSLError):
                pass
    try:
        status = int(status_line.split(" ")[1])
        answer = json.loads(raw or b"{}")
    except (IndexError, ValueError):
        raise LinkError(502, "invalid answer") from None
    if status != 200:
        message = answer.get("error") if isinstance(answer, dict) else None
        raise LinkError(status, message if isinstance(message, str) else "request refused")
    if not isinstance(answer, dict):
        raise LinkError(502, "invalid answer")
    return seen, answer


async def probe_pin(host, port, *, timeout=6.0) -> str:
    """The pin of whatever answers TLS at host:port. Sends no request."""
    async with asyncio.timeout(timeout):
        _, writer = await asyncio.open_connection(
            host, port, ssl=client_context(), server_hostname=None if _is_ip(host) else host
        )
        try:
            return hashlib.sha256(writer.get_extra_info("ssl_object").getpeercert(binary_form=True)).hexdigest()
        finally:
            writer.close()
            try:
                await writer.wait_closed()
            except (OSError, ssl.SSLError):
                pass


def _is_ip(host: str) -> bool:
    try:
        ipaddress.ip_address(host.split("%", 1)[0])
        return True
    except ValueError:
        return False


def valid_host(host) -> bool:
    """An IP literal or a DNS name (MagicDNS, .local): nothing else is dialled."""
    if not isinstance(host, str) or not 0 < len(host) <= 253:
        return False
    if _is_ip(host):
        return True
    labels = host.rstrip(".").split(".")
    return all(0 < len(x) <= 63 and x.replace("-", "").isalnum() and x.isascii() for x in labels)
