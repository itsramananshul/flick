# One microphone mode: always talking

The microphone is on or off. While it is on Flick listens the whole time,
also while it works, and sorts what it hears. Typing stays as it is.

This file is the contract between the brain and a client (the Mac app, the
Windows client). The brain side is in `desktop/src/flick/talk.py` and
`server/session.py`. An older client that knows none of this keeps working:
everything new is sent only to a client that names the capability
`talk.continuous` in `session.create`.

## Three loops

They run at the same time and none waits for another.

1. **Listen.** The client's microphone and its speech detection, and the
   brain's partial transcripts. Never paused by a model call, an action or
   Flick's own speech.
2. **Decide.** Each finished clause or utterance is sorted (below). Clear
   cases by rule, at once. The rest by one small model call of its own: it
   shares no queue and no lock with the task's planner, and the task goes on
   while it runs.
3. **Do.** The running task. It takes a decision at a safe point between
   actions. "Stop" also cancels the planning call in flight and the lines
   not yet run. After a change it plans from the screen as it is now.

Only one task controls the screen at a time.

## What the client sends

Nothing new on the wire.

- `session.create` with `capabilities` containing `talk.continuous` (and
  `talk.transcript`, which it implies).
- While the mic is on: audio as binary media frames of kind 2 (PCM16, 24 kHz,
  mono), as for push to talk. Send them while there is sound that may be
  speech; silence need not be sent.
- The client finds the end of each utterance itself (about 0.7 s of quiet)
  and sends `input.audio.end` with `{"hands_free": true}` (and `pointer`,
  as before). No key, click or other message is needed to send anything.
- Audio goes on during a task, during a model call and while a confirmation
  is on screen.
- Sound that does not pause: cut the utterance yourself after 30 s (send
  `input.audio.end`, go on with the next frame). The brain drops a single
  utterance longer than 120 s without transcribing it, and says nothing.
- While the client plays Flick's own voice, either cancel the echo or set
  `"echo": true` on the `input.audio.end` of an utterance that overlapped
  it. The brain then takes only a stop word from that utterance.
- Mic off: stop sending. An utterance cut off by it: `input.audio.end` with
  `{"cancel": true}`.

## What the brain sends

| Event | When | New for `talk.continuous` |
|---|---|---|
| `live.transcript` `{role:"user", text, final:false}` | every 0.6 s of speech or so, while an utterance is being said; also during a task | sent during a task too |
| `live.transcript` `{role:"user", text, final:true, decision}` | once per utterance that had words | the `decision` field, and `hint` with some `ignore` |
| `task.updated` with `state:"queued"` | a request said with "after that", "when you are done": it waits its turn and starts by itself | queued spoken requests |
| `task.updated`, `computer.commands` **before** `input.audio.end` | a first clause that is complete and safe starts while the user still speaks ("open Safari, search for…") | yes: do not assume a task starts only after the utterance ended |
| `say` `{text, ack:true}` | what is starting ("Opening Safari") | unchanged |
| `computer.label.updated` `Paused` | "stop", "wait" | unchanged |

`decision` is one of:

| Value | Meaning | What the client shows |
|---|---|---|
| `start` | a new request, started now | the words, as a request |
| `add` | folded into the running task at its next step | the words, then the task goes on |
| `change` | a correction: the planning call in flight is cancelled, the task plans again from the screen as it is | the words |
| `later` | queued behind the running task | the words; the queue is in `task.updated` |
| `replace` | the running task ended and this one started | the words |
| `answer` | a question about what Flick is doing, answered with a `say`; the task is not touched | the words, then the answer |
| `stop` | everything stopped | "Stopped" |
| `ignore` | not meant for Flick: nothing happens | the words, quietly (dimmed, no sound, gone after a moment) |
| `wait` | half a sentence; held until the rest comes | the words |

A client must treat a value it does not know as `ignore`.

`hint`, only with `ignore` and only to a client that declares the
capability `talk.hint` (a client that refuses unknown fields must add the
optional `hint` string to its transcript type first): `"name"` means the words were a clear request
that was left alone only because the computer plays sound (below). The
client shows the words as for any `ignore` and beside them
`Say “Flick” first`, for 5 s instead of the usual moment, and opens its
strip for that long if it was closed. No dialog, no sound. Ordinary talk never carries a hint. A client ignores a
hint it does not know.

## What the client shows

Three states that must look different, so that silence never looks like
listening forever:

- **mic on**, nothing heard: a steady mark;
- **hearing**: sound is coming in; the partial words appear as they are said;
- **working**: a task runs. The mic stays on, and the first two states still
  show beside it.

The mic is off when the app starts. Turned on, it stays on through and after
tasks until the user turns it off.

### The same on every client

- **Locked or asleep.** The microphone closes while the computer is locked
  or asleep, and what was half heard is dropped (`input.audio.end` with
  `cancel`), so nothing said to a locked computer is acted on. Afterwards it
  goes back to how the user left it, and the strip says "Microphone on again".
- **Taking over.** While the user speaks, and for half a second after, only
  the pointer's movement is not a takeover (a hand resting on the trackpad).
  Keys, clicks, scrolling and Esc take over as ever: the microphone also
  hears a video, and that must never keep the user from taking over.
- **Where speech goes.** "What Flick sends" says it in words: turned into
  text on this computer, or sent to the service it names when there is no
  speech model here. With neither, nothing said is sent anywhere.
- **Stopping.** Esc twice and Stop end the task. The microphone stays on:
  only its switch turns it off.

## Rules of the brain

### Acting before the sentence ends

The partial transcript is cut into clauses. The first one starts when all of
this holds:

- nothing else is running or held;
- another clause has begun after it, with a command of its own ("open
  Safari, search …"; not "open Safari and Chrome"), and that does not take
  it back ("open Safari, no …" waits);
- two transcripts in a row read it the same. "open Safari" with nothing
  after it yet counts as a first reading, and so does a transcript made in
  a pause of the speaker;
- it is a command Flick runs without a model and that is easy to undo: open
  an app or a site, scroll, a new tab. Never close, quit, delete, send, buy,
  sign out; never a clause whose words can still change what it means
  ("search for mechanical…").

When the utterance ends, the final transcript is cut the same way. A clause
that already ran is not run again, also when the final words differ a
little ("Open Safari." for "open safari"): it is compared by what it does,
not by its letters. The rest follows as one request, in order. A correction
of the clause that ran ("no, Chrome") becomes the request it means ("open
Chrome").

Before the utterance has ended, nothing heard reaches a model unless the
rules below already call it a request.

Full access still never asks; Auto asks where it asked before.

### While a task runs

A short order to stop interrupts the task even over sound, including from
the first partial transcript. Fillers and a clipped “top” can count during
a task. Negations such as “don't stop” and nouns such as “bus stop” do
not. “Stop and open Safari” stops first. Only the explicit next command
from the finished utterance can start, under the usual listening rules.
Speed requests such as “can you go faster” go to the current planner as
feedback. They never replace the task or change saved cursor settings.

| Said | Decision |
|---|---|
| "alright, stop", "stop playing", "enough", "wait", "cancel", "hold on" | `stop`, at once, from the partial transcript, no model |
| "no, …", "not that …", "actually …", "I meant …", "instead …" | `change` |
| "and …", "also …", "then …", "too", a short phrase that is no command ("the second one", "faster") | `add` |
| "after that …", "afterwards …", "when you are done …", "once that is done …", "later …" | `later` |
| a command of its own ("open Mail") over a planner task | by its meaning: `replace`, `later` or `add`; a model call decides, and `replace` if it does not answer in 4 s. No rule can tell "open the report" as a step of the task from a new request, and a wrong `replace` ends the task |
| a command of its own over an instant command ("scroll down" is running) | `replace`, by rule: it starts when the instant command has ended |
| "no, wikipedia.org" while "open example.com" is still with the model | `change`, of that utterance, not of the task: the model call is dropped and "open wikipedia.org" is sorted in its place. "no" alone drops it |
| "no, Chrome" while the instant command "open Safari" runs, or up to 8 s after it began | "open Chrome" |
| "what are you doing", "why …", "how long …" | `answer` |
| a lone word, a long stretch of talk, talk that is no request | `ignore` |

### While nothing runs

Started (`start`): a command ("open …", "can you …"), a greeting, a question
about the screen ("what is this", "what's on my screen"), anything after
"Flick" or "hey Flick", and an answer in the half minute after Flick asked
something. Everything else is `ignore`: with Full access a wrong action costs
more than a missed one. More than 30 words in one utterance, with no "Flick"
in front, is talk and is ignored too.

A short command can still count when speech recognition cuts off its
beginning or splits a word. Flick compares the whole line locally with
commands, known apps and sites, and named controls on the current screen.
For example, “you scroll down” can mean “scroll down”. The strip shows
the interpretation. Say “no, …” to correct it. A sound-alike of “Flick”
does not count as the name when the computer is playing sound.

For longer requests with a clipped start or a misheard verb, Flick checks
for a command and a computer-related object on the device first. A file,
an app name or a control on the current screen can supply that evidence.
Signs of conversation, like a habit or a comment about the speaker, count
against it. A line starting with “you” also needs evidence that it points
to something, like “this file”, a named destination or a scroll direction.
Flick ignores damaged openings for sensitive actions, including sending,
deleting, buying, signing out, closing or quitting. Say the request clearly
instead. Only the opening changes. The rest stays as heard.

Only a line that passes the request rules can go to a model. For a
recovered opening or a navigation request with an unclear direction, the model can use the raw
words, front app, recent requests and available screen. If it finds no
request, the line disappears without a task or reply. Two close matches
for a name can prompt a short choice. Stop words take priority. Flick
leaves dictated words alone. Auto still checks risky steps. In Full access
Flick leaves risky wording for the planner to interpret as heard.

Talk is kept out further by three rules, since a video or a person in the
room also says sentences that begin with a verb:

- after an ignored utterance of eight words or more, a command needs
  "Flick" in front for the next 6 s (a conversation or a video goes on);
- common phrases that begin with a command verb but are talk ("make sure
  …", "check out …", "take a look …") are not commands;
- a question is answered only when it is about the screen, or said to
  "Flick".

What was queued with "after that" outlives a correction: "no, open
wikipedia instead" changes the running task and the queue stays. "Stop",
"never mind", "forget that" and "forget it" stop the task and drop the
queue too: nothing queued starts after a stop, and those tasks are shown
as stopped, so a task that says queued always still runs. The client shows
what is queued ("Next: open Notes", with "and 2 more" for a longer queue).

A queued task ("after that, scroll down") is tried as an instant command
when its turn comes, like a request said to an idle Flick.

**While the computer itself plays sound.** The microphone also hears a
video, music or a call, and Flick cannot tell that voice from the user's.
The client says so in `client.state` as `sound_playing`, by this rule, the
same on every client:

- True while another app has sound going out to an output that the room
  can hear. The system says which processes play and to which output; no
  sound is read, and the client's own voice never counts.
- An output that cannot be heard does not count: muted, volume at nothing,
  or the computer's own headphone jack. Decide from the output the app
  really plays to, not from the one chosen in the settings, and read it
  anew every time (headphones plugged in or out, the volume keys). An
  output that does not say what it is (Bluetooth, USB) counts as heard: a
  Bluetooth loudspeaker looks like Bluetooth headphones.
- True for a while after the sound stopped: as long as the sound lasted,
  at least 1 s and at most 3 s. A beep holds for a second, a video for
  three. Sound that starts again inside that time is the same sound going
  on.
- Send `client.state` at least twice a second while the microphone is on.

The brain counts sound as playing for an utterance when a report said so
at any time from half a second before its first audio frame until it is
sorted. So a line of a video starts nothing even when the sound stopped
right after it, and a short hold lets nothing through.

While sound counts as playing an idle brain starts something only for
words said to "Flick" by name, or an answer in the half minute after
Flick asked. Nothing starts before the sentence ends without the name,
and "no, Chrome" corrects nothing. "Stop" works as ever, a running task
is sorted as ever, and with nothing playing every rule above is
unchanged. The cost: with music on, a request needs "Flick, ..." in
front, and the strip says so when it hears one (`hint`, above). An app
that keeps its output open while silent still counts as playing when the
output can be heard: the client cannot tell silence from sound without
reading the sound. On Windows it can: the system gives each app's peak
level (the bar in the volume mixer) without any recording, so there an app
that is open and silent does not count. The level is read only while the
microphone is on and stays on the PC.

Known problems. With Bluetooth or USB headphones the guard stays on,
because such an output does not say that it is headphones: a request then
needs "Flick, ..." while anything plays, and the strip says so. An app that
holds a heard output open in silence does the same on the Mac. On Windows
an app that takes an output for itself alone (exclusive mode) has no level
the system can read, and so does not count.

What this cannot do: tell his voice from another voice. A short command
said by a video after a few seconds of quiet ("open the door") still
starts a task.

### The model that sorts

The one model call of loop 2 goes to the fast model when one is set, else
to the planner's provider as a request of its own. Measured on the Mac
with the ChatGPT plan (one shared app-server process): a sorting turn
started one second into a planner turn of 4.2 s ended after 1.5 s, inside
the planner's turn; alone it took 1.9 to 2.9 s. So that provider runs the
two side by side and neither waits for the other. No answer within 4 s: a
command replaces the task, anything else is ignored.

## Checked

- `desktop/tests/test_one_mic_mode.py`: the clauses, the sorting, never
  twice, and a planner that takes 5 s per call: the words keep coming and
  "stop" cancels that call within 0.3 s of being recognised.

## After a pause

A task the user started stops when they move the mouse or press a key, press
Esc or say "stop", and the label is `Paused`: the strip says "Paused. Say or
type go on to continue". For as long as the label stays `Paused` (up to
10 minutes), "go on", "continue", "carry on" and "keep going" (said or typed, with
or without "Flick") continue that task: the same task starts again, and the
new run takes over what the paused one ran, was told and entered, so the
planner looks at the screen and goes on from where the task stands and a
result is still traced back to all the steps. "Stop" or "never mind" ends the
paused task (label `Listening`), a new request starts as usual, and either
way the pause is over: "go on" is ordinary talk again. While the computer
plays sound only "Flick, go on" continues, and the strip shows the hint.
After 10 minutes of `Paused` the label goes back to `Listening` and the line
goes: "go on" is then talk like any other, said to whoever is in the room.
"Flick, go on", or "go on" typed, still continues the task until another
task starts or "stop" is said.

The mouse and keys count from the moment the task starts until it ends, also
while Flick thinks or waits; not while it waits for an answer to a
confirmation. A short bump of the mouse does not count, and neither does what
Flick itself sends. Input another program sends (a remote desktop, a macro
tool) counts as the user's.

A task the user did not start here, and Guide mode, are not continued.

## For the Windows client

- Declare `talk.continuous` only once `LiveTranscript` in
  `clients/protocol/src/brain.rs` takes the optional `decision` string (it
  denies unknown fields). Done.
- `sound_playing` by the rule under "While the computer itself plays
  sound": only outputs that can be heard, the hold as long as the sound
  lasted (1 to 3 s), `client.state` twice a second while the mic is on.
  Done, with the peak level of each app in place of "has its output open".
- Declare `talk.hint` once `LiveTranscript` takes the optional `hint`
  string, and show `Say “Flick” first` for `hint: "name"`. Done.
- One mic control: on or off. No push to talk, no one-request button, no
  separate Live choice.
- Speech detection on the client, an utterance ends after about 0.7 s of
  quiet; frames and `input.audio.end {"hands_free": true}` as above.
- Show the three states and the partial words.
- "Go on" after a pause needs nothing from the client: keep showing the
  `Paused` line while the label is `Paused`, and send what is said or typed
  as always.
