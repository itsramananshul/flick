"""Offline release checks. No network or installed application is involved."""
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import updates


class Updates(unittest.TestCase):
    def test_verified_replace(self):
        data = b"new image"
        digest = hashlib.sha256(data).hexdigest()
        name = "Flick-linux-1.0.1.AppImage"
        release = {"tag_name": "v1.0.1", "assets": [
            {"name": n, "browser_download_url": n} for n in (name, "SHA256SUMS.txt")]}
        assets = {updates.RELEASE+"&page=1": json.dumps([release]).encode(), name: data,
                  "SHA256SUMS.txt": f"{digest}  {name}\n".encode()}
        with tempfile.TemporaryDirectory() as folder, patch.object(
                updates, "fetch", lambda url: io.BytesIO(assets[url])):
            path = Path(folder) / "Flick-linux.AppImage"
            path.write_bytes(b"previous")
            self.assertIsNone(updates.available("1.0.1"))
            _, url, expected = updates.available("1.0.0")
            with self.assertRaises(ValueError):
                updates.replace_image(path, url, "0"*64)
            self.assertEqual(path.read_bytes(), b"previous")
            updates.replace_image(path, url, expected)
            self.assertEqual(path.read_bytes(), data)
            self.assertEqual(list(path.parent.iterdir()), [path])
            assets["SHA256SUMS.txt"] *= 2
            with self.assertRaises(ValueError):
                updates.available("1.0.0")

    def test_latest_usable_linux_release(self):
        def release(v, **flags):
            names = ["Flick-linux.AppImage", f"Flick-linux-{v}.AppImage", "SHA256SUMS.txt"]
            return dict(tag_name="v"+v, assets=[
                dict(name=n, browser_download_url=v+"/"+n) for n in names], **flags)

        latest = release("1.0.12")
        latest["assets"].pop(1)  # Only the unversioned alias.
        rows = [latest, release("1.0.11"), release("1.0.13", draft=True),
                release("1.0.14", prerelease=True), release("1.0.9"), release("1.0.10")]
        digest = "a"*64
        files = {updates.RELEASE+"&page=1": json.dumps(rows).encode(),
                 "1.0.11/SHA256SUMS.txt": (digest+"  Flick-linux-1.0.10.AppImage").encode(),
                 "1.0.10/SHA256SUMS.txt": (digest+" *Flick-linux-1.0.10.AppImage").encode()}
        with patch.object(updates, "fetch", lambda url: io.BytesIO(files[url])):
            self.assertEqual(updates.available("1.0.8"),
                             ("1.0.10", "1.0.10/Flick-linux-1.0.10.AppImage", digest))
            self.assertIsNone(updates.available("1.0.10"))
