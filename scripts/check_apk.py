"""Check a built Flick APK before it is published. Stdlib only.

    python3 scripts/check_apk.py <apk> --version 0.2.10 --sdk <Android SDK> [--cert <sha256>] [--same-as <apk>]

- The package, versionName and versionCode are the release's, and the app is
  not debuggable.
- The APK is signed, with the certificate --cert when it is given.
- Only the signature differs from --same-as, the APK that was tried out.
- Nothing private is inside: no keys, no e-mail or network addresses, no paths
  or names of the machine that built it, and no web address that is not on the
  list below. What is found is named by its kind and file, never printed.
- The licences it has to carry are inside.
"""

from __future__ import annotations

import argparse
import os
import re
import socket
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PACKAGE = "dev.flick.android"
LICENSES = "assets/licenses.txt"
ABIS = {"arm64-v8a", "armeabi-v7a", "x86_64"}

# Web addresses the libraries and the app's own texts name. The app has no
# address of its own to call: the user types one in.
HOSTS = {
    "schemas.android.com",
    "developer.android.com",
    "issuetracker.google.com",
    "goo.gle",
    "youtrack.jetbrains.com",
    "kotlinlang.org",
    "github.com",
    "www.apache.org",
    "www.w3.org",
    "ns.adobe.com",
    "your-proxy.example.com",
}
# The example in the field for a computer's address.
EXAMPLES = (b"192.168.1.20",)
# Licence texts name people and projects on purpose, and the libraries' native
# code, built by their authors, holds their paths. These are searched for keys
# and for this machine only.
NOT_OURS = re.compile(r"^(assets/licenses\.txt|META-INF/.*(LICENSE|NOTICE|AL2\.0|LGPL2\.1).*|lib/.*\.so)$")

KEYS = {
    "API key": rb"\b(?:sk|rk|pk)-[A-Za-z0-9_-]{20,}",
    "Google API key": rb"AIza[0-9A-Za-z_-]{35}",
    "GitHub token": rb"\b(?:gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{30,})",
    "AWS key": rb"\bAKIA[0-9A-Z]{16}\b",
    "Slack token": rb"\bxox[abprs]-[A-Za-z0-9-]{10,}",
    "JSON web token": rb"\beyJ[A-Za-z0-9_-]{15,}\.eyJ[A-Za-z0-9_-]{15,}",
    "private key": rb"-----BEGIN [A-Z ]*PRIVATE KEY-----",
    "bearer token": rb"Bearer [A-Za-z0-9._-]{16,}",
}
PRIVATE = {
    "e-mail address": rb"\b[A-Za-z0-9._%+-]{2,}@[A-Za-z0-9-]{2,}(?:\.[A-Za-z0-9-]+)*\.(?:com|net|org|edu|dev|io|tech|app|me|ai|co)\b",
    "home folder": rb"(?:/Users/|/home/|[A-Z]:\\Users\\)[A-Za-z0-9._-]+",
    "private network address": (
        rb"(?<![\d.])(?:10\.\d{1,3}|192\.168|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))"
        rb"\.\d{1,3}\.\d{1,3}(?![\d.])"
    ),
    "private host name": rb"\b[a-z0-9-]+(?:\.[a-z0-9-]+)*\.(?:ts\.net|local|lan)\b",
}
URL = re.compile(rb"https?://([A-Za-z0-9.-]+\.[A-Za-z]{2,}|\d{1,3}(?:\.\d{1,3}){3})")


def version_code(version: str) -> int:
    """The rule in android/app/build.gradle.kts, written a second time."""
    if not re.fullmatch(r"\d{1,4}\.\d{1,3}\.\d{1,3}", version):
        raise ValueError(f"not MAJOR.MINOR.PATCH: {version}")
    major, minor, patch = map(int, version.split("."))
    return major * 1_000_000 + minor * 1_000 + patch


def machine_names() -> dict[str, bytes]:
    """What would name this machine or its user, read from the machine, so none of it is in this file."""
    names = {"user name": os.environ.get("USER", ""), "home folder": str(Path.home()), "host name": socket.gethostname()}
    for key in ("ComputerName", "LocalHostName"):
        try:
            names[key] = subprocess.run(["scutil", "--get", key], capture_output=True, text=True).stdout.strip()
        except OSError:
            pass
    try:
        out = subprocess.run(["git", "-C", str(ROOT), "config", "user.email"], capture_output=True, text=True)
        names["git e-mail"] = out.stdout.strip()
    except OSError:
        pass
    return {kind: name.lower().encode() for kind, name in names.items() if len(name) >= 4 and name != "localhost"}


def private_things(name: str, data: bytes, machine: dict[str, bytes]) -> list[str]:
    """Kinds of private things in one file of the APK. Text may be UTF-8 or UTF-16."""
    found: set[str] = set()
    wide = b"\n".join(m.group(0)[::2] for m in re.finditer(rb"(?:[\x20-\x7e]\x00){6,}", data))
    for text in (data, wide):
        found.update(kind for kind, pattern in KEYS.items() if re.search(pattern, text))
        low = text.lower()
        # Whole words: a short user name is also a part of ordinary ones.
        found.update(kind for kind, value in machine.items() if re.search(rb"(?<![a-z0-9])" + re.escape(value) + rb"(?![a-z0-9])", low))
        if not NOT_OURS.match(name):
            for example in EXAMPLES:
                text = text.replace(example, b"")
            found.update(kind for kind, pattern in PRIVATE.items() if re.search(pattern, text))
            hosts = {m.group(1).decode().lower() for m in URL.finditer(text)}
            found.update("web address not on the list" for h in hosts if h not in HOSTS)
    return sorted(found)


def contents(apk: Path, machine: dict[str, bytes]) -> list[str]:
    out = []
    with zipfile.ZipFile(apk) as z:
        names = z.namelist()
        for name in names:
            out += [f"{kind} in {name}" for kind in private_things(name, z.read(name), machine)]
        abis = {n.split("/")[1] for n in names if n.startswith("lib/")}
        if abis != ABIS:
            out.append(f"native code for {', '.join(sorted(abis)) or 'nothing'}, expected {', '.join(sorted(ABIS))}")
        shipped = z.read(LICENSES).decode() if LICENSES in names else ""
        for own in (ROOT / "LICENSE", ROOT / "android" / "LICENSE"):
            if own.read_text(encoding="utf-8").strip() not in shipped:
                out.append(f"{own.relative_to(ROOT)} is not in {LICENSES}")
    return out


def tool(sdk: Path, name: str) -> str:
    found = sorted((sdk / "build-tools").glob(f"*/{name}"), key=lambda p: [int(x) for x in re.findall(r"\d+", p.parent.name)])
    if not found:
        raise SystemExit(f"{name} is not in {sdk}/build-tools")
    return str(found[-1])


def badging(text: str, version: str) -> list[str]:
    """Problems in what `aapt2 dump badging` says."""
    m = re.search(r"^package: name='([^']*)' versionCode='([^']*)' versionName='([^']*)'", text, re.M)
    if not m:
        return ["aapt2 cannot read the package"]
    want = (PACKAGE, str(version_code(version)), version)
    out = [f"{what} is {got}, expected {w}" for what, got, w in zip(("package", "versionCode", "versionName"), m.groups(), want) if got != w]
    if "application-debuggable" in text:
        out.append("the app is debuggable")
    return out


def signature(text: str, cert: str | None) -> list[str]:
    """Problems in what `apksigner verify --print-certs` says."""
    got = re.findall(r"certificate SHA-256 digest: ([0-9a-f]{64})", text)
    if not got:
        return ["no signing certificate"]
    if cert and set(got) != {cert.lower()}:
        return ["signed with another certificate than the release's"]
    return []


def without_signature(apk: Path) -> bytes:
    """The APK's bytes without its signing block, and without the one number that says
    where the list of files starts, which moves with the block's size."""
    data = apk.read_bytes()
    end = data.rfind(b"PK\x05\x06")
    if end < 0:
        raise ValueError(f"{apk.name} is not a zip file")
    files = int.from_bytes(data[end + 16 : end + 20], "little")
    start = files
    if data[files - 16 : files] == b"APK Sig Block 42":
        start = files - int.from_bytes(data[files - 24 : files - 16], "little") - 8
    return data[:start] + data[files : end + 16] + data[end + 20 :]


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="Check a Flick APK before it is published.")
    ap.add_argument("apk", type=Path)
    ap.add_argument("--version", required=True)
    ap.add_argument("--sdk", type=Path, required=True)
    ap.add_argument("--cert", help="the SHA-256 of the certificate it must be signed with")
    ap.add_argument("--same-as", type=Path, help="the APK it may only differ from in the signature")
    a = ap.parse_args(argv)

    def run(*cmd: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(cmd, capture_output=True, text=True)

    found = badging(run(tool(a.sdk, "aapt2"), "dump", "badging", str(a.apk)).stdout, a.version)
    signed = run(tool(a.sdk, "apksigner"), "verify", "--print-certs", str(a.apk))
    found += signature(signed.stdout, a.cert) if signed.returncode == 0 else ["apksigner: " + (signed.stderr.strip() or "the signature is not valid").splitlines()[0]]
    if a.same_as and without_signature(a.apk) != without_signature(a.same_as):
        found.append(f"more than the signature differs from {a.same_as.name}")
    found += contents(a.apk, machine_names())
    for p in found:
        print(f"error: {p}", file=sys.stderr)
    if found:
        return 1
    print(f"{a.apk.name}: {PACKAGE} {a.version} ({version_code(a.version)}), {a.apk.stat().st_size / 1e6:.1f} MB")
    print("certificate SHA-256 " + re.findall(r"certificate SHA-256 digest: ([0-9a-f]{64})", signed.stdout)[0])
    print("nothing private inside, licences inside")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
