# Working in any app

Flick has to act in apps it has never seen, also ones that draw their own
interface and tell the system little or nothing about it. This is what makes
that work, and what each client has to provide. Nothing here names an app.

## What the brain does

- **Picture first when the list is thin.** A fully self-drawn window gives an
  empty element list. The picture alone was enough in every such app measured,
  so there is no text recognition step.
- **Look before done** (`Brain._unseen`). A `done` in the same turn as drawing,
  dragging, several clicks, a click where the list has no control, or text no
  field read back is sent back with the picture of the result. At most twice a
  task.
- **Giving up** (`GAVE_UP`). The first `done` that says "couldn't" is sent back
  once with other routes to try. Never after a refused or declined step.
- **A stronger model when stuck** (`Brain._stronger`). On a ChatGPT plan the
  rest of the task goes to the plan's own default model after giving up, or
  after three turns that changed nothing. A model the user picked stays.
- **His work is safe.** No save, export or overwrite unless asked; typing and
  inserting replace the selection, so deselect first; undo a wrong step.

## What a client has to provide

| | Mac | Windows |
|---|---|---|
| Picture after every step, longest edge 1280, password fields masked | yes | yes |
| `ax.elements` for **every visible window of the app in front**, front to back: tool palettes, inspectors and other floating panels, popovers, dialogs | yes | yes, also tool windows; not a window a dialog blocks |
| Elements covered by another window of the app left out | yes | yes, and what is scrolled out of view |
| The accessibility tree of embedded web content asked for in any app that carries it, not by app name | yes | yes: the page is there on the first read (Chromium, Electron, WebView2 measured) |
| `drag`, `hold mouse` / `move` / `release mouse`, modifier held during a click | yes | yes |
| `field_value` after typing, when a field can be read back | yes | yes |
| `front_is_browser` from the system's registered browsers | yes | yes |
| `stale_target` when the place changed after the picture | yes | yes |

The brain turns `press cmd+shift+>` into the keys that make it
(`keys.unshifted`) before the client sees the line. The table is US layout.
