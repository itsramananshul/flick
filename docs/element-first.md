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

### The password mask, made fast

The mask holds every frame while it cannot tell whether a password field is
focused. In a browser, with the keyboard on the page itself, that needs a
check of the page under a second old. On a busy Mac (builds on every core)
that check ran at background priority, gave the browser 80 ms to answer and
waited half a second after each failure: frames were held most of the time,
with or without the element list. The brain refuses any line planned before
a hold, so tasks died on a hold of 0.2 s.

| On an idle page, 30 s watched | Frames held |
|---|---|
| Before (load average about 18) | 61% of the time |
| Checks at the priority of work the user waits for (load 77 to 90) | 27% |
| And 0.5 s for the page check's answer, retry 0.1 s after a failure (load 61 to 72) | 0% |

Nothing about what is masked or held changed: the same checks, the same
fail-closed rules. The page check runs beside the frames, so its longer
answer time delays no frame. Over the final live passes (activity, load 12
to 36) frames were held 4 to 6% of the time, against 24 to 40% before. What
is left is mostly the focus probe, which a frame waits on and so keeps its
80 ms.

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
- **Is the element covered?** First the window list: is the top window at
  the element's centre the app's own? If another process has a window
  there, Flick asks the system what is under the point
  (`AXUIElementCopyElementAtPosition`). A see-through window that passes
  clicks on (a screen pen, a recorder's frame, a second Flick's overlay)
  does not count; a real window over the element still refuses the line
  with `covered_target`, and the model is told to bring the app forward.
- The same element pressed twice in a row ("Next" twice) waits 0.4 s
  between the presses. A page still animating the first press merged the
  second, and a carousel ended one slide short.
- The client keeps the last 64 tables (8 before). A turn writes up to 20
  lines against one table, and every key of a calculator publishes a new
  one: with 8 kept, the 13th key named a table that was gone.
- Whole-screen acting is a switch on the executor (`screenElements`), set by
  the session when the whole screen is shared. Without it an element line
  with no target app is refused as before.

### The prompt and the screenshot

- With a table, the prompt puts the list and the element commands before the
  pixel commands, and says a pixel is only for what the list does not have
  (a canvas, a game board, a video).
- A turn carries every step the model is sure of: up to 6 lines, and up to
  20 on controls that stay put (a calculator's keys).
- A task ends in the turn that completes it when the last step is certain,
  instead of one more turn to look.
- A listed control beats a gesture: the carousel's own Next button, pressed
  by id once per slide in one turn, instead of two pixel swipes (the second
  pixel line on a spot that just changed is refused as stale).
- A step marked (ok) has run and is never done again. The model counts what
  the task asked for against what ran.

### When a line is refused

A refused line used to end the task, or send the model back to redo steps
that had worked. Now:

- The feedback says who stopped the turn. "The user interrupted" is said
  only when the user did; after a failed line the model is told that the
  lines after it did not run and the ones marked (ok) did.
- `covered_target` and a line refused because the app held the screen for a
  moment are feedback, twice in a row at most. After a hold the next turn
  waits for frames and plans on one taken after it. The refused line itself
  never runs.
- An ended hold is no longer shown to the model: the old reason stayed in
  the client state it reads, in half the turns of a live run.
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
| Acting on an element with the real pointer, the cover check | `desktop/app/Sources/FlickClient/ElementDrive.swift` |
| Password mask: priority, page check | `desktop/app/Sources/FlickClient/SecureFieldMask.swift` |
| Refusals as feedback, the gap between two presses | `desktop/src/flick/server/dispatch.py` |
| Table lines, states, `rich` | `desktop/src/flick/elements.py` |
| Grammar: name check, `select`, `scroll #N` | `desktop/src/flick/commands.py` |
| Element-first prompt | `desktop/src/flick/brain/prompt.py` |
| Picture policy | `desktop/src/flick/brain/loop.py` (`_picture`, `lighter`) |
| Session accepts whole-screen tables | `desktop/src/flick/server/session.py` (`element_tables`) |
| Windows: whole-screen table, acting by id | `desktop/clients/core/src/privacy.rs`, `session.rs`, `desktop/clients/windows/src/win/ax.rs` |
| Tests | `desktop/tests/test_element_first.py`, `test_elements.py`, `test_refusal_recovery.py`, `test_frames_held.py`, `desktop/app/Tests/FlickCoreTests/ElementScanTests.swift`, `FlickClientTests/ClientTests.swift` |

Tools for looking at it, none of which act:

    flick-client elements --screen --rows     the table a whole-screen session sends, and its read time
    flick-client hit --app NAME X Y           what is under a point, and whether a click there is the app's
    flick-client connect ... --screen-elements off    a session without the table, to compare

`flick-client connect` logs every new table: `ax.elements e12: 113 elements in 64 ms`.

## Windows: notes for whoever builds it

The Rust was written on a Mac with no Rust toolchain. It has since been
built on Windows and run end to end there (the commits "Windows e2e: a
whole-screen session types and presses by element number" and "an open
classic menu is listed first and picked by number"): the window in front
and the taskbar are read in 146 ms with the frame, the password field is
never listed, and `type #N` and `press #N` land with real input.
`KEEP_TABLES` = 64 has since been built and tested on Windows too.

    cd desktop/clients
    cargo fmt --all
    cargo test -p flick-lines              # parser and table parity with Python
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

### Changed after the live runs on the Mac

- `KEEP_TABLES` in `clients/core/src/session.rs` is 64, for the reason
  above. Built and tested on Windows.
- The brain side is shared, so Windows gets it as is: refusals as feedback,
  the 0.4 s between two presses of one element, the two prompt rules.
- `covered_target` is now a refusal the model recovers from.

### Done on Windows since

- **The cover check.** Before a whole-screen click, `Accessibility::hit`
  asks UI Automation what is at the point (`ElementFromPoint`, then its
  process). Not the element's app (the taskbar's, for a taskbar element):
  `covered_target`, nothing posted. A window of Flick's own class that
  takes clicks (the strip's pill, the question card, Settings) is not a
  cover and is never clicked: the element is pressed or focused through its
  UI Automation pattern instead (`act_screen`). A see-through Flick window
  is skipped by the hit test, so it is never taken for a cover. The e2e
  fixture has a cover window of another class and one of Flick's class.
- **States.** SelectionItem `IsSelected` and Toggle `ToggleState` are
  cached with the rest; a checked box reads `on`.
- **Read-back after a whole-screen `type #N`**
  (`Accessibility::read_back_focused`: the field that has the keyboard, in
  whatever app, never a password field). The brain feeds it back for
  `el_type` as it does for `type`.
- **A fake-screen session test.** `FakeAccessibility` can report a whole
  screen; `session_fake.rs` clicks by id, types and reads back, refuses a
  cover and acts on an element under Flick's own window.
- `--screen-elements off` on the Windows app, as on the Mac client, for
  the comparison below.

### Not done on Windows

- Reading in parallel. One cached subtree call per window is already one
  round trip each; measure before adding threads.
- Linux: `Accessibility::screen` has a default that returns `None`.

## Live results (Windows, 17 December 2026)

The same task list on the Windows test PC, one run per cell. The app itself
(`flick-windows-app --task ... --no-voice --exit-when-done`, with
`--screen-elements off` for the left column), whole screen, Drive, Full
access unless the row says Auto, the default ChatGPT planner. Each browser
row starts from a new throwaway Chrome profile; a plain window sits behind
the app under test. Turns count model turns; seconds run from the request
to the task's end and include the planner's retries: during these runs
ChatGPT wrote nothing within 8 s on about one turn in four, and each retry
cost about 9 s.

| Task | Screenshot only | Element list |
|---|---|---|
| Search for mechanical keyboards | done, 2 turns, 32.6 s (1 retry), a picture each turn | done, 2 turns, 24.9 s (1 retry), no picture |
| Open a YouTube video about how bridges are built | done, 14 turns, 93.2 s, pixel clicks after nine waits for the page | done, 5 turns, 45.1 s (1 retry), `press #31` |
| Carousel: next slide twice | two sideways scrolls in 1 turn, 9.6 s | slide 3, 2 turns, 22.7 s (1 retry), Next by pixel, then by id |
| 2048, 30 moves | done, 3 turns, 48.8 s (1 retry), 30 key presses | not done, 3 of 3 runs: the first turn timed out twice. After the fixes below: 2 of 4 runs done (4 turns, 36.1 s; 5 turns, 84.5 s) |
| Calculator: 8+7+6+4+3+2+1 | 31, 1 turn, 7.7 s, typed with Return | 31, 2 turns, 13.2 s, the 14 keys by id in one turn |
| Close Calculator, Full access | closed, 6.3 s, not asked, a pixel click on its X | closed, 3.9 s, not asked, alt+f4 |
| Close Calculator, Auto | closed, 8.5 s, **not asked**: a pixel click on its X. Now asked: `click 1889 112 (button "Close Calculator")`, left open | asked after 5.7 s (alt+f4), left open (nobody answered) |

Reading the table:

- The list saves turns where the page names what to press (YouTube 14 to 5
  turns, a search with no picture). Where the model can type the whole
  task (the sum, a search URL) the screenshot column is as fast or faster.
- **Close in Auto by pixel is not asked.** Without the list the model
  clicked Calculator's X by its pixels, and the gate scored the click 0.5
  and let it run. With the list the same request was `press alt+f4` and was
  asked. Fixed: see "Asking what is under a click" below.
- **2048 with the list never got a first line from ChatGPT**: three runs,
  each turn ended at the 8 s limit twice, while the screenshot column ran
  the same page fine. The game board is not in the list (the page exposes
  no controls for it); the prompt held Chrome's own controls and the
  taskbar, 2.5 KB, smaller than the Calculator prompt that worked.
  Fixed as far as Flick can: see "Slow ChatGPT turns" below.
- **The carousel** was a local test page (Previous and Next buttons, no
  autoplay). The two scrolls of the left column landed on slide 5 on a
  page that moved one slide per 60 px of scroll, and on slide 2 on a page
  that took one slide per gesture: they came 0.1 s apart. The right column
  pressed Next.
- The table includes the taskbar on every turn, as designed.

### Asking what is under a click

The whole-screen table leaves out the classic title-bar buttons of Win32
windows, and a pixel click names no element at all. A pixel `click` or
`double` that the table does not put on a button, menu item, link, check
box or radio button now makes the brain ask the client what a click there
would press: `ax.query` with `at: [x, y]` in frame pixels, a client that
advertises `ax.hit`. Windows answers with UI Automation's
`ElementFromPoint`, then the nearest pressable ancestor, and whether it sits
in a dialog; never a password field, and in a private session only the
target app. The gate scores that element like one from the table: a
"Close" button (Calculator's X is named "Close Calculator", automation id
"Close"), a Quit or Close menu item or a close-tab button asks in Auto,
as alt+f4 does. Full access never asks, and the question is not sent when
confirmations are off. The query waits at most 1 s; no answer leaves the
click scored as before. The Mac client does not advertise `ax.hit` yet, and
Linux answers nothing.

### Slow ChatGPT turns

Logging the exact prompt showed nothing wrong with it: the same request,
replayed through the same Codex app server off the live desktop, got its
first line in about 3 s with or without the list, warm or cold. Live, Codex
took 4 to 10 s before it even acknowledged the request, and sometimes 16
to 45 s to the first line, in the screenshot column too. The list was not
the cause; the cause is not found (not the list, CPU, the event loop, the
binary or its arguments). Two things made those slow turns fail, and both
are fixed:

- The client kept the frame mapping of the last 64 frames, about 16 s of a
  changing page. After a long turn every line was refused as
  `no_frame_mapping`. Now only lines with a point need their frame; a key
  press or typed text runs on the newest mapping.
- After ChatGPT wrote nothing within 8 s, the retry had the same 8 s. The
  turn after a silent one now waits up to the whole turn's deadline for its
  first line.

Two of four runs then did 30 moves. The two failures were a turn of over
45 s and a retry that also stayed silent for 16 s (before the second fix).

## Live results (Mac, 17 December 2026)

Both columns are the same build and the same brain, each from a clean
throwaway browser profile; the only difference is the element list
(`--screen-elements off` for the left column). Headless client, whole
screen, Full access unless the row says Auto, the default ChatGPT planner.
Other projects' builds had the Mac at a load average of 12 to 36 during the
runs. One run per cell, so small differences mean nothing.

| Task | Screenshot only | Element list |
|---|---|---|
| Open wikipedia.org (instant) | done, 31 to 99 ms to the command | the same path |
| Search for mechanical keyboards | done, 2 turns, 9.3 s, 2 pictures | done, 1 turn, 6.2 s, no picture |
| Open a YouTube video about how bridges are built | done, 5 turns, 25.1 s, a pixel click | done, 3 turns, 18.4 s, `press #89` |
| Lower the volume (instant) | done, 4 to 9 ms | the same path |
| Keep scrolling (instant, stopped after 14 s) | 12 scrolls, first after 0.2 s, then every 1.2 s | the same path |
| Carousel: next slide twice | done, 3 turns, 10.5 s, one pixel swipe per turn | done, 2 turns, 8.1 s, Next by id twice in one turn |
| 2048, 30 moves | done, 4 turns, 15.5 s, 0.52 s a move | done, 4 turns, 18.4 s, 0.61 s a move |
| Calculator: 8+7+6+4+3+2+1 | 31, 8 turns, 38.7 s, 22 actions (typed it, then did it again by key) | 31, 3 turns, 16.7 s, 15 of 16 actions by id, the 15 keys in one turn |
| Close Calculator, Full access | closed, 4.1 s, not asked | closed, 4.1 s, not asked |
| Close Calculator, Auto, answer No | asked ("quits or closes"), left open | asked, left open |
| Close Calculator, Auto, answer Yes | asked, closed, 3.8 s | asked, closed, 4.1 s |

Reading the table:

- **Per step.** A step the model has to think about costs its first token:
  2.1 to 4.6 s in these runs, in both columns. Nothing on the client changes
  that. The list wins by needing fewer turns and by doing many actions per
  turn: calculator keys go out about 0.17 s apart, 2048 moves 0.5 to 0.6 s.
  "Under 2 s per step" holds for instant commands and inside a turn, not
  for a turn that waits on the model.
- **Instant commands** take 4 to 99 ms from the request to the command, and
  do not use the list.
- **2048** is a game board: the list has nothing to add, the picture goes
  every turn, and the larger prompt cost a little.
- The Calculator run in the right column is from the client that keeps 64
  tables, made later the same evening at a load average of about 20. The
  run before that change took 5 turns and 25.0 s: its thirteenth key was
  refused as `stale_target`, which was that limit.
- "Close Safari" was run on Calculator. The owner's Safari was open, and a
  close test never runs on an app that holds his data.
- The volume cannot be read back on this Mac, so that row is checked by the
  media keys that were posted.
- The headless client has no confirmation dialog: its `--confirm` policy
  answered the Auto question. The question itself comes from the brain's
  gate, the same one the app shows.

### What the live runs found, now fixed

Earlier passes of the right column failed in ways the unit tests had not
shown:

1. Every element was refused as covered: another Flick's see-through
   overlay was in the window list. Fixed by asking what is under the point.
2. The carousel went to slide 6, then to 4, instead of 3: after a refused
   second swipe the model was told "the user interrupted" and redid the
   steps. Fixed by the feedback and the two prompt rules.
3. "Open a YouTube video" and the carousel stopped on a frame hold of a
   fraction of a second. Fixed by the mask's speed and by re-planning after
   a hold.
4. Two presses 0.1 s apart were merged by the page. Fixed by the 0.4 s gap.
5. A 13-key sum outlived its table. Fixed by keeping 64.
6. Calculator reopened showing the last sum and the model reported it
   without pressing a key. Not a bug, but it voided two runs: the task now
   starts from another sum.

## Real app check (Mac, 18 December 2026)

The dev build of the app itself (not the headless client), the owner's copy
stopped for the runs, a throwaway Chrome profile, the ChatGPT planner, Full
access, another project's build running alongside. Tasks were typed into the
strip under the notch; each run's log is in `~/.flick/runs`.

| Task | Result |
|---|---|
| Open wikipedia.org and search for mechanical keyboards | done, 1 turn, 5.7 s, 57 elements; the strip showed "Opening wikipedia.org" |
| Calculator: 8+7+6+4+3+2+1 | 31, 4 turns, 17.8 s; the 14 keys by id in one turn |
| Click Chrome's New Tab button, under the open strip | done, 1 turn, 5.8 s, `press #4 "New Tab"`; the tab count went from 3 to 4, so the click went to Chrome, not the strip |
| Open play2048.co and play 30 moves | done, 6 turns, 32.0 s; closed the welcome popup, then 30 arrows (score 176) |

What these runs found, now fixed:

1. After a task ended, the strip kept showing its start line ("Opening
   Calculator") instead of the result. The start line is now marked as an
   acknowledgement (`say` with `ack`) and is dropped once its task is over.
2. `press #13 ""` (an unnamed button, quoted empty) was refused as a bad
   line. An empty quoted name now means the element itself.
3. In the app a "play N moves" skip stopped the task ("command failed or
   denied") before the turn's arrow keys: the session took the skip for a
   refusal. It is now a skip, as in the CLI.
4. 2048's welcome popup took the first 12 arrows and nothing moved, yet they
   counted as the moves beginning, so the popup's close button was refused.
   Arrows begin the moves only once they change the screen outside areas
   that change on their own (an ad beside the board did). Escape is allowed
   too, and the move count starts again after a click on a control, so
   swallowed arrows are not counted as moves.

### Spoken, through the real speech path

`FLICK_TEST_AUDIO=<file>` now feeds a recording to the Mac app in place of
the microphone. `FLICK_TEST_TALK` says how it is started: `button` (the
default, the app presses its own microphone button and has to find the end of
speech itself), `click` (waits for a real click on the button) or `key` (a
held talk key, let go when the recording ends, as in the runs below). Each command below was
made with `say`, converted to a 16 kHz mono WAV, and heard by the local
Parakeet v3 model (English) in the real dev build, throwaway Chrome, the
ChatGPT planner, Full access, push to talk. Times count from letting go.

| Said | Heard | First action | Result |
|---|---|---|---|
| "open wikipedia dot org" | OpenWikipedia.org | 2.3 s | done, 1 turn |
| "search for mechanical keyboards" | Search for mechanical keyboards. | 2.5 s | done, 1 turn, opened Wikipedia's search |
| "scroll down" | Scroll down. | 0.2 s | done, no model turn |
| "what's on my screen" | What's on my screen? | 4.1 s | the answer card described the page |
| "hi" | Hi | 2.7 s | "Hi! How can I help?" |

Found, now fixed: the first "what's on my screen" answered nothing. The
model quoted the page's title inside its answer (`answer "... "Keyboard
technology" article ..."`), the line was refused and only `done` ran. An
answer that ends on its closing quote, with the quotes inside in pairs, is
now taken whole. The Rust line parser does not have this yet, and the
parity fixture has no case for it.

### A pixel click on a close button

The Mac client now answers `ax.hit` too: the element macOS finds at the
point, or the nearest button, menu item, tab or link within four levels
above it, with the dialog it sits in. Never a password field, never
Flick's own windows, and only the target app's when the session has one.
Checked on Calculator with `flick-client --screen-elements off` and one
`click` on its red button sent through the brain's gate:

| | Asked | Calculator |
|---|---|---|
| Auto | yes, `quits or closes: button "close button"`; the client answered in 7 ms | stayed open (the question was declined) |
| Full access | no, and the client was not queried | closed |

## Open

- **Table reads are paced per read, not per frame.** Page and scroll-area
  content is read for at most 0.25 s (`ElementScan.Limits.contentBudget`),
  in chunks with the clock checked between them; past that only the app's
  own controls and anything open on top are read, and the table says it was
  cut. A read still follows every changed frame: backing off while nothing
  is being planned is not done.
- **Windows**: ChatGPT through Codex is sometimes slow to start a turn on
  the live desktop (16 to 45 s) and not when the same request is replayed;
  the cause is not found. The Rust line parser's empty-name change is
  compiled and tested on Windows, and the Windows strip drops the `ack`
  start line once a task is over. The Windows client does not send
  `changed_rect`, so there every change counts when the brain decides
  whether a "play N moves" turn's arrows moved anything.

Fixed since the first live pass: the strip, the confirm pill and drawings
register the part that takes clicks with `OwnWindows`, and Flick's own
windows let its clicks through (a click waits up to 0.3 s for them, then
fails with `covered_target` rather than click Flick); a second pixel line
on the spot of the turn's own first line is no longer refused as stale.
