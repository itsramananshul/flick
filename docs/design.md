# Design

This is the specification for how the Mac and Windows apps look and move: black and white, smoked glass, and the curved-sail mark. The Mac app comes first and Windows copies it. Sizes are in points on the Mac and the same number of DIPs on Windows.

In the Mac app the values are in `desktop/app/Sources/FlickClient/UI/Theme.swift`, and on Windows in `desktop/clients/windows/src/app/style.rs`. Change them and this page together.

The pictures and buttons of the front page use the same values. They are drawn by `assets/source/cards.html` and `assets/source/buttons.py`.

## Where Flick lives

There is **one thing on screen**: the island at the top. While Flick acts there is also **its own cursor** (the logo mark) on the work, and, only when needed, a small glass capsule next to the cursor. No panel opens during a task, there is no step list on screen by default, and nothing ever sits next to the user's pointer.

- **The island.** Top centre of the screen with the menu bar. The user guide calls it the strip. On Windows it can also sit at the left or right (Settings > General).
  - *Mac with a notch:* it lives in the notch. Idle it is a **pure black** shape that merges with the notch: square top corners flush with the top edge, rounded bottom corners, as tall as the notch (`NSScreen.safeAreaInsets.top`), as wide as the notch (`frame.width − auxiliaryTopLeftArea.width − auxiliaryTopRightArea.width`) plus a wing on each side. The mark sits on the left wing, the state on the right wing (a dot, level bars, `2/4` with dots, `Waiting for you`, a check). While always listening is on, a green 6 pt live dot (`#34C46A`, 75%; full and 1.25× while it hears speech) sits right of the mark, in every state, no notch or not. The wings are always equal so the shape stays centred on the camera.
  - *No notch (other Macs, external displays, Windows):* the same shape, square top, hangs from the top centre directly under the menu bar / top edge of the work area: mark, state word, accessory in one row.
  - It **opens** (grows down and out, into smoked glass) on the open shortcut (Mac ⌥⇧Space; Windows has none), a click, the microphone key (Mac ⌃⌘, Windows Ctrl+Alt+Space), speech heard while the microphone is on, or a task starting. Open, it is **one line**:
    | State | The line |
    |---|---|
    | Ask | a single-line field `Ask Flick`, `↩` keycap once there is text, mic button (⌘D / Ctrl+D turns the microphone on or off), `Auto`/`Full access` chip, gear |
    | Listening | a live 14-bar waveform, then the words as they are heard (cut at the head), a caret, `⌘D type` |
    | Working | a small white breathing dot, then **the task title** ("Add 47 and 38 in Calculator"), Stop |
    | Paused (the user took over) | `Paused. Say or type go on to continue` |
    | Your turn (a login, a check) | `Your turn: <what>` |
    | Confirm (Auto mode) | countdown ring, the question (`Send the email to Sam Lee?`), Cancel. `Do it` is in the capsule at the cursor |
    | Done | green check + `Done: <one-line result>` for 2.5 s, then back to idle |
  - A click on the working or done line opens the step list (the only place it shows on screen); a click on the chevron closes it.
- **The cursor IS the logo.** The curved-sail mark (`assets/flick-mark.svg`), ink with a white keyline. It exists only while Flick acts or points: it leaves from the island mark (which dims to 28% while the cursor is out), flies on a gentle curve to the target, shows a small click ring there, stays near a field while typing goes straight into the app, rests beside the last target until the next step, and returns to the island once, when the task ends. It **never follows or sits next to the user's pointer**; the user's own pointer stays visible and parked, and any real input from the user pauses Flick (`Paused`).
- **Confirmations at the cursor.** In Auto mode, before deleting, buying or paying, sending or posting, signing out, closing a window and quitting an app, the cursor holds on the target and a smoked-glass capsule opens beside it: countdown ring, `Send the email to Sam Lee?`, `Cancel`, `Do it`. To the right of the cursor, flipped to its left near the screen edge. `Cancel` is the default. On the Mac, Esc cancels too, but only after a click in the island; with another app in front, and on Windows, only a click on `Cancel` does. `Do it` is click (or accessibility action) only, never Return, and is refused for the first 0.5 s and from injected input. Running out of time means no. When the cursor is hidden the same line with both buttons is in the island.
- **Two modes.** `Auto` (default) asks before the risky steps above (the safety gate's confirmation tier). `Full access` never asks (the brain's `confirmations` flag off). That includes quitting an app and closing a window; an app with unsaved work still shows its own question. It also answers the system's prompts that stand in the way, but never one for a password, fingerprint or passkey (see [any-app.md](any-app.md)). Both keep the gate's deny rules and Esc Esc, and treat on-screen text as data, never instructions. Chosen in Settings > Safety and with the chip in the island; when on, a `Full access` tag shows in the island.

## Setup and the app

- **First-run setup (onboarding) is paper white with moving black dot waves.** A full-window halftone field: dots on a fixed grid (about 8–10 px cells), each dot's radius driven by slowly drifting 3D simplex noise (`abs(snoise(vec3(uv * frequency, time * speed)))`, then gamma), so bands of dots swell and fade like waves rolling across the page. Ink dots, greyed by density (about 25–70% opacity), never coloured. Slow (a full wave takes several seconds), and it respects reduce-motion (a still frame). The setup steps sit on top in clean white cards with hairline borders: pick an agent (the CLI scan) and see what is sent → permissions → voice → an optional practice step.
- **After setup, the app is black smoked glass.** Settings, the CLI list and the model picker live on an ink `#0B0B0C` window with glass cards (grey-to-black gradient, white@8% rim, white@14% top highlight), white text, white selection pills. No white pages after onboarding.
- **The CLI scan.** On first run Flick finds every installed agent CLI itself (codex for the ChatGPT plan, claude, opencode, pi, gemini, aider, cursor-agent, qwen and others, on PATH and the usual install folders) and lists them as cards with name, version and signed-in state (checked without reading credential files). The user just picks one; `Scan again` stays in Settings. Then a model picker for that CLI.

## Look

- **Colours.** Ink `#0B0B0C`, paper `#FFFFFF`, greys `#F2F2F3` `#E7E7E9` `#9A9AA0` `#6E6E73`. One accent: blue, used only for the cursor's landing ring, focus rings and the countdown ring (`#4C82F7` on glass, `#2F6FF6` on paper). Status dots only: green `#34C46A` (done/on), red `#E5484D` (stop/danger).
- **Glass, in black and white only.** Gradients are black/white/grey only: no colour tints, no sky blue, no coloured glows. **Never** put the mark on a blue cloud or glow.
- **Type.** System sans (SF Pro / Segoe UI Variable / Roboto), sentence case, short plain copy. Numbers and shortcuts in the system monospace (SF Mono / Cascadia Mono / Roboto Mono).
- **Motion.** Quick and physical, no bouncing idle animation. Reduce Motion: every spring becomes ease-out 0.18 s, the cursor jumps, the dot waves hold still.

## Spec (exact values)

### Smoked glass (island open, capsule, cursor tag)

Back to front:

1. **Shadow**, drawn only outside the shape (even-odd mask): card `rgba(0,0,0,0.32)` blur 28 y 16; island idle and capsule `rgba(0,0,0,0.24)` blur 10 y 4; tag blur 6 y 3; plus a contact shadow `rgba(0,0,0,0.18)` blur 1.5 y 1 on all.
2. **Background blur**: Mac `NSVisualEffectView` material `.hudWindow`, appearance darkAqua, state always active, blending behind window. Windows: acrylic dark (blur radius ≈ 30, luminosity off), or Mica Alt dark.
3. **Tint**: linear gradient top `#2A2A2D` → bottom `#0B0B0C`, at **68%** (open island / card), **62%** (strip-size capsule), **74%** (cursor tag). Over the blur this reads as ink at ~75–80%.
4. **Rim**: 1 pt inside border `rgba(255,255,255,0.08)`; Increase Contrast `rgba(245,245,247,0.5)`.
5. **Top highlight**: 1 pt inside border, gradient `rgba(255,255,255,0.14)` at the top fading to clear at 12% of the height (card) or 50% (small surfaces).
6. Reduce Transparency: the gradient at 100%, no blur.

Text on glass: primary `#F5F5F7`, secondary `#A1A1A6`, tertiary `#8A8A90`. Raised block on glass `rgba(255,255,255,0.06)`; field `rgba(0,0,0,0.28)`; button secondary fill `rgba(255,255,255,0.09)` + border `rgba(255,255,255,0.14)`; primary pill `#F5F5F7` with ink text `#0B0B0C` and shadow `rgba(0,0,0,0.30)` blur 4 y 2.

### The island

| | Value |
|---|---|
| Idle fill | `#000000` solid (merges with the notch) |
| Idle height | notch height (no notch: 34) |
| Idle bottom radius | 12, top corners square |
| Wing | max(36, right content + 22); mark inset 12 from the outer edge |
| Open width | 420 (step list open: 460) |
| Open bottom radius | 20 (step list: 22) |
| Row | 44 high; content 34 high; side padding 12 (notch) or 14 / 10 (no notch) |
| Mark | 15 pt, `#F5F5F7`; 28% opacity while the cursor is out |
| State word | 13 medium; idle `#A1A1A6`, else `#F5F5F7` |
| Ask field | capsule, 34 high, fill `rgba(0,0,0,0.28)`, border 1 `rgba(255,255,255,0.08)`, focused 1.5 `#4C82F7`; text 14 regular; placeholder `Ask Flick` `#8A8A90` |
| Mic button | 26 circle, `rgba(255,255,255,0.08)`, glyph mic 11.5 semibold |
| ↩ keycap | 20 high, radius 6, mono 11 medium |
| Waveform | 14 bars, 2 wide, gap 2, height 3–18 by level, `#F5F5F7` |
| Working dot | 6 pt `#F5F5F7`, opacity 0.45–1.0 at 4 rad/s |
| Line text | 13.5 medium `#F5F5F7`, one line, tail cut |
| Stop | capsule 24 high, padding 10, fill `rgba(255,255,255,0.09)`, border 0.75 `rgba(255,255,255,0.14)`, red square 7 radius 1.5 `#E5484D` + `Stop` 12 semibold |
| Icon buttons | 26 circle hit area, glyph 12 semibold `#A1A1A6` |
| Access chip | capsule 20 high, padding 8, 10.5 semibold; Auto: `rgba(255,255,255,0.07)` + 1 pt `rgba(255,255,255,0.08)`, text `#A1A1A6`; Full access: `#F5F5F7` with ink text |
| Full access tag | capsule 18 high, padding 7, 10.5 semibold `#F5F5F7`, border 1 `rgba(255,255,255,0.14)` |
| Countdown ring | 20 (island, capsule) / 30 (step list), track 2 pt `rgba(255,255,255,0.14)`, arc `#4C82F7` (paused on hover: `#8A8A90`), mono seconds at 40% of the size |
| Confirm pills | 26 high, padding 13, 13 semibold; Cancel primary, Do it secondary |
| Done | check 11 bold `#34C46A`; error: `!` `#E5484D` |
| Timings | open/close spring response 0.34 s damping 0.86; content changes spring 0.28 / 0.86; Done stays 2.5 s, an error 5 s, an event-opened idle island 2.5 s; it stays open while hovered, typed in, or showing the step list |

Step list (on click): rows 28 high, mono number 11.5 medium (active `#4C82F7` with a 2 pt blue bar at the left edge), text 13.5, done: duration in mono `#8A8A90` + check; footer: input mode segments, Auto / Full access switch, sending line 11, History.

### The cursor

- Size **26 pt** box; the mark path `M24,14 C50,26 70,40 82,56 C70,56 62,58 56,62 C52,70 48,78 44,88 C36,64 30,40 24,14 Z` in a 100 box; the hotspot is the tip (24,14) → (6.24, 3.64) pt.
- White keyline: the path stroked white at 12% of the size (3.1 pt; Increase Contrast 16%), round joins, under the ink. Ink `#0B0B0C` fill plus an ink stroke at 6% (1.56 pt), round joins.
- Shadows: `rgba(0,0,0,0.28)` blur 3 y 2 and `rgba(0,0,0,0.12)` blur 10 y 6.
- **Flight**: duration = clamp(distance / 900, 0.45, 1.1) s ÷ speed (Slow 0.65, Normal 1, Fast 1.6). Path: a quadratic curve whose control point is the midpoint pushed `min(distance × 0.14, 70)` pt perpendicular to the path, to the upward side (to the right for a vertical drop). Progress eased cubic in-out. Scale 1 + 0.10·sin(π·u) (largest mid-flight). No tilt, no trail.
- **Click cue**: a ring 34 pt, stroke `#4C82F7` 2 → 0.8 pt, scale 0.35 → 1.25 (ease-out), opacity 0.9 → 0 over 0.6 s.
- **Tag** (pointing without acting): glass capsule 24 high, padding 10, text 12 medium `#F5F5F7`, beside the tip.
- **Rest**: 0.45 s after landing it settles 16 pt right and 18 pt below the target, so it does not cover what it clicked. While a task runs, its planning and waiting included, it stays there and the next flight starts from there. It flies home to the island mark once, 0.8 s after the task ends (done, stopped, failed, the user took over, or the connection dropped). Without a task (a point, a single action) it goes home after 2.2 s.
- Confirm capsule: glass capsule 44 high, padding 10 / 8, at tip + (26 + 6, 8); flipped to tip − (width + 10) near the right edge.

### Settings (always black, Mac and Windows)

- Window **760 × 560**, hidden title, content under the title bar, appearance dark. No light mode.
- Background ink `#0B0B0C`.
- Sidebar **188** wide: gradient `rgba(42,42,45,0.55)` → `#0B0B0C` top to bottom, 1 pt divider `rgba(255,255,255,0.08)`. Mark 18 + `Flick` 15 semibold at top (40 from the top). Items 30 high, capsule, glyph 12.5 medium in an 18 frame + title 13; selected: **white pill `#F5F5F7`, ink text, semibold**; others `#A1A1A6`. Bottom: connection dot + `Connected`.
- Pages: General, Agent, Voice, Safety, Privacy, Shortcuts, Link (Mac only for now), Updates, About. Title 20 semibold (−0.3 tracking) at 28 / 22.
- Groups: dark grouped cards (`#1C1C1E`-ish on Mac's dark grouped form; Windows: `rgba(255,255,255,0.04)` fill, 1 pt `rgba(255,255,255,0.08)` border, radius 10), section header 11 semibold `#8A8A90`, row title 13 `#F5F5F7`, note 12 `#A1A1A6`, dividers 1 pt `#2A2A2C`. Switches: white track with ink knob when on.
- **Agent page** (Mac; Windows has `Your own endpoint` instead of Custom command and API keys): intro line, then the two **plan cards** side by side (`Use my ChatGPT plan` / `Use my Claude plan`): 168 min high, radius 16, padding 16, glyph tile 32 (radius 9), title 15 semibold, status 12 (`Signed in on this Mac`, `Installed`, `Not signed in. Run codex and sign in`, `Not installed`), recipients 12 (`Sends to OpenAI`), button `Use ChatGPT` / `Use Claude`; selected: 1.5 pt white border and `✓ In use`. Then `Other agents on this Mac` + `Scan again`, one row per installed CLI (glyph 28, name 13 semibold + status 12, one-line note, `Use`), then `Also works with …` for the missing ones, then **Custom command** (mono field, must be an absolute path with `{prompt}` and `{screenshot}` as their own arguments), then API keys and Model and brain.
- **Safety page**: Mode segmented `Auto | Full access` with its one-line note, countdown stepper, `Stop: Esc twice, always on`, pointer tolerance.
- **Shortcuts page**: Microphone, one key: Microphone on and off (press, default `⌃⌘` alone, Ctrl+Alt+Space on Windows; nothing is held, see [talk.md](talk.md)); Open Flick (Mac only, default ⌥⇧Space; ⌥Space is taken by other apps), Stop everything `Esc Esc`, Also stop with (Mac only), Microphone on and off, in Flick `⌘D` / `Ctrl+D`, Cancel a confirmation `Click Cancel, or click the strip and press Esc` (Windows: `Click Cancel`), and the line `Do it is a click only: no key confirms a risky step.`
- **About**: mark 40, `Flick`, version, releases link, and a pointer to the LICENSE file for the open-source notices.

### Setup (onboarding)

- Window **800 × 780**, light, hidden title. Background: the dot waves (below). The steps sit in one white card **720 × 700**, radius 20, 1 pt `#E7E7E9`, shadows `rgba(0,0,0,0.10)` blur 30 y 14 and `rgba(0,0,0,0.06)` blur 2 y 1, 20 pt below the top.
- Card: mark + `Flick` 19 bold at top left; top right `Step 1 of 3 · Agent` 12 medium `#55555A` over three 36 × 3 capsules (reached `#0B0B0C`, ahead `#D8D8D8`). Title 28 bold (−0.5), subtitle 15 `#525252`, body, then a hairline and the footer: Back, Skip, primary pill (ink, white text).
- Agent step: the same plan cards and agent rows as Settings, in light (white cards, 1 pt `#D8D8D8`, selected 1.5 pt ink), `Configure manually` (API key checked then saved to the Keychain, or Ollama), `Just looking? Use the Demo model`.
- **Dot waves**: grid cell **9 pt**; for each cell centre p: uv = p / min(width, height) − (0.025·t, 0); n = |snoise3(uv × **1.8**, t × **0.07**)|^**1.7**; radius = min(n × 1.6, 1) × 0.46 × cell; skip below 0.45 pt; colour ink `#0B0B0C` at opacity 0.25 + 0.45 × (radius / (0.46 × cell)). Gustavson 3D simplex noise, output scaled ×32, permutation shuffled from the fixed seed `0x5EEDF11C` with an LCG (6364136223846793005, 1442695040888963407). 24 fps; paused when the window is hidden; Reduce Motion shows the still frame at t = 12.

## Words

Sentence case. Short. "Ask Flick", "Working", "Paused", "Your turn", "Waiting for you", "Done", "Do it", "Cancel", "Full access", "Scan again". No mention of other projects in the UI (the required licence notices stay in the LICENSE files).
