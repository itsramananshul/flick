"""scripts/release-android.sh and the check it runs on the APK (scripts/check_apk.py)."""

from __future__ import annotations

import hashlib
import importlib.util
import re
import subprocess
import zipfile
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "release-android.sh"
GRADLE = ROOT / "android" / "app" / "build.gradle.kts"
spec = importlib.util.spec_from_file_location("check_apk", ROOT / "scripts" / "check_apk.py")
check_apk = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check_apk)


def test_the_version_code_rises_with_every_version():
    order = ["0.1.0", "0.2.9", "0.2.10", "0.2.999", "0.3.0", "0.10.0", "0.999.999", "1.0.0", "2.0.1"]
    codes = [check_apk.version_code(v) for v in order]
    assert codes == sorted(set(codes))
    assert check_apk.version_code("0.2.10") == 2010
    # Above the 1 of every build before this rule, and below Android's limit.
    assert min(codes) > 1 and codes[-1] < 2_100_000_000
    for bad in ("0.2", "0.2.1000", "0.2.1-beta", "v0.2.1"):
        with pytest.raises(ValueError):
            check_apk.version_code(bad)


def test_the_app_takes_its_version_from_the_repository():
    text = GRADLE.read_text(encoding="utf-8")
    assert 'file("../VERSION")' in text
    assert "versionName = flickVersion" in text and "versionCode = flickVersionCode" in text
    assert "major.toInt() * 1_000_000 + minor.toInt() * 1_000 + patch.toInt()" in text


def test_another_package_version_or_a_debug_build_is_refused():
    good = "package: name='dev.flick.android' versionCode='2010' versionName='0.2.10' platformBuildVersionName='17'\n"
    assert check_apk.badging(good, "0.2.10") == []
    assert check_apk.badging(good, "0.2.11") == ["versionCode is 2010, expected 2011", "versionName is 0.2.10, expected 0.2.11"]
    assert check_apk.badging(good + "application-debuggable\n", "0.2.10") == ["the app is debuggable"]
    assert check_apk.badging("", "0.2.10") == ["aapt2 cannot read the package"]


def test_only_the_release_certificate_is_accepted():
    cert = re.search(r"^CERT=([0-9a-f]{64})$", SCRIPT.read_text(encoding="utf-8"), re.M)
    assert cert
    out = "Signer #1 certificate SHA-256 digest: {}\nSigner #1 public key SHA-256 digest: " + "c" * 64
    assert check_apk.signature(out.format(cert.group(1)), cert.group(1)) == []
    assert check_apk.signature(out.format("a" * 64), cert.group(1)) == ["signed with another certificate than the release's"]
    assert check_apk.signature("", None) == ["no signing certificate"]


# Put together here, so that this file holds no key or address itself.
PRIVATE = {
    "API key": "sk-" + "a1B2" * 8,
    "Google API key": "AIza" + "x" * 35,
    "GitHub token": "ghp_" + "a" * 36,
    "private key": "-----BEGIN " + "PRIVATE KEY-----",
    "e-mail address": "someone" + "@" + "example.com",
    "home folder": "/Users/" + "someone/src",
    "private network address": "http 192.168." + "7.31 ",
    "private host name": "my-laptop" + ".local",
    "web address not on the list": "https://" + "ai.example.org/v1",
    "host name": "Someones-Mac",
}


@pytest.mark.parametrize("kind", PRIVATE)
@pytest.mark.parametrize("encoding", ["utf-8", "utf-16-le"])
def test_private_things_are_found_and_not_repeated(kind, encoding):
    data = b"\x00\x01" + PRIVATE[kind].encode(encoding) + b"\x00\x02"
    found = check_apk.private_things("classes.dex", data, {"host name": b"someones-mac"})
    assert kind in found
    assert not any(PRIVATE[kind] in f for f in found)


def test_what_the_app_itself_says_is_no_finding():
    own = b"https://your-proxy.example.com/v1 http://schemas.android.com/apk 127.0.0.1 0.2.10 sk-"
    assert check_apk.private_things("classes.dex", own, {}) == []
    # A user name inside a word is not one.
    assert check_apk.private_things("assets/words", b"relationship", {"user name": b"ions"}) == []
    # Licences and the libraries' native code name their authors, not this machine.
    library = b"/home/" + b"author/kaldi/src /home/" + b"me/src"
    assert check_apk.private_things("lib/arm64-v8a/libvosk.so", library, {"user name": b"someone"}) == []
    assert check_apk.private_things("lib/arm64-v8a/libvosk.so", library, {"home folder": b"/home/" + b"me"}) == ["home folder"]
    assert check_apk.private_things("assets/licenses.txt", b"https://www.openfst.org", {}) == []


def apk(path: Path, files: dict[str, bytes]) -> Path:
    with zipfile.ZipFile(path, "w") as z:
        for name, data in files.items():
            z.writestr(name, data)
    return path


def test_the_licences_and_the_native_code_must_be_inside(tmp_path):
    libs = {f"lib/{abi}/libvosk.so": b"x" for abi in check_apk.ABIS}
    shipped = (ROOT / "android/app/src/main/assets/licenses.txt").read_bytes()
    assert check_apk.contents(apk(tmp_path / "good.apk", {**libs, "assets/licenses.txt": shipped}), {}) == []
    bare = check_apk.contents(apk(tmp_path / "bare.apk", {"lib/x86/libvosk.so": b"x"}), {})
    assert "LICENSE is not in assets/licenses.txt" in bare and "android/LICENSE is not in assets/licenses.txt" in bare
    assert any(p.startswith("native code for x86,") for p in bare)
    text = shipped.decode()
    for part in ("Apache License", "Vosk", "Kaldi", "OpenFst", "OpenBLAS", "CLAPACK", "libf2c", "libffi", "JNA"):
        assert part in text


def run(*args: str) -> subprocess.CompletedProcess[str]:
    return subprocess.run(["/bin/sh", str(SCRIPT), *args], capture_output=True, text=True)


def test_bad_arguments_are_refused_before_anything_runs():
    for bad in ([""], ["0.2"], ["latest"], ["0.2.1-beta"], ["0.2.1", "--upload"], ["0.2.1", "--ref"]):
        r = run(*bad)
        assert r.returncode == 2 and "usage" in r.stderr, bad
    r = run("0.2.1", "--publish", "--ref", "HEAD")
    assert r.returncode == 1 and "only a build of the tag" in r.stderr


def test_it_only_adds_to_a_release_that_is_there():
    text = SCRIPT.read_text(encoding="utf-8")
    code = "\n".join(line for line in text.splitlines() if not line.lstrip().startswith("#"))
    assert "gh release create" not in code and "gh release edit" not in code
    assert "--latest" not in code and "--prerelease" not in code and "--draft" not in code
    # Uploads come after the branch that ends every call without --publish.
    build, publish = code.split("nothing was uploaded", 1)
    assert "gh release" not in build and "exit 0" in publish.split("gh release", 1)[0]


def fake_apk(path: Path, files: dict[str, bytes], block: bytes) -> None:
    """A zip with an APK signing block in front of its list of files."""
    apk(path, files)
    data = path.read_bytes()
    end = data.rfind(b"PK\x05\x06")
    start = int.from_bytes(data[end + 16 : end + 20], "little")
    size = (len(block) + 24).to_bytes(8, "little")
    signing = size + block + size + b"APK Sig Block 42"
    moved = (start + len(signing)).to_bytes(4, "little")
    path.write_bytes(data[:start] + signing + data[start : end + 16] + moved + data[end + 20 :])


def test_two_signatures_of_one_build_are_told_from_two_builds(tmp_path):
    plain = apk(tmp_path / "plain.apk", {"classes.dex": b"code"})
    for name, code, block in (("a", b"code", b"x" * 40), ("b", b"code", b"y" * 900), ("c", b"c0de", b"x" * 40)):
        fake_apk(tmp_path / f"{name}.apk", {"classes.dex": code}, block)
    a, b, c = (check_apk.without_signature(tmp_path / f"{n}.apk") for n in "abc")
    assert a == b == check_apk.without_signature(plain)
    assert a != c


class Publish:
    """The script's second step in a repository of its own, with stand-ins for
    the Android tools and gh. The build of the first step is there."""

    def __init__(self, tmp: Path) -> None:
        self.root, self.gh, self.cert = tmp / "repo", tmp / "gh", re.search(r"^CERT=(\w+)$", SCRIPT.read_text(), re.M).group(1)
        self.out = self.root / "android/build/release-android/0.2.10"
        for d in ("scripts", "android"):
            (self.root / d).mkdir(parents=True)
        for f in ("scripts/release-android.sh", "scripts/check_apk.py", "LICENSE", "android/LICENSE"):
            (self.root / f).write_bytes((ROOT / f).read_bytes())
        (self.root / "VERSION").write_text("0.2.10\n")
        (self.root / ".gitignore").write_text("build/\n")
        git = ["git", "-C", str(self.root), "-c", "user.name=t", "-c", "user.email=t", "-c", "commit.gpgsign=false"]
        subprocess.run(["git", "init", "-q", "--bare", str(tmp / "origin.git")], check=True)
        for cmd in (["init", "-q"], ["add", "."], ["commit", "-qm", "t"], ["tag", "v0.2.10"],
                    ["remote", "add", "origin", str(tmp / "origin.git")], ["push", "-q", "origin", "v0.2.10"]):  # fmt: skip
            subprocess.run([*git, *cmd], check=True, capture_output=True)
        head = subprocess.run([*git, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()

        self.out.mkdir(parents=True)
        files = {f"lib/{abi}/libvosk.so": b"x" for abi in check_apk.ABIS}
        files["assets/licenses.txt"] = (ROOT / "android/app/src/main/assets/licenses.txt").read_bytes()
        unsigned, tested = self.out / "unsigned.apk", self.out / "Flick-android-0.2.10-tested.apk"
        apk(unsigned, files)
        fake_apk(tested, files, b"throwaway" * 5)
        fake_apk(tmp / "signed.apk", files, b"release" * 9)
        digest = [hashlib.sha256(p.read_bytes()).hexdigest() for p in (unsigned, tested)]
        (self.out / "tested").write_text(f"{head} {digest[0]} {digest[1]}\n")

        self.gh.mkdir()
        (self.gh / "SHA256SUMS.txt").write_text("a" * 64 + "  Flick-mac-0.2.10.zip\n")
        (tmp / "key.jks").write_text("key")
        self.keystore = tmp / "keystore.properties"
        self.properties(r"storePassword=store\\pass", r"keyPassword=key\\pass")
        tools = tmp / "sdk/build-tools/36.0.0"
        self.tool(tools / "aapt2", "echo \"package: name='dev.flick.android' versionCode='2010' versionName='0.2.10'\"")
        self.tool(
            tools / "apksigner",
            f"""case "$1" in
verify) echo "Signer #1 certificate SHA-256 digest: $FAKE_CERT" ;;
sign) [ "$RELEASE_STORE_PASSWORD" = "$STORE" ] && [ "$RELEASE_KEY_PASSWORD" = "$KEY" ] || exit 1
  echo signed >> '{tmp}/signatures'
  while [ "$1" != --out ]; do shift; done; cp '{tmp}/signed.apk' "$2" ;;
esac""",
        )
        self.tool(tmp / "jdk/bin/java", ":")
        self.tool(
            tmp / "bin/gh",
            f"""cd '{self.gh}'
case "$1 $2" in
"auth status") ;;
"release view") [ -z "${{NO_RELEASE:-}}" ] || exit 1; ls ;;
"release download") while [ "$1" != --dir ]; do shift; done; cp SHA256SUMS.txt "$2/" ;;
"release upload") shift 3; while [ "$1" != --repo ]; do cp "$1" .; shift; done ;;
*) echo "gh $*" >> '{tmp}/unexpected'; exit 1 ;;
esac""",
        )
        self.signatures = tmp / "signatures"
        self.env = {
            "PATH": f"{tmp}/bin:/usr/bin:/bin",
            "HOME": str(tmp),
            "ANDROID_HOME": str(tmp / "sdk"),
            "JAVA_HOME": str(tmp / "jdk"),
            "FLICK_KEYSTORE_PROPERTIES": str(self.keystore),
            "STORE": r"store\pass",
            "KEY": r"key\pass",
            "FAKE_CERT": self.cert,
        }

    def properties(self, *passwords: str) -> None:
        lines = [f"storeFile={self.keystore.parent}/key.jks", "keyAlias=flick", *passwords]
        self.keystore.write_bytes("\n".join([*lines, ""]).encode())

    @staticmethod
    def tool(path: Path, body: str) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"#!/bin/sh\n{body}\n")
        path.chmod(0o755)

    def __call__(self, **env: str) -> subprocess.CompletedProcess[str]:
        cmd = ["/bin/sh", str(self.root / "scripts/release-android.sh"), "0.2.10", "--publish"]
        return subprocess.run(cmd, capture_output=True, text=True, env={**self.env, **env}, timeout=60)

    @property
    def uploaded(self) -> set[str]:
        return {p.name for p in self.gh.iterdir()} - {"SHA256SUMS.txt"}


@pytest.fixture
def publish(tmp_path):
    return Publish(tmp_path)


def test_publishing_signs_once_and_uploads_both_names(publish):
    r = publish()
    assert r.returncode == 0, r.stderr
    assert publish.uploaded == {"Flick-android-0.2.10.apk", "Flick-android.apk"}
    sums = (publish.gh / "SHA256SUMS.txt").read_text().splitlines()
    digest = hashlib.sha256((publish.gh / "Flick-android.apk").read_bytes()).hexdigest()
    assert sums == ["a" * 64 + "  Flick-mac-0.2.10.zip", f"{digest}  Flick-android-0.2.10.apk", f"{digest}  Flick-android.apk"]
    # A second call, after an upload that failed half way, does not sign again.
    assert publish().returncode == 0
    assert publish.signatures.read_text() == "signed\n"


def test_any_other_certificate_is_never_uploaded(publish):
    r = publish(FAKE_CERT="b" * 64)
    assert r.returncode == 1 and "another certificate" in r.stderr
    assert not publish.uploaded and not (publish.out / "Flick-android-0.2.10.apk").exists()


def test_an_apk_that_is_not_the_tried_out_one_is_never_uploaded(publish, tmp_path):
    fake_apk(tmp_path / "signed.apk", {"classes.dex": b"something else"}, b"release" * 9)
    r = publish()
    assert r.returncode == 1 and "more than the signature differs" in r.stderr
    assert not publish.uploaded


def test_passwords_in_the_environment_come_before_the_file(publish):
    r = publish(RELEASE_STORE_PASSWORD="env store", RELEASE_KEY_PASSWORD="env\\\\key", STORE="env store", KEY="env\\\\key")
    assert r.returncode == 0, r.stderr
    # Each one by itself, like in build.gradle.kts.
    (publish.out / "signed").unlink()
    r = publish(RELEASE_KEY_PASSWORD="env key", KEY="env key")
    assert r.returncode == 0, r.stderr
    assert publish.signatures.read_text() == "signed\nsigned\n"


@pytest.mark.parametrize(
    ("written", "password"),
    [
        (r"storePassword=a\\b", r"a\b"),
        (r"storePassword = \\\\n\=\:\#\!$x`'\"", "\\\\n=:#!$x`'\""),
        (r"  storePassword: a=b c", "a=b c"),
        ("storePassword=caf\\u00e9\\\n   more", "caf\u00e9more"),
        ("#storePassword=no\nstorePassword=first\r\nstorePassword=last\r", "last"),
    ],
)
def test_the_file_is_read_like_java_reads_it(publish, written, password):
    publish.properties(written, "keyPassword=k")
    r = publish(STORE=password, KEY="k")
    assert r.returncode == 0, r.stderr


def test_without_passwords_or_with_wrong_ones_nothing_is_uploaded(publish):
    publish.properties("storePassword=only-one")
    r = publish()
    assert r.returncode == 1 and "no signing passwords" in r.stderr
    publish.properties("storePassword=wrong-one", "keyPassword=wrong-two")
    r = publish()
    assert r.returncode == 1 and "was not signed" in r.stderr
    assert "wrong-" not in r.stdout + r.stderr
    assert not publish.uploaded and not publish.signatures.exists()


def test_what_can_fail_without_the_key_fails_before_it_is_used(publish):
    r = publish(NO_RELEASE="1")
    assert r.returncode == 1 and "there is no release v0.2.10 yet" in r.stderr
    (publish.out / "unsigned.apk").write_bytes(b"changed")
    r = publish()
    assert r.returncode == 1 and "no checked build" in r.stderr
    assert not publish.signatures.exists() and not publish.uploaded


def test_the_sums_list_both_names_and_keep_the_other_lines(tmp_path):
    """The script's own write_sums, with a gh that hands out a release's file."""
    body = re.search(r"^write_sums\(\) \{.*?^\}$", SCRIPT.read_text(encoding="utf-8"), re.M | re.S)
    assert body
    old, new = "a" * 64, "b" * 64
    others = [f"{old}  Flick-mac-0.2.10.zip", f"{old}  Flick-mac.zip", f"{old} *Flick-windows-0.2.10.zip", f"{old}  Flick-windows.zip"]
    (tmp_path / "published").write_text("\n".join([others[0], f"{old}  Flick-android.apk", *others[1:], f"{old}  Flick-android-0.2.10.apk"]) + "\n")
    work = tmp_path / "work"
    work.mkdir()
    script = f"""set -eu
REPO=r TAG=v0.2.10 SUMS=SHA256SUMS.txt APKNAME=Flick-android-0.2.10.apk FIXEDNAME=Flick-android.apk HASH={new}
WORK='{work}'
gh() {{ case "$2" in view) echo SHA256SUMS.txt;; download) cp '{tmp_path}/published' "$WORK/$SUMS";; esac; }}
{body.group(0)}
write_sums
write_sums
"""
    subprocess.run(["/bin/sh", "-c", script], check=True, capture_output=True, text=True)
    assert (work / "SHA256SUMS.txt").read_text().splitlines() == [
        *others,
        f"{new}  Flick-android-0.2.10.apk",
        f"{new}  Flick-android.apk",
    ]
