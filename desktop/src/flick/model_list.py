"""The models a provider offers, for the model pickers of the Mac and Windows apps
(`flick models --provider <vendor> --json`).

One answer shape for every provider: id, name, default, images (true, false or
null when the source does not say). The list is asked of the real source:

  chatgpt         Codex `model/list` (the plan's own list)
  opencode        `opencode models`
  pi              `pi --list-models`
  cursor-agent    `cursor-agent models`
  openrouter, vercel   the public catalog (catalog.py)
  openai, deepseek, anthropic, gemini   GET /models with the saved key
  ollama, lmstudio, vllm   the local server's own list
  claude-code, gemini-cli   no list command: SHORT_NAMES below
  qwen-code   no list command and no fixed names: says so, a name can be typed

A failed or empty answer is a ModelListError, never an empty list. Nothing
about the screen, a prompt or a key is logged or kept: the key is sent only to
the vendor's own /models address, and the cache holds ids and names only (24 h,
the stale copy with its date when the network fails).
"""

from __future__ import annotations

import asyncio
import json
import os
import re
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any, Callable

import httpx

from . import accounts, catalog
from .config import Config

TTL_S = 24 * 3600
TIMEOUT_S = 20.0
MAX_BYTES = 8 * 1024 * 1024
USER_AGENT = "flick-models/1"

# CLIs with no list command: the short names each one accepts for --model.
# Kept here and nowhere else. images None: the CLI does not say.
SHORT_NAMES: dict[str, list[tuple[str, str]]] = {
    "claude-code": [("sonnet", "Sonnet (latest)"), ("opus", "Opus (latest)"), ("haiku", "Haiku (latest)")],
    "gemini-cli": [("pro", "Pro (latest)"), ("flash", "Flash (latest)"), ("flash-lite", "Flash-Lite (latest)")],
}
NO_LIST = {"qwen-code": "Qwen Code does not list its models."}
CLI_LIST_ARGS: dict[str, list[str]] = {
    "opencode": ["models"],
    "pi": ["--list-models"],
    "cursor-agent": ["models"],
}
KEY_LISTS = ("openai", "deepseek", "anthropic", "gemini")
LOCAL = ("ollama", "lmstudio", "vllm")
VENDORS = (
    "chatgpt", *CLI_LIST_ARGS, *SHORT_NAMES, *NO_LIST, "openrouter", "vercel", *KEY_LISTS, *LOCAL,
)


class ModelListError(RuntimeError):
    """Why the list could not be had; short, plain, safe to show."""


@dataclass
class Entry:
    id: str
    name: str
    default: bool = False
    images: bool | None = None


@dataclass
class ModelList:
    vendor: str
    models: list[Entry]
    source: str
    fetched_at: float

    def to_json(self) -> dict[str, Any]:
        return {
            "vendor": self.vendor,
            "source": self.source,
            "fetched_at": time.strftime("%Y-%m-%d %H:%M UTC", time.gmtime(self.fetched_at)),
            "models": [asdict(m) for m in self.models],
        }


_ANSI = re.compile(r"\x1b\[[0-9;?]*[A-Za-z]")
_ID = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:/#@+-]{0,180}")


# ------------------------------------------------------------------ parsers
def _dedupe(entries: list[Entry]) -> list[Entry]:
    seen: set[str] = set()
    out = []
    for e in entries:
        if e.id not in seen and _ID.fullmatch(e.id):
            seen.add(e.id)
            out.append(e)
    return out


def parse_chatgpt(rows: Any) -> list[Entry]:
    out = []
    for m in rows if isinstance(rows, list) else []:
        if not isinstance(m, dict):
            continue
        mid = str(m.get("id") or m.get("model") or "")
        mods = m.get("inputModalities")
        out.append(
            Entry(mid, str(m.get("displayName") or mid), m.get("isDefault") is True,
                  ("image" in mods) if isinstance(mods, list) else None)
        )
    return _dedupe(out)


def parse_lines(text: str) -> list[Entry]:
    """`opencode models`: one `provider/model` id per line."""
    out = []
    for line in _ANSI.sub("", text).splitlines():
        line = line.strip()
        if line and " " not in line:
            out.append(Entry(line, line))
    return _dedupe(out)


def parse_cursor(text: str) -> list[Entry]:
    """`cursor-agent models`: `id - Name (current, default)` per line."""
    out = []
    for line in _ANSI.sub("", text).splitlines():
        m = re.fullmatch(r"\s*([A-Za-z0-9][A-Za-z0-9._:/#@+-]*)\s+-\s+(.+?)\s*", line)
        if m:
            name = m.group(2)
            default = bool(re.search(r"\((?:[^)]*,\s*)?default\b[^)]*\)\s*$", name))
            out.append(Entry(m.group(1), re.sub(r"\s*\([^)]*\)\s*$", "", name) if default or "(current" in name else name, default))
    return _dedupe(out)


def parse_pi(text: str) -> list[Entry]:
    """`pi --list-models`: a table whose header names provider, model and images."""
    rows = [re.split(r"\s{2,}", l.strip()) for l in _ANSI.sub("", text).splitlines() if l.strip()]
    if not rows:
        return []
    head = [h.lower() for h in rows[0]]
    if "provider" not in head or "model" not in head:
        return []
    p, m = head.index("provider"), head.index("model")
    img = head.index("images") if "images" in head else None
    out = []
    for r in rows[1:]:
        if len(r) <= max(p, m):
            continue
        images = None
        if img is not None and len(r) > img and r[img].lower() in ("yes", "no", "true", "false"):
            images = r[img].lower() in ("yes", "true")
        out.append(Entry(f"{r[p]}/{r[m]}", f"{r[p]}/{r[m]}", False, images))
    return _dedupe(out)


def parse_openai_style(body: Any) -> list[Entry]:
    data = body.get("data") if isinstance(body, dict) else None
    if not isinstance(data, list):
        return []
    return _dedupe([Entry(str(d["id"]), str(d.get("display_name") or d["id"]))
                    for d in data if isinstance(d, dict) and d.get("id")])


def parse_gemini(body: Any) -> list[Entry]:
    data = body.get("models") if isinstance(body, dict) else None
    out = []
    for d in data if isinstance(data, list) else []:
        if not isinstance(d, dict) or "generateContent" not in (d.get("supportedGenerationMethods") or []):
            continue
        mid = str(d.get("name") or "").removeprefix("models/")
        if mid:
            out.append(Entry(mid, str(d.get("displayName") or mid)))
    return _dedupe(out)


def parse_ollama(body: Any) -> list[Entry]:
    data = body.get("models") if isinstance(body, dict) else None
    return _dedupe([Entry(str(d["name"]), str(d["name"]))
                    for d in data if isinstance(d, dict) and d.get("name")] if isinstance(data, list) else [])


def from_catalog(models: list[catalog.Model]) -> list[Entry]:
    return _dedupe([Entry(m.id, m.name, False, m.vision) for m in models])


# ------------------------------------------------------------------- cache
def cache_path(cfg: Config, vendor: str) -> Path:
    return Path(cfg.data_dir).expanduser() / "model-lists" / f"{vendor}.json"


def _read_cache(path: Path) -> tuple[float, list[Entry]] | None:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        rows = data["models"]
        out = [Entry(r["id"], r["name"], r["default"], r["images"]) for r in rows]
        if not out or not all(isinstance(e.id, str) and isinstance(e.name, str) and isinstance(e.default, bool)
                              and (e.images is None or isinstance(e.images, bool)) for e in out):
            return None
        return float(data["fetched_at"]), out
    except (OSError, ValueError, KeyError, TypeError):
        return None


def _write_cache(path: Path, at: float, models: list[Entry]) -> None:
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
        tmp.write_text(json.dumps({"fetched_at": at, "models": [asdict(m) for m in models]}), encoding="utf-8")
        os.replace(tmp, path)
    except OSError:
        pass  # a cache that cannot be written only costs the next call a request


# ----------------------------------------------------------------- sources
def _get_json(url: str, headers: dict[str, str], transport: httpx.BaseTransport | None, trust_env: bool) -> Any:
    host = httpx.URL(url).host
    try:
        with httpx.Client(timeout=httpx.Timeout(TIMEOUT_S), transport=transport, follow_redirects=False,
                          trust_env=trust_env, headers={"user-agent": USER_AGENT, "accept": "application/json", **headers}) as c:
            resp = c.get(url)
    except httpx.HTTPError as exc:
        raise ModelListError(f"could not reach {host} ({type(exc).__name__})") from None
    if resp.status_code in (401, 403):
        raise ModelListError(f"{host} refused the key (HTTP {resp.status_code})")
    if resp.status_code >= 400:
        raise ModelListError(f"HTTP {resp.status_code} from {host}")
    if len(resp.content) > MAX_BYTES:
        raise ModelListError(f"the list from {host} is too large")
    try:
        return resp.json()
    except ValueError:
        raise ModelListError(f"{host} did not answer with a list") from None


def _key_list(vendor: str, cfg: Config, transport: httpx.BaseTransport | None) -> list[Entry]:
    key = cfg.api_key(vendor)
    if not key:
        raise ModelListError(f"no {vendor} key is saved, so the list cannot be asked for")
    base = cfg.base_url(vendor)
    if vendor == "anthropic":
        return parse_openai_style(_get_json(f"{base}/models?limit=1000", {"x-api-key": key, "anthropic-version": "2023-06-01"}, transport, True))
    if vendor == "gemini":
        return parse_gemini(_get_json(f"{base}/models?pageSize=1000", {"x-goog-api-key": key}, transport, True))
    return parse_openai_style(_get_json(f"{base}/models", {"authorization": f"Bearer {key}"}, transport, True))


def _local_list(vendor: str, cfg: Config, transport: httpx.BaseTransport | None) -> list[Entry]:
    base = cfg.base_url(vendor)
    if vendor == "ollama":
        root = base[:-3] if base.endswith("/v1") else base
        return parse_ollama(_get_json(f"{root}/api/tags", {}, transport, False))
    return parse_openai_style(_get_json(f"{base}/models", {}, transport, False))


def _cli_list(vendor: str, cfg: Config) -> list[Entry]:
    cli = next(c for c in accounts.CLIS if c.id == vendor)
    launch = accounts.launcher(vendor)
    if not launch:
        raise ModelListError(f"{cli.account} is not installed on this computer")
    env = accounts.child_env(cli, launch[0], dict(os.environ), Path.home())
    env["NO_COLOR"] = "1"
    ran = accounts.run_status([*launch, *CLI_LIST_ARGS[vendor]], env, str(Path.home()), TIMEOUT_S)
    if ran is None:
        raise ModelListError(f"{cli.account} did not answer in time")
    code, text = ran
    if code != 0:
        raise ModelListError(f"{cli.account} could not list its models (exit {code}). Check that you are signed in")
    return {"opencode": parse_lines, "cursor-agent": parse_cursor, "pi": parse_pi}[vendor](text)


async def _chatgpt_list(cfg: Config) -> list[Entry]:
    from .providers import chatgpt
    from .providers.base import ProviderError

    provider = chatgpt.create("", cfg)
    try:
        client = await provider._client()
        rows = await client.models(provider._models_file())
    except ProviderError as exc:
        raise ModelListError(str(exc)[:200]) from None
    finally:
        await chatgpt.close_all()
    return parse_chatgpt(rows)


def load(
    vendor: str,
    cfg: Config,
    *,
    refresh: bool = False,
    now: Callable[[], float] = time.time,
    transport: httpx.BaseTransport | None = None,
) -> ModelList:
    vendor = vendor.lower()
    if vendor not in VENDORS:
        raise ModelListError(f"no model list for {vendor!r}")
    if vendor in NO_LIST:
        raise ModelListError(NO_LIST[vendor])
    if vendor in SHORT_NAMES:
        return ModelList(vendor, [Entry(i, n) for i, n in SHORT_NAMES[vendor]], "the names this CLI accepts", now())
    if vendor in catalog.CATALOG_VENDORS:
        try:
            cat = catalog.load(vendor, cfg, refresh=refresh, now=now, transport=transport)
        except (catalog.CatalogError, ValueError, httpx.HTTPError) as exc:
            raise ModelListError(str(exc) if isinstance(exc, (catalog.CatalogError, ValueError)) else type(exc).__name__) from None
        models = from_catalog(cat.models)
        if not models:
            raise ModelListError(f"{vendor} returned no models")
        return ModelList(vendor, models, cat.source, cat.fetched_at)
    path = cache_path(cfg, vendor)
    cached = _read_cache(path)
    t = now()
    if vendor != "chatgpt" and cached and not refresh and 0 <= t - cached[0] < TTL_S:
        return ModelList(vendor, cached[1], "cache", cached[0])
    try:
        if vendor == "chatgpt":
            models = asyncio.run(_chatgpt_list(cfg))
        elif vendor in KEY_LISTS:
            models = _key_list(vendor, cfg, transport)
        elif vendor in LOCAL:
            models = _local_list(vendor, cfg, transport)
        else:
            models = _cli_list(vendor, cfg)
        if not models:
            raise ModelListError(f"{vendor} answered with no models")
    except ModelListError as exc:
        if cached and vendor != "chatgpt":
            return ModelList(vendor, cached[1], f"stale cache (not refreshed: {exc})", cached[0])
        raise
    if vendor != "chatgpt":
        _write_cache(path, t, models)
    return ModelList(vendor, models, "network" if vendor in KEY_LISTS + LOCAL else "the CLI", t)
