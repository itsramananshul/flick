#!/bin/sh
# Build Flick.app and FixtureApp.app into app/build.noindex/. The .noindex
# suffix keeps Spotlight out, so these test builds never show up in Spotlight
# or Launchpad beside the installed /Applications/Flick.app, and a build here
# never moves itself into Applications (FlickCore/Install.swift).
#
#   scripts/bundle.sh                  release build, ad-hoc signature
#   FLICK_CONFIG=debug scripts/bundle.sh debug build (faster, smaller disk use)
#   FLICK_SIGN_ID="Developer ID Application: Name (TEAMID)" scripts/bundle.sh
#                                      Developer ID signature with hardened runtime
#                                      and a secure timestamp (ready to notarize)
#   FLICK_LOCAL_SIGN=1 scripts/bundle.sh
#                                      stable self-signed identity from
#                                      local-identity.sh, so macOS keeps the app's
#                                      privacy permissions across rebuilds (this Mac only)
#
# The app's version is the repository's VERSION file (FLICK_VERSION overrides it).
#
# Notarization is a separate, manual step (xcrun notarytool); this script never
# uploads anything.
set -eu
cd "$(dirname "$0")/.."

CONFIG="${FLICK_CONFIG:-release}"
VERSION="${FLICK_VERSION:-$(tr -d ' \n\r' < ../../VERSION)}"
case "$VERSION" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) echo "error: VERSION must be MAJOR.MINOR.PATCH, found '$VERSION'" >&2; exit 1 ;;
esac
SIGN_ID="${FLICK_SIGN_ID:-}"
# FLICK_BUILD_OUT puts the apps elsewhere (a release build beside the installed one).
OUT="${FLICK_BUILD_OUT:-build.noindex}"
# A secure timestamp needs a certificate Apple's timestamp server accepts; a local one has none.
TIMESTAMP="--timestamp"
SIGN_KC=""
# The user's keychain search list, one path per line, without the quotes
# `security list-keychains` prints around each.
keychains() { security list-keychains -d user | sed -e 's/^[[:space:]]*"//' -e 's/"[[:space:]]*$//'; }
# Set the search list to the paths on stdin, each one argument (never eval).
set_keychains() {
  set --
  while IFS= read -r kc; do
    [ -n "$kc" ] && set -- "$@" "$kc"
  done
  security list-keychains -d user -s "$@"
}
if [ -z "$SIGN_ID" ] && [ "${FLICK_LOCAL_SIGN:-0}" = 1 ]; then
  # Read before local-identity.sh: creating its keychain adds it to the list.
  OLD_KCS="$(keychains)"
  trap 'printf "%s\n" "$OLD_KCS" | set_keychains' EXIT
  SIGN_ID="$(scripts/local-identity.sh)"
  TIMESTAMP="--timestamp=none"
  SIGN_KC="$HOME/Library/Keychains/flick-signing.keychain-db"
  # codesign only finds identities on the user's keychain search list, so add
  # the signing keychain while this script runs; the trap puts the list back.
  printf '%s\n%s\n' "$OLD_KCS" "$SIGN_KC" | set_keychains
fi

sign() {
  if [ -n "$SIGN_KC" ]; then codesign --keychain "$SIGN_KC" "$@"; else codesign "$@"; fi
}

echo "==> swift build -c $CONFIG (FlickApp, FixtureApp, flick-client)"
swift build --build-system native -j 2 -c "$CONFIG" --product FlickApp
swift build --build-system native -j 2 -c "$CONFIG" --product FixtureApp
swift build --build-system native -j 2 -c "$CONFIG" --product flick-client
BIN="$(swift build --build-system native -j 2 -c "$CONFIG" --show-bin-path)"

make_app() {
  name="$1"; exe="$2"; plist="$3"; ents="$4"; icon="${5:-}"
  app="$OUT/$name.app"
  rm -rf "$app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  cp "$BIN/$exe" "$app/Contents/MacOS/$name"
  cp "$plist" "$app/Contents/Info.plist"
  # The repository's VERSION is the app's version (Windows reads the same file).
  if [ "$name" = Flick ]; then
    plutil -replace CFBundleShortVersionString -string "$VERSION" "$app/Contents/Info.plist"
  fi
  if [ -n "$icon" ]; then
    cp Resources/Flick-white.svg "$app/Contents/Resources/"
    cp "$icon" "$app/Contents/Resources/$(basename "$icon")"
  fi
  cp ../LICENSE "$app/Contents/Resources/LICENSE"
  printf 'APPL????' > "$app/Contents/PkgInfo"
  if [ -n "$SIGN_ID" ]; then
    sign --force --options runtime "$TIMESTAMP" --entitlements "$ents" --sign "$SIGN_ID" "$app"
  else
    codesign --force --options runtime --entitlements "$ents" --sign - "$app"
  fi
  codesign --verify --strict "$app"
  echo "    built $app ($(codesign -dv "$app" 2>&1 | grep -E '^(Identifier|Signature)' | tr '\n' ' '))"
}

mkdir -p "$OUT" build.noindex
swift scripts/make_icon.swift
make_app "Flick" FlickApp Resources/Flick-Info.plist Resources/Flick.entitlements build.noindex/AppIcon.icns
make_app "FixtureApp" FixtureApp Resources/FixtureApp-Info.plist Resources/FixtureApp.entitlements
# Headless client next to the apps, same signature.
cp "$BIN/flick-client" "$OUT/flick-client"
if [ -n "$SIGN_ID" ]; then
  sign --force --options runtime "$TIMESTAMP" --sign "$SIGN_ID" "$OUT/flick-client"
else
  codesign --force --options runtime --sign - "$OUT/flick-client"
fi

plutil -lint "$OUT/Flick.app/Contents/Info.plist" "$OUT/FixtureApp.app/Contents/Info.plist" >/dev/null
echo "==> done: $OUT/Flick.app $OUT/FixtureApp.app $OUT/flick-client"
if [ -z "$SIGN_ID" ]; then
  echo "    ad-hoc signed; set FLICK_SIGN_ID to sign with a Developer ID (then notarize with xcrun notarytool)"
  echo "    rebuilding drops macOS permissions; FLICK_LOCAL_SIGN=1 (make app-stable) keeps them"
fi
