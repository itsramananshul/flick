#!/bin/sh
# Build Flick for the Mac and put it on the GitHub release v<ver>.
#
#   scripts/release-mac.sh 0.2.1
#
# 1. desktop/app/scripts/bundle.sh with FLICK_LOCAL_SIGN=1, stamped <ver>,
#    into desktop/build.noindex/release-mac/ (the installed app/build.noindex/Flick.app is
#    left alone).
# 2. The brain inside the app: the pinned Python runtime and the hash-locked
#    wheels (scripts/dmg_brain.py stage), so the downloaded app runs on its own.
# 3. Signed again, inside out, with the same local identity, and checked for
#    this machine's paths.
# 4. Flick-mac-<ver>.zip (ditto -c -k --keepParent), and the same file as
#    Flick-mac.zip: the download links on the front page point to
#    releases/latest/download/Flick-mac.zip, which never changes. The updaters
#    only look for the name with the version.
# Refuses to start unless the working tree is clean, HEAD is origin/main and
# VERSION at HEAD is <ver>; the tag is made on exactly that commit and checked.
# 5. SHA256SUMS.txt: the release's file (the Windows line stays), with this
#    zip's two lines added or replaced; gh release upload --clobber, creating
#    release v<ver> first when the Windows side has not: as a pre-release,
#    never Latest. The front page and the updaters read releases/latest, so a
#    release becomes Latest only by hand, once every platform's files are on
#    it and checked:
#      gh release edit v<ver> --repo itsramananshul/flick --prerelease=false --latest
#    This script never changes that state of a release that exists.
#
# The updater installs a download only when it is signed with the same
# certificate as the running app, so releases come from the Mac that holds the
# local identity. Needs gh signed in with write access. No GitHub Actions.
set -eu
REPO="${FLICK_REPO:-itsramananshul/flick}"
case "${1:-}" in
  v[0-9]*.[0-9]*.[0-9]* | [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "usage: scripts/release-mac.sh MAJOR.MINOR.PATCH" >&2; exit 2 ;;
esac
VER="${1#v}"
TAG="v$VER"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DESKTOP="$ROOT/desktop"
OUT="$DESKTOP/build.noindex/release-mac"
WORK="$OUT/work"
APP="$OUT/Flick.app"
ZIPNAME="Flick-mac-$VER.zip"
ZIP="$OUT/$ZIPNAME"
FIXEDNAME="Flick-mac.zip"
FIXED="$OUT/$FIXEDNAME"
SUMS="SHA256SUMS.txt"
KC="$HOME/Library/Keychains/flick-signing.keychain-db"

step() { printf '\n==> %s\n' "$1"; }
fail() { printf '\nerror: %s\n' "$1" >&2; exit 1; }

[ "$(uname -m)" = arm64 ] || fail "the bundled runtime is Apple silicon only"
FILEVER="$(tr -d ' \n\r' < "$ROOT/VERSION")"
# The brain reports flick.__version__, which follows VERSION: release only that version.
[ "$FILEVER" = "$VER" ] || fail "VERSION says $FILEVER; bump it (and flick/__init__.py) before releasing $VER"
gh auth status >/dev/null 2>&1 || fail "gh is not signed in (gh auth login)"
# The release is exactly one commit that is on origin/main: nothing local, no
# push that was rejected, and the tag on that commit and no other. (0.2.7's
# tag was made by GitHub on the commit before the release, after a rejected push.)
[ -z "$(git -C "$ROOT" status --porcelain)" ] || fail "the working tree has changes: commit them (and push) first"
git -C "$ROOT" fetch -q origin main || fail "could not fetch origin/main"
SHA="$(git -C "$ROOT" rev-parse HEAD)"
[ "$SHA" = "$(git -C "$ROOT" rev-parse origin/main)" ] || fail "HEAD is not origin/main: push first, and do not release when the push was rejected"
HEADVER="$(git -C "$ROOT" show HEAD:VERSION | tr -d ' \n\r')"
[ "$HEADVER" = "$VER" ] || fail "VERSION at HEAD says $HEADVER, not $VER"
tag_sha() { git -C "$ROOT" ls-remote origin "refs/tags/$TAG" "refs/tags/$TAG^{}" | tail -1 | awk '{print $1}'; }
TAGSHA="$(tag_sha)"
[ -z "$TAGSHA" ] || [ "$TAGSHA" = "$SHA" ] || fail "tag $TAG is on $TAGSHA, not on HEAD ($SHA)"
HOST_PY="$DESKTOP/.venv/bin/python"
[ -x "$HOST_PY" ] || HOST_PY="$(command -v python3)"

step "1/5 Flick.app $VER"
rm -rf "$OUT"
mkdir -p "$WORK"
( cd "$DESKTOP/app" && FLICK_LOCAL_SIGN=1 FLICK_VERSION="$VER" FLICK_BUILD_OUT="$OUT/app" scripts/bundle.sh )
ditto "$OUT/app/Flick.app" "$APP"
rm -rf "$OUT/app"
strip -S "$APP/Contents/MacOS/Flick"
[ "$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")" = "$VER" ] || fail "the app is not stamped $VER"

step "2/5 the brain inside the app"
"$HOST_PY" -I "$DESKTOP/scripts/dmg_brain.py" stage --app "$APP" --cache "$DESKTOP/build.noindex/dmg/cache"

step "3/5 signature (local identity) and leak check"
IDENTITY="$("$DESKTOP/app/scripts/local-identity.sh")"
OLD_KCS="$(security list-keychains -d user | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//')"
restore() { printf '%s\n' "$OLD_KCS" | { set --; while IFS= read -r k; do [ -n "$k" ] && set -- "$@" "$k"; done; security list-keychains -d user -s "$@"; }; }
trap restore EXIT
printf '%s\n%s\n' "$OLD_KCS" "$KC" | { set --; while IFS= read -r k; do [ -n "$k" ] && set -- "$@" "$k"; done; security list-keychains -d user -s "$@"; }
"$HOST_PY" -I "$DESKTOP/scripts/dmg_brain.py" sign --app "$APP" --identity "$IDENTITY" --keychain "$KC" --work "$WORK"
"$HOST_PY" -I "$DESKTOP/scripts/dmg_brain.py" leaks --app "$APP"

step "4/5 $ZIPNAME"
( cd "$OUT" && ditto -c -k --keepParent Flick.app "$ZIPNAME" )
HASH="$(shasum -a 256 "$ZIP" | awk '{print $1}')"
echo "sha256 $HASH"
ln -f "$ZIP" "$FIXED"

step "5/5 release $TAG"
# A new release starts as a pre-release, which GitHub never serves as Latest: a release
# with only some platforms' files must not be what releases/latest serves.
gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1 ||
  gh release create "$TAG" --repo "$REPO" --title "Flick $VER" \
    --notes "Flick $VER. Mac: unzip $ZIPNAME and open Flick; it moves itself to Applications." \
    --prerelease --target "$SHA"
TAGSHA="$(tag_sha)"
[ "$TAGSHA" = "$SHA" ] || fail "tag $TAG is on ${TAGSHA:-nothing}, not on $SHA: nothing was uploaded"
write_sums() {
  rm -f "$WORK/$SUMS"
  if gh release view "$TAG" --repo "$REPO" --json assets --jq '.assets[].name' | grep -qx "$SUMS"; then
    gh release download "$TAG" --repo "$REPO" --pattern "$SUMS" --dir "$WORK" --clobber
  fi
  touch "$WORK/$SUMS"
  { grep -v -E "[[:space:]]\*?($(printf '%s|%s' "$ZIPNAME" "$FIXEDNAME" | sed 's/[.]/[.]/g'))\$" "$WORK/$SUMS" | grep -v '^[[:space:]]*$' || true
    printf '%s  %s\n' "$HASH" "$ZIPNAME" "$HASH" "$FIXEDNAME"; } > "$WORK/$SUMS.new"
  mv "$WORK/$SUMS.new" "$WORK/$SUMS"
}
write_sums
gh release upload "$TAG" "$ZIP" "$FIXED" "$WORK/$SUMS" --repo "$REPO" --clobber
# The Windows side may have replaced the sums at the same moment: check ours
# is there, and add it once more if not.
mkdir -p "$WORK/check"
gh release download "$TAG" --repo "$REPO" --pattern "$SUMS" --dir "$WORK/check" --clobber
if ! grep -qx "$HASH  $ZIPNAME" "$WORK/check/$SUMS" || ! grep -qx "$HASH  $FIXEDNAME" "$WORK/check/$SUMS"; then
  echo "$SUMS changed during the upload; adding this zip's lines again"
  write_sums
  gh release upload "$TAG" "$WORK/$SUMS" --repo "$REPO" --clobber
fi
echo "released $ZIPNAME and $FIXEDNAME on $REPO $TAG"
gh release view "$TAG" --repo "$REPO" --json isPrerelease,isDraft --jq '"pre-release: \(.isPrerelease), draft: \(.isDraft)"'
echo "Latest stays as it was. When every platform is on $TAG and checked:"
echo "  gh release edit $TAG --repo $REPO --prerelease=false --latest"
