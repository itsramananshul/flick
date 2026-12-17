"""Pairing codes and the proofs built from them (docs/link.md, Pairing).

A code is 80 random bits in Crockford base32, shown as ABCD-EFGH-JKMN-PQRS.
Both sides derive K from it; the joiner proves it knows K for the
certificate pin it saw, and the inviter answers with a proof bound to the
token it issued. Nothing here keeps state.
"""

from __future__ import annotations

import hashlib
import hmac
import re
import secrets
from urllib.parse import parse_qs, quote, urlsplit

ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"  # Crockford: no I, L, O, U
CODE_CHARS = 16  # 80 bits
_LOOKALIKE = str.maketrans({"O": "0", "I": "1", "L": "1"})
_HEX64 = re.compile(r"[0-9a-f]{64}")
_HEX32 = re.compile(r"[0-9a-f]{32}")


def new_code() -> str:
    raw = "".join(secrets.choice(ALPHABET) for _ in range(CODE_CHARS))
    return "-".join(raw[i : i + 4] for i in range(0, CODE_CHARS, 4))


def normalize(code: str) -> str:
    """The code as typed (any case, dashes, spaces, O for 0) in canonical form.
    Raises ValueError for anything that is not 16 code characters."""
    if not isinstance(code, str) or len(code) > 64:
        raise ValueError("invalid pairing code")
    plain = re.sub(r"[\s\-_.]", "", code).upper().translate(_LOOKALIKE)
    if len(plain) != CODE_CHARS or any(c not in ALPHABET for c in plain):
        raise ValueError("invalid pairing code")
    return plain


def key(code: str) -> bytes:
    return hashlib.sha256(b"flick-link v1 code\n" + normalize(code).encode()).digest()


def _mac(k: bytes, *parts: str) -> str:
    return hmac.new(k, "\n".join(parts).encode(), hashlib.sha256).hexdigest()


def joiner_proof(k: bytes, pin: str, nonce: str) -> str:
    return _mac(k, "joiner", pin, nonce)


def inviter_confirm(k: bytes, pin: str, nonce: str, token: str) -> str:
    return _mac(k, "inviter", pin, nonce, token)


def same(a: str, b: str) -> bool:
    return isinstance(a, str) and isinstance(b, str) and hmac.compare_digest(a.encode(), b.encode())


def new_token() -> str:
    return secrets.token_hex(32)


def new_nonce() -> str:
    return secrets.token_hex(16)


def new_node_id() -> str:
    return secrets.token_hex(16)


def token_hash(token: str) -> str:
    return hashlib.sha256(b"flick-link token\n" + token.encode()).hexdigest()


def is_hex64(value) -> bool:
    return isinstance(value, str) and _HEX64.fullmatch(value) is not None


def is_node_id(value) -> bool:
    return isinstance(value, str) and _HEX32.fullmatch(value) is not None


def pair_url(host: str, port: int, code: str, pin: str, name: str) -> str:
    return (
        f"flick://link/pair?h={quote(host, safe='')}&p={int(port)}&c={normalize(code)}"
        f"&f={pin}&n={quote(name, safe='')}"
    )


def parse_pair_url(url: str) -> dict:
    """{host, port, code, pin, name} from a flick://link/pair URL; ValueError otherwise."""
    parts = urlsplit(url.strip())
    if parts.scheme != "flick" or parts.netloc != "link" or parts.path != "/pair":
        raise ValueError("not a Flick pairing link")
    q = {k: v[0] for k, v in parse_qs(parts.query, strict_parsing=True).items() if len(v) == 1}
    port = int(q.get("p", "0"))
    pin = q.get("f", "")
    if not (0 < port < 65536) or not is_hex64(pin) or not q.get("h"):
        raise ValueError("incomplete pairing link")
    return dict(host=q["h"], port=port, code=normalize(q.get("c", "")), pin=pin, name=q.get("n", "")[:64])
