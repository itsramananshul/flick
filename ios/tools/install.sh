#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
: "${1:?Pass the connected iPhone identifier from xcrun devicectl list devices}"
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
tools/build_runner.sh
prefix=$(awk '/^ICTRL_BUNDLE_PREFIX = / {print $3;exit}' vendor/iCTRL/Config/Local.xcconfig)
xcodebuild -jobs 2 -project Flick.xcodeproj -scheme Flick -configuration Debug \
    -destination "generic/platform=iOS" -derivedDataPath .build/Device -allowProvisioningUpdates build
xcrun devicectl device install app --device "$1" vendor/iCTRL/iCTRLUITests-Runner.ipa
xcrun devicectl device install app --device "$1" .build/Device/Build/Products/Debug-iphoneos/Flick.app
xcrun devicectl device process launch --device "$1" "$prefix.ictrl.uitests.xctrunner"
# The brain can only launch the runner installed here. Never accept a
# device identifier or bundle name supplied by a network request.
if [[ "${FLICK_PHONE_KEEPER:-1}" == 1 && "$1" =~ ^[A-Fa-f0-9][A-Fa-f0-9-]{15,39}$ && "$prefix" =~ ^[A-Za-z0-9.-]+$ ]]; then
    (
        umask 077
        mkdir -p "$HOME/.flick/link"
        config=$(mktemp "$HOME/.flick/link/runner.XXXXXX")
        printf '{"udid":"%s","bundle":"%s.ictrl.uitests.xctrunner"}\n' "$1" "$prefix" >"$config"
        mv "$config" "$HOME/.flick/link/runner.json"
    )
    echo "Flick will check this runner while the desktop brain runs. Remove ~/.flick/link/runner.json to disable."
fi
echo "Allow runner notifications, then open Flick. Pair only on first setup."
