"""Two planners for one task: a fast one for simple steps, the user's own
for everything else.

The user's chosen provider (`provider`) stays what plans their tasks. When
they also name a `fast_provider`, a turn the brain judges simple (a short
request, the screen as a rich element list, no screenshot needed, nothing
gone wrong so far) goes to the fast one first. The brain decides per turn
(`Brain._fast_turn`) and calls `route()`; this class only carries it out and
falls back:

- The fast model fails, says it is busy, or writes nothing in time, before
  any of its reply went out: the same turn goes to the user's provider at
  once. Nothing ran, so nothing can run twice.
- It fails after part of its reply went out: the turn ends there with what
  it wrote (those lines may have run already), and `failed` tells the brain
  to plan the rest with the user's provider.

Both write coordinates in the user's provider's space: the brain's parser
and the element list have one space per task.
"""

from __future__ import annotations

import asyncio
import time
from typing import AsyncIterator, Sequence

import httpx

from .base import Frame, Message, ProviderError, StreamTiming, ToolSpec

# The fast model's first text must arrive within this long, or the turn goes
# to the user's provider. A fast model that takes longer than the strong one
# usually does is not worth waiting for.
FIRST_TEXT_S = 2.5


# A fast server that is down costs every simple task its wait (up to
# FIRST_TEXT_S when it stays silent). After this many failures in a row it is
# left out for REST_S, then tried once more: one more failure rests it again.
REST_AFTER = 2
REST_S = 60.0


class Rest:
    """How the fast model has done lately, kept across tasks (one per name)."""

    def __init__(self) -> None:
        self.failures = 0
        self.until = 0.0

    def resting(self) -> bool:
        return time.monotonic() < self.until

    def note(self, ok: bool) -> None:
        self.failures = 0 if ok else self.failures + 1
        if self.failures >= REST_AFTER:
            self.until = time.monotonic() + REST_S


_rests: dict[str, Rest] = {}


class RoutedProvider:
    supports_audio_in = False

    def __init__(self, fast, strong, first_text_s: float = FIRST_TEXT_S, rest: Rest | None = None):
        self.fast = fast
        self.strong = strong
        self.rest = rest if rest is not None else _rests.setdefault(str(getattr(fast, "name", "")), Rest())
        self.first_text_s = first_text_s
        self.supports_images = getattr(strong, "supports_images", True)
        # One space for the whole task: the user's provider's.
        self.coordinate_space = getattr(strong, "coordinate_space", "pixels")
        self.lane = "strong"  # which one the next stream() asks first
        self.used = "strong"  # which one wrote the last reply
        self.failed = False  # the fast model failed on the last turn (before or after it wrote)
        self.why = ""  # one line for the log when it did
        self.fast_ms: float | None = None  # how long the fast try took before the fallback

    @property
    def name(self) -> str:
        return (self.fast if self.used == "fast" else self.strong).name

    @property
    def timing(self) -> StreamTiming | None:
        return getattr(self.fast if self.used == "fast" else self.strong, "timing", None)

    @property
    def model_used(self) -> str:
        """The user's own planner's real model, when it says (chatgpt.py)."""
        return "" if self.used == "fast" else getattr(self.strong, "model_used", "")

    def route(self, fast: bool) -> str:
        """Pick the planner for the next turn; returns its lane name."""
        self.lane = self.used = "fast" if fast and not self.rest.resting() else "strong"
        self.failed = False
        self.why = ""
        self.fast_ms = None
        return self.lane

    def open_task(self):
        """The user's own planner may keep one turn open for the task
        (chatgpt.PlanTask); the fast one still takes its steps."""
        opener = getattr(self.strong, "open_task", None)
        kept = opener() if callable(opener) else None
        if kept is None:
            return None
        self.strong = kept
        return self

    def close(self) -> None:
        close = getattr(self.strong, "close", None)
        if callable(close):
            close()

    async def warm(self) -> None:
        """Get both ready (a connection, a local process). Failures are left
        for the first request, as for a single provider."""

        async def one(p) -> None:
            warm = getattr(p, "warm", None)
            if callable(warm):
                await warm()

        await asyncio.gather(one(self.fast), one(self.strong), return_exceptions=True)

    async def stream(
        self,
        messages: list[Message],
        *,
        images: Sequence[Frame] = (),
        tools: Sequence[ToolSpec] = (),
        max_tokens: int = 800,
    ) -> AsyncIterator[str]:
        if self.lane == "fast":
            sent = False
            t0 = time.monotonic()
            stream = self.fast.stream(messages, images=images, tools=tools, max_tokens=max_tokens)
            try:
                first = True
                while True:
                    try:
                        if first:
                            # The deadline is on the read, never around the
                            # yield: a timeout there would cancel the brain.
                            async with asyncio.timeout(self.first_text_s):
                                chunk = await anext(stream)
                        else:
                            chunk = await anext(stream)
                    except StopAsyncIteration:
                        break
                    if chunk:
                        first = False
                        sent = sent or bool(chunk.strip())
                        yield chunk
                if sent:
                    self.rest.note(True)
                    return
                self.why = "the fast model wrote nothing"
            except TimeoutError:
                self.why = f"the fast model wrote nothing within {self.first_text_s:g} s"
            except ProviderError as exc:
                self.why = f"the fast model failed: {str(exc)[:160]}"
            except (httpx.HTTPError, OSError, ValueError) as exc:  # no connection, a dropped one, a bad reply
                self.why = f"the fast model failed: {type(exc).__name__}"
            finally:
                aclose = getattr(stream, "aclose", None)
                if aclose is not None:
                    try:
                        await aclose()
                    except Exception:
                        pass
            self.failed = True
            self.rest.note(False)
            self.fast_ms = (time.monotonic() - t0) * 1000
            if sent:
                return  # what it wrote stands; the brain plans the rest with the user's provider
            self.used = "strong"
        async for chunk in self.strong.stream(messages, images=images, tools=tools, max_tokens=max_tokens):
            yield chunk


_CONNECTORS = (
    "and", "then", "after", "before", "while", "until", "unless", "if", "every", "each", "all", "both",
    "compare", "summarize", "summarise", "summary", "explain", "why", "how", "which", "best", "cheapest",
    "write", "draft", "reply", "fill", "book", "order", "buy", "send", "delete", "plan",
)  # fmt: skip
SIMPLE_MAX_WORDS = 14


def simple_request(text: str) -> bool:
    """A short, single-step request ("click the sign in button", "open the
    downloads page", "turn on dark mode"): at most SIMPLE_MAX_WORDS words and
    none that make it a chain of steps, a judgement, a piece of writing, or
    something Auto asks about. Everything else is the user's provider's."""
    words = [w.strip(".,;:!?\"'()").lower() for w in (text or "").split()]
    words = [w for w in words if w]
    if not words or len(words) > SIMPLE_MAX_WORDS:
        return False
    return not any(w in _CONNECTORS for w in words)
