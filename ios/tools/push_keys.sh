#!/bin/bash
set +x
set -euo pipefail
cd "$(dirname "$0")/.."
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
: "${LITELLM_API_KEY:?Export LITELLM_API_KEY before running this script}"
: "${1:?Pass a device identifier or a simulator identifier with --sim as the second argument}"
bundle=dev.flick.remote
if [[ -f Config/Local.xcconfig ]]; then
    bundle=$(awk '/^FLICK_BUNDLE_ID = / {print $3;exit}' Config/Local.xcconfig)
fi
# The app saves the key for this address, so without one there is nothing to save it for.
server=$(awk '/^FLICK_MODEL_SERVER *=/ {sub(/^[^=]*= */, ""); sub(/ *\/\/.*/, ""); print; exit}' Config/Local.xcconfig 2>/dev/null || true)
if [[ -z $server || $server == *: ]]; then
    echo "No key saved: set FLICK_MODEL_SERVER = models.example.com (your server, without https://) in ios/Config/Local.xcconfig, then build and install Flick again." >&2
    exit 1
fi
# Neither argv nor a file carries the key. Only Debug reads the child environment.
if [[ ${2:-} == --sim ]]; then
    SIMCTL_CHILD_FLICK_PROXY_KEY="$LITELLM_API_KEY" xcrun simctl launch --terminate-running-process "$1" "$bundle" >/dev/null 2>&1
else
    DEVICECTL_CHILD_FLICK_PROXY_KEY="$LITELLM_API_KEY" xcrun devicectl device process launch --terminate-existing --device "$1" "$bundle" >/dev/null 2>&1
fi
echo "Launched Flick. Check Settings for the saved key."
