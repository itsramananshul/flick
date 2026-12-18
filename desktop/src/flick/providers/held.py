"""A planner asked early, whose reply waits.

The brain can start planning a request before the user has finished saying
it: speech-to-text has the words in the pause at the end, a few hundred
milliseconds before the recording ends (audio/early.py). The request goes to
the model then, and this wrapper holds everything the model writes back
until `commit` is set, which the session does once the finished recording
turned out to be those same words. Until then no line reaches the parser,
the safety gate or the client, so nothing can run, show or be said. If the
user went on talking, the session cancels the run and nothing ever comes
out (server/session.py, Speculation).

Everything else (name, timing, coordinate space, a router's lane) is the
wrapped provider's own.
"""

from __future__ import annotations

import asyncio
from typing import AsyncIterator, Sequence

from .base import Frame, Message, ToolSpec


class HeldProvider:
    def __init__(self, inner):
        self.inner = inner
        self.commit = asyncio.Event()
        self.asked = False  # a request went out while the reply was still held

    def __getattr__(self, name):
        # Only for what this class does not define: name, timing,
        # coordinate_space, supports_images, route, failed, why, warm...
        return getattr(self.inner, name)

    def open_task(self):
        """One open turn per task (chatgpt.PlanTask), behind this hold: the
        brain plans with what this returns, so it must never be the inner one."""
        opener = getattr(self.inner, "open_task", None)
        kept = opener() if callable(opener) else None
        if kept is None:
            return None
        self.inner = kept  # its close and the rest are reached through __getattr__
        return self

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        inner = self.inner.stream(messages, images=images, tools=tools, max_tokens=max_tokens)
        if self.commit.is_set():
            async for chunk in inner:
                yield chunk
            return
        self.asked = True
        queue: asyncio.Queue = asyncio.Queue()

        async def pump() -> None:
            try:
                async for chunk in inner:
                    queue.put_nowait((chunk, None))
                queue.put_nowait((None, None))
            except Exception as exc:  # handed to the reader, where the brain expects it
                queue.put_nowait((None, exc))

        task = asyncio.get_running_loop().create_task(pump())
        try:
            await self.commit.wait()
            while True:
                chunk, exc = await queue.get()
                if exc is not None:
                    raise exc
                if chunk is None:
                    return
                yield chunk
        finally:
            if not task.done():
                task.cancel()
            await asyncio.gather(task, return_exceptions=True)
            aclose = getattr(inner, "aclose", None)
            if aclose is not None:
                try:
                    await aclose()
                except Exception:
                    pass
