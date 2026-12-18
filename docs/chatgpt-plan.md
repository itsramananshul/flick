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
is ready, and again after a task when it has changed, as `model` in
`computer.label.updated`; a client that does not know the field ignores it.

The list is kept between starts (`chatgpt-models.json` in the data folder): the
last good one is used at once and asked for again in the background. An empty or
late answer is never kept; the step then runs on the plan's default and the next
one looks again.

## Before the first step

The brain starts Codex when it starts itself, and again when the process has
gone, so a request does not wait for it. Which features to turn off is asked
once per Codex build (`chatgpt-features.json`), not once per request.

Only the first step of a task, which opens a new thread, is ever silent for many
seconds: of 162 first steps 9 took over 4 s to the first line and 3 over 8 s; of
687 later steps in an open turn none took over 5.2 s. So when a first step has
written nothing for 4 s, Flick asks a second time and uses whichever answers
first. The other one is stopped before any line is passed on, so no line can run
twice. It costs one more request in about one task in twenty.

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

## One open turn per task

Flick used to start a new Codex thread for every step and send everything
again: the rules, the task, the screen. Now a task keeps one Codex turn open
(`chatgpt.PlanTask`). The model calls Flick's tool with its next lines; the
answer to that call is the screen after they ran. A new picture is steered into
the running turn (`turn/steer`). An element list that did not change is named,
not repeated.

Ten steps on a test page, half of them readable only in the picture, terra on
priority, 3 runs each (1 run for the variant that failed), all ten steps right
unless noted:

| How | First command, after the first step | Ten steps |
|---|---|---|
| A new thread per step (before) | 1.70 s | 26.9 s |
| One thread, a new turn per step | 1.80 s | 24.5 s |
| One open turn, the picture in the tool's answer | | failed: the picture arrives as text, the model sees nothing |
| **One open turn, the picture steered in** | **1.05 s** | **17.9 s** |
| One open turn, three small pictures per step | 1.20 s | 20.9 s |
| A new thread per step, three small pictures | | 25.2 s |

More pictures per step did not help, so a step still sends one. Most of what
the model reads each step is then cached by the service (about 10,700 of 11,950
tokens at the median).

The same setting in the finished code, whole tasks, median of 3 runs, all right:

| Task | Open turn | New thread per step |
|---|---|---|
| Ten steps | 17.6 s | 23.6 s |
| The form | 7.6 s | 14.7 s |
| 2048, 30 moves (score) | 6.3 s (196) | 7.9 s (188 to 196) |
| Image editor: black and white | 6.5 s | 8.6 s |
| Image editor: warmer | 7.5 s | 7.6 s |

The image-editor tasks need only one to three steps, so there is little to save.

The turn is dropped, and the next step starts a new thread with the whole
screen, when the user stops or says something new mid-step, when Codex reports
an error, when the rules change (another kind of screen), and after 40 steps or
60,000 tokens. `codex_keep_turn = false` turns all of this off. Pictures are the
same masked frames as before.

## What Codex does not offer

The plan's models take text and pictures (astra also audio). None takes video,
and Codex's realtime threads take only text and audio. So a live video of the
screen is not possible on the plan today. One open turn that is shown each new
picture is the closest there is.
