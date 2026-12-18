"""Flick Link through a real brain session (docs/link.md): a paired desktop
runs a task in this brain, and this brain sends the user's "on Studio PC, ..."
to that desktop, mirrors its confirmation, speaks its result and stops it.

Instant commands only (no model, no key); servers on 127.0.0.1; secrets in
memory; Bonjour off so nothing is multicast.
"""

from __future__ import annotations

import asyncio
import json
import socket
import uuid
from contextlib import asynccontextmanager
from io import BytesIO

from PIL import Image

from flick.config import Config
from flick.link.__main__ import invite
from flick.link.client import join
from flick.link.runtime import running
from flick.link.state import Home
from flick.link.vault import MemoryVault
from flick.server import Hub
from flick.server.session import HEADER
from test_link import Node
from ws_test_server import APP_OWNER_TOKEN, owner_fields, socket_dir, ws_connection


def frame(seq=17):
    buf = BytesIO()
    Image.new("RGB", (128, 96), "white").save(buf, "JPEG")
    return HEADER.pack(1, 0.5, seq) + buf.getvalue()


async def send(ws, kind, **data):
    await ws.send(json.dumps(dict(type=kind, data=data)))


async def until(ws, kind, timeout=5, **fields):
    async with asyncio.timeout(timeout):
        while True:
            event = json.loads(await ws.recv())
            if event["type"] == kind and fields.items() <= event["data"].items():
                return event["data"]


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


@asynccontextmanager
async def brain(tmp_path):
    """This brain with one app session (dry-run) and Link on at 127.0.0.1."""
    home = Home(tmp_path / "brain", MemoryVault())
    with home.edit() as st:
        st["node"]["name"] = "Mac"
        st["enabled"] = True
        st["port"] = free_port()
    config = Config(provider="openai:gpt-6-luna", decider="openai:gpt-6-luna", stt="fake:search")
    hub = Hub(config, owner_token=APP_OWNER_TOKEN)
    with socket_dir() as tmp:
        async with ws_connection(hub.websocket, tmp + "/ws") as ws:
            await send(ws, "session.create", mode="dry-run", modes=["dry-run", "drive"],
                       drive_consent=True, **owner_fields(),
                       displays=[dict(id=7, width_pt=64, height_pt=48, scale=2, origin=[100, 50])])
            await until(ws, "computer.label.updated", label="Listening")
            await ws.send(frame())
            await send(ws, "media.frame.meta", seq=17, display=7)
            s = next(iter(hub.sessions))
            await s.ring.wait_first()
            async with running(hub, home, host="127.0.0.1", bonjour=False) as rt:
                await rt.sync()
                assert rt.enabled
                yield ws, s, rt, home


def test_a_paired_desktop_runs_an_instant_task_in_this_brain(tmp_path):
    async def run():
        async with brain(tmp_path) as (ws, s, rt, home):
            pc = await Node(tmp_path, "Studio PC").start()
            try:
                await join(pc.home, "127.0.0.1", invite(home)["code"], port=home.load()["port"],
                           hosts=["127.0.0.1"])
                mac_id = home.load()["node"]["id"]
                task = str(uuid.uuid4())
                remote = pc.desktop(mac_id)
                assert (await remote.call("run", dict(id=task, text="scroll down")))["state"] == "active"
                c = (await until(ws, "computer.commands"))["cmds"][0]
                assert c["line"] == "scroll 64 48 0 360" and c["mode"] == "dry-run"
                await send(ws, "computer.command.results", results=[dict(cmd_id=c["cmd_id"], at=1, ok=True)])
                await asyncio.wait_for(s.job, 2)
                st = await remote.call("status", dict(id=task))
                assert st["state"] == "done" and st["message"] == "Done"
                # A task from the link is the MCP kind: never the user's.
                assert all(t.id not in s.user_tasks for t in s.tasks.list())
            finally:
                await pc.close()

    asyncio.run(run())


def test_the_user_sends_a_task_to_another_desktop_and_hears_the_result(tmp_path):
    async def run():
        async with brain(tmp_path) as (ws, s, rt, home):
            pc = await Node(tmp_path, "Studio PC").start()
            try:
                await join(pc.home, "127.0.0.1", invite(home)["code"], port=home.load()["port"], hosts=["127.0.0.1"])
                await send(ws, "input.text.append", text="On Studio PC, open Notepad")
                for _ in range(100):
                    if pc.runner.current:
                        break
                    await asyncio.sleep(0.05)
                local = pc.runner.current
                assert pc.runner.tasks[local]["title"] == "open Notepad"
                pc.runner.tasks[local]["notes"].append("Opening Notepad")
                pc.runner.asking = [dict(confirm_id="c9", summary="press return (send)")]
                ask = await until(ws, "confirm.request")
                assert ask["summary"] == "On Studio PC: press return (send)"
                await send(ws, "confirm.reply", confirm_id=ask["confirm_id"], approved=True)
                for _ in range(100):
                    if pc.runner.answers:
                        break
                    await asyncio.sleep(0.05)
                assert pc.runner.answers == [("c9", True)]
                pc.runner.finish(local, "done", "Notepad is open")
                said = await until(ws, "say")
                assert said["text"] == "Notepad is open"
                await asyncio.wait_for(s.job, 3)
                notes = s.tasks.notes(s.tasks.list()[-1].id)
                assert "On Studio PC: Opening Notepad" in notes and notes[-1] == "Notepad is open"

                # Esc twice here stops the task over there.
                await send(ws, "input.text.append", text="on studio pc open Paint")
                for _ in range(100):
                    if pc.runner.current:
                        break
                    await asyncio.sleep(0.05)
                local = pc.runner.current
                await asyncio.sleep(0.8)  # the relay is polling
                await send(ws, "computer.input.nack", scope="escape", released=[])
                for _ in range(100):
                    if pc.runner.tasks[local]["state"] == "stopped":
                        break
                    await asyncio.sleep(0.05)
                assert pc.runner.tasks[local]["state"] == "stopped"

                # Unknown devices are said, never run here instead.
                await send(ws, "input.text.append", text="on the iPhone, open Notes")
                err = await until(ws, "error", code="link")
                assert err["message"] == "No iPhone is paired with this device."
            finally:
                await pc.close()

    asyncio.run(run())
