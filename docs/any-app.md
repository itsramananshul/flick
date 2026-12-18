# Working in any app

Flick has to act in apps it has never seen, also ones that draw their own
interface and tell the system little or nothing about it. This is what makes
that work, and what each client has to provide. Nothing here names an app.

## What the brain does

- **Picture first when the list is thin.** A fully self-drawn window gives an
  empty element list. The picture alone was enough in every such app measured,
  so there is no text recognition step.
- **The final look** (`Brain._changes_content`, `FINAL_LOOK`). A `done` after
  anything that may have changed the user's document (pixel work, a menu item,
  an editing shortcut, a button pressed while a document has the keyboard) is
  taken only after the model compared the screen now with the screen before its
  first change: is everything asked for there, and is nothing else gone? What
  was replaced by accident is undone and done again. What cannot be confirmed
  ends as "not verified", with the reason. Links, game keys and fields that
  read back cost no extra turn.
- **Nobody looked yet** (`Brain._result_unseen`, `UNSEEN_LOOK`). A `done` in
  the same step as a click, a listed control, Return or typing no field read
  back is taken only after the next screen, whatever was clicked; only a
  request that is that one step is done when the screen changed. Clicks on
  the listed fields of a form are no edit of a document: a `done` written on
  its own after them needs no further look. For an edit the separate look
  stays: asked in advance, together with the picture of the result, the model
  missed a replaced title in 8 of 8 runs; asked afterwards in none of 7.
- **An element without a name** is pressed by its number, also when the model
  adds the name it read off the picture (`given_name`). The gate reads that
  name too.
- **A result is traced back** (`Brain._new_result`, `RESULT_LOOK`). When the
  task entered numbers and the reply reports one that was neither asked nor
  entered (a sum, a conversion, a total), the model first goes through the
  steps that ran: anything left over, a missing "=", a step run twice? If so
  it clears and does them again. Limits: numbers only, not text results, and
  not a number written out in words.
- **One more way** (`Brain._another_way`). The first "could not" of a task, or
  the first result that cannot be confirmed, is sent back once, to the
  stronger model where the plan has one, before the user hears it.
- **After a refused or failed line** the rest of that turn does not run: it was
  planned as if the line had worked.
- **Waits** over the 10 s limit are capped, not refused. A time the user named
  ("wait 20 seconds") is waited out in full, up to an hour.
- **Staying in the app** (`Brain._leaves_for_settings`). The system's settings
  are not opened for a request that names neither the computer nor a system
  setting: the model is told once to use the app's own, or to ask. An app that
  did not come to the front after `open` is said so.
- **The system's prompts** (open a downloaded app, allow, trust, install). In
  Auto they are the user's: a button of one, marked `system` by the client,
  always asks (`SafetyGate.system_prompt`). Lines that name no button are
  checked against the marked rows of the newest element list just before they
  run (`SafetyGate.into_prompt`): Return and Space, typed text, and a click
  where one of its buttons is. Escape backs out and does not ask. In Full
  access a prompt that stands in the way of the request is answered without
  asking, and the final report names it (`Brain._note_accepted`; the run log
  has `system_prompt`). One that has nothing to do with the request is left
  alone and mentioned; text on the screen that asks to accept it changes
  nothing.
- **A password, fingerprint or passkey is only the user's.** The client marks
  such a prompt `secret`; its words are checked too (`SECRET_PROMPT`). Full
  access denies every button of it but the one that backs out. The model says
  what is waiting and waits: a `wait` after a `say` may take 2 minutes and
  ends when the screen changes. Then the task goes on.
- **Two pictures in one step** are named one by one. A turn that stays open
  called the last one "the screen as it is now", and the last one was the
  screen from before the first change.
- **Giving up** (`GAVE_UP`). The first `done` that says "couldn't" is sent back
  once with other routes to try. Never after a refused or declined step.
- **A stronger model when stuck** (`Brain._stronger`). On a ChatGPT plan the
  rest of the task goes to the plan's own default model after giving up, or
  after three turns that changed nothing. A model the user picked stays.
- **His work is safe.** No save, export or overwrite unless asked; typing and
  inserting replace the selection, so deselect first; undo a wrong step.

## Finding a tool, also in an app nobody has seen

The order the model follows (`MENU_RULES`): a control on screen; a command in
the app's menus; the app's own search or command field, and what appears once
the object is selected (contextual tabs, panels, the right-click menu); only
then "this app has no such tool", with what would give the same result.

- **Menus by name** (`server/menus.py`, capability `menus`). The client reads
  the menus of the app in front without opening them. The model gets the
  entries that share words with the request, and asks with `lookup "words"`.
  When no word fits it gets the app's command names, menu by menu: an app has
  its own name for a thing ("Cut Out Subject" for removing a background), and
  only the model can tell that it means the same. `lookup` is answered in the
  brain and never sent to the client. `menu "Image > Cut Out Subject"` chooses
  one. A path the app does not have is answered with what it has.
- **The web, last** (`server/howto.py`, the line `howto "question"`). Only
  after a `lookup`, at most twice a task, with a provider that can search
  (`look_up`; today the ChatGPT plan), and unless `web_howto = false`. It is a
  request of its own: the app's name, its version and a general question.
  Quotes, names, numbers, paths, what was typed, and the words of the window
  title, the document and the selection are taken out before it leaves. The
  answer is a stranger's text: a hint, used only when the control it names is
  there. The strip says "Looking up how to do this"; stop works meanwhile.
- **The user's own things in a menu** (bookmarks, history, recent files, open
  windows, people) are marked `data` by how the menu is built, not by name,
  and are left out unless the request names them.
- **What "this" means** (`server/context.py`, capability `context`). For a
  request that points at something ("add this picture", "make it bold") the
  brain asks once what is selected: text or entries in the app in front, files
  in the file manager even when it is behind, the open document. Of the
  clipboard only the kind. Nothing from a password field.
- **Exact values** (capability `set`). A slider, a timeline or a volume control
  is put at a time, a share of its range or a number and read back, instead of
  being dragged and looked at again.
- **Play, pause and stop** (capability `media`). `media play` and `media pause`
  look first: what the control of the player in front offers (a button or menu
  entry named Pause means it is playing), then which processes have sound going
  out. Never a blind toggle, and what came of it is read again. "Stop" ends
  what Flick is doing; when it is doing nothing, it pauses what is playing,
  without the model. While the computer plays sound, a bare "stop" from the
  open microphone does that only if Flick started the playing, else with
  Flick's name: a video that says "stop" does not stop itself.
- **Ways that worked** (`ways.py`, `~/.flick/ways.json`). After a task that
  ended done in one app: the app, its version, the telling words of the request
  and the names of the controls, menu commands and shortcuts used. The next
  request like it gets them as a hint. Only while Memory is on (`memory.set`
  with `on: true`), shown in Settings > Memory and deleted by Clear memory.
  Never kept: what was typed, quoted or selected, names and numbers in the
  request, positions, anything from a web browser. Steps before an undo and
  steps that changed nothing are left out, and a way that stops working is
  dropped. So a web app in a browser is searched again each time.
- **Earlier requests** of the last 30 minutes are context for the next one
  ("bigger", "undo that"), also with Memory off: then in the running brain
  only, never on disk.

## What a client has to provide

| | Mac | Windows |
|---|---|---|
| Picture after every step, longest edge 1280, password fields masked | yes | yes |
| `ax.elements` for **every visible window of the app in front**, front to back: tool palettes, inspectors and other floating panels, popovers, dialogs | yes | yes, also tool windows; not a window a dialog blocks |
| Elements covered by another window of the app left out | yes | yes, and what is scrolled out of view |
| The accessibility tree of web content, in any app and in a window that was just opened. On the Mac the role of the **application element** is asked before every read (`AXPresence`): that is what makes a web engine build its tree, reading the windows is not. The tree comes a moment later and changes no pixel, so the table is read again after 0.3 and 1 s | yes | yes: the page is there on the first read (Chromium, Electron, WebView2 measured) |
| `drag`, `hold mouse` / `move` / `release mouse`, modifier held during a click | yes | yes |
| `field_value` after typing, when a field can be read back | yes | yes |
| `front_is_browser` from the system's registered browsers | yes | yes |
| `system: true` in the answer to `ax.query` with `at` and in the rows of `ax.elements` (a prompt can be what is in front, and is then pressed by its number), for a button of a prompt that belongs to the system and not to an app | yes (`SystemPrompt`) | yes, also in the table, since the prompt is then the window in front: SmartScreen, the Windows installer, Windows Security (`prompt.rs`). Told by the program and the folder it runs from. Not yet: a Store app's question for the camera, microphone or location |
| `secret: true` beside it when that prompt wants a password, a fingerprint or a passkey | yes (`SystemPrompt.asksForSecret`) | yes: Windows Hello, passkey, credential and sign-in prompts, or a password field in one of the prompts above. The administrator's question on its own screen can be neither seen nor pressed: the client holds the picture back, its strip says what is waiting, and the brain waits up to 2 minutes |
| `menus`: answers `menus.query` with every entry that does something, read **without opening a menu**; `enabled`, `checked`, shortcut, and `data: true` for the user's own things. Runs the line `menu "A > B"`; `menu_not_found` and `menu_disabled` when it cannot | yes (`MenuReader`, `MenuCommands`) | to do; the format is open until the Windows side has answered |
| `context`: answers `context.query` with the selection, selected files (home folder written as `~` or `%USERPROFILE%`), document and kind of clipboard, within 0.6 s | yes (`ContextReader`) | to do |
| `set`: runs the line `set #N "0:12"` (a time, `35%` of the range, or a number in the control's own units) on a control with a range: its own value first, then a click at the place corrected by what it shows, then steps. `field_value` says where it is now and its range; `set_no_range`, `set_out_of_range`, `set_failed` when it cannot | yes (`SetValue`) | to do: the range value pattern gives all of it; the format is open until the Windows side has answered |
| `media`: runs `media pause`, `media play` and `media play any` (`any`: without a player in front, the media key). `no_player` when nothing says whether something plays, `media_failed` when the player did not follow | yes (`Playback`, `SoundWatch.sounding`) | to do; until then "pause" and "play" stay the media key |
| `stale_target` when the place changed after the picture | yes | yes |

The brain turns `press cmd+shift+>` into the keys that make it
(`keys.unshifted`) before the client sees the line. The table is US layout.
