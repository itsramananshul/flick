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

### X11 app

Build from this directory with `cargo build --locked -j2 -p flick-linux`. Install the brain in a Python virtual environment first (see `make venv` in the parent directory). The strip uses system Python at `/usr/bin/python3`, GTK 3, GIO and Cairo. The [tested versions](linux/gtk-versions.txt) are available on Debian 12 through `python3-gi python3-gi-cairo gir1.2-gtk-3.0`. Install `at-spi2-core` and run in an X11 desktop with a session bus, XInput 2 and XTest.

Set `FLICK_PYTHON` to the absolute path of the virtual environment's Python and `FLICK_PROVIDER` to your chosen provider spec. Launch `target/debug/flick-linux` or `target/debug/flick-linux --mode drive`. Each task starts an authenticated loopback brain. The demo model cannot drive the whole screen.

Allow desktop control, click the top strip, then type your request and press Return. Auto asks before risky steps. Full access skips those questions and keeps the deny rules. Cancel, timeout and injected clicks refuse a confirmation. Move the mouse or press a key to pause, click the paused field and type `go on` to resume. Esc twice stops a task. Right-click the strip to quit.

X11 checks exposed AT-SPI password bounds before encoding each frame. It cannot recognize secrets in custom-drawn controls that supply no password role. Avoid sensitive screens. The app currently shares display 1, with typed requests only. Voice capture, setup and Wayland drive are pending.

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

On Wayland the portal doesn't say which program owns the window you pick, so Flick relies on your choice.

### What has been tested

The X11 app was exercised in a Debian 12 container under Openbox on Xvfb and TigerVNC with a test-only scripted provider. The Xvfb integration test covers password geometry, Private capture, element actions and held-key release. A live provider and physical hardware remain untested.


`make e2e-linux` has passed on Ubuntu 24.04 with Xvfb (X11), and `make appimage-linux` has built an AppImage there. The Wayland code compiles against PipeWire, but has not been run on a real Wayland desktop. No Linux build is published.

## Dependencies

Versions are exact in `Cargo.toml`, with checksums in `Cargo.lock`. Build with `--locked`. Add a dependency only with a pinned version and a reason.
