"""Check the latest published release and replace only a verified AppImage."""
import hashlib
import json
import os
import re
import tempfile
import urllib.request
from pathlib import Path

RELEASE = "https://api.github.com/repos/itsramananshul/flick/releases?per_page=100"
MAX_IMAGE = 512 << 20


def version_tuple(tag):
    if not re.fullmatch(r"v?[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Unexpected release version")
    return tuple(map(int, tag.lstrip("v").split(".")))


def fetch(url):
    if not url.startswith("https://"):
        raise ValueError("HTTPS required")
    response = urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent":"Flick-linux"}), timeout=30)
    if not response.url.startswith("https://"):
        response.close()
        raise ValueError("Insecure redirect")
    return response


def available(current):
    installed = version_tuple(current)
    candidates = []
    page = 1
    while True:
        with fetch(f"{RELEASE}&page={page}") as response:
            releases = json.loads(response.read(16 << 20))
        for release in releases:
            if release.get("draft") or release.get("prerelease"):
                continue
            try:
                version = version_tuple(release["tag_name"])
            except ValueError:
                continue
            if version > installed:
                candidates.append((version, release))
        if len(releases) < 100:
            break
        page += 1
    for _, release in sorted(candidates, key=lambda item: item[0], reverse=True):
        offer = verified_offer(release)
        if offer:
            return offer
    return None


def verified_offer(release):
    tag = release["tag_name"]
    version = tag.lstrip("v")
    assets = {a["name"]:a["browser_download_url"] for a in release["assets"]}
    name = f"Flick-linux-{version}.AppImage"
    if name not in assets or "SHA256SUMS.txt" not in assets:
        return None
    with fetch(assets["SHA256SUMS.txt"]) as response:
        lines = response.read(1<<20).decode().splitlines()
    sums = [line.split()[0].lower() for line in lines
            if re.fullmatch(r"[0-9a-fA-F]{64}\s+\*?" + re.escape(name), line)]
    if not sums:
        return None
    if len(sums) != 1:
        raise ValueError("Missing or ambiguous release checksum")
    return version, assets[name], sums[0]


def replace_image(path, url, expected):
    path = Path(path)
    if not path.is_absolute() or path.is_symlink() or not path.is_file() or not os.access(path,os.W_OK):
        raise ValueError("Move the AppImage to a writable folder first.")
    sha = hashlib.sha256()
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as f:
        temp = Path(f.name)
        try:
            with fetch(url) as src:
                while block := src.read(256*1024):
                    if f.tell()+len(block)>MAX_IMAGE:
                        raise ValueError("Unexpected download size")
                    sha.update(block)
                    f.write(block)
            f.flush()
            os.fsync(f.fileno())
            if not f.tell() or sha.hexdigest()!=expected:
                raise ValueError("The checksum didn’t match. Flick was not changed.")
            os.fchmod(f.fileno(),0o755)
            os.replace(temp,path)
        finally:
            temp.unlink(missing_ok=True)
