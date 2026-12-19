"""The model picker's source: one parser per source, errors, cache, no key kept."""

import json

import httpx
import pytest

from flick import model_list as ml
from flick.config import Config


def cfg(tmp_path, **kw):
    c = Config()
    c.data_dir = str(tmp_path)
    return c


def mock(handler):
    return httpx.MockTransport(handler)


def test_chatgpt_rows_keep_default_and_images():
    rows = [{"id": "a", "isDefault": True, "inputModalities": ["text", "image"]},
            {"id": "b", "inputModalities": ["text"]}, {"model": "c"}, "junk"]
    got = ml.parse_chatgpt(rows)
    assert [(e.id, e.default, e.images) for e in got] == [("a", True, True), ("b", False, False), ("c", False, None)]


def test_opencode_lines_skip_noise():
    got = ml.parse_lines("\x1b[0mlitellm/x/y\n\nsome warning text\nanthropic/claude-x\nlitellm/x/y\n")
    assert [e.id for e in got] == ["litellm/x/y", "anthropic/claude-x"]


def test_cursor_lines():
    got = ml.parse_cursor("Available models\n\nauto - Auto\ngpt-x - GPT X (current, default)\nsonnet-y - Sonnet Y\n")
    assert [(e.id, e.name, e.default) for e in got] == [
        ("auto", "Auto", False), ("gpt-x", "GPT X", True), ("sonnet-y", "Sonnet Y", False)]


def test_pi_table_reads_images_column():
    text = "provider   model      context  images\nanthropic  sonnet-x   200K     yes\nopenai     mini-y     128K     no\n"
    got = ml.parse_pi(text)
    assert [(e.id, e.images) for e in got] == [("anthropic/sonnet-x", True), ("openai/mini-y", False)]
    assert ml.parse_pi("nothing useful here") == []


def test_openai_style_and_gemini_and_ollama():
    assert [e.id for e in ml.parse_openai_style({"data": [{"id": "m1"}, {"id": "m2", "display_name": "Two"}, {}]})] == ["m1", "m2"]
    g = ml.parse_gemini({"models": [{"name": "models/g1", "displayName": "G1", "supportedGenerationMethods": ["generateContent"]},
                                    {"name": "models/emb", "supportedGenerationMethods": ["embedContent"]}]})
    assert [(e.id, e.name) for e in g] == [("g1", "G1")]
    assert [e.id for e in ml.parse_ollama({"models": [{"name": "qwen2.5vl:7b"}]})] == ["qwen2.5vl:7b"]
    assert ml.parse_openai_style({"nope": 1}) == []


def test_catalog_vision_becomes_images():
    from flick.catalog import Model

    got = ml.from_catalog([Model("a/b", "AB", True, True), Model("c/d", "CD", False, True)])
    assert [(e.id, e.images) for e in got] == [("a/b", True), ("c/d", False)]


def test_short_names_are_one_table(tmp_path):
    got = ml.load("claude-code", cfg(tmp_path))
    assert [e.id for e in got.models] == ["sonnet", "opus", "haiku"]


def test_a_cli_without_a_list_says_so(tmp_path):
    with pytest.raises(ml.ModelListError, match="Qwen Code does not list its models"):
        ml.load("qwen-code", cfg(tmp_path))


def test_key_list_sends_key_only_to_the_vendor_and_never_keeps_it(tmp_path, monkeypatch):
    monkeypatch.setenv("OPENAI_API_KEY", "sk-secret-123")
    seen = []

    def handler(req):
        seen.append((str(req.url), req.headers.get("authorization")))
        return httpx.Response(200, json={"data": [{"id": "m1"}]})

    c = cfg(tmp_path)
    got = ml.load("openai", c, transport=mock(handler))
    assert [e.id for e in got.models] == ["m1"] and got.source == "network"
    assert seen == [("https://api.openai.com/v1/models", "Bearer sk-secret-123")]
    assert "sk-secret" not in (ml.cache_path(c, "openai").read_text() + json.dumps(got.to_json()))


def test_no_key_is_an_error_not_an_empty_list(tmp_path, monkeypatch):
    for name in ("OPENAI_API_KEY",):
        monkeypatch.delenv(name, raising=False)
    with pytest.raises(ml.ModelListError, match="no openai key"):
        ml.load("openai", cfg(tmp_path))


@pytest.mark.parametrize("resp,match", [
    (httpx.Response(401), "refused the key"),
    (httpx.Response(500), "HTTP 500"),
    (httpx.Response(200, text="<html>"), "did not answer"),
    (httpx.Response(200, json={"data": []}), "no models"),
])
def test_failed_or_empty_answer_is_an_error(tmp_path, monkeypatch, resp, match):
    monkeypatch.setenv("DEEPSEEK_API_KEY", "k")
    with pytest.raises(ml.ModelListError, match=match):
        ml.load("deepseek", cfg(tmp_path), transport=mock(lambda r: resp))


def test_cache_then_stale_copy_when_network_fails(tmp_path, monkeypatch):
    monkeypatch.setenv("ANTHROPIC_API_KEY", "k")
    c = cfg(tmp_path)
    ok = mock(lambda r: httpx.Response(200, json={"data": [{"id": "claude-x", "display_name": "X"}]}))
    ml.load("anthropic", c, now=lambda: 1000.0, transport=ok)
    boom = mock(lambda r: (_ for _ in ()).throw(AssertionError("asked again")))
    assert ml.load("anthropic", c, now=lambda: 2000.0, transport=boom).source == "cache"
    down = mock(lambda r: httpx.Response(503))
    stale = ml.load("anthropic", c, now=lambda: 1000.0 + ml.TTL_S + 5, transport=down)
    assert [e.id for e in stale.models] == ["claude-x"] and stale.source.startswith("stale cache")


def test_ollama_uses_its_own_tags(tmp_path):
    seen = []

    def handler(req):
        seen.append(str(req.url))
        return httpx.Response(200, json={"models": [{"name": "llava:7b"}]})

    assert ml.load("ollama", cfg(tmp_path), transport=mock(handler)).models[0].id == "llava:7b"
    assert seen == ["http://localhost:11434/api/tags"]


def test_cli_missing_and_failing(tmp_path, monkeypatch):
    monkeypatch.setattr(ml.accounts, "launcher", lambda v, *a, **k: None)
    with pytest.raises(ml.ModelListError, match="not installed"):
        ml.load("opencode", cfg(tmp_path))
    monkeypatch.setattr(ml.accounts, "launcher", lambda v, *a, **k: ["/bin/echo"])
    monkeypatch.setattr(ml.accounts, "run_status", lambda *a, **k: (1, "boom"))
    with pytest.raises(ml.ModelListError, match="could not list"):
        ml.load("opencode", cfg(tmp_path))
    monkeypatch.setattr(ml.accounts, "run_status", lambda *a, **k: None)
    with pytest.raises(ml.ModelListError, match="in time"):
        ml.load("opencode", cfg(tmp_path))
    monkeypatch.setattr(ml.accounts, "run_status", lambda *a, **k: (0, "only a warning line\n"))
    with pytest.raises(ml.ModelListError, match="no models"):
        ml.load("opencode", cfg(tmp_path))


def test_cli_json_error_shape(tmp_path, capsys, monkeypatch):
    from flick import cli

    monkeypatch.setattr(ml.accounts, "launcher", lambda v, *a, **k: None)
    monkeypatch.setenv("FLICK_DATA_DIR", str(tmp_path))
    code = cli.main(["models", "--provider", "pi", "--json"])
    out = json.loads(capsys.readouterr().out)
    assert code == 1 and "not installed" in out["error"]
