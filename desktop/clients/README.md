# Windows and Linux clients

This Rust workspace holds the Windows and X11 apps and two command-line clients, `flick-windows` and `flick-linux`. The Mac app is in [`../app`](../app).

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

On first launch, choose an installed agent or enter a model and an OpenAI-compatible endpoint. A supplied key is stored through Secret Service. If no keyring is available, Flick explains why it cannot save the key. Settings also controls accessible control sharing, Guide or Drive, microphone and automatic listening.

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
| Esc twice | XInput2 | GlobalShortcuts portal, Super+Esc by default |

Wayland defaults to Guide on first setup. Pick the primary monitor. The portal does not establish the owner of a selected window. Flick withholds the frame if a password field is exposed because global coordinates can be unreliable. Drive requires both RemoteDesktop devices and a bound stop shortcut. Wayland does not provide X11-style physical input verification or pause-on-input. Use Stop or the compositor-assigned shortcut. GTK layer shell places the strip on KDE and wlroots. Other desktops use a regular window. The cursor overlay requires layer shell and one monitor.

### What has been tested

X11 testing used Debian 12, Openbox, Xvfb and TigerVNC with a scripted provider and a separate live brain. The integration test covers password geometry, Private capture, element actions and held-key release. Voice testing used a synthetic audio source. Clean Ubuntu 22.04 and 24.04, Debian 12 and Fedora 43 root filesystems were used to check AppImage setup over a shared X display.

The Wayland strip and keyboard entry ran on nested KWin and Sway. The ordinary window ran on Mutter. GNOME Shell needed a login service unavailable in the container. Neither virtual portal delivered screen frames, so Wayland capture, driving, shortcut activation and physical hardware remain unverified.

## Dependencies

Versions are exact in `Cargo.toml`, with checksums in `Cargo.lock`. Build with `--locked`. Add a dependency only with a pinned version and a reason.
