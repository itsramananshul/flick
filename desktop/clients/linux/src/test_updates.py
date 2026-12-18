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
        assets = {updates.RELEASE: json.dumps(release).encode(), name: data,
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
