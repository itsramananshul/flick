"""scripts/release-mac.sh and the local-identity signature it uses."""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT.parent / "scripts" / "release-mac.sh"


@pytest.fixture
def dmg():
    sys.path.insert(0, str(ROOT / "scripts"))
    try:
        import dmg_brain

        yield dmg_brain
    finally:
        sys.path.remove(str(ROOT / "scripts"))


def test_the_local_identity_signs_without_a_timestamp_from_its_own_keychain(dmg, tmp_path):
    kc = tmp_path / "flick-signing.keychain-db"
    args = dmg.codesign_args("ABC123", keychain=kc)
    assert args[-5:] == ["--timestamp=none", "--keychain", str(kc), "--sign", "ABC123"]
    assert "--timestamp" not in args
    # Developer ID and ad-hoc stay as they were.
    assert dmg.codesign_args("Developer ID Application: X (T)")[-3:] == ["--timestamp", "--sign", "Developer ID Application: X (T)"]
    assert dmg.codesign_args(None)[-2:] == ["--sign", "-"]


def test_the_release_is_the_mac_zip_and_the_shared_sums():
    text = SCRIPT.read_text(encoding="utf-8")
    assert 'ZIPNAME="Flick-mac-$VER.zip"' in text
    assert "ditto -c -k --keepParent Flick.app" in text
    assert 'SUMS="SHA256SUMS.txt"' in text
    assert "FLICK_LOCAL_SIGN=1" in text
    assert "--draft" not in text and "--prerelease" not in text
    assert "actions" not in text.lower().replace("no github actions", "")


def test_a_bad_version_is_refused_before_anything_runs():
    for bad in ("", "0.2", "latest"):
        r = subprocess.run(["/bin/sh", str(SCRIPT), bad], capture_output=True, text=True)
        assert r.returncode == 2 and "usage" in r.stderr
