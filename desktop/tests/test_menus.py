"""The commands in an app's menus: what the model gets to see and how one is run (server/menus.py)."""

import asyncio
import json

import pytest

from flick.commands import Command, describe_command, parse_line
from flick.config import Config
from flick.brain.prompt import system_prompt
from flick.safety.gate import SafetyGate
from flick.server.dispatch import WireSink, recoverable
from flick.server.menus import MenuList, Menus
from flick.server.session import Session
from test_protocol_spec import FakeWS, errors


def entry(path, **more):
    return {"path": path.split(" > "), **more}


ANSWER = {
    "query_id": "m",
    "app": "Slides",
    "entries": [
        entry("File > Export…", key="cmd+e"),
        entry("File > Open Recent > Background ideas", data=True),
        entry("Edit > Undo"),
        entry("Format > Slide Background…"),
        entry("Format > Picture > Remove Background", enabled=False),
        entry("Format > Picture > Crop"),
        entry("View > Ruler", checked=True),
        entry("Only one part"),
    ],
}


def names(found):
    return [" > ".join(e["path"]) for e in found]


def test_the_request_brings_up_the_commands_that_fit():
    menus = MenuList("Slides", ANSWER)
    assert len(menus.entries) == 7  # an entry without a menu is none
    found = names(menus.find("remove the background from this picture", "", 12))
    assert found[0] == "Format > Picture > Remove Background"
    assert "Format > Slide Background…" in names(menus.find("make the background black", "", 12))
    assert menus.find("play some music", "", 12) == []


def test_the_users_own_entries_stay_out_unless_the_request_names_them():
    menus = MenuList("Slides", ANSWER)
    own = "File > Open Recent > Background ideas"
    assert own not in names(menus.find("make the background black", "make the background black", 12))
    # The model cannot fish for it either: only the user's words count.
    assert own not in names(menus.find("background ideas", "make the background black", 12))
    assert own in names(menus.find("open background ideas", "open background ideas", 12))
    assert "Background ideas" not in menus.outline()


def test_hint_and_lookup_say_how_to_choose_one():
    async def go():
        async def ask():
            return ANSWER

        m = Menus(ask)
        hint = await m.fitting("Slides", "remove the background from this picture")
        assert 'menu "Format > Picture > Remove Background"  (greyed out)' in hint
        assert await m.fitting("Slides", "play some music") == ""
        assert 'menu "View > Ruler"  (on)' in await m.lookup("Slides", "rulers", "x")
        nothing = await m.lookup("Slides", "sparkles", "x")
        assert "no command" in nothing and "- Format > Picture: " in nothing

    asyncio.run(go())


def test_a_slow_or_silent_app_holds_nothing_up():
    async def go():
        async def never():
            await asyncio.sleep(30)

        async def none():
            return None

        loop = asyncio.get_running_loop()
        start = loop.time()
        slow = Menus(never)
        assert await slow.fitting("Slides", "crop") is None  # not read yet: asked again next turn
        assert loop.time() - start < 1
        assert "no menus that can be read" in await Menus(none).lookup("Slides", "crop", "x")

    asyncio.run(go())


def test_a_list_of_another_app_is_not_used():
    async def go():
        async def ask():
            return ANSWER

        assert await Menus(ask).fitting("Painter", "crop") is None

    asyncio.run(go())


@pytest.mark.parametrize(
    "line, ok", [('menu "File > Export…"', True), ('menu "File"', False), ("menu", False), ('lookup "crop, cut"', True), ('lookup ""', False)]
)
def test_lines(line, ok):
    assert isinstance(parse_line(line), Command) is ok


def verdict(line, confirmations=True):
    gate = SafetyGate(None, live=True, confirmations=confirmations)
    cmd = parse_line(line)
    return gate.closing_target(cmd), gate.floor(cmd), gate.needs_risk_check(cmd)


def test_a_menu_command_is_checked_like_the_button_of_that_name():
    closing, _, risk = verdict('menu "File > Close Window"')
    assert closing is not None and closing.action == "confirm" and risk
    assert verdict('menu "Edit > Delete"')[1]
    assert verdict('menu "Table > Delete > Row"')[1]  # the submenu it is in counts too
    closing, floor, _ = verdict('menu "Format > Slide Background…"')
    assert closing is None and not floor
    assert describe_command(parse_line('menu "Edit > Copy"')) == 'menu "Edit > Copy"'


def test_the_prompt_offers_it_only_with_a_client_that_can():
    assert 'lookup "' not in system_prompt(platform="macos", app_client=True, elements=True)
    for platform in ("macos", "windows"):
        told = system_prompt(platform=platform, app_client=True, elements=True, menus=True)
        assert 'menu "' in told and 'lookup "' in told
    assert 'lookup "' not in system_prompt(guide=True, menus=True)


def test_a_lookup_that_matches_nothing_shows_the_apps_own_names():
    """Live: "remove background" found nothing, and Flick said there was no such tool; it was called Cut Out Subject."""
    async def ask():
        return {"app": "Slides", "entries": [
            {"path": ["Image", "Cut Out Subject"]}, {"path": ["Image", "Replace…"], "enabled": False},
            {"path": ["Window", "Letter to Ana"], "data": True},
            *({"path": ["Text", "Font", f"Face {i}"]} for i in range(40)),
        ]}

    async def go():
        told = await Menus(ask).lookup("Slides", "remove background", "x")
        assert "- Image: Cut Out Subject, Replace… (greyed out)" in told
        assert "Ana" not in told and "Face 29, and 10 more" in told
        one = await Menus(ask).lookup("Slides", "image", "x")
        assert 'menu "Image > Cut Out Subject"' in one and 'menu "Image > Replace…"  (greyed out)' in one

    asyncio.run(go())
    many = MenuList("Big", {"entries": [{"path": [f"Menu {i}", "C" * 80 + str(j)]} for i in range(9) for j in range(20)]})
    assert len(many.names()) < 7000 and "Menu 8: 20 commands" in many.names()


def test_an_entry_that_shares_one_word_does_not_hide_the_right_one():
    """Live: "import media add video" showed only what has "add" in it; the command was Bring In Media."""
    async def ask():
        return {"app": "Cutter", "entries": [{"path": ["File", "Bring In Clips…"]}, {"path": ["Clip", "Add Marker"]}, {"path": ["Clip", "Split"]}]}

    async def go():
        m = Menus(ask)
        told = await m.lookup("Cutter", "import media add video", "x")
        assert told.index('menu "Clip > Add Marker"') < told.index("- File: Bring In Clips…")
        # Once for a request; and not at all when an entry has all the words.
        assert "Bring In" not in await m.lookup("Cutter", "add sparkle footage", "x")
        assert "Bring In" in await m.lookup("Cutter", "add footage", "y")
        assert "Bring In" not in await m.lookup("Cutter", "add marker", "z")

    asyncio.run(go())


def test_a_guessed_shortcut_is_called_one():
    m = Menus(None)
    assert m.no_shortcut("Cutter", ["cmd", "o"]) is None  # nothing known about the app
    m._lists["Cutter"] = MenuList("Cutter", {"entries": [{"path": ["Edit", "Undo"], "key": "cmd+z"}, {"path": ["File", "New"], "key": "cmd+shift+n"}]})
    assert "shortcut cmd+o" in m.no_shortcut("Cutter", ["cmd", "o"])
    for known in (["shift", "cmd", "n"], ["cmd", "v"], ["cmd", "right"], ["b"], []):
        assert m.no_shortcut("Cutter", known) is None
    m._lists["Bare"] = MenuList("Bare", {"entries": [{"path": ["Edit", "Undo"]}]})
    assert m.no_shortcut("Bare", ["cmd", "o"]) is None  # its list has no shortcuts at all


def test_a_path_the_app_does_not_have_is_answered_with_what_it_has():
    m = Menus(None)
    assert m.instead("Slides", "Format > Crop") is None
    m._lists["Slides"] = MenuList("Slides", ANSWER)
    assert 'menu "Format > Picture > Crop"' in m.instead("Slides", "Format > Image > Crop")
    assert "- Format > Picture: " in m.instead("Slides", "Insert > Chart")
    for error in ("menu_not_found", "menu_disabled"):
        assert recoverable(error, "drive")


def test_a_lookup_never_goes_to_the_client():
    """No client knows the line: its answer "bad_command" would end the task."""
    s = Session(Config(), FakeWS())
    res = asyncio.run(WireSink(s).execute(parse_line('lookup "crop"'), None))
    assert res.error is None and s.ws.queue.empty()


def test_the_session_asks_the_client():
    async def go():
        ws = FakeWS()
        s = Session(Config(), ws)
        job = asyncio.create_task(s.menus.lookup("Slides", "crop", "crop it"))
        ask = await ws.queue.get()
        assert ask["type"] == "menus.query" and not errors(ask)
        reply = {"type": "menus.result", "data": {**ANSWER, "query_id": ask["data"]["query_id"]}}
        reply["data"]["entries"] = ANSWER["entries"][:-1]
        assert not errors(reply)
        await s.receive(json.dumps(reply))
        assert "Picture > Crop" in await job

    asyncio.run(go())
