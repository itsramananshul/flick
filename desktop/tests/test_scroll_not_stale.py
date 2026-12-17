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
