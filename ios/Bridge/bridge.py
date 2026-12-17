"""Pair a phone to one running Flick Mac session. No desktop imports or dependencies."""
import argparse
import hashlib
import hmac
import ipaddress
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import subprocess
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Unavailable(Exception):
    pass


def control(path, **request):
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(4)
        client.connect(str(path))
        client.sendall(json.dumps(request).encode() + b"\n")
        with client.makefile("rb") as stream:
            reply = json.loads(stream.readline(65536))
    if not isinstance(reply.get("value"), dict):
        raise Unavailable
    return reply["value"]


class Remote:
    """Only expose tasks from this bridge. The brain's stop operation is session-wide."""
    def __init__(self, path):
        self.path = path
        self.lock = threading.Lock()
        self.active = None
        self.closed = {}
        self.deadline = 0

    def request(self, op, id, text=None):
        if str(uuid.UUID(id)) != id or op not in ("run", "status", "stop"):
            raise ValueError
        with self.lock:
            now = time.monotonic()
            self.closed = {k: t for k, t in self.closed.items() if t > now}
            if op == "stop":
                self.closed[id] = now + 120  # A cancelled POST can arrive after its stop.
                if self.active and self.active[0] == id:
                    self._stop()
                return {"state": "stopped"}
            if id in self.closed:
                raise Unavailable
            if op == "run":
                if self.active or not isinstance(text, str) or not 0 < len(text.strip()) <= 2000:
                    raise Unavailable
                inode = self.path.stat().st_ino
                task = control(self.path, op="run_task", text=text)
                self.active = (id, task["task_id"], inode)
            else:
                if not self.active or self.active[0] != id:
                    raise Unavailable
                task = self._status()
            self.deadline = now + 12
            state = task["state"]
            if state in ("done", "stopped"):
                self.active = None
                self.closed[id] = now + 120
                notes = task.get("notes") or [""]
                summary = notes[-1][:500]
                if summary.startswith("instant:") or state == "stopped":
                    summary = ""
                return {"state": state, "message": summary}
            if state != "active":
                raise Unavailable
            return {"state": state}

    def _status(self):
        _, number, inode = self.active
        if self.path.stat().st_ino != inode:
            self.active = None
            raise Unavailable
        return control(self.path, op="task_status", id=number)

    def _stop(self):
        if self._status()["state"] == "active":
            if control(self.path, op="stop").get("stopped") is not True:
                raise Unavailable
        self.active = None

    def expire(self, force=False):
        with self.lock:
            if self.active and (force or time.monotonic() > self.deadline):
                try:
                    self._stop()
                except (Unavailable, OSError, ValueError, KeyError):
                    # Never report a cancellation we couldn't verify.
                    self.active = None
                    print("Stop unconfirmed. Check Flick on your Mac.", flush=True)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass  # Never log requests or pairing data.

    def do_POST(self):
        auth = self.headers.get("Authorization", "").encode()
        if self.path != "/v1/remote" or not hmac.compare_digest(auth, self.server.auth):
            self.send_error(403)
            return
        try:
            length = int(self.headers["Content-Length"])
            if not 0 < length <= 16384:
                raise ValueError
            data = json.loads(self.rfile.read(length))
            result = self.server.remote.request(**data)
        except (TypeError, ValueError, KeyError, AttributeError):
            self.send_error(400)
            return
        except (OSError, Unavailable):
            self.send_error(409)
            return
        body = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)


class Server(ThreadingHTTPServer):
    def finish_request(self, request, address):
        request.settimeout(6)
        with self.context.wrap_socket(request, server_side=True) as secure:
            super().finish_request(secure, address)

    def handle_error(self, request, address):
        pass  # Malformed TLS and disconnected clients.

    def service_actions(self):
        self.remote.expire()


def configure(folder, host, port):
    folder.mkdir(mode=0o700, parents=True, exist_ok=True)
    if folder.stat().st_mode & 0o077:
        raise PermissionError("Pairing directory must be private")
    cert, key, pairing = [folder / name for name in ("cert.pem", "key.pem", "Flick.json")]
    if not cert.exists():
        subprocess.run(["/usr/bin/openssl", "req", "-newkey", "rsa:2048", "-nodes",
                        "-x509", "-days", "365", "-subj", "/CN=Flick",
                        "-keyout", str(key), "-out", str(cert)],
                       check=True, stderr=subprocess.DEVNULL)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(cert, key)
    token = json.loads(pairing.read_text())["token"] if pairing.exists() else secrets.token_hex(32)
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert.read_text())).hexdigest()
    pairing.write_text(json.dumps(dict(host=host, port=port, token=token, pin=pin)))
    return context, ("Bearer " + token).encode()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("host", help="Your Mac's private Wi-Fi IPv4 address")
    parser.add_argument("--port", type=int, default=8766)
    parser.add_argument("--brain-port", type=int, default=8765)
    args = parser.parse_args()
    address = ipaddress.IPv4Address(args.host)
    if not any(address in ipaddress.ip_network(block) for block in
               ("10.0.0.0/8", "192.168.0.0/16", "172.16.0.0/12", "127.0.0.0/8")):
        parser.error("Use a private or loopback address")
    os.umask(0o077)
    directory = Path.home() / ".flick" / "iphone"
    with Server((str(address), args.port), Handler) as server:
        server.context, server.auth = configure(directory, str(address), server.server_port)
        server.remote = Remote(directory.parent / f"control-{args.brain_port}.sock")
        print("Import ~/.flick/iphone/Flick.json on your iPhone. Keep it private.", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            server.remote.expire(force=True)


if __name__ == "__main__":
    main()
