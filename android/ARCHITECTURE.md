# How the Android app works

Flick for Android runs on the phone itself. It doesn't use the Python brain that the Mac and Windows apps share, but it follows the same steps: look at the screen, ask a model, act, look again. To install it, see the [Android guide](README.md).

**On this page:** [The strip and the microphone](#the-strip-and-the-microphone) · [One task, turn by turn](#one-task-turn-by-turn) · [Commands](#commands) · [Safety](#safety)

The code is in `app/src/main/java/dev/flick/android`.

| Part | Files |
|---|---|
| The service that runs a task | `FlickOverlayService` |
| Pictures of the screen | `ScreenCaptureSession`, `ScreenChange` |
| Reading and pressing controls | `FlickAccessibilityService`, `ScreenElements`, `PhoneCommandRunner` |
| The model | `VisionChatClient`, `CompanionPrompt`, `FlickCommands` |
| Asking before risky steps | `ActionSafetyGate`, `ActionConfirmationPanel` |
| Voice | `ContinuousSpeech`, `VoiceInput`, `VoiceTurns`, `HeardSpeech`, `FlickVoice` |
| The strip, cursor, setup and settings | `FlickStripView`, `CursorOverlayView`, `FlickOnboarding`, `FlickHome` |
| Pairing with other devices | `link/`, described in [docs/link.md](../docs/link.md) |

## The strip and the microphone

A small strip sits at the top of the screen. Tap it to type, or to stop a task. Hold it to talk.

Always listening is on by default. For English, Flick keeps one recording open and recognizes speech on the phone. For other languages, and when that isn't available, it uses Android's speech recognizer.

Touching the screen while Flick acts hands control back to you.

## One task, turn by turn

1. **Look.** Flick hides its own windows for a moment and takes a picture, 1,280 pixels on its longest side. If it may tap for you, it also lists the controls on the screen with a number, name, value and position each. Dialogs come first, then controls, then plain text, up to 150 rows. Password fields and controls covered by another window are left out.
2. **Ask.** It sends the picture, the list, your words and the last ten exchanges to the OpenAI-compatible server in Settings. It streams the answer when the server supports that.
3. **Act.** Each finished line that is a command runs at once, while the rest is still arriving. Any other line is speech. At most 6 commands run per turn and 30 per task.
4. **Go on or finish.** The next turn tells the model what each command did. `done` ends the task.

A turn also ends after anything that changes the screen a lot, such as opening an app or scrolling, after a refused command, and when you take over.

## Commands

| Command | What it does |
|---|---|
| `tap #N "name"`, `tap X Y` | Taps a control or a point |
| `type #N "text"`, `type "text"` | Types in a field |
| `enter` or `press enter` | Presses the keyboard's action key |
| `focus #N` | Puts the cursor in a field |
| `scroll up`, `down`, `left`, `right` | Scrolls |
| `open "app"`, `back`, `home` | Moves between apps |
| `wait [ms]` | Waits 1 second, or 100 to 5,000 ms |
| `point #N "label"`, `point X Y "label"` | Shows you where to tap |
| `done`, `ignore` | Ends the task, or ignores speech that wasn't meant for Flick |

Just before acting on `#N`, Flick reads the control again. If it's gone, has moved or has another role, the command is refused as `stale_target`. If the name doesn't match, it is refused as `wrong_element`. The model then gets a new list.

**Tapping** uses the control's own click action when it has one, and a touch at its centre when it doesn't.

**Typing** tries three ways in order: setting the field's text, the keyboard's input connection (Android 13 and newer), and pasting. The clipboard is cleared after a paste. Flick reads the field back each time. If nothing worked, it adds the keyboard's keys to the list so the model can tap them. It never types in a password field.

**Checking.** Flick compares a small grey copy of the screen from before and after each action. It tells the model when nothing changed, refuses `done` after an action that did nothing, and stops a task that keeps repeating itself. This happens on the phone and needs no model call.

## Safety

Before each tap and Enter, `ActionSafetyGate` decides whether to go ahead, ask or refuse.

- It refuses taps in Android's permission prompts, and taps on the keyboard while a password field is in use.
- In **Auto**, the default, it asks before controls that send, post, delete, pay, buy, subscribe, call, sign out or uninstall, and before Enter in a message box. No answer means no, and it doesn't ask about the same step again in that task.
- In **Full access** it doesn't ask. The refusals stay.

Text on the screen is given to the model as content, not as instructions. Errors are cleaned of keys before they are shown or logged.

If Flick isn't allowed to tap for you, it only points and explains.

Flick uses these permissions: drawing over other apps, microphone, screen sharing, the accessibility service and notifications.

## Releases

`scripts/release-android.sh` builds the APK from the release's tag, checks it, and in a second step signs and uploads it. The version comes from the `VERSION` file in the repository's root, for the app as for the computers. One APK serves every phone. Most of its 54 MB is the English speech model and the speech library.

A release build refuses addresses without `https`, drops info logs, and is minified. So try the APK the script makes, not only a debug build. The licences of everything inside are in `app/src/main/assets/licenses.txt`.
