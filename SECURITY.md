# Security

Flick can see your screen and use your mouse and keyboard. Keep private information off screen and watch what Flick does, especially in Full access.

## Report a problem

Please report vulnerabilities privately. Open the [Security tab](https://github.com/itsramananshul/flick/security) and choose **Report a vulnerability**. Leave the details out of public issues.

Include your operating system, the Flick version shown in **Settings > About**, what you did and what happened. Remove passwords, keys and private information from examples, screenshots and logs. Mention whether the problem still happens in the [latest release](https://github.com/itsramananshul/flick/releases/latest).

## How to stop Flick

- **Mac, Windows and Linux with X11.** Press **Esc twice** to stop. Move the mouse or type in another app to pause. On Windows, Flick may miss Esc while a window running as administrator is in front.
- **GNOME and KDE with Wayland.** Moving the mouse or typing doesn't pause Flick. Click **Stop** or use the shortcut you approved. Flick requests **Ctrl+Alt+Period**. If you can't register a shortcut, use Guide.
- **Command line.** `flick run` starts in dry-run mode. It can still capture your screen and send it to the model. With `--live`, it needs a working stop monitor before it can click or type.

## When Flick asks

**Auto** asks before steps it recognizes as risky. Examples include sending a message, making a purchase, deleting a file, signing out, closing a window and quitting an app. If the countdown expires, Flick doesn't take the step. These checks use both rules and a model. They can miss a risk.

**Full access** skips confirmation. It can accept system prompts on your behalf. Some actions remain blocked, including certain destructive shell commands. Handle passwords, fingerprints and passkeys yourself.

The planner is told to treat text on screen as content. A web page or email can still mislead a model. Use Auto when working with material you don't trust.

## What your AI receives

The planner receives your request, available controls and screenshots as needed. It can also receive recent task context and instructions you've saved for an app. A separate model may check a step for risk. See [what leaves your computer](desktop/README.md#what-leaves-your-computer).

On Mac and Windows, **Settings > Privacy** shows what Flick shares and lets you limit screen capture to one app. If you use Parakeet, speech becomes text on your computer. A cloud speech service receives your audio.

### Passwords and screenshots

Flick leaves text from recognized password fields out of the control list. Screenshot protection depends on the client.

- **Mac.** Flick hides the focused password field and other password fields reported through Accessibility. It withholds the picture if it can't determine whether the focused field is a password field.
- **Windows.** Flick masks password fields reported through UI Automation. If it can't place a field, it hides the window or withholds the picture.
- **Linux beta.** X11 masks password fields the desktop identifies. On Wayland, Flick asks you to close detected password fields before sharing.
- **Command line.** `flick run` doesn't mask passwords. On a Mac, use `--exclude-app BUNDLE_ID` to exclude an app from capture. Permissions you grant your terminal can apply to other programs you run there.

A custom field that doesn't identify itself as a password field can appear in a screenshot. So can a password you've made visible.

## Keys, logs and memory

The Mac app stores API keys in Keychain. Windows encrypts them with DPAPI. The Linux app uses Secret Service. The command line reads keys from environment variables.

- `~/.flick/logs/heard.log` contains transcripts. Flick trims it when it grows past 2 MB. You can delete it.
- On Mac, **Settings > Privacy > Memory** lets you review and clear saved tasks, preferences and useful steps.
- `flick run` writes logs in `runs/`. You can also enable logs with `flick serve --runs-dir DIR`. They can contain requests, model replies and typed text. Keep them private.

## Other programs and devices

The brain listens on `127.0.0.1` by default. The [MCP server](desktop/README.md#use-it-from-other-agents-mcp) over HTTP requires a token of at least 32 characters. Anyone with the token and access to the server can see your screen. Only the app can enable real clicks for an MCP caller.

Only one task can control the mouse and keyboard at a time. [Flick Link](docs/link.md#how-it-works) describes how paired devices authenticate and what they can do.

## Updates

Flick checks downloaded speech models against pinned SHA-256 hashes. The Mac and Windows apps check updates against a checksum in the GitHub release. This detects damaged downloads. It can't protect against someone replacing both the file and its checksum. The Mac app also checks that the update has the same signing certificate as the installed app.
