#!/bin/sh
# Build Flick for Android and put it on the GitHub release v<ver>, in two steps.
#
#   scripts/release-android.sh 0.2.10              builds and checks; asks for nothing, uploads nothing
#   scripts/release-android.sh 0.2.10 --publish    signs that build, checks it again, uploads it
#   scripts/release-android.sh 0.2.9 --ref HEAD    a rehearsal of the first step on any commit
#
# Build:
# 1. The source of the tag, unpacked into android/build/release-android/<ver>/src:
#    no local change and no local setting can get into the app.
# 2. assembleRelease there, unsigned, without Gradle's build cache.
# 3. Signed with a throwaway key as Flick-android-<ver>-tested.apk, to install and
#    try out, and checked by scripts/check_apk.py: version, licences, and nothing
#    private inside.
#
# Publish, which takes a few seconds:
# 4. The same unsigned build signed with Flick's key. android/keystore.properties
#    names the key file and its alias; the two passwords come from the environment
#    (RELEASE_STORE_PASSWORD, RELEASE_KEY_PASSWORD) or, when they are not there,
#    from varlock, which asks for Touch ID once. After FLICK_SIGN_TIMEOUT seconds
#    (120) without an answer it stops. Called again, an APK that is signed and
#    checked is not signed again.
# 5. Checked again: the certificate must be the one below (Android only updates an
#    app signed with the same key, so any other key is refused), and the APK must be
#    the tried-out one in every byte but the signature.
# 6. Flick-android-<ver>.apk, and the same file as Flick-android.apk, for links to
#    releases/latest/download/Flick-android.apk. SHA256SUMS.txt keeps every other
#    line. The release must be there already: this script never creates one and
#    never changes whether it is a pre-release or the latest.
#
# Needs JDK 21, the Android SDK, and gh signed in with write access to publish.
set -eu
REPO="${FLICK_REPO:-itsramananshul/flick}"
CERT=4923bdcef19e935412e0ba9f30b25956c4a62114a281466b178e29251fa4cef0
usage() { echo "usage: scripts/release-android.sh MAJOR.MINOR.PATCH [--publish | --ref COMMIT]" >&2; exit 2; }
case "${1:-}" in
  *[!0-9.v]*) usage ;;
  v[0-9]*.[0-9]*.[0-9]* | [0-9]*.[0-9]*.[0-9]*) ;;
  *) usage ;;
esac
VER="${1#v}"
shift
PUBLISH=0 REF=
while [ $# -gt 0 ]; do
  case "$1" in
    --publish) PUBLISH=1 ;;
    --ref) [ $# -gt 1 ] || usage; REF="$2"; shift ;;
    *) usage ;;
  esac
  shift
done
TAG="v$VER"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/android/build/release-android/$VER"
SRC="$OUT/src"
UNSIGNED="$OUT/unsigned.apk"
TESTED="$OUT/Flick-android-$VER-tested.apk"
APKNAME="Flick-android-$VER.apk"
APK="$OUT/$APKNAME"
FIXEDNAME="Flick-android.apk"
FIXED="$OUT/$FIXEDNAME"
SUMS="SHA256SUMS.txt"

sha() { shasum -a 256 "$1" | awk '{print $1}'; }
step() { printf '\n==> %s\n' "$1"; }
fail() { printf '\nerror: %s\n' "$1" >&2; exit 1; }

[ "$PUBLISH" = 0 ] || [ -z "$REF" ] || fail "only a build of the tag can be published"
PROPS="${FLICK_KEYSTORE_PROPERTIES:-$ROOT/android/keystore.properties}"
prop() { sed -n "s/^[[:space:]]*$2[[:space:]]*=[[:space:]]*//p" "$1" 2>/dev/null | tail -1; }
SDK="${ANDROID_HOME:-$(prop "$ROOT/android/local.properties" sdk.dir)}"
[ -n "$SDK" ] || SDK="$HOME/Library/Android/sdk"
[ -d "$SDK/build-tools" ] || fail "no Android SDK: set ANDROID_HOME"
APKSIGNER="$(ls -d "$SDK"/build-tools/*/apksigner | sort -V | tail -1)"
[ -n "${JAVA_HOME:-}" ] || JAVA_HOME=/opt/homebrew/opt/openjdk@21/libexec/openjdk.jdk/Contents/Home
[ -x "$JAVA_HOME/bin/java" ] || fail "no JDK 21: set JAVA_HOME"
export JAVA_HOME ANDROID_HOME="$SDK"

if [ -n "$REF" ]; then
  SHA="$(git -C "$ROOT" rev-parse --verify "$REF^{commit}")" || fail "no commit $REF"
else
  SHA="$(git -C "$ROOT" ls-remote origin "refs/tags/$TAG" "refs/tags/$TAG^{}" | tail -1 | awk '{print $1}')"
  [ -n "$SHA" ] || fail "there is no tag $TAG on GitHub yet"
  git -C "$ROOT" fetch -q origin "refs/tags/$TAG" || fail "could not fetch $TAG"
fi
SRCVER="$(git -C "$ROOT" show "$SHA:VERSION" | tr -d ' \n\r')"
[ "$SRCVER" = "$VER" ] || fail "VERSION at $SHA says $SRCVER, not $VER"
# No JAR signature (Android 11 doesn't need one): it would put files named after the key into the APK.
# The passwords go from the environment to apksigner: never into a file, an argument or the output.
sign() { # KEYSTORE ALIAS OUT [command in front]
  ks="$1" ks_alias="$2" to="$3"
  shift 3
  "$@" "$APKSIGNER" sign --ks "$ks" --ks-key-alias "$ks_alias" --ks-pass env:RELEASE_STORE_PASSWORD \
    --key-pass env:RELEASE_KEY_PASSWORD --v1-signing-enabled false --v4-signing-enabled false --out "$to" "$UNSIGNED"
}
check() { python3 "$ROOT/scripts/check_apk.py" "$@" --version "$VER" --sdk "$SDK"; }

if [ "$PUBLISH" = 0 ]; then
  step "1/3 the source of $SHA"
  rm -rf "$OUT"
  mkdir -p "$SRC"
  git -C "$ROOT" archive "$SHA" VERSION android | tar -x -C "$SRC"

  step "2/3 the app"
  ( cd "$SRC/android" && ./gradlew --no-daemon --no-build-cache -Pkotlin.compiler.execution.strategy=in-process :app:assembleRelease </dev/null )
  mv "$SRC/android/app/build/outputs/apk/release/app-release-unsigned.apk" "$UNSIGNED" || fail "the build left no unsigned APK"
  rm -rf "$SRC"

  step "3/3 checks, signed with a throwaway key"
  RELEASE_STORE_PASSWORD=throwaway RELEASE_KEY_PASSWORD=throwaway
  export RELEASE_STORE_PASSWORD RELEASE_KEY_PASSWORD
  "$JAVA_HOME/bin/keytool" -genkeypair -keystore "$OUT/throwaway.jks" -alias test -keyalg RSA -keysize 2048 -validity 30 \
    -dname "CN=Flick test key" -storepass:env RELEASE_STORE_PASSWORD -keypass:env RELEASE_KEY_PASSWORD 2>/dev/null
  sign "$OUT/throwaway.jks" test "$TESTED" env
  rm -f "$OUT/throwaway.jks"
  check "$TESTED"
  printf '%s %s %s\n' "$SHA" "$(sha "$UNSIGNED")" "$(sha "$TESTED")" > "$OUT/tested"
  echo "built $SHA: try $TESTED, then scripts/release-android.sh $VER --publish"
  echo "nothing was uploaded"
  exit 0
fi

# Everything that can fail without the key is checked before the key is asked for.
step "1/3 the build and the release"
[ -f "$OUT/tested" ] && [ "$(cat "$OUT/tested")" = "$SHA $(sha "$UNSIGNED") $(sha "$TESTED")" ] ||
  fail "there is no checked build of $TAG ($SHA) here: run scripts/release-android.sh $VER first"
gh auth status >/dev/null 2>&1 || fail "gh is not signed in (gh auth login)"
gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1 || fail "there is no release $TAG yet: the Mac or Windows script creates it"

step "2/3 signature"
if [ -f "$APK" ] && [ "$(cat "$OUT/signed" 2>/dev/null)" = "$SHA $(sha "$APK")" ]; then
  echo "signed already"
else
  rm -f "$APK" "$OUT/signed"
  KEYSTORE="$(prop "$PROPS" storeFile)" ALIAS="$(prop "$PROPS" keyAlias)"
  [ -f "$KEYSTORE" ] || fail "the key named in keystore.properties is not there"
  if [ -n "${RELEASE_STORE_PASSWORD:-}" ] && [ -n "${RELEASE_KEY_PASSWORD:-}" ]; then
    sign "$KEYSTORE" "$ALIAS" "$APK" env
  else
    VARLOCK_DIR="${FLICK_SIGNING_VARLOCK:-$HOME/.config/varlock/signing/flick}"
    [ -d "$VARLOCK_DIR" ] || fail "no RELEASE_STORE_PASSWORD and RELEASE_KEY_PASSWORD, and no varlock folder for them"
    helpers() { pgrep -x varlock-local-encrypt 2>/dev/null | sort || true; }
    helpers > "$OUT/helpers"
    echo "waiting for Touch ID"
    sign "$KEYSTORE" "$ALIAS" "$APK" exec varlock run -p "$VARLOCK_DIR" -- &
    SIGNER=$!
    left="${FLICK_SIGN_TIMEOUT:-120}"
    while kill -0 "$SIGNER" 2>/dev/null; do
      if [ "$left" -le 0 ]; then
        # Only what this call started: a helper that was there before belongs to another session.
        kill "$SIGNER" 2>/dev/null || true
        helpers | comm -13 "$OUT/helpers" - | while read -r pid; do kill "$pid" 2>/dev/null || true; done
        rm -f "$APK" "$OUT/helpers"
        fail "Touch ID was not answered: nothing was signed or uploaded"
      fi
      left=$((left - 1))
      sleep 1
    done
    rm -f "$OUT/helpers"
    wait "$SIGNER" || { rm -f "$APK"; fail "the APK was not signed: nothing was uploaded"; }
  fi
fi
check "$APK" --cert "$CERT" --same-as "$TESTED" || { rm -f "$APK" "$OUT/signed"; fail "this APK cannot be released: nothing was uploaded"; }
HASH="$(sha "$APK")"
printf '%s %s\n' "$SHA" "$HASH" > "$OUT/signed"
echo "sha256 $HASH"
ln -f "$APK" "$FIXED"

step "3/3 release $TAG"
WORK="$OUT/work"
rm -rf "$WORK"
mkdir -p "$WORK/check"
write_sums() {
  rm -f "$WORK/$SUMS"
  if gh release view "$TAG" --repo "$REPO" --json assets --jq '.assets[].name' | grep -qx "$SUMS"; then
    gh release download "$TAG" --repo "$REPO" --pattern "$SUMS" --dir "$WORK" --clobber
  fi
  touch "$WORK/$SUMS"
  { grep -v -E "[[:space:]]\*?($(printf '%s|%s' "$APKNAME" "$FIXEDNAME" | sed 's/[.]/[.]/g'))\$" "$WORK/$SUMS" | grep -v '^[[:space:]]*$' || true
    printf '%s  %s\n' "$HASH" "$APKNAME" "$HASH" "$FIXEDNAME"; } > "$WORK/$SUMS.new"
  mv "$WORK/$SUMS.new" "$WORK/$SUMS"
}
write_sums
gh release upload "$TAG" "$APK" "$FIXED" "$WORK/$SUMS" --repo "$REPO" --clobber
# The Mac or Windows side may have replaced the sums at the same moment: check
# ours are there, and add them once more if not.
gh release download "$TAG" --repo "$REPO" --pattern "$SUMS" --dir "$WORK/check" --clobber
if ! grep -qx "$HASH  $APKNAME" "$WORK/check/$SUMS" || ! grep -qx "$HASH  $FIXEDNAME" "$WORK/check/$SUMS"; then
  echo "$SUMS changed during the upload; adding this APK's lines again"
  write_sums
  gh release upload "$TAG" "$WORK/$SUMS" --repo "$REPO" --clobber
fi
echo "released $APKNAME and $FIXEDNAME on $REPO $TAG"
