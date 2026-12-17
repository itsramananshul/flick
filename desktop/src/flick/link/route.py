"""Which node runs a request (docs/link.md, Routing).

"on my Mac, open Chrome" / "open Notes on the iPhone" / a node's own name
picks a device; otherwise the default target from Settings, else this
device. Pure functions: the runtime gives them the state and what it knows
about phones paired with other desktops.
"""

from __future__ import annotations

import re
from dataclasses import dataclass

from .state import PHONES

KIND_WORDS = {
    "mac": ("mac", "macbook", "macbook pro", "macbook air", "imac", "mac mini", "mac studio", "mac pro"),
    "windows": ("windows", "windows pc", "windows laptop", "windows computer", "pc"),
    "linux": ("linux", "linux pc", "linux computer"),
    "iphone": ("iphone",),
    "android": ("android", "android phone", "pixel", "galaxy"),
}
PHONE_WORDS = ("phone", "mobile", "cell phone", "cellphone")
_SEP = r"[\s,:;.!\-–—]*"
# "turn on the PC", "log on the Mac": "on" belongs to the verb, not a device.
_PARTICLE_VERBS = {"turn", "switch", "log", "logged", "sign", "signed", "click", "tap", "press", "focus", "hold"}


@dataclass
class Target:
    id: str
    name: str
    kind: str
    via: str | None  # the desktop to call: None for this node's own server


@dataclass
class Route:
    text: str
    target: Target | None = None  # None: run here
    error: str | None = None

    @property
    def local(self) -> bool:
        return self.target is None and self.error is None


def _norm(s: str) -> str:
    return " ".join(re.sub(r"[^\w\s]", " ", s.lower()).split())


def _phrases(state: dict, phones: dict) -> list[tuple[str, str]]:
    """(phrase, key) pairs, longest first. key: 'id:<node>', 'kind:<kind>' or 'phone'."""
    out = []
    me = state["node"]
    for node_id, node in [(me["id"], me), *state["peers"].items(), *phones.items()]:
        name = _norm(node.get("name", ""))
        if name and len(name) >= 2:
            out.append((name, "id:" + node_id))
    for kind, words in KIND_WORDS.items():
        out += [(w, "kind:" + kind) for w in words]
    out += [(w, "phone") for w in PHONE_WORDS]
    return sorted(out, key=lambda p: -len(p[0]))


def split(text: str, phrases: list[tuple[str, str]]) -> tuple[str, str] | None:
    """(key, rest) when `text` names a device at its start or end."""
    for phrase, key in phrases:
        words = r"\s+".join(map(re.escape, phrase.split()))
        lead = re.match(rf"^\s*(?:please\s+)?on\s+(?:my\s+|the\s+)?{words}\b{_SEP}(?P<rest>\S.*)$", text, re.I | re.S)
        if lead:
            return key, lead.group("rest").strip()
        tail = re.match(rf"^(?P<rest>.*\S)\s+on\s+(?:my\s+|the\s+)?{words}\s*[.!?]*\s*$", text, re.I | re.S)
        if tail and tail.group("rest").split()[-1].lower() not in _PARTICLE_VERBS:
            return key, tail.group("rest").strip(" ,")
    return None


def _candidates(state: dict, phones: dict) -> dict[str, tuple[dict, str | None]]:
    """node id -> (record, via). Own phones and desktops: via None / themselves."""
    out = {}
    for node_id, phone in phones.items():
        out[node_id] = (phone, phone["via"])
    for node_id, peer in state["peers"].items():
        if peer.get("role") == "desktop":
            out[node_id] = (peer, node_id)
        else:
            out[node_id] = (peer, None)
    return out


def resolve(key: str, state: dict, phones: dict, seen: dict) -> Target | str | None:
    """A Target, None for this device, or an error to say."""
    me = state["node"]
    cands = _candidates(state, phones)

    def target(node_id):
        rec, via = cands[node_id]
        return Target(node_id, rec.get("name", ""), rec.get("kind", ""), via)

    if key.startswith("id:"):
        node_id = key[3:]
        return None if node_id == me["id"] else target(node_id)
    if key.startswith("kind:"):
        kind = key[5:]
        if kind == me["kind"]:
            return None
        matches = [i for i, (rec, _) in cands.items() if rec.get("kind") == kind]
        if not matches:
            return f"No {_kind_name(kind)} is paired with this device."
        return target(max(matches, key=lambda i: seen.get(i, 0)))
    # "my phone"
    if me["kind"] in PHONES:
        return None
    matches = [i for i, (rec, _) in cands.items() if rec.get("kind") in PHONES]
    if not matches:
        return "No phone is paired with this device."
    return target(max(matches, key=lambda i: seen.get(i, 0)))


def _kind_name(kind: str) -> str:
    return {"mac": "Mac", "windows": "Windows PC", "linux": "Linux computer", "iphone": "iPhone",
            "android": "Android phone"}.get(kind, kind)


def route(text: str, state: dict, phones: dict | None = None, seen: dict | None = None) -> Route:
    """Where `text` runs. `phones`: phones paired with other desktops,
    {id: {name, kind, via}}; `seen`: node id -> when last heard from."""
    phones = {k: v for k, v in (phones or {}).items() if k not in state["peers"] and k != state["node"]["id"]}
    seen = seen or {}
    found = split(text, _phrases(state, phones))
    if found is not None:
        key, rest = found
        where = resolve(key, state, phones, seen)
        if isinstance(where, str):
            return Route(rest, error=where)
        return Route(rest, target=where)
    default = state.get("default_target")
    if default:
        cands = _candidates(state, phones)
        if default not in cands:
            return Route(text, error="The default device is no longer paired. Choose another in Settings.")
        rec, via = cands[default]
        return Route(text, target=Target(default, rec.get("name", ""), rec.get("kind", ""), via))
    return Route(text)
