"""Element first: the model gets the screen as a numbered list and acts by id.

The list has each element's state and bounds, the grammar checks a written
name against the id, a scroll may name an element, the prompt puts the list
and the element commands before the pixel commands, and the screenshot goes
along only on the turns that need to see.
"""

import io
from types import SimpleNamespace

import pytest

from flick.brain import loop
from flick.brain.loop import Brain, BrainConfig, lighter
from flick.brain.prompt import (
    ELEMENT_BATCH_LINE,
    ELEMENT_DONE_LINE,
    MAC_MENU_LINE,
    MAC_MENU_LINE_LISTED,
    build_context,
    element_first,
    system_prompt,
)
from flick.commands import Command, Rejected, grid_to_frame, parse_line
from flick.config import ConfigError, load_config
from flick.elements import RICH_CONTROLS, parse_table
from flick.types import Frame

W, H = 400, 300


def el(n, role, x, y, w=40, h=20, **kw):
    return dict(n=n, role=role, x=x, y=y, w=w, h=h, **kw)


def table(*els, name="t1"):
    return parse_table(dict(table=name, frame_seq=1, frame=[W, H], elements=list(els)))


FORM = (
    el(1, "AXTextField", 10, 10, 200, title="Search"),
    el(2, "AXButton", 220, 10, title="Send"),
    el(3, "AXButton", 10, 40, title="Archive", enabled=False),
    el(4, "AXButton", 60, 40, 20, help="Move to Trash"),
    el(5, "AXScrollArea", 0, 70, 400, 200),
    el(6, "AXButton", 300, 10, title="Send copy"),
)


# ------------------------------------------------------------------ the list
def test_lines_show_state_layer_and_bounds():
    t = table(
        el(1, "AXTextField", 10, 10, 200, title="Search", value="cats", focused=True),
        el(2, "AXCheckBox", 10, 40, title="Wi-Fi", value="1"),
        el(3, "AXSwitch", 10, 70, title="Bluetooth", value="0", enabled=False),
        el(4, "AXRadioButton", 10, 100, title="Week", value="1"),
        el(5, "AXRadioButton", 60, 100, title="Day", value="0"),
        el(6, "AXMenuBarItem", 30, 0, 40, 12, title="File", layer="menubar"),
        el(7, "AXDockItem", 100, 280, 20, 20, title="Notes", layer="dock"),
        el(8, "AXButton", 10, 130, title="Start", layer="taskbar"),
        el(9, "AXButton", 10, 160, title="Delete", layer="dialog"),
        el(10, "AXRow", 10, 190, 300, 20, title="report.pdf", selected=True),
    )
    assert t.lines() == [
        '#1 textfield "Search" = "cats" (focused) @110,20 200x20',
        '#2 checkbox "Wi-Fi" (on) @30,50 40x20',
        '#3 switch "Bluetooth" (off) (disabled) @30,80 40x20',
        '#4 radiobutton "Week" (selected) @30,110 40x20',
        '#5 radiobutton "Day" @80,110 40x20',
        '#6 menubaritem "File" (menu bar) @50,6 40x12',
        '#7 dockitem "Notes" (Dock) @110,290 20x20',
        '#8 button "Start" (taskbar) @30,140 40x20',
        '#9 button "Delete" (in open dialog) @30,170 40x20',
        '#10 row "report.pdf" (selected) @160,200 300x20',
    ]
    # On the 0-1000 grid the centre and the size are both on the grid.
    assert t.lines("norm1000")[0] == '#1 textfield "Search" = "cats" (focused) @275,67 500x67'


def test_the_other_clients_role_words_read_the_same():
    # Windows and Linux name roles in plain words and may send on or off.
    t = table(
        el(1, "checkbox", 10, 10, title="Wi-Fi", value="on"),
        el(2, "radio", 10, 40, title="Day", value="on"),
        el(3, "tab", 10, 70, title="Home", selected=True),
        el(4, "button", 10, 100, title="Start", layer="taskbar"),
        el(5, "field", 10, 130, 200, title="Search", value="cats", focused=True),
        *[el(i, "button", 10 * i, 200, 10, 10, title=f"Key {i}") for i in range(6, 10)],
    )
    assert t.lines()[:5] == [
        '#1 checkbox "Wi-Fi" (on) @30,20 40x20',
        '#2 radio "Day" (selected) @30,50 40x20',
        '#3 tab "Home" (selected) @30,80 40x20',
        '#4 button "Start" (taskbar) @30,110 40x20',
        '#5 field "Search" = "cats" (focused) @110,140 200x20',
    ]
    assert t.controls() == 8 and t.rich  # every control but the taskbar's


def test_states_are_kept_only_when_true():
    t = table(
        el(1, "AXButton", 0, 0, title="A", focused=False, selected="yes"),
        el(2, "AXTab", 50, 0, title="B", selected=True),
    )
    assert "focused" not in t.get(1) and "selected" not in t.get(1)
    assert t.get(2)["selected"] is True


def test_a_table_is_rich_when_it_names_enough_controls_of_the_app():
    chrome = [el(i, "AXDockItem", 10 * i, 280, 10, 10, title=f"App {i}", layer="dock") for i in range(1, 30)]
    assert not table(*chrome).rich  # the Dock alone says nothing about the app in front
    unnamed = [el(i, "AXButton", 10 * i, 10, 10, 10) for i in range(1, 30)]
    assert not table(*unnamed).rich  # a canvas app's nameless buttons
    named = [el(i, "AXButton", 10 * i, 10, 10, 10, title=f"Key {i}") for i in range(1, RICH_CONTROLS + 1)]
    assert table(*named).rich and table(*named).controls() == RICH_CONTROLS
    assert not table(*named[:-1], dict(named[-1], enabled=False)).rich


# --------------------------------------------------------------- the grammar
def cmd(line, t=None, **kw):
    return parse_line(line, width=W, height=H, elements=table(*FORM) if t is None else t, **kw)


@pytest.mark.parametrize(
    "line",
    [
        'press #2 "Send"',
        "press #2 'Send'",
        'press #2 "send"',
        'click #2 "Send"',
        'tap #2 "Send"',
        "tap #2",
        'select #2 "Send"',
        "Select #2",
        'press #2 (button "Send")',
    ],
)
def test_a_press_may_carry_the_name_it_read(line):
    p = cmd(line)
    assert isinstance(p, Command) and p.verb == "el_press" and p.args["el"] == 2 and p.raw == "press #2"


def test_an_empty_name_is_the_unnamed_element_itself():
    # A live run: the table listed the 2048 site's close button with no name,
    # the model wrote `press #13 ""`, and the line was refused as an option.
    unnamed = table(el(1, "AXButton", 0, 0, title="Send"), el(13, "AXButton", 50, 0))
    for line in ('press #13 ""', "press #13 ''", 'select #13 ""', 'click #13 ""'):
        p = cmd(line, unnamed)
        assert isinstance(p, Command) and p.verb == "el_press" and p.args["el"] == 13 and p.raw == "press #13"
    assert isinstance(cmd('rightclick #13 ""', unnamed), Rejected)  # a right click still needs coordinates


def test_a_slipped_id_is_corrected_by_its_name_or_refused():
    # The name is exact and one element has it: that element is the one meant.
    p = cmd('press #3 "Send"')
    assert isinstance(p, Command) and p.args["el"] == 2 and p.raw == "press #2" and p.source == 'press #3 "Send"'
    assert cmd('press #9 "Send"').args["el"] == 2  # an id that is not in the list at all
    assert cmd('press #2 "Move to Trash"').args["el"] == 4  # named by its help text
    # No element has the name: nothing is pressed, and the reason says what #2 is.
    p = cmd('press #2 "Delete"')
    assert isinstance(p, Rejected) and p.reason.startswith('wrong_element: #2 is button "Send", not "Delete"')
    assert cmd('press #9 "Delete"').reason == "no element #9 in the table"
    # Two elements share the name: the id decides, and a wrong id is refused.
    twins = table(
        el(1, "AXButton", 0, 0, title="Open"),
        el(2, "AXButton", 50, 0, title="Open"),
        el(3, "AXButton", 100, 0, title="Close"),
    )
    assert cmd('press #2 "Open"', twins).args["el"] == 2
    assert isinstance(cmd('press #3 "Open"', twins), Rejected)
    # A disabled element is never the correction.
    assert isinstance(cmd('press #2 "Archive"'), Rejected)
    assert cmd('press #3 "Archive"').reason == "element #3 is disabled"


def test_select_and_tap_without_an_id_are_not_element_lines():
    assert cmd("select the file") is None and cmd("Select all of it") is None  # prose
    p = cmd("tap 10 20")
    assert isinstance(p, Command) and p.verb == "click" and (p.args["x"], p.args["y"]) == (10, 20)
    assert isinstance(cmd('rightclick #2 "Send"'), Rejected)
    assert isinstance(cmd('press #2 "Send" twice'), Rejected)


@pytest.mark.parametrize(
    ("line", "dx", "dy"),
    [
        ("scroll #5 down", 0, 600),
        ("scroll #5 up", 0, -600),
        ("scroll #5 left", -600, 0),
        ("scroll #5 right 120", 120, 0),
        ("scroll #5 0 900", 0, 900),
        ("scroll #5, -40, 0", -40, 0),
    ],
)
def test_scroll_at_an_element_is_a_scroll_at_its_centre(line, dx, dy):
    p = cmd(line)
    assert isinstance(p, Command) and p.verb == "scroll"
    assert p.args == dict(x=200, y=170, dx=dx, dy=dy, el_at=5) and p.raw == f"scroll 200 170 {dx} {dy}"
    # The centre is in frame pixels already: a model on the 0-1000 grid does not rescale it.
    assert grid_to_frame(p, W, H).args["x"] == 200


@pytest.mark.parametrize(
    "line",
    ["scroll #5", "scroll #5 sideways", "scroll #5 down 0", "scroll #5 1 2 3", "scroll #9 down", "scroll #5 0 20000"],
)
def test_bad_element_scrolls_are_refused(line):
    assert isinstance(cmd(line), Rejected)


def test_element_lines_without_a_table_fall_back_to_coordinates():
    for line in ('press #2 "Send"', "select #2", "scroll #5 down"):
        p = parse_line(line, width=W, height=H)
        assert isinstance(p, Rejected) and "no element table" in p.reason


# ---------------------------------------------------------------- the prompt
@pytest.mark.parametrize("platform", ["macos", "windows", "linux"])
@pytest.mark.parametrize("space", ["pixels", "norm1000"])
def test_with_a_table_the_prompt_is_element_first(platform, space):
    plain = system_prompt(space, platform=platform)
    prompt = system_prompt(space, elements=True, platform=platform)
    assert "press #N" not in plain and ELEMENT_BATCH_LINE not in plain
    # The list and the element commands come before the pixel commands.
    assert prompt.index('press #N "name"') < prompt.index("click X Y")
    parts = ('type #N "text"', "focus #N", 'select #N "name"', "scroll #N DX DY", ELEMENT_BATCH_LINE, ELEMENT_DONE_LINE)
    for part in parts:
        assert part in prompt
    assert "at most 6), then stop" not in prompt
    assert ("0-1000 grid" in prompt) == (space == "norm1000")
    # A step that ran is never done again (a live run swiped a carousel five times for "twice").
    assert "Never repeat a step that ran" in prompt and "Never repeat a step that ran" not in plain
    # A listed Next button is pressed by id; a pixel swipe only without one, repeated at the same spot.
    assert "A listed control beats a gesture" in prompt
    assert "repeat the line at the same spot" in prompt and "is refused (stale_target)" not in prompt


def test_element_first_fails_loudly_when_the_prompt_changes_under_it():
    with pytest.raises(ValueError):
        element_first("a prompt without the lines it replaces")


def test_menu_bar_titles_are_pressed_by_id_when_listed():
    assert MAC_MENU_LINE in system_prompt(elements=True, platform="macos")
    listed = system_prompt(elements=True, platform="macos", menu_bar=True)
    assert MAC_MENU_LINE not in listed and MAC_MENU_LINE_LISTED in listed


def context(**kw):
    frame = Frame(jpeg=b"", width=W, height=H, t=0.0)
    base = dict(task="x", frame=frame, turn=1, max_turns=10, held="", confirmed=[], feedback=[])
    return build_context(**{**base, **kw})


def test_context_says_when_no_picture_is_attached():
    lines = table(*FORM).lines()
    seen = context(elements=lines)
    blind = context(elements=lines, picture=False)
    assert f"Screenshot: {W}x{H} px" in seen and "No screenshot" not in seen
    assert f"Screen: {W}x{H} px" in blind and f"inspect 0 0 {W} {H}" in blind
    assert '#2 button "Send" @240,20 40x20' in blind


# ---------------------------------------------------------- the picture policy
def brain(task="open the settings", **kw):
    state = dict(cfg=BrainConfig(), _want_picture=False, _pixels_used=False, extra_images=[], task=task, transcript=[])
    return SimpleNamespace(**{**state, **kw})


def rich():
    return table(*[el(i, "AXButton", 10 * i, 10, 10, 10, title=f"Key {i}") for i in range(1, 12)])


def test_a_rich_list_goes_without_the_picture():
    assert Brain._picture(brain(), rich()) is False


def test_the_picture_goes_along_when_the_turn_needs_to_see():
    thin = table(el(1, "AXButton", 0, 0, title="Only"))
    assert Brain._picture(brain(), None) and Brain._picture(brain(), thin)  # no list, or a canvas app
    assert Brain._picture(brain(_want_picture=True), rich())  # a line failed, or the model asked to look
    assert Brain._picture(brain(_pixels_used=True), rich())  # the model works by pixels here
    assert Brain._picture(brain(extra_images=[b"zoom"]), rich())
    assert Brain._picture(brain(cfg=BrainConfig(guide=True)), rich())
    assert Brain._picture(brain(cfg=BrainConfig(picture="always")), rich())
    for task in ("make it blue", "flip the board", "rotate the 3D view", "play 2048 for 30 moves", "swipe the carousel", "what colour is the logo", "open a YouTube video"):
        assert Brain._picture(brain(task), rich()), task
    for task in ("open calculator and compute 8+7", "search for cats", "lower the volume", "close Safari"):
        assert not Brain._picture(brain(task), rich()), task
    # What the user said last counts like the task.
    assert Brain._picture(brain(transcript=["now play the game"]), rich())


def test_the_picture_setting_is_checked(monkeypatch, tmp_path):
    empty = tmp_path / "flick.toml"
    empty.write_text("")
    assert load_config(empty).picture == "auto"
    monkeypatch.setenv("FLICK_PICTURE", "always")
    assert load_config(empty).picture == "always"
    monkeypatch.setenv("FLICK_PICTURE", "never")
    with pytest.raises(ConfigError):
        load_config(empty)


def test_lighter_keeps_the_pixel_size_and_never_grows():
    from PIL import Image

    noise = Image.effect_noise((640, 400), 80).convert("RGB")
    out = io.BytesIO()
    noise.save(out, "JPEG", quality=95)
    big = Frame(jpeg=out.getvalue(), width=640, height=400, t=0.0)
    assert len(big.jpeg) >= loop.LIGHT_JPEG_MIN_BYTES
    light = lighter(big)
    assert len(light.jpeg) < len(big.jpeg) and (light.width, light.height) == (640, 400)
    with Image.open(io.BytesIO(light.jpeg)) as image:
        assert image.size == (640, 400)  # coordinates written on it still hold
    small = Frame(jpeg=b"tiny", width=10, height=10, t=0.0)
    assert lighter(small) is small
    broken = Frame(jpeg=b"x" * loop.LIGHT_JPEG_MIN_BYTES, width=10, height=10, t=0.0)
    assert lighter(broken) is broken
