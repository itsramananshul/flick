#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
./generate.sh
export PATH="$PWD/.build/xcodegen/bin:$PATH"
if [[ ! -f vendor/iCTRL/Config/Local.xcconfig ]]; then
    ICTRL_BUNDLE_PREFIX="${ICTRL_BUNDLE_PREFIX:-dev.flick.remote}" vendor/iCTRL/Scripts/setup-signing.sh >/dev/null
fi
if [[ ! -f Config/Local.xcconfig ]]; then
    sed -n '/^DEVELOPMENT_TEAM = /p;s/^ICTRL_BUNDLE_PREFIX = /FLICK_BUNDLE_ID = /p' vendor/iCTRL/Config/Local.xcconfig > Config/Local.xcconfig
fi
cd vendor/iCTRL
cp iCTRLKit/BuildStamp.swift ../../.build/BuildStamp.original
trap 'cp ../../.build/BuildStamp.original iCTRLKit/BuildStamp.swift' EXIT
make ipa
