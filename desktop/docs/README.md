# Flick desktop guide

[Build from source](../README.md#build-from-source) · [Privacy](../README.md#what-leaves-your-computer) · [Windows](../clients/windows/README.md) · [Project](https://github.com/itsramananshul/flick)

## Try it on Mac

Open the menu-bar icon, choose **Demo** in setup and select **Dry-run**. The scripted planner needs no model account. Dry-run can still capture your screen. For a walkthrough, **Guide** points at the target with a blue triangle and a short label. Press Escape twice to stop.

Use **Settings → Privacy** to share one app. Review the recipients before you connect. Voice transcription, Live mode and the safety checker have separate provider choices. A local planner alone does not guarantee that those other services stay on this Mac.

## Use an installed CLI

| Choice in Settings → Models | Planner | Check your own sign-in |
| --- | --- | --- |
| Use my ChatGPT plan | `chatgpt:` | `codex login status` |
| Claude Code | `claude-code:` | `claude auth status` |

Sign in directly in the vendor's CLI. Flick never opens its credential files. Both planners receive the current request and screen context. Flick launches a trusted executable by absolute path with a restricted environment and an empty working folder. The CLI itself handles authentication. Your plan's limits and the provider's data handling apply.

Codex receives one tool, `flick_commands`. Claude Code receives frames and instructions over stdin. The CLI must support safe mode, restricted mode, an empty tool list, strict MCP configuration and nonpersistent sessions. Flick checks the initialization event for empty tool and MCP lists and accepts only plain command lines from a successful turn. Unsupported versions or incompatible managed settings can make this route unavailable. The separate `claude:` alias still selects the Anthropic API with a key.

OpenCode appears in `flick doctor` for status only. A configured integration does not establish a valid login. The inspected versions of `opencode run` have no equivalent tool and MCP lockdown. Gemini's API providers remain available, with no Gemini CLI planner.

## Local files and upgrades

- The source build uses the adjacent `.venv`. Keep it beside the source tree as described in the [build instructions](../README.md#build-from-source).
- The brain reads `~/.config/flick/config.toml`, `./flick.toml`, `FLICK_*` environment variables and `~/.flick` for private data. The app uses `dev.flick.desktop` for preferences and Keychain entries.
- Look in `~/Library/Logs/Flick/brain.log` for startup problems. Session logs in `runs/` can include requests, replies and typed text. Keep them private.
- Updates are manual. Review [Flick releases](https://github.com/itsramananshul/flick/releases) or rebuild locally. A new ad-hoc build may require granting macOS permissions again.

## Change the icon

Run `make app` in `desktop/`. The icon generator draws [the black cursor](../app/Resources/Flick.svg) on a white rounded square for all ten macOS sizes and creates the ICNS with iconutil. The menu bar uses [the white mask](../app/Resources/Flick-white.svg) as a template. Linux packaging uses the black SVG.
