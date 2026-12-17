import asyncio
import json
from unittest.mock import Mock

import pytest

from flick.link import keeper
from test_link import Node, call_as, phone
from flick.link.wire import LinkError

DEVICE = "0" * 8 + "-" + "1" * 16
BUNDLE = "test.flick.ictrl.uitests.xctrunner"


def configured(tmp_path):
    service = keeper.PhoneKeeper(tmp_path)
    service.path.write_text(json.dumps(dict(udid=DEVICE, bundle=BUNDLE)))
    return service


@pytest.mark.parametrize("running", [True, False])
def test_device_check_and_request_share_one_launch(tmp_path, monkeypatch, running):
    def device(*args):
        assert args[args.index("--device") + 1] == DEVICE
        if "processes" in args:
            processes = [{"executable": "file:///a/iCTRLUITests-Runner"}] if running else []
            result = dict(runningProcesses=processes)
        else:
            assert args[-1] == BUNDLE and "--terminate-existing" not in args
            result = {}
        return json.dumps(dict(info=dict(outcome="success"), result=result)).encode()

    run = Mock(side_effect=device)
    monkeypatch.setattr(keeper.sys, "platform", "darwin")
    monkeypatch.setattr(keeper, "_run", run)
    service = configured(tmp_path)

    async def check():
        assert await asyncio.gather(service.ensure(), service.ensure()) == [True, True]

    asyncio.run(check())
    assert run.call_count == (1 if running else 2)


def test_missing_config_and_unavailable_device_never_launch(tmp_path, monkeypatch):
    run = Mock(return_value=b'{"info":{"outcome":"failed"}}')
    monkeypatch.setattr(keeper.sys, "platform", "darwin")
    monkeypatch.setattr(keeper, "_run", run)
    service = keeper.PhoneKeeper(tmp_path)
    assert not asyncio.run(service.ensure())
    service.path.write_text(json.dumps(dict(udid=DEVICE, bundle="another.app")))
    assert not asyncio.run(service.ensure())
    run.assert_not_called()
    assert not asyncio.run(configured(tmp_path).ensure())
    assert run.call_count == 1


def test_windows_uses_selected_tunnel_and_preserves_running_process(tmp_path, monkeypatch):
    run = Mock(side_effect=[b"0\n", b"Process launched with pid 42\n"])
    monkeypatch.setattr(keeper.sys, "platform", "win32")
    monkeypatch.setattr(keeper, "_run", run)
    assert asyncio.run(configured(tmp_path).ensure())
    assert run.call_args.args[-4:] == ("--tunnel", DEVICE, "--no-kill-existing", BUNDLE)


def test_only_authenticated_iphone_can_request_fixed_operation(tmp_path, monkeypatch):
    async def check():
        mac = await Node(tmp_path, "Mac").start()
        try:
            iphone = await phone(tmp_path, mac, "iPhone", "iphone")
            pixel = await phone(tmp_path, mac)
            client = call_as(iphone, mac.id)
            called = []

            async def ensure():
                called.append(True)
                return True

            monkeypatch.setattr(mac.server.keeper, "ensure", ensure)
            with pytest.raises(LinkError) as error:
                await mac.server.handle("runner/start", {}, {}, "127.0.0.1")
            assert error.value.status == 401
            with pytest.raises(LinkError):
                await call_as(pixel, mac.id).call("runner/start", {})
            with pytest.raises(LinkError):
                await client.call("runner/start", {"bundle": "another.app"})
            assert not called
            assert await client.call("runner/start", {}) == {"ok": True}
            await phone(tmp_path, mac, "Second", "iphone")
            with pytest.raises(LinkError) as error:
                await client.call("runner/start", {})
            assert error.value.status == 409
            assert called == [True]
        finally:
            await mac.close()

    asyncio.run(check())
