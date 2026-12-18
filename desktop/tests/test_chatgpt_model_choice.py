"""`chatgpt:` with the model left on default: the plan's fast model and tier
when its own list offers them, and less when Codex refuses (chatgpt.py)."""

import pytest
from test_chatgpt_provider import _ignore_real_codex_install, codex, collect, provider_for  # noqa: F401

from flick.providers.base import ProviderError

LINES = 'press cmd+t\ndone "opened a new Safari tab"\n'


def threads(codex):  # noqa: F811
    starts = [e["in"]["params"] for e in codex.entries() if e.get("in", {}).get("method") == "thread/start"]
    return [(p.get("model"), p.get("serviceTier")) for p in starts]


def test_default_runs_the_fast_model_on_the_fast_tier(codex):  # noqa: F811
    p = provider_for(codex)
    assert collect(p) == LINES
    assert threads(codex) == [("gpt-6.1-terra", "priority")]
    assert (p.model_used, p.tier_used) == ("gpt-6.1-terra", "priority")


def test_a_plan_without_that_model_keeps_its_own_default(codex):  # noqa: F811
    codex.mode("old-model-list")
    p = provider_for(codex)
    assert collect(p) == LINES
    assert threads(codex) == [(None, "priority")]


def test_a_codex_that_lists_no_models_is_asked_for_nothing(codex):  # noqa: F811
    codex.mode("no-model-list")
    assert collect(provider_for(codex)) == LINES
    assert threads(codex) == [(None, None)]


def test_the_users_own_model_stays(codex):  # noqa: F811
    p = provider_for(codex, model="stub-big")
    assert collect(p) == LINES
    assert threads(codex) == [("stub-big", "priority")]
    assert p.model_used == "stub-big"


def test_the_fast_tier_can_be_turned_off(codex):  # noqa: F811
    assert collect(provider_for(codex, fast_tier=False)) == LINES
    assert threads(codex) == [("gpt-6.1-terra", None)]


def test_a_refused_tier_is_dropped_and_the_task_goes_on(codex):  # noqa: F811
    codex.mode("tier-refused")
    p = provider_for(codex)
    assert collect(p) == LINES
    assert threads(codex) == [("gpt-6.1-terra", "priority"), ("gpt-6.1-terra", None)]
    assert p.tier_used == ""


def test_a_refused_model_falls_back_to_the_plans_default(codex):  # noqa: F811
    codex.mode("model-refused")
    p = provider_for(codex)
    assert collect(p) == LINES
    assert threads(codex) == [("gpt-6.1-terra", "priority"), (None, None)]
    assert p.model_used == "stub-big"


def test_the_users_own_refused_model_is_an_error_not_another_model(codex):  # noqa: F811
    codex.mode("model-refused")
    with pytest.raises(ProviderError, match="not supported"):
        collect(provider_for(codex, model="stub-old"))
    assert {model for model, _ in threads(codex)} == {"stub-old"}


def test_what_was_refused_is_remembered_for_the_next_task(codex):  # noqa: F811
    import asyncio

    from flick.providers import chatgpt
    from test_chatgpt_provider import MSGS

    codex.mode("model-refused")

    async def two_tasks():
        for _ in range(2):  # every task has a provider of its own
            assert "".join([c async for c in provider_for(codex).stream(MSGS)]) == LINES
        await chatgpt.close_all()

    asyncio.run(two_tasks())
    assert threads(codex) == [("gpt-6.1-terra", "priority"), (None, None), (None, None)]
