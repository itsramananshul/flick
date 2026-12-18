# Making a step feel instant

Instant commands ("scroll down", "open Safari") act in under 0.3 s. A step
the model plans took 2 to 5 s on the Mac and 5 to 12 s on Windows. This is
where that time goes, what was changed, and what is still slow.

## Where the time goes

### In the owner's own runs

From the run logs in `~/.flick/runs` (140 first lines of a model turn, the
Mac app, mostly the ChatGPT plan), `scripts/profile_step.py --logs`:

| Stage | Median | 90th percentile |
|---|---|---|
| Age of the screen frame the turn was planned on | 177 ms | 517 ms |
| Request sent to the first byte of an answer (transport) | 68 ms | 513 ms |
| Model: request to the first complete line | 2632 ms | 3733 ms |
| Line written to line posted to the client (parse, safety gate, wire) | 35 ms | 378 ms |
| Posted to the screen changing (the app's own response) | 182 ms | 380 ms |
| **Frame to the screen changing** | **3164 ms** | **4680 ms** |

The prompt is about 7,700 tokens a turn: 8.4 k characters that never change
in a session (the rules), then about 2.8 k per turn (the task, the element
list). Building it takes 0.1 ms.

So about 85 % of a step is the model writing its first line. Capture, the
prompt, parsing, the safety gate and the click itself are about 0.4 s
together.

### Per provider

The same first-turn prompt (a browser screen with 60 listed elements), five
runs each, on this Mac. `scripts/profile_step.py chatgpt: claude-code: mock:`

| Stage | ChatGPT plan (Codex app-server) | Claude Code (CLI) | Direct HTTP (streaming) |
|---|---|---|---|
| Start | 904 ms once per session (the app-server; done before the first request) | a new process every turn: 107 ms to start, 67 ms to check the sign-in | a new TLS connection to the proxy: 153 ms; kept open it costs nothing |
| Request to the first sign of an answer | 15 ms | 850 to 1000 ms | 94 ms round trip to the proxy on a kept connection |
| First complete line | 2896 ms (2337 to 3175) | 1618 ms (1193 to 2580) | the model's first token + about 30 ms |
| End of the turn | 4159 ms | 1618 ms (the same moment) | first token + about 100 ms for a two-line answer |

- **ChatGPT plan.** The lines arrive in one tool call, all at once, so
  nothing can run before the last line is written. After the call the model
  wrote a second, empty answer for another 1.2 to 1.7 s, and the next turn
  waited for it.
- **Claude Code.** The CLI gives the final text only (that is deliberate:
  nothing it does on the way may act). Half of its time is thinking before
  the answer.
- **Direct HTTP.** The column is the brain against a local stand-in model
  (first token after 350 ms): first line 386 ms, end 460 ms. So the brain
  and the wire add about 30 ms to whatever the model takes. No real model
  was measured: see "Not measured" below.

## What changed

| | Before | After |
|---|---|---|
| ChatGPT plan: end of a turn | 4159 ms | 2421 ms (2109 to 3103): the turn ends with its tool call |
| HTTP providers: connection | closed after 5 s idle, so most requests opened a new one (about 150 ms) | kept 120 s, and opened again when the user starts to speak |
| "click Sign in", "search for X", "close tab", "pause", copy/paste | a model turn (2 to 5 s) | no model: the command is posted in a few ms |
| A spoken request | planned when the recording ended | planned from the pause before the end; the reply waits for the end |
| "OpenWikipedia.org", "open wikipedia dot org" (as speech-to-text writes them) | a model turn (2.3 s) | read as typed, then instant |
| "hi", "thanks", "how are you" | a model turn (2.7 s) | answered at once |
| Simple steps | the chosen provider | a faster one first, if the user names one (`fast_provider`); off by default |

### The ChatGPT turn ends with its tool call

`providers/chatgpt.py`, `end_after_call`. Once the `flick_commands` call has
delivered its lines the turn is interrupted instead of waiting for the
model's closing words. The lines are the whole answer, so nothing is lost,
and every turn after the first starts 1.2 to 1.7 s sooner. This applies to
Windows as it is: the provider is the brain's.

### Acting while the model still writes

This was already there for providers that stream text: `Brain._turn` hands
each line to the dispatcher when its newline arrives, so line 1 runs while
the model writes line 2, with the same stale-frame and cover checks. It
cannot help the two sign-in providers: ChatGPT delivers one tool call, and
Claude Code only the final text. It is what makes a direct HTTP model fast.

### A fast planner in front of the chosen one

`providers/router.py`, `fast_provider` in the config. Off unless the user
sets it; the chosen provider is never changed.

```toml
# ~/.config/flick/config.toml
fast_provider = "litellm:MODEL"
[base_urls]
litellm = "https://PROXY/v1"
```

and `LITELLM_API_KEY` where the brain can read it. `litellm` is a new
OpenAI-compatible vendor with no default address.

A turn goes to the fast one only when all of this holds, else to the chosen
provider:

- the request is short (14 words at most), one step, with no "and then",
  nothing to judge or write, and nothing risky (delete, buy, send, sign
  out, quit, close);
- the screen is described by the element list, and no picture is needed;
- it is one of the first three turns, and the two before it were simple too;
- not Guide mode, and the fast one has not failed in this task.

The chosen provider takes over:

- the same turn, when the fast one fails or writes nothing for 2.5 s;
- the rest of the task, when the fast one wrote no command, or failed after
  it had started to write (the turn ends there; nothing is run twice).

A fast server that is down is not asked again for every task: after two
failures in a row it is left out for a minute, then tried once more
(`REST_AFTER`, `REST_S`). Without this a silent server cost every simple
task the full 2.5 s.

A LiteLLM proxy may cache answers by the request's text (the owner's
does: the same prompt again comes back in a tenth of a second with an
`x-litellm-cache-key` header). A plan must never come from there: every
request to the `litellm` vendor ends with a line of its own (`uncached` in
`providers/openai_compatible.py`), so the same request on the same screen,
or a retry after a step that changed nothing, is a new text and reaches
the model. Another screen is another prompt anyway (the element list is in
it). The line is at the end, so the provider's own prompt cache still
matches the long unchanged start. Settings > Test does the same, and shows
no time for a reply that carries the cache header.

Every line still goes through the same parser and safety gate, whoever
wrote it. The run log's `turn` event says which lane (`fast` or `strong`)
and `turn_done` which model.

### More requests that need no model

`instant.py`. Each runs only when it can mean one thing; anything else is
the model's, as before.

| Said | Does | Only when |
|---|---|---|
| "click Sign in", "press the Send button", "open Downloads" (no such app) | `press #N "name"` | exactly one enabled control in the element list has exactly that name (the one on top, if a sheet is open). Auto still asks where it would have asked. If the press is refused (moved, covered, gone) the model takes the request. |
| "search for X", "google X", "look up X" | address bar, the words, forward delete (drops the autocomplete), return | a browser is in front; not "search X for Y", "search in this page". On the Mac and Windows the words are typed only once the address bar has the keyboard: a busy page can keep it after cmd+L or ctrl+L. After 1.5 s without it nothing is typed (`address_bar_missed`) and the model takes the request. |
| "close tab" | cmd+W / ctrl+W | a browser is in front. Auto asks first, Full access does not. |
| "copy", "paste", "cut", "select all", "redo" | the chord | said alone ("copy that" yes, "copy the first paragraph" no) |
| "pause", "play", "resume", "pause the video" | the play/pause media key | the Mac and Windows (Linux has no such key yet). "play some jazz" is a task. |
| "hi", "hello", "thanks", "how are you" | the reply, spoken and shown | said alone. "hi, open Safari" is the request. |

New tab, back, forward, reload, scroll, volume, open, switch and type were
instant already.

### Spoken requests are read as typed

`audio/spoken.py`, used for transcripts only and never for text to type.
Speech-to-text glues the verb on ("OpenWikipedia.org" for "open wikipedia
dot org") and spells addresses out. A known command verb at the very start
followed by a capital letter is split off (names such as OpenAI and
PlayStation stay whole), "x dot com" becomes "x.com" before a usual
address ending (not before "to" or "in", which are top-level domains too),
and "goto" is "go to". A typed "open wikipedia dot org" opens the address
as well. App and site names that were misheard were already put right
(`audio/correct.py`).

### Planning starts before the user has finished

`server/session.py` (`Speculation`), `providers/held.py`, `plan_early` in
the config (`auto`, or `off`).

Speech-to-text on this computer already transcribes in the pause at the
end of a request, 250 ms after the last word, while hands-free still waits
out its 700 ms of silence (and push to talk waits for the keys). Now the
request and the screen go to the planner as soon as that transcript is
there. The reply is held back whole: not one line reaches the parser, the
safety gate or the client before the recording has ended with exactly
those words. Then the held lines run as if the request had just been sent,
through the same checks, stale frame included.

If the user goes on talking, says something else, or presses stop, the
early request is cancelled and nothing of it is ever seen. Nothing is
planned early for an instant command, a stop word, half a sentence, a
routine, a request for another device, in Guide mode, or while a task runs.

What it buys is the time between the early transcript and the end of the
recording: up to 450 ms hands-free, more with push to talk when the keys
are let go late. The cost is a request thrown away each time the user
pauses and goes on.

The spoken start line ("Opening Safari", "Searching for ...") already went
out the moment the request was known.

## Live results (Mac, 18 December 2026)

The dev build of the app itself with this brain, a throwaway Chrome
profile, the ChatGPT planner (given as a launch argument; the owner's
settings were not changed), Full access unless the row says Auto. One run
per row, so small differences mean nothing. Times are from the run logs:
"first action" is the request to the first command posted to the client.

Typed (sent through the brain's control socket). "Before" is the same task
in `docs/element-first.md` (17 and 18 December, the same Mac and planner):

| Task | Before | Now: first action | Now: whole task |
|---|---|---|---|
| Search for mechanical keyboards | 1 turn, 6.2 s | 0.03 s, no model | 2.0 s (four key lines; Google's results) |
| Open a YouTube video about how bridges are built | 3 turns, 18.4 s | 3.6 s | 2 turns, 10.5 s; the video played |
| Pause, play (that video) | a model turn | 0.01 s | 0.01 s; the picture stopped and started |
| New tab | instant | 0.01 s | 0.01 s |
| Open Calculator | instant | 0.10 s | 0.10 s |
| Calculator: 9+7+6+4+3+2+1 | 3 to 4 turns, 16.7 to 17.8 s | 4.2 s | 2 turns, 10.1 s; 32, 14 keys by id in one turn |
| Open play2048.co and play 30 moves | 6 turns, 32.0 s | 3.1 s | 5 turns, 19.4 s; 30 arrows, score 120 |
| Close tab, Full access | a model turn | 0.01 s | closed, not asked |
| Close tab, Auto | | asked "press cmd+w?" (Cancel / Do it) | not answered: left open after 3 s |
| Close Calculator, Full access | 4.1 s | 2.1 to 2.4 s | closed, not asked (1 turn) |
| hi | 2.7 s | 0.03 s, no model | "Hi! How can I help?" |

Spoken, through the real speech path (`FLICK_TEST_AUDIO`, a `say`
recording, local Parakeet v3, push to talk). Times count from the end of
the recording; "before" is the same recording method one day earlier:

| Said | Before: first action | Now: first action | |
|---|---|---|---|
| "search for mechanical keyboards" | 2.5 s | 0.02 s | no model; 1.4 s until Return was pressed |
| "open wikipedia dot org" | 2.3 s | 0.04 s | no model |
| "hi" | 2.7 s | 0.01 s | no model |
| "scroll down" | 0.2 s | 0.06 s | no model |
| "what's on my screen" | 4.1 s | 3.6 s, 3.7 s (two runs) | planned early both times: the request left 0.15 and 0.16 s before the recording ended |
| "close tab", Auto | | asked | left open |

Reading it:

- Everything that no longer needs a model acts in under 0.1 s.
- A step the model plans still waits for the model: 2.1 to 4.2 s to the
  first action with the ChatGPT plan. The tasks finish sooner (10 s where
  they took 17 to 18 s) mostly because a turn now ends with its tool call,
  so each later turn starts over a second earlier, and they took fewer
  turns in these runs. The target of 1.5 s per model step is **not** met on
  the ChatGPT plan; only a faster model can do that (below).
- Planning early gave 0.15 s here. Push to talk with a recording lets go
  0.3 s after the last word; hands-free waits 0.7 s, so it gains more.
- The Calculator sum is 9+7+... because Calculator came back showing the
  last test's result, and the first run just read 31 off the display.
- The owner's app was not running when these runs began; it was started
  from /Applications afterwards.

### The fast planner in the app

Settings > Agent > **Fast model** (Mac). Off by default.

- **Server**: the address of an OpenAI-compatible server. `https://` only,
  except for a server on this Mac; `/v1` is added when the address has no
  path.
- **Model**: typed, or picked from **List**, which asks the server's
  `/v1/models`.
- **Key**: saved in Flick's own Keychain service as `LITELLM_API_KEY` and
  handed to the brain the app starts, in its environment, like the other
  keys. It is never written to a file, a log or the screen.
- **Test**: one streamed request of a few tokens. Shows the time to the
  first reply, or a plain error (wrong key, no such model, no answer). The
  server's own error text is not shown.

The app passes the setting to its brain as `--fast-provider litellm:MODEL
--fast-base-url URL`, and `--fast-provider off` when the switch is off, so
the app's setting wins over a `fast_provider` in the config file. Changing
it restarts the brain. While the address or the model is missing or wrong
the section says "Not in use yet" and the brain runs without it.

**Consent.** With the switch on and the setting complete, the server's host
is one of the recipients in "What Flick sends". It was not in what the
user accepted before, so Flick shows that sentence again and sends nothing,
to anyone, until it is accepted. A server on this Mac (loopback) is not
listed.

### Comparing models

```
cd desktop
PYTHONPATH=src .venv/bin/python scripts/profile_step.py --runs 5 \
    --all litellm --match mini --match flash   # every listed model with one of these in its name
PYTHONPATH=src .venv/bin/python scripts/profile_step.py --runs 5 \
    --models litellm                               # only print the names
PYTHONPATH=src .venv/bin/python scripts/profile_step.py --runs 5 \
    litellm:MODEL_A litellm:MODEL_B chatgpt:       # named ones, same prompt
```

(`LITELLM_API_KEY` in the environment, `[base_urls] litellm` or
`FLICK_LITELLM_BASE_URL` set.) Every model gets the same made-up screen,
with a new page address in each run: a proxy may keep replies, and LiteLLM
answered a repeated prompt in about 0.1 s without asking the model. A reply
that still came from its cache is marked and not timed. The reply limit is
the app's, 600 tokens (`--max-tokens`). The run
ends with a ranking, fastest first line first, and marks a model whose
first line was not a command the parser takes. Pick the fastest one that
is right every time.

### ChatGPT against one proxy model, live on Windows

18 December 2026, whole-screen `--task` runs, the same requests on the
ChatGPT plan and on `opencode/glm-5.3-flash` as the only planner behind a
LiteLLM proxy. Seconds from the request to the end of the task.

| Request | ChatGPT plan | glm-5.3-flash |
|---|---|---|
| Search for mechanical keyboards, 2 runs | 24.1, 26.7 | 22.1, and one failed (502 after 29.0) |
| Add seven numbers in Calculator, 2 runs | 17.0, 14.2 | 8.6, 11.0 |
| 30 moves of 2048, 5 runs | all done: 32.9, 86.6, 33.5, 90.4, 31.2 | none done |

- The five 2048 failures: one command failed (`no_frame_mapping`, first line
  after 23.7 s), three HTTP 502 (after 13.2, 15.9 and 14.9 s), one connect
  timeout (55.4 s).
- The 502s came at 01:19:16 (a probe, after 18.4 s), 01:25:00, 01:32:56,
  01:35:10 and 01:38:19, the timeout at 01:41:11 (New York time). Other
  requests to the same model in between were answered.
- First token over the runs: ChatGPT 2.5 to 32.9 s, glm 2.1 to 39.9 s.

Two hours later, 10 rounds of one planner turn (`profile_step.py`'s prompt,
no screenshot, nothing clicked, each prompt new, the models in random order,
03:26 to 03:32). Seconds to the first complete command line:

| Model | Median | Slowest | Failures |
|---|---|---|---|
| ChatGPT plan | 2.1 | 2.7 | 0 of 10 |
| opencode/glm-5.3-flash | 2.3 | 2.6 | 0 of 10 |
| opencode/minimax-m3.1-flash | 2.7 | 7.8 | 0 of 10 |
| opencode/deepseek-v4.1-flash | 2.8 | 4.1 | 0 of 10 |
| opencode/qwen3.8-flash | 3.7 | 7.7 | 0 of 10 |
| opencode/gemini-4-argon | 6.5 | 8.8 | 2 of 10, empty |

- gemini-4-argon's empty replies are the app's 600-token limit: it thinks
  first, up to 872 tokens in three runs with a limit of 2000, and none of
  those three was empty.
- No 502 for any model in these rounds. The earlier ones came in a 20-minute
  stretch when only glm was asked, so it is still open whether they follow
  that model or the whole proxy.

So no proxy model was quicker than the ChatGPT plan on this prompt, and
glm-5.3-flash, the closest, failed too often live to suggest as a default.

### An answer that says it has started

"what's on my screen", "what is this", "what am I looking at", "read this
to me" and the like (12 words at most) still go to the model, but the
strip says "Looking at your screen" at once, before the model's first
byte. More small talk is answered with no model: "who are you", "what can
you do", "bye", "never mind".

### The fast planner, live against a stand-in server (Mac, 18 December 2026)

The dev app with settings, Keychain service and brain of its own
(`FLICK_SETTINGS_SUITE`, `FLICK_KEYCHAIN_SERVICE`, another port), the
user's planner on the ChatGPT plan, and a stand-in OpenAI-compatible server
at the Mac's own network address, so that it is not loopback and consent
names it. The section was driven through the accessibility tree.

| Step | Result |
|---|---|
| Switch on, address without `/v1`, a dummy key, **List** | the server's two models listed; the key reached it; nothing else was sent |
| A model picked | the brain stops, "What Flick sends" opens with "New since you last agreed: the fast model server at …"; no brain and no request until **I understand** |
| **Test**, no key saved | "… refused the key." |
| **Test**, key saved | "First reply after 0.32 s" (0.33 s on a second try) |
| **Test**, server answers 502 | "… had an error of its own (HTTP 502). Try again." |
| **Test**, server silent | "… did not answer in time." |
| "clear the calculator", server well | fast lane: first action after 0.39 s, done after 0.57 s; the request carried the element list and no picture |
| the same, server answers 502 | handed to ChatGPT in the same turn after 8 ms; first action 3.0 s, done 4.2 s |
| the same, server silent | handed over after 2.5 s; first action 5.4 s, done 6.3 s |
| Switch off | the brain restarts with `--fast-provider off`; the same task: ChatGPT alone, first action 2.5 s, done 3.8 s, no request to the server |

Against the same stand-in made to cache like the proxy (identical text
answered at once, with the header): three presses of **Test** gave 0.39,
0.38 and 0.38 s, and "clear the calculator" twice on the same screen was
two requests (0.46 and 0.35 s to the first action); no reply came from the
cache.

No task was lost in either failure. Found on the way and fixed: "What
Flick sends" (and History) opened one point wide since the redesign of 17
December, so a consent asked for outside onboarding could not be seen
(`AppWindows.make`, `WindowSizeTests`).

Spoken "what's on my screen" (`FLICK_TEST_AUDIO`, fast model off, two runs):
"Looking at your screen" 0.04 s and 0.55 s after the recording ended, the
answer after 5.0 s and 5.9 s. All of that is the model's first byte (4.9
and 5.1 s on the ChatGPT plan that night; 3.6 s the evening before). The
recording was 1.3 s long, too short for planning to start early.

## Not measured

**No real model behind the proxy on the Mac** (for Windows see "ChatGPT
against one proxy model" above). The LiteLLM key is not stored where
the app keeps provider keys (the Keychain service has none), there was no
unlocked varlock session, and asking for one would have put a Touch ID
prompt on a Mac its owner was away from. So the fast lane, the kept
connection, the warm-up, the Test button and the model list are tested
against a stand-in server only (live in the app, above, and in unit
tests), and which model is fastest and still good enough is not known. No
default model name is suggested: the one model timed on Windows was not
reliable, so the model field in Settings stays empty until "Comparing
models" above has been run against the real server and one model is right
every time.

## Windows

The brain is shared, so the ChatGPT turn ending with its tool call, the
fast planner, the kept connection, the element press, search, close tab and
the clipboard chords, and planning early all apply to Windows with no
client change. The Windows client's side:

1. **The play/pause key**: done. The client posts `VK_MEDIA_PLAY_PAUSE`
   (0xB3, an extended key) and `instant.match` returns it on Windows. Live
   in Chrome: "pause", "play", "pause the video" and "resume" each stopped
   or started the page's audio, with no model. The key goes to the media
   session Windows has as current, which may not be the app in front.
   Linux still needs XF86AudioPlay (0x1008ff14) in
   `clients/linux/src/keysyms.rs`.
2. **"search for X"**: done. Live in Chrome and Edge, each with
   wikipedia.org visited before: typing "wikip" completes to
   wikipedia.org, and "search for wikip" still searched for "wikip" (1.6 s
   and 2.0 s, no model): the forward delete drops the autocomplete. Like
   "new tab" and "close tab", it needs the app in front, and the client
   names it in every Windows session (`Client::report_front`), whole-screen
   or Private.
   After ctrl+L in a browser the client waits, up to 1.5 s, until UI
   Automation says the focus is a field outside the page, as the Mac does,
   else it answers `address_bar_missed` (`WinAx::address_field_ready`).
   Live in Chrome, typed at the hotkey: 2.2 s on a plain page; on a page
   that swallows ctrl+L nothing reached the page's field and the model took
   the request.
3. **Planning early needs the early transcript**, which exists only for
   speech-to-text that stays on the computer (`stt_early = auto`). With a
   cloud speech service on Windows nothing changes unless `stt_early = on`.
4. **The slow start of a ChatGPT turn on the live Windows desktop** (16 to
   45 s at times, `docs/element-first.md`) is not touched by any of this.
   `scripts/profile_step.py chatgpt:` runs on Windows as it is and shows
   whether the time is in the app-server's start, the first byte or the
   model.
5. **"open wikipedia.org"**: done. The client opens http and https
   addresses in the browser in front, else in the default browser, and
   brings its window forward (`WinLauncher::open_link`). A Private session
   opens one only in its own app, if that is a browser. `clients/core/src/link.rs` checks the
   address again on the client: every other scheme, spaces, quotes, bad
   escapes and user names are refused; a bare host gets https://, unless an
   app has that name. Live in Chrome, with no model: 0.9 s typed at the
   hotkey, 0.8 s spoken. For a live test, `FLICK_TEST_BROWSER` (a program
   or shortcut) and `FLICK_TEST_BROWSER_EXE` (its file name) stand in for
   the default browser.
6. **"open calculator" from any app**: done. A hotkey session shares the
   whole screen, once the user has accepted the "What Flick sends" text
   (`Settings::may_share_screen`). "Private: one app" in Settings > Privacy
   keeps the old one-app session, where another app is refused as
   `off_target_app`.
7. **Misheard and spelled app names**: "open a root browser" and "a roue
   browser, R double O" open Roo if it is installed. `instant.spelled_name`
   reads the spelling; `clients/windows/src/launch.rs` (`pick`) matches a
   name that ends in "browser" to the browsers Windows has registered, and
   only if one is clearly closest. No name is built in.

8. **The fast model setting.** The brain side is shared: `flick serve
   --fast-provider litellm:MODEL --fast-base-url URL` (or `--fast-provider
   off`), with the key in the brain's environment as `LITELLM_API_KEY`.
   The Windows client needs the same Settings section (switch, server,
   model, key in the Credential Manager, Test, the `/v1/models` list), to
   pass those two flags and the key when it starts the brain, and to add
   the server's host to its "What Flick sends" recipients so consent is
   asked again before anything goes there. The rules the Mac applies to the
   address are in `FlickCore/FastModel.swift` (`baseURL`, `validModel`).

## Where the code is

| What | Where |
|---|---|
| The profile | `desktop/scripts/profile_step.py` |
| ChatGPT turn end | `desktop/src/flick/providers/chatgpt.py` (`end_after_call`) |
| Fast planner | `providers/router.py`; `Session.planner`, `Brain._fast_turn` |
| Kept connection, warm-up | `providers/_http.py` (`KEEPALIVE_S`, `preconnect`), `Session.rewarm` |
| Instant paths | `instant.py` (`element_line`, `_SEARCH`, `_MEDIA`), `Session.element_intent` |
| Planning early | `server/session.py` (`Speculation`, `early_ready`, `claim_spec`), `providers/held.py`, `tasks.TaskStore.preview` |
| Spoken requests, small talk | `audio/spoken.py`, `instant.small_talk` |
| Fast model in the app | `app/Sources/FlickCore/FastModel.swift`, `FlickClient/FastModelProbe.swift`, `FlickApp/FastModelSettings.swift`; `cli.apply_fast_planner` |
| Tests | `app/Tests/FlickCoreTests/FastModelTests.swift`, `tests/test_fast_lane.py`, `test_instant_more.py`, `test_plan_early.py`, `test_spoken.py` |
