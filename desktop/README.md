# Flick for developers

This page is about building Flick, running it from a terminal and connecting other programs to it. To install and use the app, read the [user guide](../README.md).

Paths and commands below are relative to `desktop/`.

**On this page:** [How it fits together](#how-it-fits-together) · [Build from source](#build-from-source) · [Command line](#command-line) · [Configuration](#configuration) · [Models](#models) · [Speech](#speech) · [Commands](#commands) · [MCP](#use-it-from-other-agents-mcp) · [Live mode](#live-mode) · [Safety](#safety) · [What leaves your computer](#what-leaves-your-computer) · [Tests](#tests)

## How it fits together

Flick on a computer is two programs.

- **The app** captures the screen, reads the buttons and fields on it, records your voice, and does the clicking and typing.
- **The brain** is a Python program. It turns speech into text, asks the AI for the next step, checks each step for safety and sends it to the app.

They talk over a WebSocket at `ws://127.0.0.1:8765/v1/session`. The app starts a brain when none is listening there, and stops it when you quit.

One task runs like this:

1. The app sends the request, a picture of the screen and a numbered list of the controls on it.
2. If the request is a common command such as "scroll down", the brain runs it without a model ([docs/instant.md](../docs/instant.md)).
3. Otherwise the brain asks the planner, which answers with one command per line, for example `press #12 "Search"`.
4. Each line goes through the safety gate as soon as it arrives, then to the app.
5. The app runs the line and reports what happened. The brain looks at the new screen and asks for the next step, until the task is done.

| Folder | What's inside |
|---|---|
| `src/flick` | The brain and the `flick` command |
| `app` | The Mac app, the headless `flick-client` and `FixtureApp`, a small app for tests (Swift) |
| [`clients`](clients/README.md) | The Windows app and the Windows and Linux command-line clients (Rust) |
| [`protocol`](protocol/README.md) | The messages between a client and the brain, as JSON Schema |
| `tests` | Tests for the brain |
| `scripts`, `benchmarks` | Packaging, CI checks and benchmarks |

The Android and iPhone apps don't use this brain. They have their own: [android](../android/ARCHITECTURE.md), [ios](../ios/DEVELOPMENT.md).

## Build from source

You need a Mac with Apple silicon, macOS 14 or newer, Swift 6 (the Command Line Tools are enough) and Python 3.12 or 3.13.

```sh
make app
open app/build.noindex/Flick.app
```

`make app` creates `.venv`, installs the brain in it and builds the app. Keep the app in the checkout, because it looks for the brain in that `.venv`. It never moves itself to Applications from there.

Each build gets a new ad-hoc signature, and macOS ties its permissions to the signature. After a rebuild, Screen Recording and Accessibility stop working even though System Settings still shows them as on. If you rebuild often, use `make app-stable`. It signs every build with a certificate it creates on your Mac, so you grant the permissions once. A build you make yourself can't install updates from GitHub, because they are signed with a different certificate.

For Windows, see [clients/windows](clients/windows/README.md). For Linux, see [clients](clients/README.md).

Other targets:

| Command | What it does |
|---|---|
| `make app-debug` | Builds the app faster, without optimization |
| `make brain-only` | Installs only the brain and the `flick` command in `.venv` |
| `make brain` | Runs the brain on port 8765 |
| `make demo` | Does a dry run with a scripted model. No key needed |
| `make doctor` | Checks permissions, keys and models, and says how to fix what's missing |
| `make dmg` | Builds `dist/Flick.dmg` with the brain inside |

When the app can't find or start its brain, look in `~/Library/Logs/Flick/brain.log`.

### Run the brain yourself

Turn off **Start the brain automatically** in **Settings > Agent**, then start one:

```sh
.venv/bin/flick serve --provider chatgpt: --stt parakeet:v3
```

The app doesn't send saved keys to a brain you started, so set them in the environment first.

## Command line

`make brain-only` puts `flick` in `.venv/bin`. Run `source .venv/bin/activate` to call it by name.

| Command | What it does |
|---|---|
| `flick run` | Does one task from the terminal, without the app |
| `flick serve` | Runs the brain for an app to connect to |
| `flick doctor` | Checks permissions, keys and models |
| `flick models` | Lists the models on OpenRouter or Vercel AI Gateway |
| `flick speech-model` | Installs, checks or removes an on-device speech model |
| `flick notes` | Lists, adds or removes notes for one app |
| `flick mcp` | Runs the MCP server |
| `flick replay` | Prints the timings from a log in `runs/` |
| `flick bench` | Measures capture, model or Live mode speed |
| `python -m flick.link` | Pairs computers and sends tasks between them ([docs/link.md](../docs/link.md)) |

`--help` after any command lists its options.

### `flick run`

`flick run` is a **dry run** unless you pass `--live`. A dry run looks at your real screen, asks the model and prints the commands, but never clicks or types.

```sh
flick run --provider fake:demo --decider local --text hi        # scripted model, no key, no network
flick run --provider chatgpt: --text "open the Downloads folder"
flick run --provider chatgpt: --text "open the Downloads folder" --live
```

`--live` uses the real mouse and keyboard, after you confirm at the prompt. Press Esc twice to stop. Moving the mouse or pressing a key pauses it. On a Mac, the terminal needs Screen Recording, Accessibility and Input Monitoring.

Use `--voice` for the microphone (install the `voice` extra first) or `--voice-file` for a 16-bit WAV file.

Each run writes a log to `runs/`. It holds the request, the model's answers and the typed text, so keep it private.

### `flick doctor`

`flick doctor --ping` sends a short text to each provider you have a key for, which can cost a little. Use `--ping-spec gemini:MODEL` to test one model.

### `flick notes`

A note is an instruction the model gets only while that app is in use. You can keep up to 5 notes for each of 10 apps.

```sh
flick notes add Mail "Sign emails with 'Best, Sam'"
flick notes
flick notes remove Mail
```

In the Mac app they are in **Settings > Privacy**.

### `flick-client`

The Mac build also contains a client without windows, for scripts and tests:

```sh
app/build.noindex/flick-client doctor
app/build.noindex/flick-client connect --target-app FixtureApp --capture app --mode dry-run
```

Run it without arguments to see the other commands.

## Configuration

Settings are read in this order. Later ones win.

1. The defaults in `src/flick/config.py`
2. `~/.config/flick/config.toml`
3. `flick.toml` in the current folder
4. Environment variables
5. Command-line flags

```toml
# ~/.config/flick/config.toml
provider = "openrouter:google/gemini-3.1-flash-lite"
decider = "openai:gpt-6-luna"
stt = "parakeet:v3"
stt_language = "fr"

[base_urls]
litellm = "https://models.example.com/v1"

[keys]
anthropic = "MY_CLAUDE_KEY"   # the name of an environment variable, not the key
```

Any setting outside a table also works as `FLICK_` plus its name in capitals, for example `FLICK_PROVIDER`. A server address works as `FLICK_<VENDOR>_BASE_URL`.

`flick.toml` comes with whatever folder you're in, so it can't set keys, server addresses, providers, safety settings or data folders.

| Setting | Default | What it does |
|---|---|---|
| `provider` | `openrouter:google/gemini-3.1-flash-lite` | The model that plans |
| `fast_provider` | none | A faster model for short, simple requests |
| `decider` | `openai:gpt-6-luna` | The model that answers quick questions, such as whether a step is risky |
| `stt` | `openai:gpt-4o-mini-transcribe` | Speech to text. The app passes its own choice |
| `stt_language` | detect | A language code such as `fr` |
| `confirmations` | `true` | Ask before steps that are hard to undo |
| `risk_threshold` | `0.6` | Ask at this risk or above, from 0 to 1 |
| `max_turns` | no limit | Stop after this many model answers |
| `picture` | `auto` | `always` sends a screenshot every turn, even when the list of controls is enough |
| `max_edge`, `fps` | `1280`, `4` | Screenshot size and rate for `flick run` |
| `app_notes` | `true` | Send notes for the app in use |
| `web_howto` | `true` | Ask the web how an app does something when its menus do not show it (ChatGPT plan only) |
| `allowed_providers`, `allowed_deciders` | none | Other models an MCP caller may pick |
| `data_dir` | `~/.flick` | Where the brain keeps its files |

Keys come from the environment: `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, `AI_GATEWAY_API_KEY`, `LITELLM_API_KEY` and others in [.env.example](.env.example). The command line never saves them. The Mac app keeps its keys in the Keychain and the Windows app encrypts them with DPAPI.

## Models

A model is written `vendor:model`, for example `gemini:gemini-3.1-flash-lite`. For the command-line apps you can leave the model out, and the app's own default is used.

| Vendor | What it uses |
|---|---|
| `chatgpt:` | Your ChatGPT plan, through the Codex CLI ([docs/chatgpt-plan.md](../docs/chatgpt-plan.md)) |
| `claude-code:` | Your Claude plan, through Claude Code |
| `opencode:`, `gemini-cli:`, `qwen-code:`, `cursor-agent:`, `pi:` | That command-line app, with its own sign-in |
| `custom-cli:` | Your own program, set in `FLICK_CUSTOM_CLI` |
| `openai:`, `anthropic:`, `gemini:`, `deepseek:` | That company's API, with a key |
| `openrouter:`, `vercel:`, `litellm:` | A gateway. LiteLLM also needs an address |
| `ollama:`, `lmstudio:`, `vllm:`, `openai-compatible:` | A server you run |
| `openai-realtime:`, `gemini-live:`, `gemini-computer-use:` | Special APIs, mostly for Live mode and tests |
| `fake:demo` | A scripted model for trying things out |

Command-line apps run with their tools, MCP servers and saved sessions off, in an empty folder. Flick only accepts an answer that is finished and used no tools. [docs/README.md](docs/README.md) has the details.

Server addresses must use `https`, unless the server is on this computer. `FLICK_ALLOW_CLEARTEXT_BASE_URL=1` turns that check off.

### Deciders

| Decider | What it is |
|---|---|
| `openai:gpt-6-luna` | OpenAI's Decisions API |
| `structured:<vendor:model>` | JSON answers from any model above |
| `jev`, `jev:openrouter:<model>` | TypeSafe's Jev, directly or through OpenRouter |
| `nemotron` | NVIDIA Nemotron on your own server. Text only |
| `local` | Keyword rules that run offline |

Without a key for the decider you chose, the brain uses `local` and says so when it starts. When the planner runs on this computer, the decider is `local` and cloud speech is off, unless you set them yourself.

### Pointer lane

An optional small model can find the target of a mouse step. With one set up, the planner can write `point "Click the Apply button"` instead of giving a position.

```sh
export FLICK_POINTER=dexter
export FLICK_DEXTER_URL=ws://127.0.0.1:8770/ws
```

The instruction and pictures of the target app go to that server. Use `wss://` for a server on another computer. `FLICK_DEXTER_KEY` holds its key, if it has one. Its clicks go through the same safety gate.

## Speech

### Voice that stays on your Mac

These models turn speech into text on your own computer. The apps offer Parakeet during setup.

| Model | Download | Languages |
|---|---|---|
| `parakeet:v3` | 670 MB | 25 European languages |
| `canary:180m-flash` | 580 MB | English, French, German, Spanish |
| `whisper:small` | 250 MB | 99 |
| `whisper:turbo` | 1.1 GB | 99, slower |

```sh
flick speech-model install parakeet:v3
flick serve --stt parakeet:v3
```

Models come from Hugging Face, pinned to one revision and checked with SHA-256. They are stored in `~/.flick/models`. The speech engine is the `local-stt` extra, which needs Python 3.12 or 3.13. `make app` installs it.

You can also use a Whisper server you run yourself, with `--stt whisper-local` or **Voice stays on this Mac** in **Settings > Voice**. Flick expects an OpenAI-style `/v1/audio/transcriptions` address on port 8178 and refuses any address that isn't on this computer. Set `FLICK_WHISPER_LOCAL_BASE_URL` for another port, and check it with `flick doctor --stt whisper-local`.

### Cloud speech

`openai:<model>`, `groq:<model>`, `gemini:<model>`, `openai-compatible:<model>` and `deepseek:asr` send your recordings to that service. If DeepSeek is your planner and there is no OpenAI key, `flick serve` uses `deepseek:asr` by default.

How Flick decides when you've finished a sentence and whether you meant it: [docs/talk.md](../docs/talk.md).

## Commands

The planner answers in these lines. You can send the same lines with `flick_act` over MCP. X and Y are pixels in the screenshot, and `#N` is a number from the list of controls.

| Lines | What they do |
|---|---|
| `press #N "name"`, `click #N`, `select #N`, `focus #N` | Act on a control |
| `type #N "text"` | Type in a field |
| `scroll #N down`, `scroll #N DX DY` | Scroll one area |
| `click X Y [left\|right\|middle] [x2]`, `double X Y`, `move X Y` | Use the mouse |
| `drag X1 Y1 X2 Y2`, `scroll X Y DX DY` | Drag or scroll at a point |
| `type "text"`, `press cmd+s` | Use the keyboard |
| `hold shift`, `release shift`, `hold mouse`, `release mouse` | Hold something down |
| `open "Safari"`, `open "https://example.com"`, `quit "Safari"` | Open an app, folder or address, or quit an app |
| `copy X Y W H` | Copy part of the screenshot to the clipboard |
| `wait MS` | Wait up to 10 seconds, or until the screen has changed and settled |
| `inspect X Y W H` | Look at part of the screen more closely |
| `say "text"`, `note "text"`, `done "summary"` | Reply, remember something, or finish |
| `task add "text"`, `task activate ID`, `task done ID` | Keep the list of steps |

Before acting on a control, the app checks that it is still there, still has that name and isn't covered. If not, it refuses the line and the planner gets to look again. [docs/element-first.md](../docs/element-first.md) explains how.

`open` on Windows takes apps and web addresses, not folders.

The planner can also draw: `point`, `box`, `highlight`, `circle`, `ellipse`, `line`, `arrow`, `stroke`, `step`, `label`, `card`, `text`, `pen`, `marker`, `erase`, `clear` and `answer`. Only the Mac app shows drawings. The exact grammar is in `src/flick/commands.py` and `src/flick/draw.py`.

### Modes

The brain has three modes. In the Mac app they are under **Settings > General > Input mode**.

| Mode | What happens |
|---|---|
| `drive` | Real clicks and typing. The default in the Mac and Windows apps |
| `dry-run` | Plans and shows where it would act, and does nothing. The default for the command line, and for MCP with no app |
| `guide` | Explains, points and draws, and never acts |

Auto and Full access are separate. They decide whether `drive` asks before steps that are hard to undo.

## Use it from other agents (MCP)

`flick mcp` lets another agent see the screen and use Flick.

```sh
claude mcp add flick -- /path/to/flick/desktop/.venv/bin/flick mcp
```

For Codex, in `~/.codex/config.toml`:

```toml
[mcp_servers.flick]
command = "/path/to/flick/desktop/.venv/bin/flick"
args = ["mcp"]
```

| Tool | What it does |
|---|---|
| `flick_observe` | Returns the latest picture of the screen, the mode and the tasks |
| `flick_run_task` | Starts a task and returns its id |
| `flick_task_status`, `flick_tasks` | Shows one task, or all of them |
| `flick_act` | Runs command lines |
| `flick_point` | Does one mouse step with the pointer lane |
| `flick_decide` | Asks the decider questions about the screen |
| `flick_stop` | Stops everything |
| `flick_set_mode` | Changes the mode while nothing is running |

With the app running, the server uses the app's brain, its mode and its safety checks. Only the app can allow real clicks. With no app, the server captures the screen itself and does dry runs only.

A caller can only pick a model you already use, one on this computer, or one in `allowed_providers`.

For HTTP instead of stdio:

```sh
export FLICK_MCP_TOKEN=$(openssl rand -hex 32)
flick mcp --http 127.0.0.1:8766
```

Send `Authorization: Bearer <token>` with each request to `http://127.0.0.1:8766/mcp`. Anyone with the token can see your screen through it.

## Live mode

Live mode keeps one realtime model connected that watches the screen and acts while it listens. It is an experiment, and no app has a button for it. You can start it only from the headless client:

```sh
app/build.noindex/flick-client connect --target-app FixtureApp --capture app --live
```

This client sends the screen but no microphone audio. `live_provider` picks the model: `gemini-live:<model>` or `openai-realtime:<model>`. Live mode is refused while speech is set to stay on this computer. `flick bench live` compares it with the normal planner.

Don't confuse it with `flick run --live`, which only turns off the dry run.

## Safety

Every line passes through `src/flick/safety/gate.py` before the app gets it.

- Some lines are always refused, in every mode, such as typing a destructive shell command.
- In Auto, deleting, sending, posting, paying, signing out and entering passwords need a yes. So do closing a window or tab and quitting an app. No answer means no.
- In Full access, nothing needs a yes. Refused lines stay refused.
- Esc twice stops everything and releases held keys. The app handles this itself, so it works even if the brain hangs.
- Only one run can use the mouse and keyboard at a time.

[SECURITY.md](../SECURITY.md) covers the limits, and how to report a problem.

## What leaves your computer

| Who gets it | What they get | When |
|---|---|---|
| The planner | Your request, the list of controls on screen, notes for the app in use, and a screenshot when one is needed | Each step of a task |
| The decider, unless it is `local` | The request, the step and, for some checks, the screenshot | When a step or a spoken sentence needs a quick check |
| The speech service, only with cloud speech | Your recordings | While the microphone is on |
| A paired device, only if you use Flick Link | The task and its result | When you send a task there |

Common commands that don't need a model send nothing to the planner. With a planner and a speech model on this computer, no part of a task leaves it.

In **Private mode** Flick sees one app. Everything else in the picture is black, and only that app's controls are read.

The apps look for updates on GitHub. There is no analytics.

Each request also carries your last few tasks and the steps Flick took, for up to 30 minutes, so "undo that" means something. That list lives in the running app and is never written to disk, with Memory on or off.

These files stay on your computer: `~/.flick/logs/heard.log` (what Flick heard, up to 2 MB), `~/.flick/app-notes.json`, `~/.flick/memory.json` (recent tasks and preferences, Mac app), and `runs/` from the command line.

## Tests

```sh
make venv          # development tools
make test-brain    # the brain
make test-macos    # the Mac app
make test-clients  # the Windows and Linux clients
make test-all      # everything
```

The tests don't use the network, your screen or your mouse. [CONTRIBUTING.md](../CONTRIBUTING.md) has the checks to run before you send a change.

`make bench-speed` measures Flick's own delays without a model. The results in [BENCHMARKS.md](BENCHMARKS.md) were recorded on 15 and 16 December 2026, and each table says which step of the code it measured.

## Licence

[MIT](LICENSE).
