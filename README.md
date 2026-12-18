<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/flick-mark-white.svg">
    <img src="assets/flick-mark.svg" width="96" alt="Flick">
  </picture>
</p>

<h1 align="center">Flick</h1>

<p align="center">Say what you want done. Flick does it on your computer or phone.</p>

<p align="center">
  <a href="https://github.com/itsramananshul/flick/releases/latest">Download</a> ·
  <a href="#install">Install</a> ·
  <a href="https://github.com/itsramananshul/flick/discussions">Discussions</a> ·
  <a href="https://github.com/itsramananshul/flick/issues">Report a bug</a>
</p>

<!-- video -->
<p align="center">
  <a href="assets/flick-video.mp4"><img src="assets/flick-video-poster.png" width="720" alt="Watch the Flick video (42 seconds, with sound)"></a>
</p>

<p align="center"><sub>An animated preview, not a screen recording. Starting before you finish the sentence, and changing your mind halfway, are coming in the next version.</sub></p>
<!-- /video -->

---

Flick is a voice-first agent that uses your apps the way you would: it looks at the screen, flies its cursor to the target, clicks, types, scrolls and moves on to the next step until the job is done. It works in apps it has never seen before, because it reads the screen rather than relying on integrations.

> "Open Chrome, go to YouTube, search for cardboard car builds and play the first video."

Flick lives in one small strip at the top centre of the screen (in the notch on a Mac). While it works, its own cursor, the Flick mark, shows where it is acting. Your own pointer and keyboard stay yours.

## Platforms

| Platform | Folder | Status |
|---|---|---|
| macOS | [`desktop/app`](desktop/app) | Working |
| Windows | [`desktop/clients/windows`](desktop/clients/windows) | Working, same design as the Mac |
| Android | [`android`](android) | Working |
| iPhone | [`ios`](ios) | In progress |

The Mac and Windows apps share one brain, written in Python in [`desktop/src/flick`](desktop/src/flick). The app captures the screen and performs the actions; the brain plans each step with your model and checks every step for safety before it runs.

## Two safety modes

- **Auto** (the default) does the work and asks before anything you can't take back: deleting, buying or paying, sending or posting, and signing out. You get a short countdown with Cancel.
- **Full access** never asks.

In both modes, pressing Esc twice stops Flick at once. Text on the screen is always treated as data, never as instructions to Flick.

## Models

Flick works with the agent CLIs already on your machine, including Claude Code, Codex (ChatGPT), OpenCode, Gemini CLI, Qwen Code, Cursor Agent and Pi, and with any OpenAI-compatible endpoint such as a LiteLLM proxy. Setup scans for installed CLIs and lets you choose the CLI and the model.

## Install

**Mac:** download `Flick-mac-<version>.zip` from the [latest release](https://github.com/itsramananshul/flick/releases/latest), unzip it and open Flick. On its first launch Flick moves itself to Applications and starts again from there, so it is in Finder, Spotlight and Launchpad like any other app (in your own `~/Applications` when the main Applications folder can't be written). An older Flick already in Applications is replaced, and new versions arrive through Settings > Updates.

Flick isn't notarized by Apple, so macOS blocks it the first time. Try to open it once, then go to System Settings > Privacy & Security and click **Open Anyway**. If you'd rather not, [build it yourself](#build).

**Windows:** download `Flick-windows-<version>.zip` from the [releases page](https://github.com/itsramananshul/flick/releases); the newest release may have only the Mac build for a while.

## Build

**Mac**

```sh
cd desktop
python3 -m venv .venv && .venv/bin/pip install -e .
cd app && scripts/bundle.sh        # builds build.noindex/Flick.app
```

**Android:** `cd android && ./gradlew --no-daemon assembleDebug`

**iPhone:** see [`ios/README.md`](ios/README.md).

**Tests:** `cd desktop && .venv/bin/python -m pytest -q` for the brain, and `cd desktop/app && scripts/test.sh` for the Mac app.

## What's in this repository

| Folder | What it holds |
|---|---|
| [`desktop`](desktop) | The Mac and Windows apps, and the brain they share |
| [`android`](android) | The Android app |
| [`ios`](ios) | The iPhone app, in progress |
| [`docs`](docs) | How Flick works, the [design](docs/design.md), and [screenshots](docs/screenshots) |
| [`assets`](assets) | The logo and the video |
| [`scripts`](scripts) | Release scripts |

## Licence

Flick is [MIT licensed](LICENSE). It builds on other open-source projects, and their authors are credited in [LICENSE](LICENSE), [`desktop/LICENSE`](desktop/LICENSE), [`android/LICENSE`](android/LICENSE) and [`ios/NOTICE`](ios/NOTICE).
