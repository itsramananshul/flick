"""Where one model step spends its time, per provider.

    PYTHONPATH=src .venv/bin/python scripts/profile_step.py chatgpt: claude-code: mock:
    PYTHONPATH=src .venv/bin/python scripts/profile_step.py litellm:opencode/qwen3.8-flash --runs 5
    PYTHONPATH=src .venv/bin/python scripts/profile_step.py --logs ~/.flick/runs

A step is: read the screen (frame and element table), build the prompt, get
the provider ready (start a CLI, open a connection), send the request, wait
for the first token, wait for the first complete command line, run it. This
script times the provider part with the planner's real prompt on a made-up
screen (a browser window, 60 elements, no screenshot), so the numbers of two
providers compare. Nothing is clicked or typed: the reply is only read.

`--logs DIR` adds the other half from run logs the app wrote (log_sessions):
the age of the frame a turn was planned on, and how long a line took from
"written" to "posted" to "the screen changed". Only times are read from the
logs, never their text.

`mock:` is a streaming HTTP server in this process (`--mock-ttft`,
`--mock-tps`): it shows what Flick itself adds around a direct HTTP model
when the network and the model cost nothing.

`--models VENDOR` lists what an OpenAI-compatible server offers, and `--all
VENDOR` times every one of them (`--match NAME` keeps only those whose name
contains NAME) on the same prompt, with a list at the end, fastest first:

    PYTHONPATH=src .venv/bin/python scripts/profile_step.py --models litellm
    PYTHONPATH=src .venv/bin/python scripts/profile_step.py --all litellm --match flash --match mini --runs 5

Every run's prompt holds a new made-up page address, because a proxy may
keep replies: LiteLLM answered a repeated prompt in about 0.1 s without
asking the model. A reply that still came from such a cache (its
`x-litellm-cache-key` header) is marked and left out of the medians.

`--connect URL` times a TLS connection to a model server and a second
request on the same connection, with no key and no prompt (a cold against a
warm connection).
"""

from __future__ import annotations

import argparse
import asyncio
import json
import statistics
import sys
import time
import uuid
from pathlib import Path

from flick.brain.prompt import build_context, system_prompt
from flick.config import load_config, split_spec
from flick.providers import get_provider
from flick.types import Frame, Message

TASK = "open the downloads page"
W, H = 1280, 800
MAX_TOKENS = 600  # what the app asks for (LoopConfig.max_tokens); a model that thinks first spends some of it


def made_up_elements(page: str = "start") -> list[str]:
    rows = [
        '#1 button "Back" @24,52 28x28',
        '#2 button "Forward" (disabled) @56,52 28x28',
        '#3 button "Reload" @88,52 28x28',
        f'#4 textfield "Address and search bar" = "example.org/{page}" @520,52 760x30',
        '#5 button "Bookmark this tab" @918,52 28x28',
        '#6 button "Extensions" @1180,52 28x28',
        '#7 button "Downloads" @1212,52 28x28',
        '#8 button "Chrome menu" @1250,52 28x28',
        '#9 tab "Start page" (selected) @120,18 200x30',
        '#10 button "New Tab" @236,18 28x28',
    ]
    names = ("Home", "Products", "Pricing", "Docs", "Blog", "Sign in", "Contact", "About", "Careers", "Status")
    n = len(rows)
    for i in range(34):
        n += 1
        rows.append(f'#{n} link "{names[i % len(names)]} {i // len(names) + 1}" @{80 + 110 * (i % 10)},{140 + 60 * (i // 10)} 96x22')
    for i, name in enumerate(("Finder", "Safari", "Notes", "Calculator", "Music", "System Settings", "Downloads", "Trash")):
        n += 1
        rows.append(f'#{n} dockitem "{name}" (Dock) @{400 + 60 * i},778 48x48')
    for i, name in enumerate(("Apple", "Chrome", "File", "Edit", "View", "History", "Bookmarks", "Window")):
        n += 1
        rows.append(f'#{n} menubaritem "{name}" (menu bar) @{24 + 62 * i},12 50x24')
    return rows


def messages() -> tuple[list[Message], float]:
    """The planner's own prompt for the made-up screen, and how long building
    it took (ms). The screen's page address is new each time, so no cache
    has the reply; the fixed part of the prompt stays the same, as in the app."""
    t0 = time.perf_counter()
    frame = Frame(jpeg=b"", width=W, height=H, t=1.0, seq=1)
    prompt = system_prompt("pixels", elements=True, platform="macos", app_client=True, draw=False, menu_bar=True)
    context = build_context(
        task=TASK, frame=frame, turn=1, max_turns=sys.maxsize, held="none", confirmed=[], feedback=[],
        elements=made_up_elements(uuid.uuid4().hex[:12]), picture=False,
    )
    return [Message("system", prompt), Message("user", context)], (time.perf_counter() - t0) * 1000


# ------------------------------------------------------------------ mock server
async def mock_server(ttft_s: float, tps: float, reply: str) -> tuple[asyncio.AbstractServer, str]:
    """An OpenAI-compatible streaming endpoint on a loopback port."""

    async def handle(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            while True:
                head = await reader.readuntil(b"\r\n\r\n")
                length = 0
                for line in head.split(b"\r\n"):
                    if line.lower().startswith(b"content-length:"):
                        length = int(line.split(b":")[1])
                await reader.readexactly(length)
                if not head.startswith(b"POST "):
                    # The warm-up (HEAD) and a model list: an answer with no body.
                    writer.write(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                    await writer.drain()
                    continue
                writer.write(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n"
                )
                await writer.drain()
                await asyncio.sleep(ttft_s)
                words = reply.replace("\n", "\n ").split(" ")
                for i, word in enumerate(words):
                    text = word if word.endswith("\n") or i == len(words) - 1 else word + " "
                    body = b"data: " + json.dumps({"choices": [{"delta": {"content": text}}]}).encode() + b"\n\n"
                    writer.write(f"{len(body):x}\r\n".encode() + body + b"\r\n")
                    await writer.drain()
                    await asyncio.sleep(1 / tps)
                body = b"data: [DONE]\n\n"
                writer.write(f"{len(body):x}\r\n".encode() + body + b"\r\n0\r\n\r\n")
                await writer.drain()
        except (asyncio.IncompleteReadError, ConnectionError):
            pass
        finally:
            writer.close()

    server = await asyncio.start_server(handle, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    return server, f"http://127.0.0.1:{port}/v1"


# ----------------------------------------------------------------------- one run
def watch_cache() -> dict:
    """Note whether the last reply came from a proxy's cache, for the
    providers that use Flick's shared HTTP client."""
    from flick.providers import _http

    seen, make = {"cached": False}, _http.client

    async def note(resp) -> None:
        if resp.request.method == "POST":
            seen["cached"] = from_cache(resp.headers)

    def client(base_url: str = ""):
        c = make(base_url)
        if note not in c.event_hooks["response"]:
            c.event_hooks = {**c.event_hooks, "response": [*c.event_hooks["response"], note]}
        return c

    _http.client = client
    seen["restore"] = lambda: setattr(_http, "client", make)
    return seen


def from_cache(headers) -> bool:
    """LiteLLM names the cache entry only on a reply it took from there."""
    return bool(headers.get("x-litellm-cache-key"))


async def one_turn(provider, msgs: list[Message], max_tokens: int = MAX_TOKENS) -> dict:
    """ms from the request to: ready (what the provider did before it sent
    anything), headers, the first token, the first complete line, the end."""
    marks: dict[str, float] = {}
    t0 = time.monotonic()
    text = ""
    async for chunk in provider.stream(msgs, images=[], max_tokens=max_tokens):
        now = time.monotonic()
        if chunk.strip():
            marks.setdefault("first_token", now)
        text += chunk
        if "\n" in text.lstrip():
            marks.setdefault("first_line", now)  # the brain runs a line when its newline arrives
    if text.strip():
        marks.setdefault("first_line", time.monotonic())  # a last line without one runs when the reply ends
    first_line = text.strip().splitlines()[0] if text.strip() else ""
    marks["done"] = time.monotonic()
    timing = getattr(provider, "timing", None)
    if timing is not None and timing.headers_at is not None:
        marks["headers"] = timing.headers_at
    out = {k: round((v - t0) * 1000) for k, v in marks.items()}
    out["line"] = first_line
    out["input_tokens"] = getattr(timing, "input_tokens", None)
    out["lines"] = len([s for s in text.splitlines() if s.strip()])
    return out


async def profile(spec: str, runs: int, args) -> list[dict]:
    cfg = load_config()
    server = None
    if split_spec(spec)[0] == "mock":
        server, url = await mock_server(args.mock_ttft, args.mock_tps, 'press #7 "Downloads"\ndone "Opened downloads"\n')
        cfg.base_urls["openai-compatible"] = url
        spec = "openai-compatible:mock"
    provider = get_provider(spec, cfg)
    rows = []
    seen = watch_cache()
    try:
        warm = getattr(provider, "warm", None)
        ready_ms = None
        if callable(warm):
            t0 = time.monotonic()
            await warm()
            ready_ms = round((time.monotonic() - t0) * 1000)
        for i in range(runs):
            seen["cached"] = False
            try:
                row = await one_turn(provider, messages()[0], args.max_tokens)
            except Exception as exc:
                row = {"error": f"{type(exc).__name__}: {str(exc)[:160]}"}
            if seen["cached"]:
                row["cached"] = True
            if i == 0 and ready_ms is not None:
                row["warm_up"] = ready_ms
            rows.append(row)
            print(f"  {spec} run {i + 1}: {row}", file=sys.stderr)
    finally:
        seen["restore"]()
        if server is not None:
            server.close()
        from flick.providers import _http, chatgpt

        await _http.aclose_all()
        await chatgpt.close_all()
    return rows


async def list_models(vendor: str) -> list[str]:
    """The model names the vendor's server lists at /models (an
    OpenAI-compatible server, e.g. a LiteLLM proxy), sorted. The key comes
    from the vendor's environment variable and is sent to that server only."""
    import httpx

    cfg = load_config()
    base = cfg.base_url(vendor)
    if not base:
        raise SystemExit(f'no address for {vendor}: set [base_urls] {vendor} = "https://.../v1" in the config file')
    key = cfg.api_key(vendor)
    headers = {"Authorization": f"Bearer {key}"} if key else {}
    async with httpx.AsyncClient(timeout=15) as client:
        r = await client.get(base + "/models", headers=headers)
    if r.status_code != 200:
        raise SystemExit(f"{vendor}: listing models failed with HTTP {r.status_code}")
    return model_names(r.json())


def model_names(body) -> list[str]:
    """The ids in a /models answer ({"data": [{"id": ...}]}), sorted, each once."""
    rows = body.get("data", []) if isinstance(body, dict) else []
    return sorted({str(r["id"]) for r in rows if isinstance(r, dict) and r.get("id")})


def timed(row: dict) -> bool:
    """A reply from the model itself: no error, and not out of a proxy's cache."""
    return "error" not in row and not row.get("cached")


def right(row: dict) -> bool:
    """Did the reply start with a command line? (The made-up screen can be
    answered several ways, so only the form is checked.)"""
    from flick.commands import parse_line

    try:
        # Prose parses to nothing. An element line is "rejected" here only
        # because no element table is given: it is still a command line.
        return parse_line(row.get("line", "")) is not None
    except Exception:
        return False


def ranking(results: dict[str, list[dict]]) -> str:
    """The specs by median time to the first complete line, fastest first;
    one whose replies were not all command lines is marked."""
    rows = []
    for spec, runs in results.items():
        good = [r for r in runs if timed(r) and r.get("first_line") is not None]
        if good:
            rows.append((statistics.median(r["first_line"] for r in good), spec, all(right(r) for r in good), len(good), len(runs)))
    rows.sort()
    out = ["Fastest first (median ms to the first complete line):"]
    for ms, spec, ok, n, total in rows:
        out.append(f"  {ms:6.0f}  {spec}" + ("" if ok else "  (a reply was not a command line)") + (f"  ({n} of {total} runs)" if n < total else ""))
    failed = [spec for spec, runs in results.items() if all("error" in r for r in runs)]
    if failed:
        out.append("  failed: " + ", ".join(failed))
    return "\n".join(out)


def med(values: list[float]) -> str:
    values = [v for v in values if v is not None]
    return f"{statistics.median(values):.0f}" if values else "-"


def provider_table(results: dict[str, list[dict]], build_ms: float) -> str:
    head = "| Provider | Warm-up (once) | Request to headers | First token | First complete line | Reply done | Runs |"
    out = [head, "|---|---|---|---|---|---|---|"]
    for spec, rows in results.items():
        good = [r for r in rows if timed(r)]
        warm = next((r["warm_up"] for r in rows if "warm_up" in r), None)
        out.append(
            f"| {spec} | {warm if warm is not None else '-'} | {med([r.get('headers') for r in good])} | "
            f"{med([r.get('first_token') for r in good])} | {med([r.get('first_line') for r in good])} | "
            f"{med([r.get('done') for r in good])} | {len(good)} of {len(rows)} |"
        )
    cached = [f"{spec} ({n})" for spec, rows in results.items() if (n := sum(bool(r.get("cached")) for r in rows))]
    if cached:
        out += ["", "From a proxy's cache, not timed: " + ", ".join(cached) + "."]
    out.append("")
    out.append(f"Prompt build: {build_ms:.1f} ms. All other numbers: ms from the request, median.")
    return "\n".join(out)


# -------------------------------------------------------------------------- logs
def log_table(folder: Path) -> str:
    """The clocks the brain logged per command line (telemetry `timing`)."""
    first: dict[str, list[float]] = {}
    later: dict[str, list[float]] = {}
    for path in sorted(folder.glob("*.jsonl")):
        for raw in path.read_text(errors="replace").splitlines():
            try:
                e = json.loads(raw)
            except ValueError:
                continue
            if e.get("type") != "timing" or not e.get("clocks") or e.get("headers_t") is None:
                continue
            into = first if e.get("index") == 1 else later
            for k, v in e["clocks"].items():
                if v is not None:
                    into.setdefault(k, []).append(v)
    names = {
        "observation": "Frame age when the request went out (capture, table)",
        "transport": "Request to the provider's first answer (spawn, network)",
        "inference": "Then to the line's first character (the model)",
        "line": "Then to the end of the line",
        "dispatch": "Line written to input posted (gate, client)",
        "app_response": "Input posted to the screen changing",
        "total": "Frame to screen change",
    }
    n1, n2 = len(first.get("total", [])), len(later.get("total", []))
    out = [f"| Stage | First line of a turn ({n1}) | Later lines ({n2}) |", "|---|---|---|"]

    def cell(values: list[float]) -> str:
        if not values:
            return "-"
        values = sorted(values)
        return f"{statistics.median(values):.0f} ({values[int(0.9 * (len(values) - 1))]:.0f})"

    for key, name in names.items():
        out.append(f"| {name} | {cell(first.get(key, []))} | {cell(later.get(key, []))} |")
    out.append("")
    out.append("ms, median (p90).")
    return "\n".join(out)


# ----------------------------------------------------------------------- connect
async def connect_times(url: str, n: int = 3) -> str:
    import httpx

    cold, warm = [], []
    for _ in range(n):
        async with httpx.AsyncClient(headers={"user-agent": "flick/0.1"}, timeout=10) as c:
            t0 = time.monotonic()
            await c.get(url)
            cold.append((time.monotonic() - t0) * 1000)
            t0 = time.monotonic()
            await c.get(url)
            warm.append((time.monotonic() - t0) * 1000)
    return f"new connection {med(cold)} ms, same connection again {med(warm)} ms (median of {n}, no key sent)"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("specs", nargs="*", help="provider specs (chatgpt:, claude-code:, litellm:MODEL, mock:)")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--max-tokens", type=int, default=MAX_TOKENS, help="reply limit (default %(default)s, as the app)")
    ap.add_argument("--models", metavar="VENDOR", help="list the models VENDOR's server offers (/v1/models) and stop")
    ap.add_argument("--all", metavar="VENDOR", help="time every model VENDOR's server lists (see --match)")
    ap.add_argument("--match", action="append", default=[], help="with --all: only models whose name contains this (repeatable)")
    ap.add_argument("--logs", help="a folder of run logs (log_sessions) to read stage times from")
    ap.add_argument("--connect", help="a URL to time a new and a reused connection to")
    ap.add_argument("--mock-ttft", type=float, default=0.35, help="mock server: seconds before its first token")
    ap.add_argument("--mock-tps", type=float, default=80.0, help="mock server: tokens per second")
    args = ap.parse_args()

    if args.models:
        print("\n".join(asyncio.run(list_models(args.models))))
        return 0
    if args.all:
        names = asyncio.run(list_models(args.all))
        if args.match:
            names = [n for n in names if any(m.lower() in n.lower() for m in args.match)]
        args.specs = list(args.specs) + [f"{args.all}:{n}" for n in names]
        print(f"{len(names)} models from {args.all}", file=sys.stderr)
    msgs, build_ms = messages()
    if args.specs:
        results = {}
        for spec in args.specs:
            results[spec] = asyncio.run(profile(spec, args.runs, args))
        chars = sum(len(m.content) for m in msgs)
        print(provider_table(results, build_ms))
        if len(results) > 1:
            print()
            print(ranking(results))
        print(f"Prompt: {chars} characters ({len(msgs[0].content)} fixed, {len(msgs[1].content)} per turn).")
    if args.logs:
        print()
        print(log_table(Path(args.logs).expanduser()))
    if args.connect:
        print()
        print(asyncio.run(connect_times(args.connect)))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
