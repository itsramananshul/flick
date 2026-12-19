# Windows and Linux clients

For installation, see [Windows](../../README.md#windows) or [Linux (beta)](../../docs/linux.md). To build the Windows app, follow the [Windows developer guide](windows/README.md).

The Rust workspace shares the session and input code in [core](core) between [windows](windows) and [linux](linux). Each client supplies its own screen capture, accessibility and input backends. The [Mac client](../app) uses Swift. All three speak the same [protocol](../protocol/README.md).

## Try a client with a simulated screen

Run these commands from `desktop/`. In one terminal, start the brain with a scripted model.

```sh
make venv
.venv/bin/flick serve --provider fake:demo --decider local
```

In a second terminal, start the client. The fake backends work on any system and don't touch your screen, mouse or keyboard.

```sh
cargo run --locked --manifest-path clients/Cargo.toml -p flick-linux -- --fake --text "show me a dry run"
```

Run `make test-clients` to test the workspace. See [MONOREPO.md](MONOREPO.md) for individual test targets.

## Build the Linux beta

On x86_64 Linux, run `make appimage-linux` from `desktop/`. The [packaging script](linux/packaging/build-appimage.sh) lists the build dependencies. The AppImage bundles the desktop app and its Python brain. The release download is named `Flick-linux.AppImage`.

| Feature | X11 | Wayland |
|---|---|---|
| Screen capture | Root window and RandR | ScreenCast portal and PipeWire |
| Input | XTest | RemoteDesktop portal |
| Stop | Esc twice through XInput2 | A shortcut approved through the GlobalShortcuts portal |
| Active app controls in the desktop app | AT-SPI | Unavailable |

Plain Cargo builds omit PipeWire. Use the `pipewire` feature for Wayland capture. To test X11 with a virtual display, see the [test script](linux/scripts/e2e.sh) and run `make e2e-linux`.

## Dependencies

Pin exact versions in `Cargo.toml`, include the updated `Cargo.lock` and explain why the dependency is needed. Build with `--locked`.
