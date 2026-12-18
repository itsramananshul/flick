# Windows and Linux clients

This Rust workspace holds the Windows app and two command-line clients, `flick-windows` and `flick-linux`. The Mac app is in [`../app`](../app).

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

Linux has a command-line client only. It plans and points, but has no way to move the mouse or type.

```
flick-linux [--brain URL] [--text TEXT] [--mode dry-run|guide|background] [--private NAME|pid:N]
```

The code for real input exists, but the command refuses `--mode drive`, because it has no window to ask for your consent in. `--mode background --private NAME` does act: it presses controls in that one app through accessibility, and answers no to every question.

`--private NAME` limits it to one app. The name can be the process, the program file, the X11 window class or the accessibility name. If two copies of the app run, use `pid:N`.

| Part | X11 | Wayland |
|---|---|---|
| Whole screen | Root window, with RandR for the monitors | ScreenCast portal and PipeWire (the `pipewire` feature) |
| One app | The app's own windows, through Composite, on black | ScreenCast portal. You pick the window |
| Controls | AT-SPI, only for the app in `--private` | The same |
| Input | XTest | RemoteDesktop portal |
| Esc twice | XInput2 | GlobalShortcuts portal, Super+Esc by default |

With the whole screen shared, the Linux client doesn't read controls.

On Wayland the portal doesn't say which program owns the window you pick, so Flick relies on your choice.

### What has been tested

`make e2e-linux` has passed on Ubuntu 24.04 with Xvfb (X11), and `make appimage-linux` has built an AppImage there. The Wayland code compiles against PipeWire, but has not been run on a real Wayland desktop. No Linux build is published.

## Dependencies

Versions are exact in `Cargo.toml`, with checksums in `Cargo.lock`. Build with `--locked`. Add a dependency only with a pinned version and a reason.
