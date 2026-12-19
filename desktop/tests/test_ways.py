"""Ways that worked are kept by name and used the next time (ways.py)."""

import json
import stat
import sys
from types import SimpleNamespace

from flick.brain.loop import RunResult
from flick.commands import Command, parse_line
from flick.config import Config
from flick.server.dispatch import SessionBrain
from flick.server.menus import MenuList, Menus
from flick.server.session import Session
from flick.ways import CLICK, Ways, hint, steps, telling


def line(text):
    return parse_line(text, width=1000, height=800)


def on(verb, role, name, **args):
    return Command(verb, {"element": {"role": role, "title": name}, **args}, raw="x")


CUT = [line("click 400 300"), line('menu "Image > Cut Out Subject"')]


def test_the_request_is_kept_without_its_content():
    assert telling("remove the background from this picture") == ["remove", "background", "picture"]
    assert telling('change the title to "Letter to my doctor"') == ["change", "title"]
    assert telling("send the budget to Ana Lopez in 2026") == ["send", "budget"]
    assert telling("make the title Garden plan", "garden PLAN") == ["title"]


def test_steps_are_names_and_never_content():
    assert steps(CUT) == [CLICK, 'menu "Image > Cut Out Subject"']
    did = [on("el_press", "AXButton", "Insert"), on("el_type", "AXTextField", "File path", text="~/secret.png"), line("press return")]
    assert steps(did) == ['press "Insert"', 'type into "File path"', "press return"]
    # What the user wrote or selected is nobody's control name; single letters are typing.
    assert "Ana" not in str(steps([on("el_press", "AXRow", "Letter to Ana"), line('menu "Edit > Copy"')]))
    assert steps([line("press a"), line("press cmd+b")]) == ["press cmd+b"]
    # Only pixels or plain typing: nothing to go by next time.
    assert steps([line("click 1 2"), line('type "Ana"'), line("click 3 4")]) == []


def test_a_wrong_way_that_was_undone_is_not_kept():
    assert steps([line('menu "Image > Flip"'), line("press cmd+z"), *CUT]) == [CLICK, 'menu "Image > Cut Out Subject"']


def assert_private(path):
    if sys.platform != "win32":
        assert stat.S_IMODE(path.stat().st_mode) == 0o600
        return

    # Windows stat reports the read-only attribute, not who has access.
    # Inspect the final file after the atomic rename, including inherited grants.
    import win32security as security

    flags = security.OWNER_SECURITY_INFORMATION | security.DACL_SECURITY_INFORMATION
    descriptor = security.GetFileSecurity(str(path), flags)
    owner = security.ConvertSidToStringSid(descriptor.GetSecurityDescriptorOwner())
    allowed = {owner, "S-1-3-4", "S-1-5-18", "S-1-5-32-544"}  # owner rights, SYSTEM, administrators
    acl = descriptor.GetSecurityDescriptorDacl()
    assert acl is not None
    for i in range(acl.GetAceCount()):
        header, mask, sid = acl.GetAce(i)
        if header[0] == security.ACCESS_ALLOWED_ACE_TYPE and mask & 0x90000001:  # generic read/all or read data
            assert security.ConvertSidToStringSid(sid) in allowed


def test_kept_found_replaced_and_dropped(tmp_path):
    w = Ways.in_data_dir(tmp_path / "private")
    ask = "remove the background from this picture"
    assert w.find("Slides", ask) == []
    assert w.keep("Slides", "3.1", ask, steps(CUT))
    assert_private(w.path)
    (known,) = w.find("slides.app", "please remove this picture's background")
    assert known["version"] == "3.1" and 'menu "Image > Cut Out Subject"' in hint("Slides", [known])
    assert w.find("Slides", "make the background black") == [] and w.find("Other", ask) == []
    w.keep("Slides", "4", ask, ["press cmd+k"])
    assert_private(w.path)
    assert [k["steps"] for k in w.find("Slides", ask)] == [["press cmd+k"]]
    w.drop("Slides", w.find("Slides", ask))
    assert w.find("Slides", ask) == [] and not w.path.exists()
    w.path.write_text("{broken")
    assert w.find("Slides", ask) == []
    for i in range(60):
        w.keep("Slides", "", "open panel " + "abcdefghijklmnopqrstuvwxyz"[i % 26] * (3 + i // 26), ["press cmd+k"])
    assert len(json.loads(w.path.read_text())["apps"]["Slides"]) == 40


def brain(tmp_path, ran, browser=False, entries=()):
    b = SessionBrain.__new__(SessionBrain)
    b.executor = SimpleNamespace(s=SimpleNamespace(state={"front_is_browser": browser}))
    b.ways, b.task, b.said = Ways.in_data_dir(tmp_path), "remove the background from this picture", []
    b._ran, b._ways_shown, b.no_effect, b.menus = ran, {}, [], Menus(None)
    b.menus._lists["Slides"] = MenuList("Slides", {"version": "7", "entries": list(entries)})
    return b


def test_only_a_confirmed_result_in_one_app_is_learned(tmp_path):
    ran = [("Slides", c) for c in CUT]
    ask = "remove the background from this picture"
    done = RunResult("done", "Removed the background.")
    for b, result in (
        (brain(tmp_path, ran, browser=True), done),
        (brain(tmp_path, [*ran, ("Mail", line("press cmd+n"))]), done),
        (brain(tmp_path, ran), RunResult("done", "I couldn't remove it.")),
        (brain(tmp_path, ran), RunResult("stopped")),
        (brain(tmp_path, ran, entries=[{"path": ["Image", "Cut Out Subject"], "data": True}]), done),
    ):
        b.learn(result)
        assert b.ways.find("Slides", ask) == []
    idle = on("el_press", "AXButton", "Home")
    b = brain(tmp_path, [("Finder", line('open "Slides"')), ("Slides", idle), *ran])
    b.no_effect = [idle]
    b.learn(done)
    known = b.ways.find("Slides", ask)
    assert known[0]["version"] == "7" and known[0]["steps"] == [CLICK, 'menu "Image > Cut Out Subject"']
    # It was told that way and it failed: gone. Stopped by the user: stays.
    for status, left in (("stopped", known), ("unverified", [])):
        b = brain(tmp_path, [])
        b._ways_shown = {"Slides": known}
        b.learn(RunResult(status))
        assert b.ways.find("Slides", ask) == left


def test_nothing_is_kept_unless_the_app_says_memory_is_on(tmp_path):
    cfg = Config()
    cfg.data_dir = str(tmp_path)
    s = Session(cfg)
    s.mode = "drive"
    assert not s.remembers_ways()
    s.memory_on = True
    assert s.remembers_ways()
    s.mode = "dry-run"
    assert not s.remembers_ways()
