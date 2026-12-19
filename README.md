<p align="center">
  <br>
  <picture><source media="(prefers-color-scheme: dark)" srcset="assets/flick-logo-dark.svg"><img src="assets/flick-logo-light.svg" height="72" alt="Flick"></picture>
</p>

<h3 align="center">Tell your computer what to do.</h3>

<p align="center">Say it or type it, and Flick does the clicking and typing in the apps you already use.<br>Free and open source.</p>

<p align="center">
  <a href="https://github.com/itsramananshul/flick/releases/latest/download/Flick-mac.zip"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/download-mac-dark.svg"><img src="assets/front-page/download-mac-light.svg" width="144" alt="Download for Mac"></picture></a>
  <a href="https://github.com/itsramananshul/flick/releases/latest/download/Flick-windows.zip"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/download-windows-dark.svg"><img src="assets/front-page/download-windows-light.svg" width="144" alt="Download for Windows"></picture></a>
  <a href="https://github.com/itsramananshul/flick/releases/latest/download/Flick-linux.AppImage"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/download-linux-dark.svg"><img src="assets/front-page/download-linux-light.svg" width="144" alt="Download for Linux (beta)"></picture></a>
  <a href="https://github.com/itsramananshul/flick/releases/latest/download/Flick-android.apk"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/download-android-dark.svg"><img src="assets/front-page/download-android-light.svg" width="144" alt="Download for Android"></picture></a>
  <a href="ios/README.md"><picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/download-iphone-dark.svg"><img src="assets/front-page/download-iphone-light.svg" width="144" alt="Guide for iPhone"></picture></a>
</p>

<p align="center">
  <a href="https://flick.anshullabs.com/">Website</a> ·
  <a href="#start-in-three-steps">Start&nbsp;in&nbsp;three&nbsp;steps</a> ·
  <a href="#how-to-use-it">How&nbsp;to&nbsp;use&nbsp;it</a> ·
  <a href="#things-to-say">Things&nbsp;to&nbsp;say</a> ·
  <a href="https://github.com/itsramananshul/flick/discussions">Discussions</a>
</p>

<!-- video -->
https://github.com/user-attachments/assets/c0d1c0a0-4af9-4295-aa18-38690dfd3133

<p align="center"><sub>An animated preview, not a screen recording.</sub></p>
<!-- /video -->

<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/card-say-dark.webp"><img src="assets/front-page/card-say-light.webp" width="408" alt="Say it, and Flick does it. Someone says: Open Notes and write milk, eggs and bread. Flick's cursor clicks into a note and types the list."></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/card-change-dark.webp"><img src="assets/front-page/card-change-light.webp" width="408" alt="Change your mind halfway. Someone says: No, make it twenty. Flick changes the number of guests from 12 to 20."></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/card-anywhere-dark.webp"><img src="assets/front-page/card-anywhere-light.webp" width="408" alt="Works in the apps you have. Flick fills in a form, with a music app and a calculator open behind it."></picture>
  <picture><source media="(prefers-color-scheme: dark)" srcset="assets/front-page/card-asks-dark.webp"><img src="assets/front-page/card-asks-light.webp" width="408" alt="Asks first. Or doesn't. Before it sends an email, Flick shows a countdown with Cancel and Do it."></picture>
</p>

<p align="center"><sub>Drawings of Flick at work, not screenshots.</sub></p>

<a name="install"></a>

## Start in three steps

### 1. Get Flick

#### Mac

**What you need:** a Mac with Apple silicon and macOS 14 or newer.

1. Download [Flick for Mac](https://github.com/itsramananshul/flick/releases/latest/download/Flick-mac.zip), unzip it and open **Flick**.
2. macOS says it can't check the app. Click **Done**.
3. Open **System Settings > Privacy & Security**, scroll down, click **Open Anyway** and confirm.

Flick moves itself to your Applications folder.

#### Windows

**What you need:** a 64-bit PC with Windows 11, or Windows 10 version 1903 or newer.

1. Download [Flick for Windows](https://github.com/itsramananshul/flick/releases/latest/download/Flick-windows.zip) and unzip it into a folder of its own.
2. In that folder, open `bin\flick-windows-app.exe`.
3. If Windows shows a warning, click **More info**, then **Run anyway**.

#### Android

**What you need:** Android 11 or newer, and the address and key of a service with a model that can see images, such as OpenRouter or LiteLLM.

1. On your phone, download [Flick for Android](https://github.com/itsramananshul/flick/releases/latest/download/Flick-android.apk) and open the file.
2. If Android asks, allow your browser to install apps, then tap **Install**.
3. Open Flick and follow the setup. The [Android guide](android/README.md) explains each permission.

#### iPhone

**What you need:** an iPhone with iOS 27, a Mac with Xcode 27 and an Apple Account. You also need a service address and key for a model that can see images.

Follow the [iPhone guide](ios/README.md) to put Flick on your phone.

#### Linux (beta)

**What you need:** an x86_64 Linux computer with X11 or Wayland. Sign in to a command-line AI or use an OpenAI-compatible server.

Download [Flick for Linux](https://github.com/itsramananshul/flick/releases/latest/download/Flick-linux.AppImage) and open a terminal in the download folder.

```sh
chmod +x Flick-linux.AppImage
./Flick-linux.AppImage
```

Follow the [Linux guide](docs/linux.md) to set up your screen and microphone. On GNOME and KDE with Wayland, Flick starts in **Guide**. Choose **Drive** in **Settings > Safety** to let it click and type.

<a name="first-time-setup"></a>

### 2. Sign in to your AI

On Mac, Windows or Linux, you can use an AI account you already have. Pick one of these options.

- **ChatGPT:** install [Codex CLI](https://github.com/openai/codex), then run `codex login` in a terminal.
- **Claude:** install [Claude Code](https://docs.claude.com/en/docs/claude-code), then run `claude` and sign in.

Open Flick and select the account in **Settings > Agent**. If you just signed in, click **Scan again**. You can also [choose another AI](#choose-your-ai).

Finish setup on your computer. You can type requests if you prefer.

- **Permissions** (Mac): **Accessibility** to click and type, **Screen Recording** to see the screen, and **Microphone** to hear you.
- **The Parakeet speech model** (about 670 MB), which turns your voice into text on your own computer. You can skip it and type instead.

### 3. Say something

While the microphone is on, Flick treats everything said nearby as a request and sends the text to the AI service you chose. Turn the microphone off when you talk to others.

Click the microphone and try one of these requests. You can also switch the microphone on with **Control + Command** on a Mac or **Ctrl+Alt+Space** on Windows and Linux with X11.

> "Open Calculator and add 47 and 38"

> "Open YouTube, search for cardboard car builds and play the first video"

> "Flick, fill in this form with my name, Sam, and the city Rome" (with a form in front of you)

To stop, press **Esc twice**. On Wayland, use **Stop** or the shortcut you approved.

## How to use it

Look for the Flick strip near the top of your screen. On a Mac with a notch, it lives in the notch.

- **Talk.** Turn the microphone on with the keys above, or click it on the strip. Then just speak. There's nothing to hold and nothing to press when you finish.
- **Type.** Click the strip, write your request and press Return.
- **Watch.** The strip shows what Flick is doing. On desktops that support the cursor overlay, you can see where Flick is about to click.

Flick checks the result by reading a field back or looking at the screen again. If a step fails, it can try another way.

### Talk while it works

You don't have to wait for Flick to finish:

- **"Stop"** stops it right away.
- **"No, make it Friday"** changes what it's doing.
- **"Also add a title"** adds to the current task.
- **"After that, open Mail"** queues the next one. Typing it works too.
- **"What are you doing?"** gets an answer, and Flick keeps going.

### Stop it or take over

On Mac, Windows and Linux with X11, press **Esc twice** to stop. To pause instead, move the mouse or type in another app. You can take over even while Flick is thinking. Say or type "go on" to continue.

On GNOME and KDE with Wayland, moving the mouse or typing doesn't pause Flick. Click **Stop** or use the shortcut you approved.

### When to say its name

Flick tries to tell when you're speaking to it. If it doesn't react, start with its name: "Flick, fill in this form".

When a video or music is playing, start with Flick’s name. If you forget, the strip reminds you: **Say "Flick" first**. On Mac and Windows, say "Flick, stop" while Flick is idle to pause playback.

## Things to say

Describe the result you want, in your own words:

- "Open Calculator and work out 18 percent of 240"
- "Open Notes and write a shopping list with milk, eggs and bread"
- "Make this photo black and white"
- "What's on my screen?"

On Mac and Windows, Flick can choose menu commands by name, set a slider to an exact value and read it back, or play and pause media. On a Mac, it can also find a moment in a video file by what you see or hear.

It helps to say the name of the app if it isn't in front, and the exact button or field when several look alike. Split a long job into parts with "after that".

<details>
<summary><b>Short commands that start almost at once</b></summary>
<br>

On Mac and Windows, Flick can handle these directly when it can identify the target.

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

</details>

## Shortcuts

| | Mac | Windows |
|---|---|---|
| Microphone on or off | <kbd>⌃</kbd> <kbd>⌘</kbd> (Control + Command) | <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>Space</kbd> |
| Open Flick to type | <kbd>⌥</kbd> <kbd>⇧</kbd> <kbd>Space</kbd> (Option + Shift + Space) | <kbd>Ctrl</kbd> <kbd>Alt</kbd> <kbd>F</kbd> or click the strip |
| Stop everything | <kbd>Esc</kbd> <kbd>Esc</kbd> | <kbd>Esc</kbd> <kbd>Esc</kbd> |
| Microphone, while the text field is open | <kbd>⌘</kbd> <kbd>D</kbd> | <kbd>Ctrl</kbd> <kbd>D</kbd> |
| Cancel a question | <kbd>Esc</kbd> or click **Cancel** | Click **Cancel** |

Change the microphone shortcut in **Settings > Shortcuts**. On a Mac you can also change the shortcut that opens Flick.

On Windows, open **Settings > Shortcuts** (Ctrl+6 in Settings). Click a shortcut or use Tab and Enter, then press your new keys. Use Ctrl, Alt or Win with a key, optionally with Shift, or press a function key on its own. Esc cancels recording. **Clear** turns a shortcut off. **Default** restores its original setting. If a shortcut is taken, your old one stays in place.

You can also assign keys to **Pause or continue** and **Stop everything**. Pressing Esc twice always stops Flick. **Start Flick** is off by default. With Flick installed, choose a Ctrl+Alt combination to start it from its Start menu shortcut when it isn't running.

See [Linux shortcuts](docs/linux.md#x11) for X11 and Wayland.

## Auto and Full access

**Auto** is the default. Flick asks before steps it recognizes as hard to undo, such as deleting, buying, sending, posting, signing out, closing a window, quitting an app or answering a prompt from the system. You see a countdown with **Cancel** and **Do it**. If you don't answer, Flick skips that step.

**Full access** skips confirmation. Flick can accept system prompts on your behalf. Passwords, fingerprints and passkeys are still up to you.

Choose a mode in **Settings > Safety**. Flick is told to treat web pages and emails as information. The model can still make mistakes. Watch it work, especially in Full access.

## Choose your AI

Open **Settings > Agent**. Flick looks for the AI apps on your computer and shows what it found. Pick a model that can see images.

<details>
<summary><b>All the choices</b></summary>
<br>

- **ChatGPT plan:** Codex CLI, signed in. No API key. Leave the model on **Default** to get a fast one. **Faster replies** asks for the quicker service and can use up your plan sooner.
- **Claude plan:** Claude Code, signed in. No API key.
- **OpenCode, Gemini CLI, Qwen Code, Cursor Agent or Pi:** that app, installed and signed in.
- **API key** (Mac): a key from OpenAI, Anthropic, Google, OpenRouter or DeepSeek.
- **A model on your own computer** (Mac): Ollama. No API key required.
- **Your own program** (Mac): a command that takes the request and a screenshot.
- **Your own endpoint** (Windows and Linux): any OpenAI-compatible address, such as LiteLLM, with its key.

<p align="center"><img src="docs/screenshots/mac/settings-agent.png" width="640" alt="The Agent page in Flick's settings, with ChatGPT and Claude plans"></p>

</details>

## Settings

Click the gear on the strip. The list below shows the Mac settings. Some options differ on Windows and [Linux](docs/linux.md).

<details>
<summary><b>What's on each page</b></summary>
<br>

- **General:** show or hide Flick's cursor, change its speed, open Flick at login.
- **Agent:** choose your AI and model, or add an API key.
- **Voice:** download the speech model, set your language, have replies read out loud.
- **Safety:** switch between Auto and Full access, and set how long a question waits.
- **Privacy:** see what's sent and to whom, share only one app, manage permissions. On a Mac you can also give Flick standing instructions for one app, such as "Sign emails with Best, Sam" for Mail, and clear or turn off its memory of recent tasks.
- **Shortcuts:** change the keys.
- **Link** (Mac): pair your other devices.
- **Updates:** check for a new version and install it.
- **About:** see which version you have.

</details>

### Updates

On Mac and Windows, Flick checks for updates and installs them while you’re away. On Mac, the idle strip shows the new version and a short summary. Choose **Update now** to download, verify and restart, or **Later** to hide that notice until tomorrow or the next launch. Automatic updates still work while you’re away. Open **Settings > Updates** and choose **Restart now** once an update is ready. On a metered connection, Windows waits for you to click **Install**. On Linux, choose **Check for updates**, then **Download and install** if an update is available. Quit and reopen Flick.

## Use your devices together

Flick Link lets you speak to one device and have the work done on another: tell your phone "Open Chrome on my Mac".

1. Put both devices on the same Wi-Fi.
2. On the Mac, open **Settings > Link**, turn it on and click **Pair new device**.
3. On your phone, open **Settings > Link > Pair with a computer**. Scan the QR code or enter the address, then enter the pairing code.

To add a Windows PC, use the commands in the [Link guide](docs/link.md#1-pair-on-the-same-wi-fi). Your devices talk to each other directly, and only devices you've paired can connect.

## Privacy

- **Voice.** Parakeet turns speech into text on your computer. If you choose a cloud speech service on a Mac, it receives the audio.
- **Screen.** Your chosen AI receives your request, available controls and screenshots as needed. Commands Flick handles directly skip the planner.
- **Passwords.** Flick omits the contents of fields marked as passwords. An unmarked field or a password you've made visible can appear in a screenshot. Hide it first.
- **Keys.** The Mac app stores keys in Keychain. Windows encrypts them. Linux uses Secret Service.
- **One app.** To share just one app on Mac or Windows, open **Settings > Privacy** and choose Private mode.

See [Security](SECURITY.md) for details about screenshots, logs and saved requests.

## When something goes wrong

<details>
<summary><b>It hears you but does nothing</b></summary>
<br>

Start with its name, as in "Flick, open Safari". Check whether something is playing sound.
</details>

<details>
<summary><b>It doesn't hear you</b></summary>
<br>

Check that the microphone is on in the strip, that the speech model is downloaded (**Settings > Voice**), and that your system allows Flick to use the microphone.
</details>

<details>
<summary><b>It can't click, type or see the screen on a Mac</b></summary>
<br>

Open **System Settings > Privacy & Security** and turn Flick on under **Accessibility** and **Screen & System Audio Recording**. If it's already on, turn it off and on again, then reopen Flick.
</details>

<details>
<summary><b>It says "Not signed in"</b></summary>
<br>

Sign in with the command-line app in a terminal, then scan again in **Settings > Agent**.
</details>

<details>
<summary><b>It's slow, or got something wrong</b></summary>
<br>

With a ChatGPT plan, leave the model on **Default**. Close heavy apps. If it got something wrong, say what to change: "Flick, no, the other one".
</details>

Still stuck? [Open an issue](https://github.com/itsramananshul/flick/issues) with what you said, what Flick did, and your system version.

## Build it yourself

The Mac, Windows and Linux apps share a Python program called the brain. The [developer guide](desktop/README.md) explains how it fits together, how to run Flick from a terminal, and how other agents can use it over MCP. All the docs are listed in [`docs`](docs/README.md).

<details>
<summary><b>Build and test</b></summary>
<br>

**Mac:** you need Swift 6 and Python 3.12 or 3.13.

```sh
cd desktop
python3 -m venv .venv && .venv/bin/pip install -e ".[dev,local-stt]"
cd app && scripts/bundle.sh
open build.noindex/Flick.app
```

**Windows:** see [`desktop/clients/windows`](desktop/clients/windows/README.md). **Android:** see [`android`](android/README.md#build-it-yourself). **iPhone:** see [`ios`](ios/README.md).

**Linux:** see the [client build guide](desktop/clients/README.md#build-the-linux-beta).

**Tests:** run these from the repository root after setting up the Mac build.

```sh
(cd desktop && .venv/bin/python -m pytest -q)
(cd desktop/app && scripts/test.sh)
```

</details>

Want to help? Start with [Contributing](CONTRIBUTING.md). To report a security problem, see [Security](SECURITY.md).

## Licence

[MIT](LICENSE). Flick builds on other open-source projects, credited in [LICENSE](LICENSE), [`desktop/LICENSE`](desktop/LICENSE), [`android/LICENSE`](android/LICENSE) and [`ios/NOTICE`](ios/NOTICE).
