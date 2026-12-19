"""A done written in the same turn as drawing or clicking by pixel is taken
only after the model has seen the picture of what those lines did."""

import asyncio
from types import SimpleNamespace

import pytest

from flick.brain.loop import numbers
from flick.types import Frame
from test_brain import DISPLAY, make


def live(scripts, **cfg):
    """A brain whose every action visibly changes the screen."""
    brain, provider, backend, decider = make(scripts, verify_done=False, max_turns=9, **cfg)
    brain.cfg.dry_run = False
    post = backend.post

    def posted(*a, **k):
        out = post(*a, **k)
        brain.ring.push(Frame(b"\xff\xd8new%d" % len(backend.posted), 1280, 831, brain.clock.now(), display=DISPLAY))
        return out

    backend.post = posted
    return brain, provider


@pytest.mark.parametrize(
    "lines",
    ["drag 100 100 300 300", "click 100 100\nclick 200 200", 'click 100 100\ntype "Sun"', "double 100 100\npress a\nclick 5 5"],
)
def test_the_result_of_pixel_steps_is_seen_before_done(lines):
    brain, provider = live([f'{lines}\ndone "drew it"\n', 'done "it is all there"\n'])
    result = asyncio.run(brain.run("draw it"))
    assert (result.status, result.summary) == ("done", "it is all there")
    second = provider.calls[1]
    assert "gone, replaced or changed" in second["messages"][1].content
    assert second["images"] == 2, "the screen now, and the one before the first change"
    assert "Image 2 is the screen before your first change" in second["messages"][1].content


@pytest.mark.parametrize("lines", ["click 100 100", "press tab", 'press down\npress down\npress return'])
def test_a_plain_step_is_done_at_once(lines):
    brain, provider = live([f'{lines}\ndone "ok"\n'])
    assert asyncio.run(brain.run("do it")).status == "done"
    assert len(provider.calls) == 1


def test_a_change_nobody_compared_is_not_called_done():
    brain, provider = live([f'drag 1 {i} 300 300\ndone "drawn {i}"\n' for i in range(1, 8)])
    result = asyncio.run(brain.run("draw it"))
    assert (result.status, result.summary) == ("unverified", "drawn 4")
    assert len(provider.calls) == 4, "three looks at most"


def test_nothing_is_claimed_aloud_before_the_look():
    brain, _ = live(['drag 1 1 300 300\nsay "It is there."\ndone "ok"\n', 'say "Now it is there."\ndone "ok"\n'])
    asyncio.run(brain.run("draw it"))
    assert brain.said == ["Now it is there."]
    brain, _ = live(['drag 1 1 300 300\nsay "One moment."\npress a\nsay "Still at it."\n', 'done "ok"\n', 'done "ok"\n'])
    asyncio.run(brain.run("draw it"))
    assert brain.said == ["One moment.", "Still at it."], "what comes with more steps is said at once"


def test_what_the_model_cannot_confirm_is_said_plainly():
    unsure = 'done "unconfirmed: the table may be off the page"\n'
    brain, provider = live(['drag 1 1 300 300\ndone "ok"\n', unsure, unsure])
    result = asyncio.run(brain.run("draw it"))
    assert (result.status, result.summary) == ("unverified", "the table may be off the page")
    assert len(provider.calls) == 3
    assert "did not take that step" in provider.calls[2]["messages"][1].content, "asked once to try another way"


def test_giving_up_aloud_is_tried_another_way_first():
    no = 'say "I couldn\'t make it red."\n'
    brain, provider = live(["click 9 9\n", no, "click 5 5\n", no], early_done_threshold=None)
    result = asyncio.run(brain.run("make it red"))
    assert (result.status, brain.said) == ("unverified", ["I couldn't make it red."])
    assert "One way that failed is not the end" in provider.calls[2]["messages"][1].content
    brain, provider = live([no, no])
    # The second refusal is spoken once, with no attempted step to verify.
    result = asyncio.run(brain.run("make it red"))
    assert (result.status, result.reply, brain.said) == ("done", "", ["I couldn't make it red."])
    assert len(provider.calls) == 2


def test_what_is_not_there_is_tried_another_way():
    unsure = 'done "unconfirmed: the date is not on the page"\n'
    brain, provider = live(['click 9 9\ntype "May 1"\ndone "ok"\n', unsure, "drag 1 1 9 9\n", 'done "there"\n'])
    result = asyncio.run(brain.run("insert the date"))
    assert (result.status, result.summary) == ("done", "there")
    assert len(provider.calls) == 4 and provider.calls[-1]["images"] == 2


def test_a_replaced_title_is_put_back_and_looked_at_again():
    brain, provider = live(
        ['press cmd+v\n', "press cmd+z\nclick 5 5\npress cmd+v\n", 'done "added"\n']
    )
    result = asyncio.run(brain.run("add it"))
    assert result.status == "done"
    assert [c["images"] for c in provider.calls] == [1, 2, 2]


def test_clicks_on_the_fields_of_a_form_are_not_an_edit_of_a_document():
    brain, _ = live(['done "x"\n'])
    field = {"role": "field", "x": 0, "y": 0, "w": 90, "h": 20}
    page = {"role": "document", "x": 0, "y": 0, "w": 900, "h": 900}
    brain.table = SimpleNamespace(elements={1: page, 2: field, 3: {**field, "role": "checkbox", "y": 40}})
    brain._turn_actions = ["click 10 10", 'type "Maya"', "click 10 50"]
    assert brain._unseen() and not brain._changes_content()
    brain._turn_actions = ["click 10 10", "click 500 500"]
    assert brain._changes_content(), "one landed on the page itself"


def test_a_click_proves_nothing_about_what_came_of_it():
    """Live: a page still empty was clicked, "Opened a video", done."""
    table = SimpleNamespace(elements={1: {"role": "button", "x": 0, "y": 0, "w": 900, "h": 900}})
    task = "open the site, search for rain and play the first video"
    for line in ("press #1", "press return", "click 5 5"):
        brain, _ = live(['done "x"\n'])
        brain.table, brain.task, brain._turn_actions, brain._acting_turns = table, task, [line], 3
        assert brain._result_unseen(), line
        brain.task, brain._acting_turns = "press the Save button", 1
        assert not brain._result_unseen(), "one step was all that was asked"
    brain._turn_actions = ["press down", "scroll 5 5 0 300"]
    assert not brain._result_unseen()


def test_the_last_click_is_seen_before_done():
    brain, provider = live(['click 5 5\ndone "Playing it."\n', "wait 10\n", 'done "It plays."\n'], early_done_threshold=None)
    brain._unseen = lambda: False
    result = asyncio.run(brain.run("search for rain and play the first video"))
    assert (result.status, result.summary) == ("done", "It plays.")
    assert "nobody has seen what it did" in provider.calls[1]["messages"][1].content


@pytest.mark.parametrize("reply, calls", [("Saved the form\n", 2), ("The form is not saved yet.\n", 3)])
def test_the_same_sentence_as_chat_text_confirms_the_done(reply, calls):
    """Live: asked to look, the model wrote its summary again without `done`,
    and a whole turn went into asking for it as a command."""
    brain, provider = live(['click 5 5\ndone "Saved the form."\n', reply, 'done "ok"\n'], early_done_threshold=None)
    brain._unseen = lambda: False
    result = asyncio.run(brain.run("fill it in and save it"))
    assert (result.status, len(provider.calls)) == ("done", calls)
    assert result.summary == ("Saved the form." if calls == 2 else "ok")


def test_a_changed_document_needs_more_than_the_same_sentence():
    """Live: the title was replaced, and "Added a table" was just said again."""
    brain, provider = live(['drag 1 1 9 9\ndone "Added it."\n', "Added it.\n", 'done "ok"\n'], early_done_threshold=None)
    result = asyncio.run(brain.run("add a table with three rows"))
    assert (result.summary, len(provider.calls)) == ("ok", 3)


@pytest.mark.parametrize("role", ["AXWebArea", "document", "image", "text", "window", "group", "AXGroup", ""])
def test_a_surface_is_no_control_on_any_platform(role):
    brain, _ = live(['done "x"\n'])
    brain.table = SimpleNamespace(elements={1: {"role": role, "x": 0, "y": 0, "w": 900, "h": 900}})
    brain._turn_actions = ["click 100 100"]
    assert brain._off_list()
    brain.table.elements[2] = {"role": "button", "x": 90, "y": 90, "w": 20, "h": 20}
    assert not brain._off_list()


@pytest.mark.parametrize(
    "line, role, writing, changes",
    [
        ("press #1", "AXMenuItem", False, True),
        ("press #1", "AXButton", True, True),  # a toolbar button while the document has the keyboard
        ("press #1", "AXButton", False, False),
        ("press cmd+b", "", False, True),
        ("press cmd+shift+z", "", False, True),
        ("press cmd+l", "", False, False),
        ("press return", "", False, False),
        ("press backspace", "", False, True),
        ("press left", "", False, False),
    ],
)
def test_which_steps_may_have_changed_the_document(line, role, writing, changes):
    brain, _ = live(['done "x"\n'])
    brain.table = SimpleNamespace(
        elements={1: {"role": role, "x": 0, "y": 0, "w": 9, "h": 9}, 2: {"role": "AXTextArea", "focused": writing}}
    )
    brain._turn_actions = [line]
    assert brain._changes_content() is changes


def test_text_the_field_read_back_needs_no_look():
    brain, provider = live(['click 100 100\ntype "Sun"\ndone "typed it"\n'])
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        if cmd.verb == "type":
            res.field_value = "Sun"
        return res

    brain.executor.execute = execute
    assert asyncio.run(brain.run("write Sun")).summary == "typed it"
    assert len(provider.calls) == 1


def test_a_click_where_the_list_has_no_control_is_looked_at():
    brain, _ = live(['done "x"\n'])
    brain.table = SimpleNamespace(
        elements={
            1: {"role": "AXImage", "x": 0, "y": 0, "w": 900, "h": 700},
            2: {"role": "AXButton", "x": 100, "y": 100, "w": 50, "h": 20},
        }
    )
    brain._turn_actions = ["click 300 300"]
    assert brain._unseen(), "only a picture there: a swatch, a canvas"
    brain._turn_actions = ["click 120 110"]
    assert not brain._unseen(), "a listed button"
    brain.table = None
    brain._turn_actions = ["click 300 300"]
    assert not brain._unseen(), "a client without a list"


def test_a_result_is_traced_back_to_the_steps_before_it_is_reported():
    """Live: "=" left out between two steps, 198 read off the screen, reported."""
    brain, provider = live(
        [
            'type "17*23"\ntype "+150"\n',
            'say "It is 198."\ndone "198"\n',
            'press escape\ntype "17*23="\ntype "+150="\n',
            'say "It is 541."\n',
            'say "It is 541."\n',
        ],
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("work out 17 times 23 plus 150"))
    assert (result.status, brain.said) == ("asked", ["It is 541."])
    look = provider.calls[2]["messages"][1].content
    assert "lead to it" in look and 'type "17*23" (ok); type "+150" (ok)' in look
    assert len(provider.calls) == 5


@pytest.mark.parametrize(
    "steps, done",
    [
        ('type "Maya, 3 tickets"', "Filled in the form with 3 tickets."),  # what was asked or entered
        ('type "weather"', "It is 14 degrees."),  # nothing was worked out from a number
        ('type "1250"', "Set to 1,250."),
    ],
)
def test_other_numbers_cost_no_extra_turn(steps, done):
    brain, provider = live([steps + "\n", f'done "{done}"\n'], early_done_threshold=None)
    assert asyncio.run(brain.run("do it")).status == "done"
    assert len(provider.calls) == 2


@pytest.mark.parametrize(
    "text, found",
    [("1,250.50 and 3", {"1250.50", "3"}), ("17*23+150", {"17", "23", "150"}), ("1 000 000", {"1000000"}), ("none", set())],
)
def test_numbers_are_compared_without_their_grouping(text, found):
    assert numbers(text) == found


def test_nothing_runs_after_a_line_that_was_refused():
    """Live: the "+" of a sum was refused and the rest was entered without it."""
    brain, provider = live(["press 1\npress nokey\npress 2\npress return\n", 'done "ok"\n'], early_done_threshold=None)
    asyncio.run(brain.run("add it"))
    second = provider.calls[1]["messages"][1].content
    assert "press 1 (ok)" in second and "press 2" not in second and "press return" not in second
    assert "lines after the rejected one did not run either" in second


def test_the_look_names_its_two_pictures():
    brain, provider = live(['drag 1 1 9 9\ndone "Drew it."\n', 'done "ok"\n'], early_done_threshold=None)
    seen, stream = [], provider.stream

    def watched(messages, *, images=(), **kw):
        seen.append([f.label for f in images])
        return stream(messages, images=images, **kw)

    provider.stream = watched
    asyncio.run(brain.run("draw a line"))
    assert seen == [[""], ["the screen as it is now", "the screen before your first change"]]


def test_resume_checks_the_screen_before_accepting_a_result_without_action():
    earlier, _ = live([])
    earlier.confirmed = ['open "Fixture" (ok)']
    brain, provider = live(['wait 100\n', 'done "The total is 87."\n', 'press x\n', 'done "Entered it."\n'], early_done_threshold=None)
    brain.carries_on(earlier)
    result = asyncio.run(brain.run("Work out the total in the app"))
    assert (result.status, result.summary) == ("done", "Entered it.")
    assert provider.calls[2]["images"] == 1
    assert "since the pause" in provider.calls[2]["messages"][1].content


def test_resume_can_confirm_work_already_visible_without_repeating_it():
    earlier, _ = live([])
    earlier.confirmed = ['press #7 "Save" (ok)']
    brain, provider = live(['done "Saved."\n', 'done "Already saved."\n'])
    brain.carries_on(earlier)
    result = asyncio.run(brain.run("Save the document"))
    assert (result.status, result.summary) == ("done", "Already saved.")
    assert len(provider.calls) == 2


def test_resume_after_acting_and_an_ordinary_answer_need_no_extra_turn():
    earlier, _ = live([])
    brain, provider = live(['press x\ndone "Entered it."\n'])
    brain.carries_on(earlier)
    assert asyncio.run(brain.run("Press x")).status == "done"
    assert len(provider.calls) == 1
    brain, provider = live(['done "The title is Spring."\n'])
    assert asyncio.run(brain.run("Read the title")).status == "done"
    assert len(provider.calls) == 1


def test_no_entry_numeric_claim_needs_screen_evidence_only_once():
    brain, provider = live(['done "The total is 87."\n', 'done "The total is 87."\n'])
    result = asyncio.run(brain.run("Work out 56 plus 31"))
    assert result.status == "done" and len(provider.calls) == 2
    assert "No input was entered" in provider.calls[1]["messages"][1].content
    assert provider.calls[1]["images"]


def test_playback_looks_again_after_a_claim_with_no_last_click():
    brain, provider = live(['say "It is playing."\ndone "Started."\n', 'done "The requested content is playing."\n'])
    result = asyncio.run(brain.run("Play the first video"))
    assert result.summary == "The requested content is playing." and not brain.said
    assert "spinner" in provider.calls[1]["messages"][1].content
    assert provider.calls[1]["images"]


@pytest.mark.parametrize("role, name", [("AXButton", "Skip ad"), ("status", "Buffering"), ("progressbar", "Loading video")])
def test_playback_does_not_pass_while_the_player_is_busy(role, name):
    brain, _ = live([])
    brain._checking_playback = True
    brain.table = SimpleNamespace(elements={1: {"role": role, "title": name}})
    assert brain._playback_pending("Done")
    brain.table.elements[1]["role"] = "link"
    assert not brain._playback_pending("Done")
    brain.table.elements[1] = {"role": "button", "title": "Pause"}
    assert not brain._playback_pending("Playing")


def test_open_waits_for_a_fresh_control_after_the_menu_bar_appears():
    from flick.elements import ElementStore, ElementTable

    async def run():
        brain, _ = live([])
        brain._opened_app = True
        brain._opened = "Editor"
        brain._seq_at_mutation = brain.ring.newest().seq
        brain.elements = ElementStore()
        brain.ring.push(Frame(b"new", 1280, 831, brain.clock.now(), display=DISPLAY))
        seq = brain.ring.newest().seq
        button = {"role": "AXButton", "title": "New"}
        brain.elements.put(ElementTable("first", seq, 1280, 831, {1: dict(button, layer="menubar")}))
        pending = asyncio.create_task(brain._wait_for_controls())
        await asyncio.sleep(0.05)
        assert not pending.done()
        brain.elements.put(ElementTable("ready", seq, 1280, 831, {1: button}))
        await asyncio.wait_for(pending, 0.3)

    asyncio.run(run())


def test_a_player_stuck_loading_cannot_confirm_even_a_repeated_claim():
    from flick.elements import ElementTable

    brain, _ = live(['say "It is playing."\n'] + ['done "It is playing."\n'] * 4, early_done_threshold=None)

    async def table(seq, width, height, **kwargs):
        spinner = {"role": "AXProgressIndicator", "title": "Loading…", "x": 2, "y": 5, "w": 12, "h": 12}
        return ElementTable(str(seq), seq, width, height, {1: spinner})

    brain.elements = SimpleNamespace(wait_for=table)
    result = asyncio.run(brain.run("Play the recording"))
    assert result.status == "unverified"
    assert not brain.said

def test_started_without_the_word_playing_also_checks_for_ad_breaks():
    brain, _ = live([])
    brain.task = "Play the city tour video"
    assert brain._playback_pending("Started the city tour video.")
    brain._checking_playback = True
    brain.table = SimpleNamespace(elements={1: {"role": "AXStaticText", "value": "Ad 1 of 2"}})
    assert brain._playback_pending("Started.")
    brain.table.elements[1]["value"] = "City tour"
    assert not brain._playback_pending("Started.")


def test_number_keys_trace_the_result_on_the_first_observation():
    brain, provider = live(['press 2\npress return\n', 'done "The total is 83."\n'])
    result = asyncio.run(brain.run("Enter 2 and tell me the total"))
    assert result.summary == "The total is 83." and len(provider.calls) == 2
    assert "lead to it" in provider.calls[1]["messages"][1].content
    assert provider.calls[1]["images"] == 2


def test_new_input_invalidates_the_first_result_look():
    brain, provider = live(['press 2\npress return\n', 'press 3\ndone "The total is 83."\n', 'done "It is 84."\n', 'done "It is 84."\n'])
    result = asyncio.run(brain.run("Enter 2 and tell me the total"))
    assert "lead to it" in provider.calls[2]["messages"][1].content
    assert result.summary == "It is 84."


@pytest.mark.parametrize("read", ['find "entrance"', 'lookup "timeline"', 'howto "jump to time"'])
def test_search_does_not_move_the_playhead(read):
    brain, provider = live([read + '\n', 'say "Stopped there."\ndone "Stopped there."\n',
                            'press right\ndone "Moved."\n', 'done "Verified."\n'])
    result = asyncio.run(brain.run("Find the entrance and stop there"))
    assert (result.status, result.summary) == ("done", "Verified.")
    assert brain.said == []
    assert "search did not perform" in provider.calls[2]["messages"][1].content
    assert "actual playhead position" in provider.calls[3]["messages"][1].content


def test_repeated_claim_after_search_is_unverified():
    brain, _ = live(['lookup "selection"\n'] + ['say "Selected it."\n'] * 5)
    result = asyncio.run(brain.run("Select the title"))
    assert result.status == "unverified"
    assert brain.said == []


def test_a_lookup_can_answer_a_question():
    brain, _ = live(['lookup "selection"\n', 'done "Under Edit"\n'])
    assert asyncio.run(brain.run("Where is Select All?")).status == "done"


@pytest.mark.parametrize("value", ["ello", "Hello".lower(), "Hell"])
def test_partial_insertion_needs_a_picture_before_success(value):
    brain, provider = live(['type "Hello"\nsay "Added."\ndone "Added."\n', 'done "Checked."\n'])
    run = brain.executor.execute

    async def execute(cmd, frame):
        res = await run(cmd, frame)
        if cmd.verb == "type":
            res.field_value = value
        return res

    brain.executor.execute = execute
    assert asyncio.run(brain.run("Write Hello")).summary == "Checked."
    assert brain.said == []
    assert "first and last characters" in provider.calls[1]["messages"][1].content


def test_explaining_a_failed_edit_is_not_completing_it():
    failed = 'done "I could not set the colour."\n'
    brain, _ = live(["press tab\n", failed, failed], early_done_threshold=None)
    assert asyncio.run(brain.run("Make it blue")).status == "unverified"


@pytest.mark.parametrize("key", ["cmd+z", "ctrl+z"])
def test_undo_checks_which_change_was_reversed_before_the_next(key):
    brain, provider = live([f'press {key}\npress {key}\ndone "Undid both"\n', 'done "Checked"\n', 'done "Checked"\n'],
                           early_done_threshold=None)
    asyncio.run(brain.run("Undo the last two changes"))
    assert "Only one Undo ran" in provider.calls[1]["messages"][1].content
    assert sum(line.startswith(f"press {key} (ok)") for line in brain.confirmed) == 1


@pytest.mark.parametrize("ending", ["say", "done", "claim"])
def test_unavailable_action_is_not_a_success_or_a_question(ending):
    from flick.server.session import failure_message, failure_note

    reason = "This editor doesn't offer a separate volume control."
    line = f'{ending if ending != "claim" else "say"} "{reason}"\n'
    if ending == "claim":
        line += 'done "Checked the settings."\n'
    brain, _ = live(["click 9 9\n", line, line], early_done_threshold=None)
    result = asyncio.run(brain.run("Make the track quieter"))
    assert (result.status, result.summary) == ("unverified", reason)
    assert reason in failure_message(result)
    assert reason in failure_note(result, failure_message(result))


@pytest.mark.parametrize(("task", "reply"), [
    ("Does it support layers?", "It doesn't support layers."),
    ("Change the balance", "I can't see that control. Which track?"),
])
def test_capability_answers_and_questions_are_still_spoken(task, reply):
    brain, _ = live([f'say "{reply}"\n'])
    assert asyncio.run(brain.run(task)).status == "asked"
    assert brain.said == [reply]


def test_first_observation_after_drag_compares_both_screens_once():
    brain, provider = live(["drag 5 5 90 90\n", 'done "Moved it."\n'])
    assert asyncio.run(brain.run("Move the shape")).status == "done"
    assert [c["images"] for c in provider.calls] == [1, 2]
    assert "gone, replaced or changed" in provider.calls[1]["messages"][1].content


def test_another_drag_during_comparison_needs_a_fresh_check():
    brain, provider = live(["drag 5 5 90 90\n", 'drag 90 90 25 25\ndone "Moved it."\n', 'done "Corrected."\n'])
    result = asyncio.run(brain.run("Move the shape"))
    assert (result.status, result.summary) == ("done", "Corrected.")
    assert [c["images"] for c in provider.calls] == [1, 2, 2]


def test_playing_a_role_is_not_a_media_claim():
    brain, _ = live([])
    brain.task = "Start a new game"
    assert not brain._playback_pending("Started with you playing the second side.")
    assert not brain._playback_pending("You're playing as the visitor.")
    assert brain._playback_pending("The recording is playing.")
    brain.task = "Play the video"
    assert brain._playback_pending("You're playing the first one.")


@pytest.mark.parametrize("key", ["/", "h", "right"])
def test_key_after_dismissing_a_panel_needs_result_evidence(key):
    brain, provider = live([f'press escape\npress {key}\ndone "Changed."\n', 'done "Checked."\n'])
    result = asyncio.run(brain.run("Change the selection"))
    assert (result.status, result.summary) == ("done", "Checked.")
    assert "nobody has seen" in provider.calls[1]["messages"][1].content


@pytest.mark.parametrize("key", ["cmd+z", "ctrl+z"])
def test_multiple_undos_check_the_results_independently(key):
    brain, provider = live(
        [f"press {key}\n", f"press {key}\n", 'done "Undid both."\n',
         'done "unconfirmed: the view did not change"\n', 'done "unconfirmed: the view did not change"\n'],
        early_done_threshold=None,
    )
    result = asyncio.run(brain.run("Undo the last two changes"))
    assert result.status == "unverified"
    assert "requested reversal" in provider.calls[3]["messages"][1].content
    assert provider.calls[3]["images"] == 2


def test_a_report_does_not_wait_again_for_previous_input(monkeypatch):
    brain, _ = live(["press tab\n", "press right\n", 'done "Selected."\n'], early_done_threshold=None)
    brain.cfg.verify_done = True
    waits = []

    async def wait(t, timeout, **kwargs):
        if "client_t" in kwargs:  # exclude the independent latency watcher
            waits.append(t)
        return None

    monkeypatch.setattr(brain.ring, "wait_change_after", wait)
    asyncio.run(brain.run("Select the next item"))
    assert len(waits) == 2
    assert waits[-1] == brain._last_dispatch_t


def test_repeating_an_undo_count_does_not_prove_the_view_was_restored():
    brain, _ = live(["press cmd+z\n", "press cmd+z\n", 'done "Undid both."\n',
                     'done "Undid the last two changes."\n'], early_done_threshold=None)
    result = asyncio.run(brain.run("Undo the last two things"))
    assert result.status == "unverified" and "which changes" in result.summary


def test_a_line_still_visible_after_a_panel_shortcut_is_not_hidden():
    failed = 'done "unconfirmed: the line is still visible"\n'
    brain, provider = live(['press escape\npress /\ndone "Hid the line."\n', failed, failed], early_done_threshold=None)
    result = asyncio.run(brain.run("Hide the line without removing it"))
    assert result.status == "unverified"
    assert provider.calls[1]["images"] == 2
    assert "object itself after the panel closed" in provider.calls[1]["messages"][1].content
