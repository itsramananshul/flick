# Windows and Linux clients

This Rust workspace holds the Windows and Linux apps and two command-line clients, `flick-windows` and `flick-linux`. The Mac app is in [`../app`](../app).

- [Windows](windows/README.md): the app, its command-line client and the installer
- [MONOREPO.md](MONOREPO.md): what each folder holds, and the build and test commands

## Try a client without touching your computer

`--fake` uses a made-up screen and no real input. Run these from `desktop/`:

```sh
make brain        # in one terminal
cargo run --manifest-path clients/Cargo.toml -p flick-linux -- --fake --text "show me a dry run"
```

The tests use the same fakes (`core/src/fakes.rs`). `make test-clients` also runs each client against the real brain with a scripted model.

## Linux

### Desktop app

Make `Flick-linux.AppImage` executable and run it. Use `--appimage-extract-and-run` on machines without FUSE. The image includes GTK, Python, the brain, speech recognition libraries, fonts and audio clients. The desktop supplies its accessibility and session buses, audio server, and display server. Updates in Settings use GitHub Releases and check the matching entry in `SHA256SUMS.txt` before replacing a writable AppImage.

On first launch, choose a signed-in agent or enter a model and an OpenAI-compatible endpoint. A supplied key is stored through Secret Service. If no keyring is available, Flick explains why it cannot save the key. For ChatGPT, install Codex, run `codex login` and select **Scan again**. Settings also controls sharing accessible controls, Guide or Drive, microphone, automatic listening and starting at login. Keep the AppImage in place if you enable login startup.

Click the microphone or use Ctrl+D in Ask. On X11, Ctrl+Alt+Space toggles listening globally. Install the local Parakeet v3 model in Voice first. Audio comes from PulseAudio or PipeWire's Pulse server. Say “Flick” before a command while other audio plays.

### Running from source

Build from this directory with `cargo build --locked -j2 -p flick-linux`. Install the brain in a Python virtual environment first (see `make venv` in the parent directory). The strip uses system Python at `/usr/bin/python3`, GTK 3, GIO and Cairo. The [AppImage versions](linux/gtk-versions.txt) are pinned separately. On Debian 12 install `python3-gi python3-gi-cairo gir1.2-gtk-3.0`. Install `at-spi2-core` and run in an X11 desktop with a session bus, XInput 2 and XTest.

Set `FLICK_PYTHON` to the absolute path of the virtual environment's Python and choose a provider during setup. Launch `target/debug/flick-linux` or `target/debug/flick-linux --mode drive`. Each task starts an authenticated loopback brain. The demo model cannot drive the whole screen.

Allow desktop control, click the top strip, then type your request and press Return. Auto asks before risky steps. Full access skips those questions and keeps the deny rules. Cancel and timeout refuse a confirmation. X11 also checks the raw hardware button press. On X11, move the mouse or press a key to pause, click the paused field and type `go on` to resume. Esc twice stops a task. Right-click the strip to quit.

X11 checks exposed AT-SPI password bounds before encoding each frame. It cannot recognize secrets in custom-drawn controls that supply no password role. Avoid sensitive screens. The app shares display 1.

### Building the AppImage

Run `linux/packaging/build-appimage.sh` from here on x86_64 Linux. Use Ubuntu 22.04 for the runtime libraries. To build against a separate clean Ubuntu tree, set `FLICK_SYSROOT` to its absolute path. Install GTK 3, GTK layer shell and Secret Service with their GI typelibs, DejaVu fonts, Adwaita icons, shared-mime-info, PipeWire libraries and modules, and pulseaudio-utils in that tree. The build system needs the pinned Rust toolchain, Clang, PipeWire development headers, binutils, pkg-config, Cairo and GObject Introspection development headers, Python 3, a C compiler, curl and standard archive tools. The package uses standalone CPython. Build the client on a system with glibc 2.35 or older compatible symbols. The output under `../.scratch/appimage/` includes both stable and versioned filenames and a checksum list.

### Command line

```
flick-linux [--brain URL] [--text TEXT] [--mode dry-run|guide] [--private NAME|pid:N]
```

Headless requests cannot authorize Drive. The graphical app handles consent.

`--private NAME` limits it to one app. The name can be the process, the program file, the X11 window class or the accessibility name. If two copies of the app run, use `pid:N`.

| Part | X11 | Wayland |
|---|---|---|
| Whole screen | Root window, with RandR for the monitors | ScreenCast portal and PipeWire (the `pipewire` feature) |
| One app | The app's own windows, through Composite, on black | ScreenCast portal. You pick the window |
| Controls | AT-SPI for the foreground app or the private target | AT-SPI for the private target |
| Input | XTest | RemoteDesktop portal |
| Emergency stop | Esc twice via XInput2 | GlobalShortcuts portal, Ctrl+Alt+Period requested |

Wayland defaults to Guide on first setup. Pick the primary monitor. For Drive, enable **Allow Remote Interaction** on GNOME or approve remote control on Plasma, then accept a stop shortcut. Without both pointer and keyboard access and a bound shortcut, Drive won't start. The portal asks to share again for each task. Flick installs a user launcher and icon on Wayland so the portal can identify the AppImage.

On X11, whole-screen Drive can read named menu commands and set numeric controls when the foreground app exposes them through AT-SPI and control sharing is on. Flick checks the value after setting it. Opening an app requests a fresh view of its controls. Media commands need a player that exposes MPRIS.

Wayland cannot verify physical clicks or detect typing. On GNOME and KDE, moving the mouse does not pause Flick. Other compositors may supply usable cursor positions. The stream doesn't identify who moved the pointer, and Flick ignores brief movement after its own input to avoid false pauses. Don't rely on movement to stop a task. Use Stop or the shortcut shown by the desktop. GTK layer shell places the strip on Plasma and supported wlroots desktops. GNOME uses a normal window. Drag the arrow to move it and use Alt+Tab if it goes behind another app. The cursor overlay requires layer shell and one monitor. The portal does not establish the owner of a selected window. Flick withholds the frame when a password field is exposed because global coordinates can be unreliable.

### What has been tested

X11 testing used Debian 12, Openbox, Xvfb and TigerVNC with a scripted provider and a separate live brain. The integration test covers password geometry, Private capture, element actions held-key release, named menus, numeric read-back and a test MPRIS player. Install xdotool for the GTK fixture. Voice testing used a synthetic audio source. Clean Ubuntu 22.04 and 24.04, Debian 12 and Fedora 43 root filesystems were used to check AppImage setup over a shared X display.

An Ubuntu 26.04.1 LTS KVM guest ran three desktop sessions as an ordinary user. On Xubuntu (Xfce session 4.20.4), checks covered setup, login startup, monitor resizing, the microphone shortcut and live-model tasks. On GNOME Shell 50.1 and Plasma 6.6.7, a scripted provider exercised real Wayland portal permissions, screen capture, pointer and keyboard input, and emergency stop. Both remembered the shortcut after reboot and requested remote access again. Sway was tested for strip placement and typing only. Later live-model runs typed into editors and tested emergency stop on both GNOME and Plasma. Physical hardware remains untested.

## Dependencies

Versions are exact in `Cargo.toml`, with checksums in `Cargo.lock`. Build with `--locked`. Add a dependency only with a pinned version and a reason.
