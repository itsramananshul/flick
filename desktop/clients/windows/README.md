# Flick for Windows

This page is for building, testing and packaging the Windows app. To install and use it, read the [user guide](../../../README.md#windows).

**On this page:** [Build](#build) · [The command-line client](#the-command-line-client) · [How it works](#how-it-works) · [Tests](#tests) · [Updates](#updates) · [Shortcuts in Windows](#shortcuts-in-windows) · [Make a release](#make-a-release) · [The MSI](#the-msi)

The folder builds these programs:

| Program | What it is |
|---|---|
| `flick-windows-app.exe` | The app: the strip, Flick's cursor, setup, settings and voice |
| `flick-windows.exe` | A command-line client for dry runs and tests |
| `flick-updater.exe` | Swaps in a new version after the app has closed |
| `flick-fixture.exe` | A small window the end-to-end test clicks in |

The session, safety and privacy code is shared with Linux in [`../core`](../core). The app starts the brain that ships beside it and talks to it over a local WebSocket, as the Mac app does.

## Build

You need Rust 1.98.1 with the MSVC tools, and Python 3.13 to package the brain. From the repository root:

```powershell
cargo build --release --locked --manifest-path desktop\clients\Cargo.toml -p flick-windows
```

If the linker stops with `LNK1104: cannot open file`, the path to the checkout is too long. Use a shorter one, or put the build output somewhere short:

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
```

## The command-line client

```
flick-windows [--brain URL] [--text "..."] [--mode dry-run|guide] [--private APP] [--seconds N]
flick-windows --fake --text "..."
```

It does a dry run unless you ask for `guide`. It refuses `drive`, because it has no window to ask for your consent in. `--fake` uses a made-up screen and works on any system.

If no brain is running, the installed `flick-windows` starts the one it came with and stops it at the end. From a source build, start a brain first with `flick serve`.

`--private notepad` limits it to one app. Windows Terminal is refused, because its tabs can hold other programs. Start a shell with `conhost.exe powershell` and use `--private powershell`.

It exits with 0 when the task is done or you stopped it, 1 when it failed or ran out of time, and 2 for wrong arguments.

## How it works

| Part | How | Code |
|---|---|---|
| Finding windows | `EnumWindows`, with the process id and start time so a reused id isn't mistaken for the same app | `winlist.rs` |
| Pictures | Windows.Graphics.Capture, scaled to at most 1,920 pixels wide. With one app shared, only its windows, on black | `frame.rs` |
| Controls | UI Automation. Values of password fields are never requested | `uia.rs` |
| Password fields in pictures | Painted over before a picture is encoded, where UI Automation finds them and the picture confirms it | `mask.rs`, `win/secure.rs` |
| Windows' own prompts | Told by the program that shows them and the folder it runs from, never by their text | `prompt.rs` |
| Sound from other apps | Each app's peak level, read only while the microphone is on, never recorded | `win/sound.rs` |
| Pressing and typing | UI Automation patterns where the control has them, `SendInput` otherwise | `keys.rs`, `typing.rs` |
| Esc twice, and noticing your input | Low-level keyboard and mouse hooks on their own thread. They never swallow a key | `hooks.rs` |
| The app's windows | `island.rs`, `pointer.rs`, `capsule.rs`, `prefs.rs`, `onboard.rs` | `app/` |

A few things that aren't obvious from the code:

- A picture is held back for a moment while a password field can't be placed in it: the first time it shows (about 0.6 s), or while it scrolls. If that goes on for 1.5 s, its whole window is painted over instead. A field that a site turns into an ordinary one to show the password can't be recognised.
- Flick marks its own input (`EVENT_TAG`), so the hooks can tell it from yours.
- With one app shared, text goes in 40 characters at a time and is read back. Some apps, such as Notepad on Windows 11, lose characters from one long burst. A bad piece is deleted and typed again, at most twice.
- Flick won't act while you hold Shift, Ctrl, Alt or Win.
- Windows doesn't pass input meant for an administrator's window to other programs. Esc twice doesn't work while such a window is in front. Click another window first.
- Positions are physical pixels, and each display counts as scale 1. The command-line client captures the main display, or the one showing the app in `--private`.

## Tests

```sh
make test-windows      # on any system, with fakes
make check-windows     # type-checks the Windows code from any system
make test-clients      # adds runs against the real brain with a scripted model
```

`tests/e2e_windows.rs` needs a real Windows desktop and only runs with `FLICK_WINDOWS_E2E=1`. It types in the fixture's field and presses its button, checks that the password in the fixture never shows up, and checks that Esc twice stops the run. It uses the real mouse and keyboard, so don't touch the computer while it runs.

## Updates

The app asks GitHub for the latest release 5 seconds after it starts, about every hour, after the PC wakes, when you open **Settings > Updates** and when you press **Check now**.

A new version is downloaded in the background, at most 1 MB a second, and checked against `SHA256SUMS.txt`. On a metered network Flick only shows the version and waits for **Install**. Flick then restarts into it when all of this is true:

- No task is running or waiting, and nothing is being typed into Flick.
- The microphone hears nothing. Sound that goes on for 10 minutes no longer counts.
- Nobody has used the PC or Flick for 2 minutes.

**Restart now** does it at once. With **Install updates automatically** off, the page offers **Install** instead.

To restart, Flick starts `flick-updater` and closes. The updater swaps the folders and starts the new version. If that closes within 10 seconds, the updater puts the old one back, and Flick tries that version again only when you click **Install**. The microphone, the mode and the open settings page are restored from `%LOCALAPPDATA%\Flick\update.json`.

The updater writes `%LOCALAPPDATA%\Flick\update.log`. Only a copy in your own user folder can update itself. A copy installed from the MSI can't. The rules are in `src/update.rs`.

To test updates, build with `FLICK_UPDATE_FEED` set to the address of a local `latest.json`. Released builds only ask GitHub.

## Shortcuts in Windows

The copy in `%LOCALAPPDATA%\Flick\app` adds Flick to the Start menu and the desktop. It puts back a missing Start menu entry each time it starts. It makes the desktop shortcut only once, so it stays deleted if you delete it. Copies in other folders make no shortcuts. The rules are in `src/shortcut.rs`.

To remove Flick, delete `%LOCALAPPDATA%\Flick` and the two shortcuts. Your settings and speech models in `%USERPROFILE%\.flick` stay until you delete that too.

## Make a release

From the repository root, with the GitHub CLI signed in:

```powershell
powershell -ExecutionPolicy Bypass -File scripts\release-windows.ps1 0.2.10 -HostPython python
```

This publishes. It builds the app and its brain, zips them, adds the checksum to the release's `SHA256SUMS.txt` and uploads both to release `v0.2.10`. The zip is uploaded a second time as `Flick-windows.zip`, so the download link on the front page stays the same for every version. It creates the release if there isn't one. Every running copy of Flick is then offered the update.

## The MSI

```powershell
pwsh desktop/clients/windows/packaging/build-msi.ps1 -HostPython python
```

This builds `Flick-<version>-x64.msi` and doesn't publish it. The releases use the zip, not the MSI. The MSI's Start menu entry opens `flick.cmd`, a terminal that does dry runs, not the app.

`packaging/check-msi.ps1` installs the MSI, checks it and removes it again. Run it only on a machine you can throw away.

How the packaged brain is built, for the zip and the MSI:

- **Python is python.org's signed build.** Smart App Control blocked the unsigned one. The build checks the signature of every file in it.
- **Dependencies come from a lock file with hashes** (`scripts/brain-lock-windows.txt` in `desktop`). `python3 scripts/dmg_brain.py lock` makes it again.
- **It runs isolated** (`python -I -B`), so your own Python packages and settings can't load into it.
- **Unused parts are left out**, such as setuptools and most of pywin32.
- **The build fails if a file contains a path from the build machine.**

Flick's own programs and some compiled dependencies aren't signed, so Windows may show a warning.
