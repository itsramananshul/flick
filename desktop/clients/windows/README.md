# Flick for Windows

The Windows client: the shared Rust core (`../core`) plus real Windows
backends. One binary, `flick-windows`, talks to the brain over the loopback
WebSocket like the macOS app does.

```
flick-windows [--brain ws://127.0.0.1:8765/v1/session] [--text "..."]
                 [--mode dry-run|guide] [--private APP] [--seconds N]
flick-windows --fake ...      # fake backends, any OS: nothing captured or touched
```

Dry-run is the default. Full screen is the default capture scope; `--private
APP` (the executable name, e.g. `notepad`) binds the session to the topmost
running instance of that app (pid plus process creation time). Flick on
Windows acts only in the foreground, as a person does (Drive mode); there is
no background mode. The client prints what it shares before the first
frame, and Windows draws its yellow capture border around it while the run
lasts. `--private WindowsTerminal` is refused: its tabs can hold other
programs, so the agent could see or type into the wrong one. Start a shell in
a console window of its own (`conhost.exe powershell`) and name the shell.
Esc twice stops everything.

Command results and replies go to stdout. The exit status is 0 when the task
is done, when you stopped it with Esc twice, or when there was no `--text`
(a connection check); 1 when the brain stopped the task, `--seconds` ran out
first or the run failed (no brain, for one), with the reason on stderr; 2 for bad arguments, including a blank
`--text`. The Linux client (`flick-linux`) shares this runner.

If every build script fails on Windows with `LNK1104: cannot open file
...build_script_build-*.exe`, the checkout path is too long: files under
`clients\target` add about 130 characters, and the linker cannot open paths
over 260. Clone to a shorter path, or point Cargo at a short folder for the
session:

```powershell
$env:CARGO_TARGET_DIR = "C:\ft"
```

## What each part does

| Part | Windows API | Decisions (tested on any OS) |
|---|---|---|
| Process identity, window list | `OpenProcess` + `GetProcessTimes` (exited processes refused), `EnumWindows`, `IsWindowVisible`, `IsIconic`, `DWMWA_CLOAKED`, `DWMWA_EXTENDED_FRAME_BOUNDS` | `winlist.rs` |
| Capture, full screen | Windows.Graphics.Capture monitor item, D3D11 staging readback, WIC JPEG | `frame.rs` (crop, downscale to 1920 wide) |
| Capture, Private mode | one capture item per top-level window of the target, composited on black; no window or a failed window capture means no frame; `Frame.owner` is the target | `frame.rs` (composite), `winlist.rs` (paint order) |
| Accessibility | `IUIAutomation`, `ElementFromHandleBuildCache` on the target's windows, one cache request (control view, subtree) | `uia.rs` (`to_ax`, rect mapping, re-locating an element) |
| Secure fields | `IsPassword` cached; the value is never in the cache request and is read afterwards for plain fields only, never for a password field or under one; a password field is never acted on by element | `uia.rs` (`reads_value`, `plan_act`) |
| Act, drive | `SendInput`, every record tagged `EVENT_TAG` in `dwExtraInfo`, each key with its scan code on the foreground layout (`MapVirtualKeyExW`); in Private mode the bound app comes to the front first (`front::bring`). As a hand does it: the pointer glides in three hops, a drag moves in steps, the wheel turns a notch at a time. A typed line goes in chunks of 40 characters: after each one the caret of the target's focused field is read through UI Automation (text pattern, or `EM_GETSEL` and the value for a classic Edit control), and a chunk that lost or repeated characters (one burst in Windows 11 Notepad can, public #939) is taken back with Backspace, only what it put there, and typed again, at most twice; text the app rewrote is kept, and a field that cannot be read (a password field, another app's, full screen) gets one burst. Before each chunk after the first, a user key or button press, a scroll, lost hooks, a held modifier or another window in front stops the line. Refused while the user holds left or right Shift, Ctrl, Alt or Win (keys the agent holds itself are left out); in Private mode every point and press must be on the target's window and keys go out only while it is in front; punctuation through `VkKeyScanExW` on the foreground layout. Elements are pressed by `InvokePattern`, `TogglePattern`, `SelectionItemPattern`, `ExpandCollapsePattern`, `ValuePattern.SetValue` or `SetFocus`, and `type #N` focuses the field and types with the keyboard | `keys.rs` (`drive`, `humanize`, `modifier_guard`, `require_on_target`), `typing.rs` (`type_checked`), `uia.rs` (`plan_act`) |
| Held keys and buttons | what the agent holds (`hold control`, `hold mouse`) is tracked and let go of on Esc twice, takeover, `release all`, a `SendInput` that Windows cuts short (including a character left half typed) and exit; `computer.input.nack` lists what was released | core `plan::Held`, `Input::release_all`; `keys.rs` |
| Esc twice, takeover | `WH_KEYBOARD_LL` and `WH_MOUSE_LL` on their own thread, never swallowing input; the session polls them between brain messages and before every command; if the hook loop fails (`GetMessageW` returns -1) the session stops as if Esc was pressed twice | `hooks.rs`, core `safety.rs`, `session.rs` (`poll_user`) |

Esc twice stops the session in every mode. Takeover (user input interrupting
the agent) applies while commands run or the agent holds a key or button,
and not in guide mode, as in the macOS app: the rest of the batch never runs
and held keys are let go.

Esc twice may not reach Flick while a window running as administrator
has focus: Windows does not pass input meant for an elevated window to a
non-elevated process's hooks. Click a normal window first, or close the
terminal running `flick-windows`. The client says so before the first frame.

Drive mode needs a consent UI the headless binary does not have, so
`flick-windows` refuses `--mode drive` (TODO in `clients/core/src/runner.rs`);
the Flick app (`flick-windows-app`) acts in Drive. Drive is tested with fakes
on any OS and, on a Windows desktop, by `tests/e2e_windows.rs`.

The session sends `platform: "windows"` in `session.create`, so the brain plans
ctrl shortcuts (`cmd` is the Windows key there), the safety gate confirms
Shift+Delete and checks other combos for risk, and typed text goes through
the Windows shell deny rules.

Coordinates: the client is per-monitor DPI aware (v2), so global points are
physical pixels and every display reports scale 1. Full-screen capture uses
the primary monitor (display 1). At startup, `--private APP` picks the monitor
showing the largest part of the app's topmost visible window. It stays on
that monitor for the session. If you move the app to another monitor, start
a new session there.

## Tests

```
make test-windows      # every decision above, on any OS
make check-windows     # the real backends type-check for x86_64-pc-windows-msvc, warnings denied
make test-clients      # plus the real brain: tests/brain_platform.rs checks ctrl is planned for this client
```

`tests/e2e_windows.rs` runs on a real Windows desktop only (the
`windows-latest` CI job sets `FLICK_WINDOWS_E2E=1`): it starts the brain
with a scripted fake model and the fixture app (`src/bin/fixture.rs`: a Name
field, a Password field holding a known secret, a button), binds to the
fixture in Private mode, types into the field and presses the button through
UI Automation, and checks that the fixture saw the press, the secret never
appeared in any tree, every read and frame was the fixture's, a full-screen
frame is a JPEG of the primary display, and the hooks turn the user's Esc
twice into a stop while ignoring the agent's own tagged Esc.

## Windows verification

The Windows build and installer need verification on a Windows host. Run Clippy and the Rust client tests, then check capture, UI Automation and hooks against the fixture in an isolated desktop session. Use the packaging scripts below to verify the installer.

## Updates

Settings > Updates. Flick asks GitHub for the latest release
(`releases/latest` of itsramananshul/flick, tags `vMAJOR.MINOR.PATCH`,
drafts and prereleases ignored) 5 seconds after it starts, every hour (plus
up to 10 minutes at random), 20 seconds after the PC wakes and when the page
opens (both only when the last answer is over 5 minutes old), and on "Check
now". It sends the last answer's
ETag, so GitHub answers 304 while nothing has changed.

When the release is newer than the version built in (the repository's
`VERSION` file, stamped by `build.rs`), Flick downloads
`Flick-windows-<ver>.zip` and `SHA256SUMS.txt`, checks the zip's SHA-256 and
unpacks it into `<root>.new` beside the install folder. By itself it does
that at 1 MB/s at most, so a running task keeps its network. The version is
then ready, and Flick restarts into it once no task is running or queued, the
microphone hears nothing (sound that goes on for 10 minutes is not waited
for), nothing is being typed into Flick, and neither the PC nor Flick was
used for 2 minutes. "Restart now" on the page does it at once. With "Install
updates automatically" off, the page only says "Version Y is available" and
offers Install.

To restart, Flick starts `flick-updater` (from a copy in %TEMP%) and quits.
The updater waits
for Flick to exit, renames the install folder to `<root>.old` and
`<root>.new` into its place, starts the new Flick, and removes `<root>.old`
once the new one is still running 10 seconds later. When the new one exits
sooner, it goes to `<root>.failed` and the old one comes back and starts;
that version is then installed again only on a click. What Flick was doing
is in `%LOCALAPPDATA%\Flick\update.json` for those seconds: whether the
microphone was on, the mode, and the open page of Settings, so the next
Flick goes on the same way (on a locked PC the microphone stays closed until
it is unlocked).
It logs to `%LOCALAPPDATA%\Flick\update.log`. No installer, prompt, UAC,
service or scheduled task. Only a copy in a per-user folder (under
%LOCALAPPDATA% or the user profile, never Program Files) updates itself;
an MSI install says it cannot. The rules (version compare, asset pick,
checksum, when to restart, swap and roll back) are in `src/update.rs` and
tested on any OS. A test build made with `FLICK_UPDATE_FEED` set to a local
`latest.json` updates from there instead of GitHub; a released one cannot.

`scripts/release-windows.ps1 <ver>` (repository root) builds the portable
Flick with `build-msi.ps1 -StageOnly`, zips it, adds its line to the
release's `SHA256SUMS.txt` (the Mac line stays) and uploads both with
`gh release upload --clobber`, creating release `v<ver>` if the Mac side
has not.

## Start menu and desktop

The copy installed in `%LOCALAPPDATA%\Flick\app` makes `Flick.lnk` in the
Start menu (`%APPDATA%\Microsoft\Windows\Start Menu\Programs`, so Start
search finds "Flick") and on the desktop (the real one, which may be in
OneDrive), both pointing at `app\bin\flick-windows-app.exe` with
`flick.ico`. Updates swap that folder in place, so they keep working. At
every start Flick puts back a missing or broken Start menu entry. The
desktop shortcut is made once: if the user deletes it, Flick remembers
that in `%LOCALAPPDATA%\Flick\desktop-shortcut.txt` and never makes it
again. A `Flick.lnk` pointing at another file that exists is left alone, and
a copy run from anywhere else makes no shortcuts. The rules are in
`src/shortcut.rs`, the files in `src/win/shortcut.rs`. The portable install
has no uninstaller; deleting `%LOCALAPPDATA%\Flick` and the two shortcuts
removes it.

## Packaging

`packaging/build-msi.ps1` builds `Flick-<version>-x64.msi` (WiX 5, pinned):
the release client in `bin\` (added to PATH), the python.org Windows
embeddable Python in `brain\python\` (version and SHA-256 pinned in the
script), the brain and its dependencies next to it, `flick-brain.cmd`
to start it on loopback, and `flick.cmd`, the Start menu entry. Only
`bin\` goes on PATH, so `bin\flick-brain.cmd` runs the brain launcher one
folder up: `flick-brain.cmd` (arguments pass through, e.g. `--port 8799`)
and `flick-windows` both work by name in a new terminal (public #1105).

- **Started by hand.** `flick-windows` run from a terminal, without
  `--fake`, starts the bundled brain itself when nothing listens at `--brain`
  (public #1213: it used to stop at "connection refused"). It finds the brain
  one folder above its own `bin\` (`brain\python\python.exe`), runs it the
  way `flick-brain.cmd` does on the `--brain` port, waits up to a minute
  for it to listen, prints its notes (a missing model key, for one), and
  stops it when the run ends; the brain also exits when the client's pipe to
  it closes. If the brain exits before it listens, never listens, or dies
  during the run, the error ends with the brain's own output, one `brain:`
  line each. A brain that already listens is used as is. `--fake` never
  starts one (it is the Start menu entry's check), and a client outside an
  install adds how to start a brain to "cannot reach the brain".

- **What a user sees.** The installer shows the license, its progress and a
  last page that says where Flick was installed and that it is in the
  Start menu (WiX's UI extension, pinned to the WiX version). The Start menu
  entry "Flick" (all users) runs `flick.cmd`. It first says that the
  Windows preview plans each task and shows what it would do, and does not
  click or type yet. It starts the brain in its own minimized window through
  `flick-brain.cmd`, unless a brain already answers. It waits up to a
  minute for the connection check to pass (`flick-windows --fake` with no
  task: fake backends, so the check installs no input hooks and captures no
  screen), then asks for tasks and runs each one with `flick-windows` in
  dry-run. `cmd.exe` runs both launchers, so no new program ships for them;
  the build writes them with CRLF line ends. Apps and features lists Flick
  with links to the project and its issues, and removes it.
- **Install check.** Run `packaging/check-msi.ps1` on a disposable Windows runner after the build. It installs the
  MSI silently and checks the Apps and features entry (name, version,
  publisher, uninstall command), the Start menu entry and its target, the
  installed files, that the installed brain imports, and, with the PATH a
  new terminal gets, that `flick-brain.cmd` and `flick-windows` are
  found by name and the brain starts by name. Then it uninstalls
  and checks that the entry, the Start menu entry and the folder are gone.

- **Signed Python.** Windows Smart App Control, which runs only signed or
  reputable code, blocked the unsigned `_asyncio.pyd` and `_overlapped.pyd` of
  the earlier standalone CPython, so the brain could not start (public #810).
  python.org's embeddable Python is signed, and the build fails unless every
  `.exe`, `.dll` and `.pyd` in it has a valid signature from an exact,
  expected signer, matched by certificate thumbprint and common name: the
  Python Software Foundation for everything except `vcruntime140.dll` and
  `vcruntime140_1.dll`, which are Microsoft's: their own signature ("Microsoft
  Windows Software Compatibility Publisher"), or the Windows system catalog's
  ("Microsoft Windows"), which Windows can report instead because it ships the
  same DLLs. The SHA-256 pin on the archive fixes the files themselves. A
  failed check lists every file that did not match.
- **Hash-locked dependencies,** as the macOS DMG does: every dependency is an
  exact pin in `pyproject.toml` (with `pywin32`, mcp's Windows-only
  dependency, under a `sys_platform == 'win32'` marker), installed from
  `scripts/brain-lock-windows.txt` (`python3 scripts/dmg_brain.py lock`
  regenerates it with `uv pip compile --python-platform x86_64-pc-windows-msvc
  --generate-hashes`) with `--require-hashes --no-deps`, wheels only, from
  PyPI only, with `PIP_CONFIG_FILE` set to the null device and no `PIP_*`
  variable from the build machine. The build fails if the lock and the pins
  differ or if pip installed anything that is not an exact pin. The embeddable
  Python has no pip, so a host Python of the same minor version installs into
  its `Lib\site-packages` through a throwaway build venv, and the brain itself
  is built offline (`--no-build-isolation --no-index`) with the locked
  setuptools.
- **Only what the brain runs,** as the macOS DMG does (`PRUNE_SITE` in
  `scripts/dmg_brain.py`). setuptools is left out after the build: its
  unsigned launchers would ship, and its `distutils-precedence.pth` would run
  at every brain start. Of pywin32 only what mcp imports stays: `pywintypes`,
  `win32api`, `win32con` and `win32job` (with `_win32sysloader` and the
  pywintypes DLL). Pythonwin, COM, ISAPI, the service host, the demos, tests,
  headers and the other extension modules are left out. The build, and the
  install check on the installed copy, import these modules and fail if they
  do not load.
- **Still unsigned:** the client and the compiled parts of some dependency
  wheels (cffi, cryptography, msgpack, pillow, pydantic-core, pywin32,
  rpds-py, websockets). The build prints them; Smart App Control judges those
  by reputation.
- **Isolated brain:** `flick-brain.cmd` runs `python.exe -I -B`, so user
  site-packages, `PYTHONPATH` and `PYTHONUSERBASE` cannot load code into it.
- **No build-machine paths:** the client is built with `--remap-path-prefix`
  for the checkout and the cargo home, pip installs with `--no-compile`,
  `direct_url.json` and the console-script launchers are removed, byte-code is
  compiled once with
  `python -B -m compileall -f -s <stage> -p brain\python --invalidation-mode unchecked-hash`,
  and the build fails if any staged file still names the checkout, the stage
  folder or the cargo home.

It builds a file; it does not sign, upload or publish. The `msi` CI job runs it
on every pull request, with Python 3.13 as the host.

```
pwsh clients/windows/packaging/build-msi.ps1 -HostPython python
```
