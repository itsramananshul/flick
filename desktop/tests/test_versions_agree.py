"""Every part reports the repository's VERSION: the brain (flick.__version__,
which pyproject.toml reads), the Mac app's Info.plist (bundle.sh stamps it
too) and the Swift fallback the headless client reports."""

from __future__ import annotations

import plistlib
import re
import tomllib
from pathlib import Path

import flick

ROOT = Path(__file__).resolve().parents[1]
VERSION = (ROOT.parent / "VERSION").read_text(encoding="utf-8").strip()


def test_version_is_a_release_version():
    assert re.fullmatch(r"\d+\.\d+\.\d+", VERSION)


def test_the_brain_reports_version():
    assert flick.__version__ == VERSION
    project = tomllib.loads((ROOT / "pyproject.toml").read_text(encoding="utf-8"))
    assert "version" not in project["project"] and "version" in project["project"]["dynamic"]
    assert project["tool"]["setuptools"]["dynamic"]["version"] == {"attr": "flick.__version__"}


def test_the_mac_app_reports_version():
    info = plistlib.loads((ROOT / "app/Resources/Flick-Info.plist").read_bytes())
    assert info["CFBundleShortVersionString"] == VERSION
    swift = (ROOT / "app/Sources/FlickCore/Protocol.swift").read_text(encoding="utf-8")
    assert f'else {{ return "{VERSION}" }}' in swift
