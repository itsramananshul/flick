# Security

Flick sees your screen and can use your mouse and keyboard. This page says what it protects, what it doesn't, and how to report a problem.

**On this page:** [Report a problem](#report-a-problem) · [What Flick does to protect you](#what-flick-does-to-protect-you) · [What you should know](#what-you-should-know)

## Report a problem

Don't put the details of a vulnerability in a public issue. Open the repository's [Security tab](https://github.com/itsramananshul/flick/security) and choose **Report a vulnerability**. Only you and the maintainer can see the report.

Say what you did, what happened, and which version and system you used (**Settings > About** shows the version). Leave out real passwords and private pictures. Fixes go into the [latest release](https://github.com/itsramananshul/flick/releases/latest), so check that the problem is still there.

## What Flick does to protect you

**You see what is shared first.** Setup shows what is sent and to which company before the first picture leaves the computer. **Settings > Privacy** shows it at any time. Private mode limits Flick to one app.

**You can always stop it.** Esc twice stops everything and releases held keys. The app listens for it, not the brain. On Windows, Esc doesn't reach Flick while a window running as administrator is in front. `flick run --live` won't start if it can't listen for Esc.

**Your input wins.** Moving the mouse or pressing a key while Flick acts pauses it.

**Auto asks before steps that are hard to undo.** That covers deleting, sending, posting, paying, signing out, entering passwords, closing windows and quitting apps. Flick shows a countdown, and no answer means no. The check combines fixed rules with a model's opinion, so it can miss something.

**Full access doesn't ask.** It only keeps the fixed list of refused actions, such as typing a destructive shell command. Use it only when you're watching.

**Text on the screen isn't an instruction.** The planner is told to treat web pages and emails as content. A model can still be fooled, which is another reason to stay in Auto.

**Password fields are never read.** Their contents are left out of the list of controls on every system. Pictures are different:

- The Mac app blacks out the password field you're in. If it can't tell whether the field is a password field, it sends no picture. It hides other password fields when the app or browser reports them to Accessibility.
- The Windows app (0.2.10 and newer) paints over password fields that the app or browser reports to UI Automation. While it can't place one in the picture, it holds the picture back or paints over the whole window.
- Custom controls that don't say they are password fields are not hidden on either system. A password you've made visible can be in the picture too.
- `flick run` doesn't black out anything.

**Keys aren't kept in plain files.** The Mac app uses the Keychain and the Windows app encrypts them with DPAPI. The command line reads environment variables and never saves them. Logs and error messages leave keys out.

**The brain only listens on this computer.** The MCP server over HTTP also binds to `127.0.0.1` and needs a token of at least 32 characters. Anyone with the token can see your screen through it. Only the app can allow real clicks for an MCP caller.

**Only one agent acts at a time.** A second run that would use the mouse is refused.

**Paired devices are authenticated.** [docs/link.md](docs/link.md) describes pairing and what a paired device may do.

**Downloads are checked.** Dependencies have exact versions, and speech models are checked with SHA-256. Both apps compare an update with the checksum in the same GitHub release. The Mac app also requires the same signing certificate as the copy you're running. The Windows app has no signature to check, so there the checksum catches a damaged download but not a release someone has tampered with.

## What you should know

- The AI you choose gets your request, the list of controls on the screen and often a picture of it. Its own privacy terms apply. To keep all of it on your computer, use a local planner and a local speech model.
- `~/.flick/logs/heard.log` keeps what Flick heard, up to 2 MB. It is never uploaded, and you can delete it.
- `runs/*.jsonl`, written by `flick run` and by `flick serve --runs-dir`, holds requests, model answers and typed text. Keep it private.
- `flick run --exclude-app <bundle id>` hides an app, such as a password manager, from pictures on a Mac.
- For `flick run`, macOS gives the permissions to your terminal, so every program you start there has them too. The Mac app has its own.
