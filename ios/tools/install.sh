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
echo "Allow runner notifications, then open Flick on the phone to pair."
