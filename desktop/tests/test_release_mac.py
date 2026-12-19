"""scripts/release-mac.sh and the local-identity signature it uses."""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT.parent / "scripts" / "release-mac.sh"
WINDOWS = ROOT.parent / "scripts" / "release-windows.ps1"
README = ROOT.parent / "README.md"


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
    assert dmg.codesign_args("Developer ID Application: X (T)")[-3:] == [
        "--timestamp",
        "--sign",
        "Developer ID Application: X (T)",
    ]
    assert dmg.codesign_args(None)[-2:] == ["--sign", "-"]


def test_the_release_is_the_mac_zip_and_the_shared_sums():
    text = SCRIPT.read_text(encoding="utf-8")
    assert 'ZIPNAME="Flick-mac-$VER.zip"' in text
    assert "ditto -c -k --keepParent Flick.app" in text
    assert 'SUMS="SHA256SUMS.txt"' in text
    assert "FLICK_LOCAL_SIGN=1" in text
    assert "--draft" not in text
    assert "actions" not in text.lower().replace("no github actions", "")


def test_a_bad_version_is_refused_before_anything_runs():
    for bad in ("", "0.2", "latest"):
        r = subprocess.run(["/bin/sh", str(SCRIPT), bad], capture_output=True, text=True)
        assert r.returncode == 2 and "usage" in r.stderr


def test_the_same_zip_is_also_uploaded_under_a_name_that_never_changes():
    """The front page links to releases/latest/download/<fixed name>."""
    mac = SCRIPT.read_text(encoding="utf-8")
    assert 'FIXEDNAME="Flick-mac.zip"' in mac
    assert 'ln -f "$ZIP" "$FIXED"' in mac
    assert 'gh release upload "$TAG" "$ZIP" "$FIXED" "$WORK/$SUMS"' in mac
    windows = WINDOWS.read_text(encoding="utf-8")
    assert '$FixedName = "Flick-windows.zip"' in windows
    assert "Copy-Item -LiteralPath $Zip -Destination $Fixed -Force" in windows
    assert "release upload $Tag $Zip $Fixed $Sums" in windows
    assert '$Lines += "$Hash  $ZipName"' in windows and '$Lines += "$Hash  $FixedName"' in windows


def test_the_front_page_links_to_the_names_the_scripts_upload():
    page = README.read_text(encoding="utf-8")
    linked = set(re.findall(r"/flick/releases/latest/download/([\w.-]+)", page))
    assert (
        {"Flick-mac.zip", "Flick-windows.zip"}
        <= linked
        <= {"Flick-mac.zip", "Flick-windows.zip", "Flick-android.apk", "Flick-linux.AppImage"}
    )
    assert (
        "user-attachments/assets/c0d1c0a0-4af9-4295-aa18-38690dfd3133\n" in page
    )  # on a line of its own, or GitHub shows no player


def test_the_sums_list_both_names_and_keep_the_other_lines(tmp_path):
    """The script's own write_sums, with a gh that hands out a release's file."""
    body = re.search(r"^write_sums\(\) \{.*?^\}$", SCRIPT.read_text(encoding="utf-8"), re.M | re.S)
    assert body
    old, new = "a" * 64, "b" * 64
    (tmp_path / "published").write_text(
        f"{old}  Flick-mac-0.2.10.zip\n{old} *Flick-mac.zip\n\n"
        f"{old}  Flick-windows-0.2.10.zip\n{old}  Flick-windows.zip\n{old}  Flick-android.apk\n"
    )
    work = tmp_path / "work"
    work.mkdir()
    script = f"""set -eu
REPO=r TAG=v0.2.10 SUMS=SHA256SUMS.txt ZIPNAME=Flick-mac-0.2.10.zip FIXEDNAME=Flick-mac.zip HASH={new}
WORK='{work}'
gh() {{ case "$2" in view) echo SHA256SUMS.txt;; download) cp '{tmp_path}/published' "$WORK/$SUMS";; esac; }}
{body.group(0)}
write_sums
write_sums
"""
    subprocess.run(["/bin/sh", "-c", script], check=True, capture_output=True, text=True)
    assert (work / "SHA256SUMS.txt").read_text().splitlines() == [
        f"{old}  Flick-windows-0.2.10.zip",
        f"{old}  Flick-windows.zip",
        f"{old}  Flick-android.apk",
        f"{new}  Flick-mac-0.2.10.zip",
        f"{new}  Flick-mac.zip",
    ]


def test_a_new_release_is_a_pre_release_and_the_script_never_marks_one_latest():
    """Latest is set by hand, once every platform's files are on the release:
    the front page and the updaters read releases/latest."""
    text = SCRIPT.read_text()
    commands = [line for line in text.splitlines() if not line.lstrip().startswith(("#", "echo"))]
    create = text[text.index("gh release create") :].split("\n\n")[0]
    assert "--prerelease" in create.split('--target "$SHA"')[0]
    assert not [line for line in commands if "--latest" in line or "release edit" in line]
