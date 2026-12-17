"""Speech post-correction (audio/correct.py) and the local heard.log (audio/heard.py)."""

import asyncio
import json
import os

import pytest

from flick.audio import correct, heard
from test_hands_free_listening import make_session, settle, utterance


@pytest.mark.parametrize(
    "said, meant",
    [
        ("open sofari", "open Safari"),
        ("bro open safari", "bro open safari"),
        ("open you tube", "open YouTube"),
        ("open calculater and type 8 plus 7", "open Calculator and type 8 plus 7"),
        ("search for 23 wallets in sofari", "search for 23 wallets in Safari"),
        ("open safari dude", "open safari dude"),
        ("close sofari", "close Safari"),
        ("open spotfy", "open Spotify"),
        ("open the calendar app", "open the calendar app"),
        ("open goggle chrome", "open Google Chrome"),
    ],
)
def test_a_misheard_name_becomes_the_name_meant(said, meant):
    assert correct.correct(said) == meant


@pytest.mark.parametrize(
    "said", ["open Rain Notes", "hi how are you", "click on the button", "Turn on the lights", "Open new view."]
)
def test_anything_not_clearly_a_known_name_stays_as_heard(said):
    assert correct.correct(said) == said


def test_names_the_client_reports_count_too():
    assert correct.correct("open figmma desktop", extra=["Figma Desktop"]) == "open Figma Desktop"


def test_heard_log_is_private_and_kept_short(tmp_path, monkeypatch):
    p = tmp_path / "logs" / "heard.log"
    monkeypatch.setattr(heard, "path", lambda d: p)
    monkeypatch.setattr(heard, "MAX_BYTES", 2000)
    for i in range(100):
        heard.write(tmp_path, heard=f"open safari {i}", request="open Safari")
    if os.name != "nt":  # Windows has no POSIX modes; the profile's ACL keeps it private
        assert oct(os.stat(p).st_mode & 0o777) == "0o600"
    lines = p.read_text().splitlines()
    assert 0 < len(lines) < 100 and json.loads(lines[-1])["heard"] == "open safari 99"


def test_speech_is_corrected_and_logged(monkeypatch, tmp_path):
    p = tmp_path / "heard.log"
    monkeypatch.setattr(heard, "path", lambda d: p)

    async def run():
        session, events = make_session(monkeypatch, ["open sofari dude"])
        started = []

        async def start(text, **kw):
            started.append(text)

        session.start = start
        try:
            await utterance(session)
            await settle(session)
            assert started == ["open Safari dude"]
        finally:
            await session.close()

    asyncio.run(asyncio.wait_for(run(), 3))
    record = json.loads(p.read_text().splitlines()[-1])
    assert record["heard"] == "open sofari dude" and record["request"] == "open Safari dude"
    assert record["hands_free"] is True and "stt_ms" in record
