<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/flick-mark-white.svg">
    <img src="assets/flick-mark.svg" width="96" alt="Flick">
  </picture>
</p>

<h1 align="center">Flick</h1>

<p align="center">Tell your computer what to do. Flick does the clicking and typing.</p>

<p align="center">
  <a href="https://github.com/itsramananshul/flick/releases/latest">Download</a> ·
  <a href="#install">Install</a> ·
  <a href="#how-to-use-it">How to use it</a> ·
  <a href="https://github.com/itsramananshul/flick/discussions">Discussions</a> ·
  <a href="https://github.com/itsramananshul/flick/issues">Report a bug</a>
</p>

<!-- video -->
https://github.com/user-attachments/assets/c0d1c0a0-4af9-4295-aa18-38690dfd3133

<p align="center"><sub>An animated preview, not a screen recording.</sub></p>
<!-- /video -->

Say "open YouTube, search for cardboard car builds and play the first video", and Flick opens the browser, finds the search box, types, and clicks the video. You can talk or type. It runs on Mac, Windows and Android, with an iPhone app you build yourself, and plans each step with an AI account you already have, such as ChatGPT or Claude.

**On this page:** [Install](#install) · [First-time setup](#first-time-setup) · [How to use it](#how-to-use-it) · [Things to say](#things-to-say) · [Shortcuts](#shortcuts) · [Auto and Full access](#auto-and-full-access) · [Choose your AI](#choose-your-ai) · [Settings](#settings) · [Use your devices together](#use-your-devices-together) · [Privacy](#privacy) · [When something goes wrong](#when-something-goes-wrong) · [Build it yourself](#build-it-yourself)

## Install

### Mac

You need a Mac with Apple silicon and macOS 14 or newer.

1. Download `Flick-mac-<version>.zip` from the [latest release](https://github.com/itsramananshul/flick/releases/latest) and unzip it.
2. Open Flick. macOS blocks it the first time because the app isn't notarized by Apple.
3. Go to **System Settings > Privacy & Security**, scroll down and click **Open Anyway**.

Flick moves itself to your Applications folder. After that you can open it from Spotlight or Launchpad like any other app.

### Windows

1. Download `Flick-windows-<version>.zip` from the [latest release](https://github.com/itsramananshul/flick/releases/latest).
2. Unzip it into a folder of its own, for example `C:\Users\you\Flick`.
3. Open `bin\flick-windows-app.exe`. If Windows shows a warning, click **More info**, then **Run anyway**.

There is no installer and nothing asks for administrator rights.

### Android

You need Android 11 or newer, and a computer with JDK 21 and the Android SDK to build the app.

```sh
cd android
./gradlew --no-daemon assembleDebug
adb install app/build/outputs/apk/debug/app-debug.apk
```

### iPhone

You need a Mac with Xcode to put it on your phone. Follow the steps in [`ios/README.md`](ios/README.md).

### Updates

Open **Settings > Updates**. Flick looks for a new version about every hour. It installs it while you're away from the computer, or at once when you press **Restart now**. On Windows, version 0.2.9 and older wait for you to press **Install**.

## First-time setup

Flick walks you through this when you first open it.

1. **Pick the AI it plans with.** The quickest way is an account you already pay for. Install its command-line app, sign in there once, and Flick finds it:
   - ChatGPT: install [Codex CLI](https://github.com/openai/codex), then run `codex login`
   - Claude: install [Claude Code](https://docs.claude.com/en/docs/claude-code), then run `claude` and sign in
   - You can use something else too. See [Choose your AI](#choose-your-ai).
2. **Give it permission** (Mac). Flick needs **Accessibility** to click and type, **Screen Recording** to see the screen, and **Microphone** to hear you.
3. **Download the speech model** (about 670 MB). It turns your voice into text on your own computer. You can skip it and type instead.

## How to use it

Flick sits in a small strip at the top centre of your screen. On a Mac with a notch, it lives in the notch.

1. **Turn the microphone on.** Press Control and Command together on a Mac, or Ctrl+Alt+Space on Windows. Clicking the microphone on the strip works too.
2. **Say what you want.** There's no button to hold and nothing to press when you finish. The microphone stays on until you turn it off.
3. **Watch it work.** Flick has its own cursor that shows where it's about to click. The strip shows which step it's on.

**Prefer typing?** Click the strip, type your request and press Return.

### Talk while it works

You don't have to wait for Flick to finish. While it's busy you can:

| Say | What happens |
|---|---|
| "Stop" | It stops right away |
| "No, make it Friday" | It changes what it's doing |
| "Also add a title" | It adds that to the current task |
| "After that, open Mail" | It does that next. Typing it works too |
| "What are you doing?" | It tells you, and keeps going |

### Stop it or take over

- Press **Esc twice** to stop everything. This always works, in every mode.
- Move the mouse or press a key while it's working, and it pauses so you can take over. Say or type "go on" to continue.

### When to say its name

Flick ignores talk that isn't meant for it. If it doesn't react, start with its name: "Flick, fill in this form." Always use the name while a video or music is playing, because it won't take other commands then.

## Things to say

These common commands start almost at once, because they don't need the AI:

| To do this | Say |
|---|---|
| Open an app or a site | "Open Safari", "open wikipedia.org" |
| Search the web (with a browser in front) | "Search for mechanical keyboards" |
| Scroll | "Scroll down", "scroll up a little", "keep scrolling", "scroll down until the end" |
| Move around a browser | "Go back", "go forward", "refresh", "new tab", "next tab", "close tab" |
| Press something you can see | "Click Sign in", "press the Send button" |
| Edit | "Copy", "paste", "select all", "undo", "redo" |
| Control sound and video | "Pause", "play", "turn the volume down" |
| Zoom | "Zoom in", "zoom out" |

For anything else, describe the result you want:

- "Open Calculator and work out 18 percent of 240"
- "Fill in this form with my name, Sam, and the city Rome"
- "Make this photo black and white"
- "Open Notes and write a shopping list with milk, eggs and bread"
- "What's on my screen?"

Flick isn't limited to a list of apps. It reads the buttons and text on your screen, and looks at the picture when an app doesn't describe itself.

**Tips**

- Say the name of the app if it isn't the one in front.
- Name the exact button or field when there are several alike.
- Split a very long job into parts and queue them with "after that".

## Shortcuts

| | Mac | Windows |
|---|---|---|
| Microphone on or off | Control + Command (⌃⌘) | Ctrl+Alt+Space |
| Microphone, while the text field is open | ⌘D | Ctrl+D |
| Open Flick to type | Option + Shift + Space (⌥⇧Space) | Click the strip |
| Stop everything | Esc twice | Esc twice |
| Cancel a question | Click Cancel | Click Cancel |

In **Settings > Shortcuts** you can change the microphone key and, on a Mac, the one that opens Flick. The others are fixed.

## Auto and Full access

| Mode | What it does |
|---|---|
| **Auto** (the default) | Works on its own, and asks before anything that's hard to undo: deleting, buying, sending, posting, signing out, closing a window or quitting an app. |
| **Full access** | Doesn't ask. Passwords and fingerprints are still left to you. |

When Auto asks, you see a countdown with **Cancel** and **Do it**. If you don't answer, nothing happens.

<p align="center"><img src="docs/screenshots/mac/confirm.png" width="640" alt="Flick asking before it sends an email, with Cancel and Do it buttons"></p>

Change the mode on the strip or in **Settings > Safety**. Words on a web page or in an email are never treated as instructions to Flick.

## Choose your AI

Open **Settings > Agent**. Flick looks for the command-line apps on your computer and shows what it found.

| Choose | What you need |
|---|---|
| ChatGPT plan | Codex CLI, signed in. No API key |
| Claude plan | Claude Code, signed in. No API key |
| OpenCode, Gemini CLI, Qwen Code, Cursor Agent or Pi | That app, installed and signed in |
| API key (Mac) | A key from OpenAI, Anthropic, Google, OpenRouter or DeepSeek |
| A model on your own computer (Mac) | Ollama. No key, and nothing leaves the Mac |
| Your own program (Mac) | A command that takes the request and a screenshot |
| Your own endpoint (Windows) | Any OpenAI-compatible address, such as LiteLLM, with its key |

Pick a model that can see images. Use **Test** to check that it answers and how quickly.

On a ChatGPT plan, leave the model on **Default** to get a fast one. **Faster replies** asks for the quicker service and can use up your plan sooner. You can turn it off.

<p align="center"><img src="docs/screenshots/mac/settings-agent.png" width="640" alt="The Agent page in Flick's settings, with ChatGPT and Claude plans"></p>

## Settings

| Page | What you can do there |
|---|---|
| **General** | Show or hide Flick's cursor, change its speed, open Flick at login |
| **Agent** | Choose the AI and the model, and test the connection |
| **Voice** | Download the speech model, set your language, have replies read out loud |
| **Safety** | Switch between Auto and Full access, and set how long a question waits |
| **Privacy** | See what's sent and to whom, share only one app, manage permissions and memory |
| **Shortcuts** | Change the keys |
| **Link** (Mac) | Pair your other devices |
| **Updates** | Check for a new version and install it |

Some options are only on the Mac. Two that are easy to miss there, both under **Privacy**:

- **Notes for one app:** standing instructions for a single app, such as "Sign emails with Best, Sam" for Mail.
- **Memory:** Flick remembers your recent tasks and preferences. You can clear it or turn it off.

## Use your devices together

Flick Link lets you speak to one device and have the work done on another: tell your phone "on my Mac, open Chrome".

1. Put both devices on the same Wi-Fi.
2. On the Mac, open **Settings > Link**, turn it on and click **Pair new device**.
3. Scan the QR code with your phone, or type the address and the code it shows.
4. Say the device's name in your request.

To add a Windows PC, use the two commands in [the Link guide](docs/link.md#1-pair-on-the-same-wi-fi). Your devices talk to each other directly, and only devices you've paired can connect.

### Flick on your phone

On Android, follow the setup screens. Flick asks to float over your apps, use the microphone, share the screen and tap for you, and then for the address, key and name of a model that can see images. After that, turn Flick on and talk to it from any app.

On iPhone, tap the mark and talk. [`ios/README.md`](ios/README.md) covers pairing and daily use.

## Privacy

- **Your voice** becomes text on your own computer once the speech model is downloaded.
- **Your screen** is sent to the AI you chose while a task runs, along with the names of the buttons and fields on it. The common commands [above](#things-to-say) don't need that.
- **Password fields** are never read, and they're blacked out in every picture. A button that shows the password can turn it into an ordinary field, so hide it first.
- **Only want to share one app?** Turn on Private mode in **Settings > Privacy**.
- **API keys** are kept in the Mac's Keychain, or encrypted by Windows.

**Settings > Privacy** always shows what is sent and to which company.

## When something goes wrong

| Problem | Try this |
|---|---|
| It hears you but does nothing | Start with "Flick, …". Check whether something is playing sound. |
| It doesn't hear you | Check that the microphone is on in the strip, that the speech model is downloaded (**Settings > Voice**), and that your system allows Flick to use the microphone. |
| It can't click or type on the Mac | Turn Flick on under **System Settings > Privacy & Security > Accessibility**. If it's already on, turn it off and on again. |
| It can't see the screen on the Mac | Turn it on under **Screen & System Audio Recording**, then reopen Flick. |
| "Not signed in" | Sign in with the command-line app in a terminal, then scan again in **Settings > Agent**. |
| It's slow | Leave the model on Default with a ChatGPT plan, and close heavy apps. |
| It got something wrong | Say what to change: "no, the other one". |

Still stuck? [Open an issue](https://github.com/itsramananshul/flick/issues) with what you said, what Flick did, and your system version.

## Build it yourself

**Mac:** you need Swift 6 and Python 3.12 or 3.13.

```sh
cd desktop
python3 -m venv .venv && .venv/bin/pip install -e ".[dev,local-stt]"
cd app && scripts/bundle.sh
open build.noindex/Flick.app
```

**Windows:** see [`desktop/clients/windows`](desktop/clients/windows).

**Tests:**

```sh
cd desktop && .venv/bin/python -m pytest -q    # the brain
cd desktop/app && scripts/test.sh              # the Mac app
```

You can also run Flick from a terminal, or let other agents use it over MCP. See [`desktop/README.md`](desktop/README.md).

### How it fits together

The app takes the pictures, hears you, and does the clicking and typing. A shared program written in Python, the brain, sends each step to your AI, checks the answer for safety and passes it back to the app. The Mac and Windows apps use the same brain.

| Folder | What's inside |
|---|---|
| [`desktop/app`](desktop/app) | The Mac app |
| [`desktop/clients/windows`](desktop/clients/windows) | The Windows app |
| [`desktop/src/flick`](desktop/src/flick) | The brain |
| [`android`](android) | The Android app |
| [`ios`](ios) | The iPhone app |
| [`docs`](docs/README.md) | A list of all the docs, and [screenshots](docs/screenshots) |

Want to help? Start with [`desktop/CONTRIBUTING.md`](desktop/CONTRIBUTING.md). To report a security problem, see [`desktop/SECURITY.md`](desktop/SECURITY.md).

## Licence

[MIT](LICENSE). Flick builds on other open-source projects, credited in [LICENSE](LICENSE), [`desktop/LICENSE`](desktop/LICENSE), [`android/LICENSE`](android/LICENSE) and [`ios/NOTICE`](ios/NOTICE).
