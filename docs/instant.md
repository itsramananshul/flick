# What makes Flick fast

Most of a step is the model writing its first command. Flick skips the model where it can, and starts it early where it can't.

## Commands that need no model

`desktop/src/flick/instant.py` runs a request itself when it can mean only one thing. Everything else goes to the planner.

| Say | What happens | Only when |
|---|---|---|
| "open Safari", "scroll down", "new tab", "go back", "volume up" | the command | |
| "click Sign in", "press the Send button" | `press #N "name"` | exactly one enabled control has that name. Auto still asks where it would have asked. |
| "search for X", "google X", "look up X" | address bar, the words, Return | a browser is in front. Flick types only once the address bar has the keyboard. |
| "close tab" | Cmd+W or Ctrl+W | a browser is in front. Auto asks first. |
| "copy", "paste", "cut", "select all", "undo", "redo" | the shortcut | said alone |
| "pause", "play", "resume" | the play/pause key | Mac and Windows |
| "hi", "thanks", "what can you do" | a short reply | said alone |

If a press is refused or the address bar doesn't get the keyboard, the planner takes the request.

## Speech

`audio/spoken.py` tidies a transcript before it is matched: "OpenWikipedia.org" becomes "open wikipedia.org", and "x dot com" becomes "x.com". Text to be typed is never changed.

Flick starts planning in the pause at the end of a sentence, before it is sure you have finished. The answer is held back until the recording ends with the same words. If you go on talking, it is thrown away. `plan_early = "off"` in the config turns this off.

## Planning

- **Commands run as they are written.** With a provider that streams text, the first line runs while the model writes the second.
- **ChatGPT plan.** A task keeps one turn open instead of starting a new one for each step. See [chatgpt-plan.md](chatgpt-plan.md).
- **Connections stay open** for 120 s and are opened again when you start to speak.

## A fast model for simple steps

You can let a second, faster model handle simple steps. It's off by default.

On the Mac, use **Settings > Agent > Fast model**. Enter the address of an OpenAI-compatible server, pick a model from its list, add a key if it needs one and click **Test**. The address must start with `https://`, unless the server runs on your Mac. Flick asks for your consent before it sends anything to the new server.

Without the app, set it in `~/.config/flick/config.toml`:

```toml
fast_provider = "litellm:MODEL"
[base_urls]
litellm = "https://YOUR-SERVER/v1"
```

The key goes in `LITELLM_API_KEY`.

The fast model gets a turn only when the request is short, has one step, isn't risky and needs no picture. Your main model takes over if the fast one fails, writes nothing for 2.5 s or gives no command. Every line goes through the same safety checks.

To compare models on the same prompt:

```sh
cd desktop
PYTHONPATH=src .venv/bin/python scripts/profile_step.py --runs 5 litellm:MODEL_A litellm:MODEL_B chatgpt:
```

## Where the code is

| What | Where |
|---|---|
| Commands without a model | `desktop/src/flick/instant.py` |
| Transcripts | `desktop/src/flick/audio/spoken.py` |
| Planning early | `desktop/src/flick/server/session.py` (`Speculation`), `providers/held.py` |
| Fast model | `desktop/src/flick/providers/router.py`, `desktop/app/Sources/FlickCore/FastModel.swift` |
| Connections | `desktop/src/flick/providers/_http.py` |
| Opening links on Windows | `desktop/clients/core/src/link.rs` |
| Timing | `desktop/scripts/profile_step.py` |
