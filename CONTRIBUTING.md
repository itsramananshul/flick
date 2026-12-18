# Contributing

Thanks for helping. You don't need to write code to be useful.

- **Something went wrong?** [Open an issue](https://github.com/itsramananshul/flick/issues/new) with what you said, what Flick did, and your system version. Check screenshots and logs for private details first.
- **An idea or a question?** Post it in [Discussions](https://github.com/itsramananshul/flick/discussions).
- **A security problem?** Don't open an issue. Follow [Security](SECURITY.md).
- **A small fix,** such as a typo or a clear bug? Send a pull request.
- **A bigger change?** Open an issue first, so nobody does the work twice.

## Send a change

1. Fork the repository and make a branch.
2. Make one change per pull request, with a test when it changes what Flick does.
3. Run the checks that match your change (see [The merge gate](#the-merge-gate)).
4. In the pull request, say what changed, why, and on which system you tried it. Add a picture if it changes how something looks.

Your change is published under the [MIT licence](LICENSE), like the rest of Flick.

The rest of this page is about the Mac and Windows apps and the brain they share. Run its commands from `desktop/`. The [developer guide](desktop/README.md) explains how the parts fit together. For the phone apps, see [Android](android/README.md#build-it-yourself) and [iPhone](ios/README.md).

## Set up

On a Mac or Linux:

```sh
make venv
make test-brain
```

On Windows, in PowerShell:

```powershell
py -3.12 -m venv .venv
.\.venv\Scripts\python.exe -m pip install -e ".[dev]"
.\.venv\Scripts\python.exe -m pytest
```

Keep the checkout path short on Windows. The Rust build fails when a path is longer than 260 characters.

## Rules

1. **Tests stay offline.** They don't use the network, the real screen or the real mouse and keyboard. Use `providers/fake.py`, `decide/fake.py`, `httpx.MockTransport` and made-up screenshots.
2. **All input goes through the safety gate.** Anything that clicks or types passes `safety/gate.py` and stops on Esc twice.
3. **The command line and the protocol start in dry-run.** The apps ask for `drive` themselves.
4. **No vendor SDKs.** Providers use `httpx` and follow `providers/base.py`. Never put a key in an error message.
5. **No telemetry or analytics.** Logs stay on the computer.
6. **Pin exact versions** of dependencies, and say why a new one is needed.
7. **No secrets** in code, tests, fixtures or git history. Use made-up names and addresses in examples.
8. **Nothing written for one app.** Flick has to work in apps it has never seen, so don't add names, positions or steps for a single app. See [docs/any-app.md](docs/any-app.md).

## The merge gate

`make ci` runs every check. This repository has no hosted CI, so run the parts that match your change before you push.

| Command | What it checks |
|---|---|
| `make ci-lint` | Formatting and lint for Python and Rust. Type errors are counted, not enforced |
| `make ci-schema` | The protocol schema, its examples and the brain's messages |
| `make ci-python` | All Python tests, with a minimum coverage on macOS |
| `make ci-rust` | Clippy and all client tests |
| `make ci-swift` | The Mac app's build and tests (macOS only) |
| `make ci-security` | Secrets in the git history, known vulnerabilities, licences, personal paths and addresses, and merge conflict markers |

If `make ci-leaks` reports a made-up path or address in a test, use `example.com` or a name that isn't a home folder. When the test needs that exact value, add it to `scripts/ci/leaks-ignore.txt` with the reason.

`make fmt` formats Python and Rust. `make tools` downloads the pinned checking tools into `.tools/`. For Rust you need the pinned toolchain:

```sh
rustup toolchain install 1.98.1 --component clippy,rustfmt
rustup target add x86_64-pc-windows-msvc --toolchain 1.98.1
```

For the Mac app, run `app/scripts/test.sh` instead of plain `swift test`, which runs no tests when only the Command Line Tools are installed.

A test that can't pass on Windows is skipped by name in `tests/conftest.py`, with the reason.

## Common changes

**Add a provider.** Create `src/flick/providers/<vendor>.py` with `create(model, config)`. Register it in `VENDORS` in `providers/__init__.py`. Add its key variable, and its address if it needs one, in `config.py`. Test the streaming with a mocked transport in `tests/test_providers.py`.

**Add a decider.** Create `src/flick/decide/<name>.py` with `create(spec_rest, config)`, following `Decider` in `decide/base.py`. Register it in `decide/__init__.py` and test it with a mocked transport.

**Change the protocol.** Edit [protocol/flick-protocol.v1.json](desktop/protocol/flick-protocol.v1.json) first, then the brain and each client. See [protocol/README.md](desktop/protocol/README.md).

**Change the safety gate or the command grammar.** Parts of both also exist in Rust. Run `make test-gate-parity` or `make test-lines-parity` to see where they differ.

**Change how the apps look.** Follow [docs/design.md](docs/design.md).

**Change a benchmark.** [BENCHMARKS.md](desktop/BENCHMARKS.md) is generated from `benchmarks/*.json`. Run `make bench-report` instead of editing it.

## Style

Python 3.11 or newer, with type hints. Small modules. Docstrings that say why, in plain words.
