# How Flick acts on the screen

On Mac, Windows and Linux with X11, Flick reads the controls of the app in front and acts on them by number. A screenshot goes along when the list isn't enough. Wayland has no control list, so Flick uses the picture there.

## The list of controls

Each turn, the planner gets the app in front, its open menus and dialogs, the menu bar and the Dock or taskbar, one control per line:

```
#12 button "Send" @734,144 68x28
#3 textfield "Search" = "cats" (focused) @400,60 320x28
#8 checkbox "Wi-Fi" (on) @120,300 20x20
#2 button "Delete" (in open dialog) @520,400 80x28
```

A line holds the role, name, value, state, layer, centre and size.

- The list has at most 150 lines, ordered by relevance: what's on top, the focused field, the app's controls, the menu bar, the Dock, disabled controls, then text.
- Only controls that are on screen are listed.
- Password fields are never listed, nor anything inside them.
- Flick reads the list again after a command or when the picture changes. An unchanged list is sent as one short message.

## Commands

```
press #N "name"     click the control (a text field gets the keyboard)
type #N "text"      click the field and type; a one-line field is replaced
focus #N            give it the keyboard
select #N "name"    the same as press, for rows, tabs and options
scroll #N DX DY     scroll at the control; scroll #N down / up / left / right
```

- **The name is a check.** If the number and the name disagree and exactly one enabled control has that name, Flick uses that one. If none has it, the line is refused with `wrong_element`.
- **Flick looks again before it acts.** A control that is gone gives `stale_target`. One that only moved is used at its new place.
- **Real input.** Flick moves the pointer to the control, clicks and types with real events. It uses an accessibility press only for a control that a click can't reach.
- **Covered controls.** If another window is in the way, the line is refused with `covered_target`. Windows that let clicks through don't count.
- **Read back.** After typing, Flick reads the field and tells the planner what it holds.
- **Repeats.** Two presses of the same control in a row are 0.4 s apart, so a page can finish reacting to the first.

A turn can have several lines: up to 6, or up to 20 on controls that stay put, such as a calculator's keys.

## When a picture is sent

If the list names at least 6 controls of the app, the turn goes without a picture. Flick adds one when the task is visual, a line failed or was refused, the planner used pixel commands, or it asked for one with `inspect`. A short list, as in a game or a canvas, always gets a picture.

`FLICK_PICTURE=always` sends one every turn.

## When a line is refused

The planner is told which lines ran, which one was refused and why, and plans again from the current screen. Steps that worked aren't repeated. A covered control gets at most two more plans in a row.

## Password fields

Frames are held while Flick can't tell whether a password field is focused. Nothing is sent and no line runs until the check succeeds. [Security](../SECURITY.md) describes what is masked on each system.

## Where the code is

| Part | File |
|---|---|
| Control list on the Mac | `desktop/app/Sources/FlickCore/ElementScan.swift`, `FlickClient/ScreenElements.swift` |
| Acting on a control, cover check | `desktop/app/Sources/FlickClient/ElementDrive.swift` |
| Password mask | `desktop/app/Sources/FlickClient/SecureFieldMask.swift` |
| Windows | `desktop/clients/windows/src/win/ax.rs`, `desktop/clients/core/src/privacy.rs`, `session.rs` |
| List format and commands | `desktop/src/flick/elements.py`, `commands.py` |
| Prompt, choice of picture | `desktop/src/flick/brain/prompt.py`, `brain/loop.py` |
| Refusals | `desktop/src/flick/server/dispatch.py` |

The Rust parser in `desktop/clients/brain/lines` is a port of the Python one. `tests/fixtures/lines_cases.json` keeps them the same. When they disagree, fix the Rust.

To look at the list without acting:

```sh
flick-client elements --screen --rows     # the list and how long it took to read
flick-client hit --app NAME X Y           # what is under a point
```
