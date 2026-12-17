"""Link's public state (~/.flick/link/state.json) and this node's TLS identity.

state.json holds only public data: ids, names, kinds, endpoints, pins, token
hashes, the default target and an open invitation's expiry. Secrets go to
the vault. The brain's link server and the `python -m flick.link` command both
change it, each under a file lock, always rewriting the whole file atomically.
"""

from __future__ import annotations

import contextlib
import datetime
import hashlib
import json
import os
import socket
import sys
import tempfile
import time
from pathlib import Path

from . import PORT, codes

KINDS = ("mac", "windows", "linux", "android", "iphone")
PHONES = ("android", "iphone")
MAX_PEERS = 32


def local_kind() -> str:
    return {"darwin": "mac", "win32": "windows"}.get(sys.platform, "linux")


def default_name() -> str:
    name = socket.gethostname().split(".")[0].strip() or local_kind().capitalize()
    return clean_name(name) or "Flick"


def clean_name(name) -> str:
    if not isinstance(name, str):
        return ""
    return " ".join("".join(c for c in name if c.isprintable()).split())[:40]


def link_dir() -> Path:
    return Path.home() / ".flick" / "link"


@contextlib.contextmanager
def _file_lock(path: Path):
    with open(path, "a+b") as fh:
        if sys.platform == "win32":
            import msvcrt

            fh.seek(0)
            for _ in range(200):
                try:
                    msvcrt.locking(fh.fileno(), msvcrt.LK_NBLCK, 1)
                    break
                except OSError:
                    time.sleep(0.02)
            else:
                raise TimeoutError("link state is locked")
            try:
                yield
            finally:
                fh.seek(0)
                msvcrt.locking(fh.fileno(), msvcrt.LK_UNLCK, 1)
        else:
            import fcntl

            fcntl.flock(fh.fileno(), fcntl.LOCK_EX)
            try:
                yield
            finally:
                fcntl.flock(fh.fileno(), fcntl.LOCK_UN)


class Home:
    """One node's link folder: state.json, cert.pem, key.pem (encrypted) and the vault."""

    def __init__(self, folder: Path | None = None, vault=None):
        self.folder = Path(folder) if folder else link_dir()
        self._vault = vault

    @property
    def vault(self):
        if self._vault is None:
            from .vault import default_vault

            self._vault = default_vault(self.folder)
        return self._vault

    # ------------------------------------------------------------- state
    def ensure_folder(self) -> None:
        self.folder.mkdir(mode=0o700, parents=True, exist_ok=True)
        if sys.platform != "win32":
            info = self.folder.stat()
            if info.st_uid != os.getuid() or info.st_mode & 0o077:
                raise PermissionError("~/.flick/link must be private (0700)")

    @property
    def path(self) -> Path:
        return self.folder / "state.json"

    def read(self) -> dict:
        try:
            data = json.loads(self.path.read_text(encoding="utf-8"))
        except FileNotFoundError:
            data = {}
        except ValueError:
            data = {}
        return self._fill(data)

    def _fill(self, data: dict) -> dict:
        if not isinstance(data, dict):
            data = {}
        node = data.get("node") if isinstance(data.get("node"), dict) else {}
        if not codes.is_node_id(node.get("id")):
            node = dict(id=codes.new_node_id(), name=default_name(), kind=local_kind())
        node["kind"] = local_kind()
        node["name"] = clean_name(node.get("name")) or default_name()
        data["node"] = node
        data["v"] = 1
        data["enabled"] = data.get("enabled") is True
        port = data.get("port")
        data["port"] = port if isinstance(port, int) and 1024 <= port <= 65535 else PORT
        peers = data.get("peers") if isinstance(data.get("peers"), dict) else {}
        data["peers"] = {k: v for k, v in peers.items() if codes.is_node_id(k) and isinstance(v, dict)}
        target = data.get("default_target")
        data["default_target"] = target if target in data["peers"] else None
        if not isinstance(data.get("invite"), dict):
            data["invite"] = None
        if not isinstance(data.get("pending"), dict):
            data["pending"] = {}
        if not isinstance(data.get("hosts"), list):
            data["hosts"] = []  # extra addresses the owner typed for this node
        return data

    def write(self, data: dict) -> None:
        self.ensure_folder()
        fd, name = tempfile.mkstemp(dir=self.folder, prefix="state.", suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(data, fh, indent=1, sort_keys=True)
            os.replace(name, self.path)
        except BaseException:
            Path(name).unlink(missing_ok=True)
            raise

    @contextlib.contextmanager
    def edit(self):
        """Read, let the caller change, write: all under the folder's lock."""
        self.ensure_folder()
        with _file_lock(self.folder / "state.lock"):
            data = self.read()
            yield data
            self.write(data)

    def load(self) -> dict:
        """The state, created (with this node's id) on first use."""
        if not self.path.exists():
            with self.edit() as data:
                return data
        return self.read()

    def mtime(self) -> float:
        try:
            return self.path.stat().st_mtime
        except FileNotFoundError:
            return 0.0

    # ---------------------------------------------------------------- TLS
    def identity(self) -> tuple[Path, Path, str, str]:
        """(cert path, encrypted key path, key password, pin); made on first use."""
        from cryptography import x509
        from cryptography.hazmat.primitives import hashes, serialization
        from cryptography.hazmat.primitives.asymmetric import ec
        from cryptography.x509.oid import NameOID

        self.ensure_folder()
        cert_path, key_path = self.folder / "cert.pem", self.folder / "key.pem"
        password = self.vault.get("tls-key-password")
        if password is None or not cert_path.exists() or not key_path.exists():
            password = codes.new_token()
            key = ec.generate_private_key(ec.SECP256R1())
            name = x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, "Flick Link")])
            now = datetime.datetime.now(datetime.timezone.utc)
            cert = (
                x509.CertificateBuilder()
                .subject_name(name)
                .issuer_name(name)
                .public_key(key.public_key())
                .serial_number(x509.random_serial_number())
                .not_valid_before(now - datetime.timedelta(days=1))
                .not_valid_after(now + datetime.timedelta(days=3650))
                .sign(key, hashes.SHA256())
            )
            pem_key = key.private_bytes(
                serialization.Encoding.PEM,
                serialization.PrivateFormat.PKCS8,
                serialization.BestAvailableEncryption(password.encode()),
            )
            self.vault.set("tls-key-password", password)
            fd = os.open(key_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
            with os.fdopen(fd, "wb") as fh:
                fh.write(pem_key)
            cert_path.write_bytes(cert.public_bytes(serialization.Encoding.PEM))
        der = _der(cert_path.read_bytes())
        return cert_path, key_path, password, hashlib.sha256(der).hexdigest()

    def pin(self) -> str:
        return self.identity()[3]

    # --------------------------------------------------------- peer secrets
    def out_token(self, peer_id: str) -> str | None:
        return self.vault.get("out:" + peer_id)

    def forget_peer_secrets(self, peer_id: str) -> None:
        self.vault.delete("out:" + peer_id)


def _der(pem: bytes) -> bytes:
    import ssl

    return ssl.PEM_cert_to_DER_cert(pem.decode())


def public_peer(peer_id: str, peer: dict) -> dict:
    """What Settings may show about a paired device."""
    return dict(
        id=peer_id,
        name=peer.get("name", ""),
        kind=peer.get("kind", ""),
        role=peer.get("role", ""),
        hosts=list(peer.get("hosts") or []),
        port=peer.get("port"),
        paired_at=peer.get("paired_at"),
    )
