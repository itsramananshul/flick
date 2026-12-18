# Command-line accounts and local files

This page covers how the brain uses the AI apps on your computer, and where Flick keeps its files. For everything else, see the [developer guide](../README.md) and the [list of docs](../../docs/README.md).

## Command-line apps

Flick can plan with an AI app you've already signed in to. You sign in to that app yourself. Flick starts it and never opens its saved sign-in.

| App | Model setting | Sign in | Check |
|---|---|---|---|
| Codex CLI | `chatgpt:` | `codex login` | `codex login status` |
| Claude Code | `claude-code:` | `claude`, then sign in | `claude auth status` |
| OpenCode | `opencode:` | `opencode auth login` | `flick doctor` |
| Gemini CLI | `gemini-cli:` | In the app | No check; try a request |
| Qwen Code | `qwen-code:` | In the app | No check; try a request |
| Cursor Agent | `cursor-agent:` | `cursor-agent login` | `flick doctor` |
| Pi | `pi:` | `pi auth` | `flick doctor` |
| Your own program | `custom-cli:` | | |

`claude:` without `-code` is different. It uses the Anthropic API with a key.

How each one runs:

- **Codex** stays open for the length of a task. It gets one tool, which returns Flick's command lines, and no shell, web search or other tools. See [docs/chatgpt-plan.md](../../docs/chatgpt-plan.md).
- **Claude Code** gets each request on its standard input, with no tools and no MCP servers. Flick checks that both lists are empty when it starts.
- **The others** start once per step, in an empty folder, with tools, MCP servers and saved sessions off and without your API keys in the environment. Flick throws away an answer that is unfinished or used a tool.

A version of an app that can't be locked down this way is refused with a message that says why.

**Your own program.** Set `FLICK_CUSTOM_CLI` to its full path and its arguments. `{prompt}` and `{screenshot}` must each be an argument of their own:

```sh
export FLICK_CUSTOM_CLI='/usr/local/bin/my-planner --ask {prompt} --image {screenshot}'
```

On a Mac you can enter it under **Custom command** in **Settings > Agent**.

## Local files

| Path | What's in it |
|---|---|
| `~/.config/flick/config.toml` | Your settings for the brain and the command line |
| `~/.flick` | Speech models, notes, Flick Link and `logs/heard.log` |
| `~/Library/Logs/Flick/brain.log` | The log of the brain the Mac app started |
| `%LOCALAPPDATA%\Flick` | The installed copy on Windows, `brain.log` and `update.log` |
| `runs/` | Logs from `flick run`, in the folder you ran it from |

`runs/` and `heard.log` can hold things you said or typed. Keep them private.

The Mac app's own settings and Keychain items are stored under `dev.flick.desktop`.

## The icon

`make app` draws the Mac icon from [Flick.svg](../app/Resources/Flick.svg). The menu bar uses [Flick-white.svg](../app/Resources/Flick-white.svg).
