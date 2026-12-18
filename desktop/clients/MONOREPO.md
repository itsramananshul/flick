# Where the code is

Flick has one brain, written in Python, and one app per system. They share one protocol, and tests check every side against it. Paths are relative to `desktop/`.

```
src/flick/                 the brain
tests/                     tests for the brain
app/                       the Mac app, flick-client and FixtureApp (Swift)
protocol/                  the messages between an app and the brain (JSON Schema)
clients/                   Rust workspace
  protocol/                the same messages as Rust types
  core/                    sessions, safety, privacy and test fakes, shared by Windows and Linux
  windows/                 the Windows app, its updater and the flick-windows command
  linux/                   the X11 app and the flick-linux command
  brain/                   parts of the brain ported to Rust: gate, lines, pycompat
  scripts/fake_brain.py    the real brain with a scripted model, for client tests
Makefile                   one target per part
```

The crates in `clients/brain` are not used by the apps yet. Tests keep them in step with the Python code.

## Build and test

| Part | Build | Test |
|---|---|---|
| Brain | `make venv` | `make test-brain` |
| Mac app | `make app` | `make test-macos` |
| Windows | See [windows/README.md](windows/README.md#build) | `make test-windows`, `make check-windows` |
| Linux | `make build-clients`, `make appimage-linux`, on Linux | `make test-linux`, `make check-linux`, `make e2e-linux` |
| All Rust code | | `make test-clients` |
| Protocol | | `make test-protocol` |
| Everything | | `make test-all` |

`check-windows` and `check-linux` type-check the code for that system from any computer. The Rust tests also run on any computer, because screen capture, input and accessibility have fakes.

## Why Rust for Windows and Linux

It can call each system's own capture, accessibility and input APIs, and it ships as a single program without a runtime. Memory safety matters in a program that controls the keyboard. Every dependency is pinned in `Cargo.toml` and `Cargo.lock`.

## Rules every client keeps

They are in [protocol/README.md](../protocol/README.md#rules-every-client-keeps).

## Credit

The Windows key and pointer mapping (`clients/windows/src/keys.rs`) is ported from the Windows port in the aievolutionpl/Voice-control-agent fork (`src/flick/act/windows.py`, [MIT](https://github.com/aievolutionpl/Voice-control-agent/blob/main/LICENSE)).
