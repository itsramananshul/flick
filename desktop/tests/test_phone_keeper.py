import asyncio
import json
import os
import subprocess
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


@pytest.fixture
def xcode(tmp_path, monkeypatch):
    """A Mac with an Xcode of its own; .setup is what the setup check does, .calls what ran."""
    developer = tmp_path / "Xcode.app" / "Contents" / "Developer"
    developer.mkdir(parents=True)
    (developer.parent / "version.plist").write_text("27.2")

    def run(args, **options):
        assert options["env"]["DEVELOPER_DIR"] == os.environ["DEVELOPER_DIR"]
        fake.calls.append(args[1])
        if args[0] == str(developer / "usr/bin/xcodebuild"):
            assert args[1:] == ("-checkFirstLaunchStatus",)
            if isinstance(fake.setup, Exception):
                raise fake.setup
            return Mock(stdout=b"")
        assert args[:2] == ("/usr/bin/xcrun", "devicectl")
        result = dict(runningProcesses=[{"executable": "file:///a/iCTRLUITests-Runner"}])
        return Mock(stdout=json.dumps(dict(info=dict(outcome="success"), result=result)).encode())

    fake = Mock(developer=developer, setup=None, calls=[], now=1000.0)
    monkeypatch.setenv("DEVELOPER_DIR", str(developer))
    monkeypatch.setattr(keeper.sys, "platform", "darwin")
    monkeypatch.setattr(keeper.subprocess, "run", run)
    monkeypatch.setattr(keeper, "time", Mock(monotonic=lambda: fake.now))
    monkeypatch.setattr(keeper, "_setup", (None, 0.0, False))
    return fake


UNFINISHED = subprocess.CalledProcessError(69, "xcodebuild")


@pytest.mark.parametrize("problem", [UNFINISHED, subprocess.TimeoutExpired("xcodebuild", 10), FileNotFoundError()])
def test_no_xcrun_until_xcode_setup_is_finished(tmp_path, xcode, problem):
    service = configured(tmp_path)
    xcode.setup = problem
    for _ in range(5):  # the periodic check, every 30 s
        assert not asyncio.run(service.ensure())
        xcode.now += 30
    assert xcode.calls == ["-checkFirstLaunchStatus"]
    xcode.setup = None
    xcode.now += keeper.SETUP_FRESH_S
    assert asyncio.run(service.ensure())
    assert xcode.calls == ["-checkFirstLaunchStatus"] * 2 + ["devicectl"]


@pytest.mark.parametrize("named", ["Contents/Developer", ""])
def test_finished_setup_is_checked_once_until_xcode_changes(tmp_path, monkeypatch, xcode, named):
    monkeypatch.setenv("DEVELOPER_DIR", str(tmp_path / "Xcode.app" / named))
    service = configured(tmp_path)
    for _ in range(3):
        assert asyncio.run(service.ensure())
        xcode.now += 30
    assert xcode.calls == ["-checkFirstLaunchStatus"] + ["devicectl"] * 3
    (xcode.developer.parent / "version.plist").write_text("27.3 updated")
    xcode.setup = UNFINISHED
    assert not asyncio.run(service.ensure())
    assert xcode.calls[4:] == ["-checkFirstLaunchStatus"]


def test_missing_xcode_runs_nothing(tmp_path, monkeypatch, xcode):
    monkeypatch.setenv("DEVELOPER_DIR", str(tmp_path / "gone" / "Contents" / "Developer"))
    assert not asyncio.run(configured(tmp_path).ensure())
    assert xcode.calls == []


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
    monkeypatch.setattr(keeper, "_xcode_ready", lambda: True)
    monkeypatch.setattr(keeper, "_run", run)
    service = configured(tmp_path)

    async def check():
        assert await asyncio.gather(service.ensure(), service.ensure()) == [True, True]

    asyncio.run(check())
    assert run.call_count == (1 if running else 2)


def test_missing_config_and_unavailable_device_never_launch(tmp_path, monkeypatch):
    run = Mock(return_value=b'{"info":{"outcome":"failed"}}')
    monkeypatch.setattr(keeper.sys, "platform", "darwin")
    monkeypatch.setattr(keeper, "_xcode_ready", lambda: True)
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
