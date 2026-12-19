"""A scroll is not refused as stale when the page moved under its point.

Windows, Chrome, "scroll down and keep scrolling" on a long article: the
screenshot a turn saw was often taken while the last scroll was still gliding,
so by the time the next `scroll` line was sent the pixels under its point had
changed and it was refused as stale_target, costing a whole turn (six of
fifteen turns in one run). A scroll acts on whatever scrolls under the point,
so only a changed screen size or display makes it stale.
"""

from io import BytesIO

from PIL import Image

from flick.commands import parse_line
from flick.server.dispatch import stale
from flick.types import Frame


def jpeg(color: str, size=(400, 300)) -> bytes:
    buf = BytesIO()
    Image.new("RGB", size, color).save(buf, "JPEG")
    return buf.getvalue()


def test_a_scroll_is_not_stale_when_the_page_moved_under_it():
    old = Frame(jpeg("white"), 400, 300, 8.36, seq=5)
    new = Frame(jpeg("black"), 400, 300, 12.5, seq=9)
    now = 13.68  # dispatched 5.3 s after the turn's frame
    assert stale(parse_line("click 250 120"), old, new, now)
    assert stale(parse_line("drag 250 120 300 120"), old, new, now)
    assert not stale(parse_line("scroll 250 120 0 825"), old, new, now)


def test_a_scroll_is_stale_when_the_screen_size_changed():
    old = Frame(jpeg("white"), 400, 300, 8.36, seq=5)
    new = Frame(jpeg("white", (500, 300)), 500, 300, 12.5, seq=9)
    assert stale(parse_line("scroll 250 120 0 825"), old, new, 13.68)


def test_new_panel_invalidates_keys_and_pointer_but_not_releases_or_listed_fields():
    from flick.server.dispatch import changed_surface

    before = Frame(b"before", 800, 720, 1, seq=1)
    panel = Frame(b"after", 1133, 891, 1.1, seq=2)
    same = Frame(b"other", 800, 720, 1.1, seq=3)
    for line in ('type "Garden"', "press space", "press return", "click 20 20", "drag 50 80 20 20"):
        assert changed_surface(parse_line(line), before, panel)
        assert not changed_surface(parse_line(line), before, same)
    for line in ("release mouse", "done", "inspect 10 10 60 60"):
        assert not changed_surface(parse_line(line), before, panel)
    field = {1: {"n": 1, "role": "AXTextField", "title": "Title"}}
    assert not changed_surface(parse_line('type #1 "Garden"', elements=field), before, panel)
