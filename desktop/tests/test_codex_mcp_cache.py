"""The Codex MCP server list is kept while Codex and its config are unchanged.

`codex mcp list` took 3.7 s on a Windows PC with 17 servers in its config,
most of the first reply's wait (7 to 8 s against 2.6 to 3.8 s on the Mac)."""

import asyncio
import json
from types import SimpleNamespace

import pytest

from flick.providers import chatgpt
from flick.providers.base import ProviderError


@pytest.fixture
def codex(tmp_path, monkeypatch):
    exe = tmp_path / "codex.exe"
    exe.write_bytes(b"stub")
    home = tmp_path / "codex-home"
    home.mkdir()
    (home / "config.toml").write_text('[mcp_servers.notes]\ncommand = "x"\n', encoding="utf-8")
    monkeypatch.setenv("CODEX_HOME", str(home))
    calls = []

    def run(argv):
        calls.append(argv[1:])
        if argv[1:3] == ["features", "list"]:
            return SimpleNamespace(returncode=0, stdout="".join(f"{f} stable true\n" for f in chatgpt.DISABLE_FEATURES))
        return SimpleNamespace(returncode=0, stdout=json.dumps([{"name": "notes"}]), stderr="")

    def mcp_lists():
        return sum("mcp" in a for a in calls)

    return SimpleNamespace(exe=str(exe), home=home, run=run, mcp_lists=mcp_lists, cache=tmp_path / "flick" / "mcp.json")


def test_the_list_is_asked_once_and_kept(codex):
    first = chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    again = chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    assert first == again and "mcp_servers.notes.enabled=false" in again
    assert codex.mcp_lists() == 1


def test_a_changed_config_asks_codex_again(codex):
    chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    (codex.home / "config.toml").write_text('[mcp_servers.notes]\ncommand = "y"\n# more\n', encoding="utf-8")
    chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    assert codex.mcp_lists() == 2


@pytest.mark.parametrize("kept", ["not json", json.dumps({"key": None, "names": ["notes"]}), "{}"])
def test_an_unreadable_or_foreign_cache_asks_codex(codex, kept):
    codex.cache.parent.mkdir(parents=True)
    codex.cache.write_text(kept, encoding="utf-8")
    chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    assert codex.mcp_lists() == 1


def test_a_cached_name_that_cannot_be_turned_off_is_never_used(codex):
    chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    kept = json.loads(codex.cache.read_text(encoding="utf-8"))
    kept["names"] = ["bad name; rm"]
    codex.cache.write_text(json.dumps(kept), encoding="utf-8")
    argv = chatgpt.launch_argv(codex.exe, codex.run, cache=codex.cache)
    assert codex.mcp_lists() == 2 and "mcp_servers.notes.enabled=false" in argv


def test_without_a_cache_codex_is_asked_every_time(codex):
    chatgpt.launch_argv(codex.exe, codex.run)
    chatgpt.launch_argv(codex.exe, codex.run)
    assert codex.mcp_lists() == 2


def test_a_kept_list_the_app_server_refuses_is_dropped_and_asked_again(tmp_path, monkeypatch):
    p = chatgpt.ChatGPTProvider(codex_bin="/x/codex", workdir=str(tmp_path / "work"))
    cache = tmp_path / "chatgpt-mcp-servers.json"  # beside the work folder, not in it
    cache.write_text("{}", encoding="utf-8")
    old = tmp_path / "work" / "mcp-servers.json"  # where an earlier build kept it
    old.parent.mkdir()
    old.write_text("{}", encoding="utf-8")
    launches = []

    def launch(codex, run=None, cache=None):
        launches.append(cache.exists() if cache else None)
        return ["codex", "app-server", str(len(launches))]

    async def shared(argv, cwd, factory):
        if argv[-1] == "1":
            raise ProviderError("the Codex MCP server 'new' is still on")
        return SimpleNamespace(account={"type": "chatgpt"})

    monkeypatch.setattr(chatgpt, "launch_argv", launch)
    monkeypatch.setattr(chatgpt, "shared_client", shared)
    asyncio.run(p._client())
    assert launches == [True, False]  # the second launch asked Codex, not the cache
    assert not list(old.parent.iterdir())  # the model's work folder holds nothing


def test_a_refusal_without_a_kept_list_is_reported_at_once(tmp_path, monkeypatch):
    p = chatgpt.ChatGPTProvider(codex_bin="/x/codex", workdir=str(tmp_path / "work"))
    monkeypatch.setattr(chatgpt, "launch_argv", lambda codex, run=None, cache=None: ["codex", "app-server"])

    async def shared(argv, cwd, factory):
        raise ProviderError("the Codex MCP server 'x' is still on")

    monkeypatch.setattr(chatgpt, "shared_client", shared)
    with pytest.raises(ProviderError, match="still on"):
        asyncio.run(p._client())
