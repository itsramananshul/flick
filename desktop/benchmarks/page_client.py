"""A Flick client whose screen is one page in a headless, throwaway Chrome.

It speaks the real protocol to a real brain (`flick serve`), so the planner
loop, the prompt, the safety gate and the checks run as they do on a desktop,
but nothing shows on the user's screen and no real pointer moves. Frames have
the Mac client's size (at most 1280 px wide), elements come from Chrome's own
accessibility tree, and commands become real mouse and key events in the page.

    python benchmarks/page_client.py --brain ws://127.0.0.1:8799/v1/session \
        --url https://example.com --task "open the More information link" --out DIR

It is a measuring tool, not a client for users: no password mask, so never
point it at a page that holds anyone's data.
"""

from __future__ import annotations

import argparse
import asyncio
import base64
import hashlib
import hmac
import io
import json
import os
import secrets
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

import numpy as np
from PIL import Image
from websockets.asyncio.client import connect

CHROME = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
WIDTH, HEIGHT = 1470, 850  # points, a laptop screen under the browser's own bars
FRAME_W = 1280
FRAME_H = round(HEIGHT * FRAME_W / WIDTH)
SCALE = FRAME_W / WIDTH
ROLES = {
    "button": "AXButton", "link": "AXLink", "checkbox": "AXCheckBox", "radio": "AXRadioButton", "tab": "AXRadioButton",
    "menuitem": "AXMenuItem", "menuitemcheckbox": "AXMenuItem", "menuitemradio": "AXMenuItem", "slider": "AXSlider",
    "spinbutton": "AXIncrementor", "combobox": "AXPopUpButton", "textbox": "AXTextField", "searchbox": "AXSearchField",
    "StaticText": "AXStaticText", "image": "AXImage", "img": "AXImage", "heading": "AXHeading", "switch": "AXSwitch",
    "ColorWell": "AXColorWell", "row": "AXRow", "option": "AXMenuItem",
}  # fmt: skip
READ_ONLY = {"AXStaticText", "AXImage", "AXHeading"}
KEYS = {
    "return": ("Enter", 13, "\r"), "escape": ("Escape", 27, ""), "tab": ("Tab", 9, ""), "space": (" ", 32, " "),
    "backspace": ("Backspace", 8, ""), "delete": ("Backspace", 8, ""), "del": ("Delete", 46, ""),
    "forwarddelete": ("Delete", 46, ""), "up": ("ArrowUp", 38, ""), "down": ("ArrowDown", 40, ""),
    "left": ("ArrowLeft", 37, ""), "right": ("ArrowRight", 39, ""), "home": ("Home", 36, ""), "end": ("End", 35, ""),
    "pageup": ("PageUp", 33, ""), "pagedown": ("PageDown", 34, ""),
}  # fmt: skip
MODS = {"option": 1, "alt": 1, "control": 2, "ctrl": 2, "cmd": 4, "command": 4, "shift": 8}
MOD_KEYS = {1: ("Alt", 18), 2: ("Control", 17), 4: ("Meta", 91), 8: ("Shift", 16)}
EDITING = {"a": "selectAll", "c": "copy", "v": "paste", "x": "cut", "z": "undo"}
PUNCT = {
    ",": 188, ".": 190, "/": 191, ";": 186, "'": 222, "[": 219, "]": 221, "\\": 220, "-": 189, "=": 187, "`": 192,
}  # fmt: skip


class Page:
    """One tab over the DevTools protocol."""

    def __init__(self, ws):
        self.ws, self.n, self.waiting = ws, 0, {}
        self.reader = asyncio.create_task(self._read())

    async def _read(self):
        async for raw in self.ws:
            m = json.loads(raw)
            if m.get("method") == "Page.javascriptDialogOpening":
                asyncio.ensure_future(self("Page.handleJavaScriptDialog", accept=True))
            f = self.waiting.pop(m.get("id"), None)
            if f is not None and not f.done():
                f.set_result(m)

    async def __call__(self, method, **params):
        self.n += 1
        f = self.waiting[self.n] = asyncio.get_running_loop().create_future()
        await self.ws.send(json.dumps({"id": self.n, "method": method, "params": params}))
        m = await asyncio.wait_for(f, 30)
        if "error" in m:
            raise RuntimeError(f"{method}: {m['error'].get('message')}")
        return m["result"]

    async def js(self, expression):
        r = await self("Runtime.evaluate", expression=expression, returnByValue=True, awaitPromise=True)
        return r["result"].get("value")


class Client:
    def __init__(self, page: Page, args):
        self.page, self.a = page, args
        self.t0 = time.monotonic()
        self.seq = 0
        self.mods = 0
        self.button = None
        self.at = (WIDTH / 2, HEIGHT / 2)
        self.nodes: dict = {}  # (role, x, y) -> the page's node
        self.tables: dict[str, dict[int, dict]] = {}
        self.table_key, self.table_id = None, ""
        self.last = None
        self.frame_jpeg = b""
        self.log: list[str] = []
        self.done = asyncio.Event()
        self.state = ""
        self.read_ms: list[float] = []
        self.shooting = asyncio.Lock()

    def now(self):
        return time.monotonic() - self.t0

    def say(self, text):
        line = f"{self.now():7.2f}  {text}"
        self.log.append(line)
        print(line, flush=True)

    async def send(self, type_, **data):
        await self.ws.send(json.dumps({"type": type_, "ts": self.now(), "data": data}))

    # ---------------------------------------------------------------- the screen
    async def shot(self, scale=SCALE, clip=None) -> Image.Image:
        c = clip or {"x": 0, "y": 0, "width": WIDTH, "height": HEIGHT}
        async with self.shooting:  # one at a time: two at different scales mix up
            r = await self.page("Page.captureScreenshot", format="png", clip={**c, "scale": scale / 2 * 1.0})
        return Image.open(io.BytesIO(base64.b64decode(r["data"]))).convert("RGB")

    async def elements(self) -> list[dict]:
        t = time.monotonic()
        out = []
        trees = [None, *self.frames]
        for frame in trees:
            try:
                tree = (await self.page("Accessibility.getFullAXTree", **({"frameId": frame} if frame else {})))["nodes"]
            except Exception:
                continue
            wanted = []
            for node in tree:
                role = ROLES.get((node.get("role") or {}).get("value"))
                if role is None or node.get("ignored") or "backendDOMNodeId" not in node:
                    continue
                props = {p["name"]: p["value"].get("value") for p in node.get("properties", [])}
                name = str((node.get("name") or {}).get("value") or "")
                if role in READ_ONLY and not name.strip():
                    continue
                if role == "AXTextField" and props.get("multiline"):
                    role = "AXTextArea"
                wanted.append((role, name, node, props))
            quads = await asyncio.gather(
                *(self.page("DOM.getContentQuads", backendNodeId=n["backendDOMNodeId"]) for _, _, n, _ in wanted),
                return_exceptions=True,
            )
            for (role, name, node, props), q in zip(wanted, quads):
                if isinstance(q, BaseException) or not q["quads"]:
                    continue
                xs, ys = q["quads"][0][::2], q["quads"][0][1::2]
                x, y, w, h = min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys)
                if w < 2 or h < 2 or not (0 <= x + w / 2 < WIDTH and 0 <= y + h / 2 < HEIGHT):
                    continue
                el = dict(role=role, x=round(x * SCALE), y=round(y * SCALE), w=max(1, round(w * SCALE)), h=max(1, round(h * SCALE)))
                self.nodes[role, el["x"], el["y"]] = node["backendDOMNodeId"]
                if name:
                    el["title" if role not in READ_ONLY else "value"] = name[:120]
                value = (node.get("value") or {}).get("value")
                if value not in (None, "") and role not in READ_ONLY:
                    el["value"] = str(value)[:120]
                for k in ("checked", "pressed"):
                    if k in props and role in ("AXCheckBox", "AXSwitch", "AXRadioButton"):
                        el["value"] = {"true": "1", "false": "0", "mixed": "2"}.get(str(props[k]).lower(), "0")
                if props.get("focused") and role.startswith("AXText"):
                    el["focused"] = True
                if props.get("selected"):
                    el["selected"] = True
                if props.get("disabled"):
                    el["enabled"] = False
                out.append(el)
        out.sort(key=lambda e: (e["role"] in READ_ONLY, e.get("enabled") is False))
        out = out[:150]
        self.read_ms.append((time.monotonic() - t) * 1000)
        return out

    async def frames_loop(self):
        """Frames as the Mac client sends them: on a change, at most 4 a
        second, and one a second anyway; the element table after each change."""
        sent = 0.0
        while not self.done.is_set():
            t = time.monotonic()
            captured = self.now()
            try:
                img = await self.shot()
            except Exception as exc:
                self.say(f"shot failed: {exc}")
                await asyncio.sleep(0.5)
                continue
            px = np.asarray(img, dtype=np.int16)
            rect, changed = [], self.last is None or self.last.shape != px.shape
            if not changed:
                ys, xs = np.nonzero(np.abs(px - self.last).max(axis=2) > 8)
                if len(xs):
                    changed = True
                    rect = [int(xs.min()), int(ys.min()), int(xs.max() - xs.min() + 1), int(ys.max() - ys.min() + 1)]
            if changed or time.monotonic() - sent > 1.0:
                sent, self.last = time.monotonic(), px
                buf = io.BytesIO()
                img.save(buf, "JPEG", quality=70)
                self.frame_jpeg = buf.getvalue()
                self.seq += 1
                await self.send(
                    "media.frame.meta", seq=self.seq, width=img.width, height=img.height, display=1, scale=2,
                    changed_rect=rect, captured=captured,
                )  # fmt: skip
                await self.ws.send(struct.pack(">BdI", 1, self.now(), self.seq) + self.frame_jpeg)
                await self.send_table(img)
            await asyncio.sleep(max(0.02, 0.25 - (time.monotonic() - t)))

    async def send_table(self, img):
        els = await self.elements()
        key = json.dumps(els)
        size = [img.width, img.height]
        if key == self.table_key:
            await self.send("ax.elements", table=self.table_id, frame_seq=self.seq, frame=size, unchanged=True)
            return
        self.table_key, self.table_id = key, f"e{len(self.tables) + 1}"
        for i, el in enumerate(els, 1):
            el["n"] = i
        self.tables[self.table_id] = {el["n"]: el for el in els}
        await self.send("ax.elements", table=self.table_id, frame_seq=self.seq, frame=size, elements=els, truncated=False)

    # ----------------------------------------------------------------- the input
    async def mouse(self, kind, x, y, **kw):
        self.at = (x, y)
        await self.page("Input.dispatchMouseEvent", type=kind, x=x, y=y, modifiers=self.mods, **kw)

    async def click(self, x, y, button="left", count=1):
        await self.mouse("mouseMoved", x, y)
        for n in range(1, count + 1):
            await self.mouse("mousePressed", x, y, button=button, clickCount=n, buttons=2 if button == "right" else 1)
            await asyncio.sleep(0.03)
            await self.mouse("mouseReleased", x, y, button=button, clickCount=n)

    async def key(self, keys):
        mods, names = self.mods, []
        for k in keys:
            if k in MODS:
                mods |= MODS[k]
            else:
                names.append(k)
        extra = [b for b in MOD_KEYS if mods & b and not self.mods & b]
        held = self.mods
        for b in extra:
            held |= b
            await self.page("Input.dispatchKeyEvent", type="rawKeyDown", key=MOD_KEYS[b][0], code=MOD_KEYS[b][0] + "Left", windowsVirtualKeyCode=MOD_KEYS[b][1], modifiers=held)
        for k in names:
            if k in KEYS:
                key, code, text = KEYS[k]
            elif k[0] == "f" and k[1:].isdigit():
                key, code, text = k.upper(), 111 + int(k[1:]), ""
            else:
                key, code, text = k, PUNCT.get(k) or ord(k.upper()[0]), k
            if mods & 8 and len(key) == 1:
                key = key.upper()
            if mods & 7:
                text = ""
            p = dict(key=key, windowsVirtualKeyCode=code, modifiers=mods)
            if len(k) == 1 and k.isalpha():
                p["code"] = f"Key{k.upper()}"
            elif len(k) == 1 and k.isdigit():
                p["code"] = f"Digit{k}"
            cmds = [EDITING[k]] if mods & 4 and k in EDITING else []
            if mods == 12 and k == "z":
                cmds = ["redo"]
            await self.page("Input.dispatchKeyEvent", type="keyDown" if text else "rawKeyDown", **p, **({"text": text} if text else {}), commands=cmds)
            await self.page("Input.dispatchKeyEvent", type="keyUp", **p)
        for b in reversed(extra):
            held &= ~b
            await self.page("Input.dispatchKeyEvent", type="keyUp", key=MOD_KEYS[b][0], code=MOD_KEYS[b][0] + "Left", windowsVirtualKeyCode=MOD_KEYS[b][1], modifiers=held)

    async def type(self, text):
        for ch in text:
            if ch == "\n":
                await self.key(["return"])
            else:
                await self.page("Input.dispatchKeyEvent", type="keyDown", text=ch, key=ch)
                await self.page("Input.dispatchKeyEvent", type="keyUp", key=ch)
            await asyncio.sleep(0.005)

    async def run(self, cmd) -> str | None:
        """Run one wire line; the error code, or None."""
        line = cmd["line"]
        verb, _, rest = line.partition(" ")
        pts = [float(v) / SCALE for v in rest.split() if v.lstrip("-").replace(".", "", 1).isdigit()]
        if el := cmd.get("element"):
            e = self.tables.get(el["table"], {}).get(el["n"])
            if e is None:
                return "stale_target"
            x, y = (e["x"] + e["w"] / 2) / SCALE, (e["y"] + e["h"] / 2) / SCALE
            now = [v for v in self.tables[self.table_id].values() if v["role"] == e["role"] and v.get("title", v.get("value")) == e.get("title", e.get("value"))]
            if not any(abs(v["x"] - e["x"]) < 5 and abs(v["y"] - e["y"]) < 5 for v in now):
                if len(now) != 1:
                    return "stale_target"
                x, y = (now[0]["x"] + now[0]["w"] / 2) / SCALE, (now[0]["y"] + now[0]["h"] / 2) / SCALE
            if verb == "focus" and e["role"] in ("AXSlider", "AXPopUpButton", "AXComboBox"):
                # As the Mac client does: focus it where the app allows that.
                # A click in the middle of a slider would also set it.
                await self.page("DOM.focus", backendNodeId=self.nodes[e["role"], e["x"], e["y"]])
            elif verb in ("press", "focus", "select"):
                await self.click(x, y)
            elif verb == "type":
                await self.click(x, y)
                await asyncio.sleep(0.12)
                if e["role"] != "AXTextArea":
                    await self.key(["cmd", "a"])
                await self.type(json.loads(rest[rest.index('"'):]))
            elif verb != "set":
                return "bad_command"
            if verb != "set":
                return None
        if verb == "move":
            if self.button:
                x0, y0 = self.at
                for i in range(1, 6):
                    await self.mouse("mouseMoved", x0 + (pts[0] - x0) * i / 5, y0 + (pts[1] - y0) * i / 5, button=self.button, buttons=1)
                    await asyncio.sleep(0.01)
            else:
                await self.mouse("mouseMoved", pts[0], pts[1])
        elif verb == "click":
            words = rest.split()
            button = next((w for w in words if w in ("right", "middle")), "left")
            count = next((int(w[1:]) for w in words if w[:1] == "x" and w[1:].isdigit()), 1)
            await self.click(pts[0], pts[1], button, count)
        elif verb == "double":
            await self.click(pts[0], pts[1], count=2)
        elif verb == "drag":
            x1, y1, x2, y2 = pts[:4]
            await self.mouse("mouseMoved", x1, y1)
            await self.mouse("mousePressed", x1, y1, button="left", clickCount=1, buttons=1)
            for i in range(1, 16):
                await self.mouse("mouseMoved", x1 + (x2 - x1) * i / 15, y1 + (y2 - y1) * i / 15, button="left", buttons=1)
                await asyncio.sleep(0.015)
            await self.mouse("mouseReleased", x2, y2, button="left", clickCount=1)
        elif verb == "scroll":
            await self.mouse("mouseWheel", pts[0], pts[1], deltaX=pts[2], deltaY=pts[3])
        elif verb == "type":
            await self.type(json.loads(rest))
        elif verb == "press":
            await self.key([k.strip() for k in rest.strip().split("+")])
        elif verb in ("hold", "release"):
            what = rest.split()
            if what[0] == "mouse":
                self.button = what[1] if len(what) > 1 and verb == "hold" else ("left" if verb == "hold" else None)
                await self.mouse("mousePressed" if verb == "hold" else "mouseReleased", *self.at, button="left", clickCount=1)
            else:
                bit = MODS.get(what[0], 0)
                self.mods = self.mods | bit if verb == "hold" else self.mods & ~bit
                key, code = MOD_KEYS[bit]
                await self.page("Input.dispatchKeyEvent", type="rawKeyDown" if verb == "hold" else "keyUp", key=key, windowsVirtualKeyCode=code, modifiers=self.mods)
        elif verb == "open":
            target = json.loads(rest)
            if not target.startswith(("http://", "https://")):
                return None if self.a.pretend_open else "open_not_found"
            await self.page("Page.navigate", url=target)
        elif verb == "wait":  # as the real clients do; newer brains wait themselves
            await asyncio.sleep(min(int(rest or 0), 10000) / 1000)
        elif verb == "set":  # the page says what the control did: window.setValue(name, value) -> [error, shown]
            n, value = rest.split(" ", 1)
            row = next((r for r in self.tables.get(self.table_id, {}).values() if r["n"] == int(n[1:])), None)
            err, shown = await self.page.js(f"window.setValue({json.dumps((row or {}).get('title') or '')},{value})")
            self.shown = shown
            return err
        elif verb == "media":  # window.media(play) -> [error, what it found]
            err, _ = await self.page.js(f"window.media?window.media({json.dumps(rest.startswith('play'))}):['no_player','']")
            return err
        elif verb == "menu":  # a page that plays an app has its own: window.menu(path) -> null or the error
            return await self.page.js(f"window.menu?window.menu({rest}.split(' > ')):'menu_not_found'")
        elif verb in ("inspect", "say", "done", "note", "copy"):
            pass
        else:
            return "bad_command"
        return None

    async def read_video(self, d):
        """Answer `video.query` with the Mac client's own reader, from the file the page's one stands for."""
        q = json.dumps({**d, "path": self.a.video})
        p = await asyncio.create_subprocess_exec(self.a.flick_client, "video", q, stdout=-1, stderr=-1)
        out, said = await p.communicate()
        self.say(f"video {d.get('count')} {d.get('start')}..{d.get('end')}{' sound' if d.get('sound') else ''}: {said.decode().strip()}")
        await self.send("video.result", **json.loads(out))

    async def read_screen(self, d):
        """Answer `screen.query` as the Mac client does: native pixels of the
        region, and the text Vision finds in it."""
        x, y, w, h = d.get("region") or [0, 0, FRAME_W, FRAME_H]
        clip = dict(x=x / SCALE, y=y / SCALE, width=w / SCALE, height=h / SCALE)
        img = await self.shot(2.0, clip)
        out: dict = {"query_id": d["query_id"], "frame_seq": self.seq, "frame": [FRAME_W, FRAME_H]}
        if d.get("text") and self.a.flick_client:
            with tempfile.NamedTemporaryFile(suffix=".png") as f:
                img.save(f.name)
                t = time.monotonic()
                p = await asyncio.create_subprocess_exec(self.a.flick_client, "read-text", f.name, stdout=subprocess.PIPE)
                raw, _ = await p.communicate()
                self.say(f"screen text: {1000 * (time.monotonic() - t):.0f} ms")
            k = w / img.width
            out["texts"] = [
                dict(text=t["text"], x=round(x + t["x"] * k), y=round(y + t["y"] * k), w=max(1, round(t["w"] * k)), h=max(1, round(t["h"] * k)))
                for t in json.loads(raw or b"[]")
            ]
        if d.get("image"):
            buf = io.BytesIO()
            img.save(buf, "JPEG", quality=85)
            out["image"] = dict(jpeg=base64.b64encode(buf.getvalue()).decode(), width=img.width, height=img.height)
        await self.send("screen.result", **out)

    async def receive(self):
        async for raw in self.ws:
            if isinstance(raw, bytes):
                continue
            m = json.loads(raw)
            d, kind = m.get("data", {}), m["type"]
            if kind == "session.created":
                self.created.set()
            elif kind == "computer.commands":
                for cmd in d["cmds"]:
                    try:
                        error = await self.run(cmd)
                    except Exception as exc:
                        error = f"{type(exc).__name__}: {exc}"
                    self.say(f"{cmd['line']}" + (f"   -> {error}" if error else ""))
                    r = dict(cmd_id=cmd["cmd_id"], ok=error is None, at=self.now())
                    if error:
                        r["error"] = error
                    elif cmd["line"].startswith("set #"):
                        r["observed"] = dict(field_value=self.shown)
                    await self.send("computer.command.results", results=[r])
            elif kind == "ax.query":
                # A page that plays a desktop says what is at a point (window.at), as the Mac client does.
                at = d.get("at")
                el = await self.page.js(f"window.at?window.at({at[0] / SCALE},{at[1] / SCALE}):null") if at and self.a.hits else None
                if el:
                    el.update(x=int(at[0]) - 5, y=int(at[1]) - 5, w=10, h=10)
                await self.send("ax.result", query_id=d["query_id"], app="Google Chrome", elements=[el] if el else [], frame=[FRAME_W, FRAME_H])
            elif kind == "menus.query":
                entries = await self.page.js("window.menus?window.menus():[]")
                await self.send("menus.result", query_id=d["query_id"], app=self.a.front, entries=entries or [])
            elif kind == "context.query":
                await self.send("context.result", query_id=d["query_id"], app=self.a.front, **(await self.page.js("window.context?window.context():{}") or {}))
            elif kind == "video.query":
                asyncio.ensure_future(self.read_video(d))
            elif kind == "screen.query":
                asyncio.ensure_future(self.read_screen(d))
            elif kind == "confirm.request":
                self.say(f"ASKED: {d['summary']}")
                await self.send("confirm.reply", confirm_id=d["confirm_id"], approved=self.a.approve)
            elif kind == "say":
                self.say(f"say: {d.get('text')}")
            elif kind == "error":
                self.say(f"error: {json.dumps(d)[:300]}")
            elif kind == "task.updated" and d["state"] in ("done", "stopped") and self.started:
                self.state = d["state"]
                self.say(f"task {d['state']}: {d.get('notes')}")
                self.done.set()

    async def drive(self):
        a = self.a
        self.created = asyncio.Event()
        self.started = False
        self.frames = []
        async with connect(a.brain, max_size=None, proxy=None) as ws:
            self.ws = ws
            receiver = asyncio.create_task(self.receive())
            caps = ["ax.query", "ax.elements"] + (["ax.hit"] if a.hits else []) + (["screen.read"] if a.screen_read else []) + (["menus", "context", "set", "media"] if a.menus else []) + (["video"] if a.video else [])
            owner = {}
            if a.token:
                nonce = secrets.token_hex(32)
                mac = hmac.new(a.token.encode(), b"flick owner app\n" + nonce.encode(), hashlib.sha256)
                owner = dict(owner_nonce=nonce, owner_proof=mac.hexdigest())
            await self.send(
                "session.create", **owner, client="page-client/1", mode="drive", modes=["drive"], drive_consent=True, capture="screen",
                platform="macos", confirmations=not a.full_access, capabilities=caps, app_notes=False,
                displays=[dict(id=1, width_pt=WIDTH, height_pt=HEIGHT, scale=2, origin=[0, 0])],
            )  # fmt: skip
            await asyncio.wait_for(self.created.wait(), 15)
            await self.send(
                "client.state", held=[], frontmost_app=self.a.front,
                frontmost_bundle="com.google.Chrome" if self.a.front == "Google Chrome" else "test.page",
                pointer=dict(x=10, y=10), drive_consent=True,
            )  # fmt: skip
            if a.memory:
                await self.send("memory.set", text="", on=True)
            loop = asyncio.create_task(self.frames_loop())
            await asyncio.sleep(2.0)
            out = Path(a.out)
            out.mkdir(parents=True, exist_ok=True)
            for i, task in enumerate(a.task):
                self.done.clear() if i else None
                if i:
                    loop = asyncio.create_task(self.frames_loop())
                (await self.shot(2.0)).save(out / f"{i}-before.png")
                self.say(f"TASK: {task}")
                start = self.now()
                self.started = True
                await self.send("input.text.append", text=task)
                try:
                    await asyncio.wait_for(self.done.wait(), a.timeout)
                except TimeoutError:
                    self.say("timeout")
                    self.state = "timeout"
                    self.done.set()
                self.say(f"RESULT {self.state} after {self.now() - start:.1f} s")
                await asyncio.sleep(0.8)
                (await self.shot(2.0)).save(out / f"{i}-after.png")
                if a.check:
                    self.say(f"CHECK {json.dumps(await self.page.js(a.check))}")
                await loop
            (out / "client.log").write_text("\n".join(self.log) + "\n")
            receiver.cancel()


async def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--brain", default="ws://127.0.0.1:8799/v1/session")
    p.add_argument("--url", required=True)
    p.add_argument("--task", action="append", required=True, help="repeat for several tasks in one page")
    p.add_argument("--out", required=True)
    p.add_argument("--ready", default="", help="JS that is true once the page can be used")
    p.add_argument("--setup", default="", help="JS to run before the first task")
    p.add_argument("--check", default="", help="JS whose value is logged after each task")
    p.add_argument("--wait", type=float, default=4.0, help="seconds to wait after the page is ready")
    p.add_argument("--timeout", type=float, default=240)
    p.add_argument("--full-access", action="store_true", help="never ask; otherwise questions are declined")
    p.add_argument("--approve", action="store_true", help="answer yes to every question")
    p.add_argument("--front", default="Google Chrome", help="the app the brain is told is in front")
    p.add_argument("--menus", action="store_true", help="the page plays an app with menus (window.menus(), window.menu(path), window.context())")
    p.add_argument("--video", default="", help="the file that stands for the video of the page's window.context() (needs --flick-client)")
    p.add_argument("--memory", action="store_true", help="say that Memory is on (ways that worked are kept in the brain's data folder)")
    p.add_argument("--hits", action="store_true", help="answer what is at a point from the page's window.at(x, y)")
    p.add_argument("--pretend-open", action="store_true", help='`open "App"` says it worked and opens nothing')
    p.add_argument("--screen-read", action="store_true", help="offer screen.read (text and zoom)")
    p.add_argument("--flick-client", default="", help="the Mac flick-client binary, for its text reader")
    p.add_argument("--token", default=os.environ.get("FLICK_PAGE_TOKEN", ""), help="the brain's FLICK_OWNER_TOKEN")
    p.add_argument("--chrome", default=CHROME)
    a = p.parse_args()
    # A separate process owns Chrome. Even SIGKILL closes our pipe to it.
    owner = Path(__file__).with_name("page_browser.py")
    chrome = subprocess.Popen(
        [sys.executable, "-I", str(owner), a.chrome, "--headless=new", "--remote-debugging-port=0", "--no-first-run",
         "--no-default-browser-check", "--disable-extensions", "--use-mock-keychain", "--mute-audio", "--force-renderer-accessibility",
         f"--window-size={WIDTH},{HEIGHT}", "--force-device-scale-factor=2", "--enable-unsafe-swiftshader", "about:blank"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, start_new_session=True,
    )  # fmt: skip
    try:
        assert chrome.stdout is not None
        profile = chrome.stdout.readline().strip()
        if not profile:
            raise RuntimeError("Could not start the test browser")
        port_file = Path(profile) / "DevToolsActivePort"
        for _ in range(100):
            if port_file.exists() and port_file.read_text().strip():
                break
            await asyncio.sleep(0.1)
        port = port_file.read_text().split()[0]
        tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json"))
        tab = next(t for t in tabs if t["type"] == "page")
        async with connect(tab["webSocketDebuggerUrl"], max_size=None, proxy=None) as ws:
            page = Page(ws)
            for domain in ("Page", "DOM", "Accessibility", "Runtime"):
                await page(f"{domain}.enable")
            await page("Emulation.setDeviceMetricsOverride", width=WIDTH, height=HEIGHT, deviceScaleFactor=0, mobile=False)
            await page("Emulation.setFocusEmulationEnabled", enabled=True)
            await page("Page.navigate", url=Path(a.url[1:]).read_text().strip() if a.url.startswith("@") else a.url)
            for _ in range(120):
                await asyncio.sleep(0.5)
                if await page.js(a.ready or "document.readyState === 'complete'"):
                    break
            if a.setup:
                await page.js(a.setup)
            await asyncio.sleep(a.wait)
            await Client(page, a).drive()
    finally:
        chrome.communicate(timeout=15)


if __name__ == "__main__":
    asyncio.run(main())
