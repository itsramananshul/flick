# Working in any app

Flick finds controls from what the app shows and what it tells the operating system. A new app should work without a list of steps written just for it.

## How Flick finds a control

The client sends a screenshot and a numbered list of controls. The list comes from the system's accessibility tools. It can include a floating palette or dialog as well as the main window. An app that draws its own controls may give Flick very little to read. In that case the planner uses the picture.

For a request such as **Make this photo black and white**, the planner can try several routes.

- **Look for a visible control.** A command such as `press #12 "Apply"` identifies a control by number and checks its name. If the target has changed, the client can reject the step with `stale_target`. The planner gets a fresh view.
- **Search the menus.** The client reads commands from the app in front. The brain answers `lookup "black and white"` from that list. If the app offers the command, the planner can choose it by its full path, such as `menu "Image > Black and White"`.
- **Look in context.** Some tools appear only after selecting an object. The planner can also try the app's search field, panels or shortcut menu.
- **Look up instructions.** With a ChatGPT plan, the brain can search the web after checking the menus. It filters the question to remove details such as file paths and selected text. The lookup includes the app's name and version. Set `web_howto = false` to turn it off. The answer is a hint. Flick still has to find the control in the app.

See [menu matching](../desktop/src/flick/server/menus.py), [web lookup](../desktop/src/flick/server/howto.py) and the [planner instructions](../desktop/src/flick/brain/prompt.py).

## What each client can do

The planner uses the capabilities the client reports. An individual app may expose only some controls.

| Request | Mac | Windows |
|---|---|---|
| Choose a menu command by name | Yes | Yes |
| Set a slider or timeline to a value and read it back | Yes | Yes |
| Play or pause media | Yes | Yes |
| Find a moment in a video file by what appears or is said | Yes | No |
| Request extra context about the selection with `context.query` | Yes | No |

For example, `set #7 "35%"` asks for a position within a control's range. `set #7 "35"` asks for 35 in the control's own units. The client reports the value it reads back. If the control has no usable range, the planner needs another route.

`media play` and `media pause` specify the desired state. When Flick is busy, **Stop** ends its task. When it's idle, **Flick, stop** can pause playback.

See the [command grammar](../desktop/src/flick/commands.py), [Windows implementation](../desktop/clients/windows/src/win/ax/commands.rs) and [client protocol](../desktop/protocol/README.md).

## How Flick checks its work

The [brain](../desktop/src/flick/brain/loop.py) stops running a batch of steps if one fails or is refused. Later steps may depend on the one that failed.

A field can report what was typed. A click often gives less information. If the planner claims success before it has seen the result, the brain can ask it to check the next screen. For document edits it can compare the result with the view before the first change. This helps catch mistakes such as replacing a title while adding a paragraph. A result that can't be verified should be reported as such.

## What the client must protect

- Leave password text out of the control list. Mark system prompts and distinguish requests for a password, passkey or fingerprint. Leave authentication to the user.
- Recheck the target before acting. A click planned for one window mustn't land in another.
- Route input through the [safety gate](../desktop/src/flick/safety/gate.py). In Auto, ask before accepting a system prompt. A user who declines a step hasn't asked Flick to find a way around it.

See [Security](../SECURITY.md) for the limits of these checks.

## How Flick remembers a useful route

A follow-up can refer to a recent task even when saved memory is off. On a Mac, **Settings > Privacy > Memory** also lets Flick keep useful steps between sessions. For example, it can remember which menu command worked in an app. It skips web browsers and leaves out typed text. **Clear memory** removes saved routes and memories. See [how routes are stored](../desktop/src/flick/ways.py).
