# Element first on the desktop

Why the phone app acted faster and more reliably than the Mac and Windows
apps, and what changed so the desktop works the same way.

## What was measured

From the owner's own run logs on the Mac (29 runs, 139 planner turns,
default whole-screen sessions):

| | Before |
|---|---|
| Turns that had an element list | 0 of 139 |
| Time to the model's first token, median (p90) | 2.70 s (3.83 s) |
| Time from one turn to the next, median (p90) | 4.53 s (14.5 s) |
| Input tokens per turn | about 8,000 |
| Commands per turn | usually 1 |

One run shows the problem by itself. Asked "Can you start the video?" in a
browser, the model wrote `move 445 515`, then `move 83 627`, then
`move 42 639`: one guessed pixel per turn, about 4.3 s each, and it never
clicked.

## Why the phone app was better

1. **It sees the screen as a list.** Every turn the phone sends a numbered
   table of every window's elements: role, name, value, on or off, focused,
   disabled, centre and size. The desktop sent that table only in Private
   mode (one shared app). A default session shares the whole screen, and
   there the model got a screenshot and nothing else.
2. **It acts on the element, not on a pixel.** `tap #7 "Send"` names the
   element and its id. The phone checks the name against the id, reads the
   element again, and taps it. The desktop model had to read coordinates off
   a picture, and a small miss lands on the wrong control or on nothing.
3. **It does several steps per turn.** With ids that hold still, the phone
   model writes up to six lines per turn. The desktop prompt was written
   around the screenshot, so the model took one careful step, waited for the
   next picture, and paid the full model latency every time.
4. **The desktop had the parts, switched off.** The element table, the
   element commands (`press #N`, `type #N`, `focus #N`) and the stale-target
   check all existed. The Mac client only read the table when a target app
   was set, and the brain refused tables from any other session.

Reading the tree was also slower than it had to be. On the Mac one node cost
about twelve calls to the accessibility service. Measured on Finder (436
nodes): 480 to 1,027 ms read one attribute at a time, 76 to 157 ms with one
batched call per node, 45 to 56 ms with batched calls and each level of the
tree read in parallel. The Dock (37 nodes) takes 1 to 3 ms.

## What changed

### The list (every turn, every session)

A whole-screen session now sends the table too. It lists the app in front,
its open menus, popovers, sheets and dialogs, the menu bar's titles and the
Dock (the taskbar on Windows). One line per element:

    #12 button "Send" @734,144 68x28
    #3 textfield "Search" = "cats" (focused) @400,60 320x28
    #8 checkbox "Wi-Fi" (on) @120,300 20x20
    #41 menubaritem "File" (menu bar) @52,12 38x24
    #57 dockitem "Notes" (Dock) @640,1050 48x48
    #2 button "Delete" (in open dialog) @520,400 80x28

- Role, name, value, state (`(on)`, `(off)`, `(focused)`, `(selected)`,
  `(disabled)`), layer, then the centre and the size.
- At most 150 lines. The cap is by relevance, not by time: what is on top
  first, then the focused field, the app's controls, the menu bar (up to
  14), the Dock (up to 24), disabled controls, and text last (at most 40% of
  the list when it is full).
- Only what is on screen: a node outside its window or scroll area is
  skipped with everything under it, and a table or outline is read through
  its visible rows.
- Password fields are never listed, nor anything under them, as before.

### Reading it fast (Mac)

`FlickCore/ElementScan.swift` walks the tree breadth first, one batched
call per node (`AXUIElementCopyMultipleAttributeValues`), each level in
parallel. `FlickClient/ScreenElements.swift` scans the app in front and the
system's bars at the same time and keeps the menu bar and Dock for 4 s,
since they rarely change. The limits (6,000 nodes, 1.2 s) are a safety net
for a broken app, not the normal cut. The table is read again only when the
frame changed or a command just ran, and an unchanged table is sent as one
short "unchanged" message.

The password mask shares the walk: a complete element walk is also the
mask's scan of the app, so the screen is not read twice.

### Acting by id

    press #N "name"     click the element (a text field gets the keyboard)
    type #N "text"      click the field and type; a one-line field is replaced
    focus #N            give it the keyboard
    select #N "name"    the same as press, for rows, tabs and options
    scroll #N DX DY     scroll at the element; scroll #N down / up / left / right

- The name after the id is a check. When the id and the name disagree and
  exactly one enabled element has that name, that element is used. When none
  has it, the line is refused with `wrong_element` and nothing is clicked.
- The client reads the element again before it acts. If it is gone the line
  fails with `stale_target`. If it only moved (the page scrolled) and is
  still the one element with that role and name, the new place is used.
- **Foreground only.** Flick moves the real pointer to the element's centre
  and clicks with real events, then types with real keys. An accessibility
  press is used only for an element a click cannot reach (covered by another
  window) that offers a press action. There is no background mode.
- After typing, the field is read back and the model is told what it holds.

### The prompt and the screenshot

- With a table, the prompt puts the list and the element commands before the
  pixel commands, and says a pixel is only for what the list does not have
  (a canvas, a game board, a video).
- A turn carries every step the model is sure of: up to 6 lines, and up to
  20 on controls that stay put (a calculator's keys).
- A task ends in the turn that completes it when the last step is certain,
  instead of one more turn to look.
- The screenshot is secondary. When the list names at least 6 controls of
  the app, the turn goes without a picture unless it needs to see: the task
  is visual (a game, a video, a drawing, a swipe, "what colour..."), a line
  failed or was refused, the model wrote pixel commands, or it asked with
  `inspect`. When the picture does go with a rich list it is a lighter JPEG
  of the same pixel size. A thin list (a canvas app, a game) always gets the
  picture. `FLICK_PICTURE=always` sends it every turn.

### What stayed

Auto and Full access and their confirmations, instant commands, takeover
when the user speaks or moves, on-device speech, the password mask, the
strip. The safety gate sees an element line exactly as before (role, name,
dialog text), so Auto still asks before deleting, buying, sending, signing
out, quitting and closing.

## Where the code is

| Part | File |
|---|---|
| Tree walk, ranking, press choice (pure, tested) | `desktop/app/Sources/FlickCore/ElementScan.swift` |
| Batched AX reads, app and system bars | `desktop/app/Sources/FlickClient/ScreenElements.swift` |
| Acting on an element with the real pointer | `desktop/app/Sources/FlickClient/ElementDrive.swift` |
| Table lines, states, `rich` | `desktop/src/flick/elements.py` |
| Grammar: name check, `select`, `scroll #N` | `desktop/src/flick/commands.py` |
| Element-first prompt | `desktop/src/flick/brain/prompt.py` |
| Picture policy | `desktop/src/flick/brain/loop.py` (`_picture`, `lighter`) |
| Session accepts whole-screen tables | `desktop/src/flick/server/session.py` (`element_tables`) |
| Windows: whole-screen table, acting by id | `desktop/clients/core/src/privacy.rs`, `session.rs`, `desktop/clients/windows/src/win/ax.rs` |
| Tests | `desktop/tests/test_element_first.py`, `test_elements.py`, `desktop/app/Tests/FlickCoreTests/ElementScanTests.swift` |

## Windows: notes for whoever builds it

None of the Rust in this change has been compiled: there is no Rust
toolchain on the Mac it was written on. Build and test on Windows first, and
expect small compile fixes.

    cd desktop/clients
    cargo fmt --all
    cargo test -p flick-brain-lines        # parser and table parity with Python
    cargo test -p flick-client-core        # screen_table, same_or_moved
    cargo test -p flick-windows
    cargo build --release -p flick-windows

### What was written

1. **Parser and table parity** (`clients/brain/lines/src/commands.rs`,
   `elements.rs`). A hand port of the Python changes: `select`, `tap`, the
   name after `press #N`, `scroll #N`, and the new line format with states,
   layers and sizes. The fixture `tests/fixtures/lines_cases.json` was
   re-recorded from Python with 236 new line cases and 11 new table cases,
   so `tests/parity.rs` and `tests/act_parity.rs` say exactly where the port
   differs. Python is the reference: when they disagree, fix the Rust.
2. **Wire** (`clients/protocol/src/lib.rs`): `AxElement` has `focused`,
   `selected` and `layer`.
3. **The whole-screen table** (`clients/core/src/privacy.rs`):
   `screen_table(parts, frame)` builds the numbered table from
   `ScreenPart`s (the window in front, windows on top of it, the taskbar)
   and caps it by relevance; `same_or_moved` finds an element again. Both
   have unit tests there.
4. **The session** (`clients/core/src/session.rs`): a full-screen session
   calls `Accessibility::screen` on the same cadence as a bound one
   (`read_table`). An element line without a bound target goes to
   `run_screen_element`: fresh read, `same_or_moved`, then a real click at
   the element's centre through `plan::plan` and `Input::post` (mode from
   the session, no target). `type #N` clicks, waits 120 ms, presses ctrl+a
   in a `field`, then types.
5. **UI Automation** (`clients/windows/src/win/ax.rs`): `WinAx::screen`
   reads the taskbar (`Shell_TrayWnd`, `Shell_SecondaryTrayWnd`), the
   foreground window, and the windows of its app above it in z-order, each
   with the existing cache request. `HasKeyboardFocus` joined the cached
   properties (`uia::property::CACHED`).

### What to check live

- The foreground window of a Store app: `screen()` looks for
  `GetForegroundWindow()` in `winlist::paint_order`. If the frame host's
  handle is not the one listed, the windows above it are not marked; the
  main read still happens through `probe::owner_of`.
- Menus and drop-downs: they are listed with layer `menu` only when they are
  top-level windows of the same process. Check a classic Win32 menu
  (`#32768`), a WinUI flyout and a browser's menu.
- `MAX_NODES` is 3,000 for the whole read. The taskbar is read first so a
  huge window cannot push it out.
- A click on a taskbar button while Flick's own window is in front.
- `type #N` in a browser's address bar and in Notepad: that the 120 ms wait
  is enough, and that ctrl+a only ever runs in a one-line `field`.
- Run the same task list as on the Mac (below) and compare per-step times.

### Not done on Windows

- `selected` and on/off state. `to_ax` sets `selected: false, on: None`.
  Read them with the cache request: add `UIA_SelectionItemPatternId` and
  `UIA_TogglePatternId` with `AddPattern`, then
  `GetCachedPatternAs::<IUIAutomationSelectionItemPattern>` /
  `CachedIsSelected()` and `IUIAutomationTogglePattern` /
  `CachedToggleState()`. The brain already prints `on`, `off` and
  `(selected)` for the roles `checkbox`, `radio` and `tab`.
- Reading the field back after a whole-screen `type #N`
  (`Accessibility::read_back` needs a bound target today).
- A session-level test with `FakeAccessibility` returning a screen
  (`fakes.rs` returns `None`, so full-screen fake sessions behave as before).
- Reading in parallel. One cached subtree call per window is already one
  round trip each; measure before adding threads.
- Linux: `Accessibility::screen` has a default that returns `None`.

## Live task list

Run in a throwaway browser profile and a throwaway Safari window only:
open a website; search; open a YouTube video; lower the volume; keep
scrolling; swipe a carousel; 2048 for 30 moves; Calculator
8+7+6+4+3+2+1; "close Safari" in Auto, then in Full access.
