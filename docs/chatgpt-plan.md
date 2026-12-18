# The model Flick uses on a ChatGPT plan

With the ChatGPT plan and the model left on "default", Flick asks Codex which
models the plan has (`model/list`) and then:

1. uses **gpt-6.1-terra** when it is on that list, else the plan's own default;
2. asks for the **priority** service tier when the model lists it. Settings >
   Agent > ChatGPT plan > Faster replies turns that off (`flick serve
   --codex-fast-tier off`, config `codex_fast_tier`).

A model the user picked stays the user's. When the service refuses the tier or
the model, Flick drops the tier first, then goes back to the plan's default,
and plans the same turn again; the task does not fail. What worked is kept for
the rest of the session.

The model in use is shown in Settings. The brain reports it once the provider
is ready, as `model` in `computer.label.updated`; a client that does not know
the field ignores it.

## What the tier costs

Codex describes the tiers itself. For terra, priority is "1.5x speed" with no
mention of more usage. For astra it is "2x speed, increased usage". So the
default is fast without using up the plan sooner; a user who picks astra and
leaves the tier on does use more.

## Terra against astra (2026-12-18)

Both on priority, the same brain and the same requests, in a throwaway headless
browser (`benchmarks/page_client.py`, `benchmarks/page_brain.py`). Whole task,
from the request to the end.

| Task | terra: right | terra: median | astra: right | astra: median |
|---|---|---|---|---|
| A form of eight fields, with a slider and a menu | 4 of 4 | 13.7 s | 4 of 4 | 7.3 s |
| 2048, 30 moves | 3 of 3 (score 164 to 172) | 6.8 s | 3 of 3 (172 to 184) | 13.3 s |
| Image editor: black and white | 4 of 4 | 4.7 s | 4 of 4 | 9.4 s |
| Image editor: make it warmer | 4 of 4 | 10.0 s | 4 of 4 | 13.2 s |

Terra is slower on the form: it takes five or more turns where astra takes
three, because it moves a slider one key at a time and opens a menu before it
types in it. It gets the same answer. Nothing it did was wrong often enough to
send a kind of turn to astra.

"2048 right" means the game counted all the moves that could move a tile. One
earlier round is left out: there, focusing the slider clicked its middle and
reset it, which was the test client's fault.

## What Codex does not offer

The plan's models take text and pictures (astra also audio). None takes video,
and Codex's realtime threads take only text and audio. So a live video of the
screen is not possible on the plan today.
