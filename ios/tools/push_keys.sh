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
# Neither argv nor a file carries the key. Only Debug reads the child environment.
if [[ ${2:-} == --sim ]]; then
    SIMCTL_CHILD_FLICK_PROXY_KEY="$LITELLM_API_KEY" xcrun simctl launch --terminate-running-process "$1" "$bundle" >/dev/null 2>&1
else
    DEVICECTL_CHILD_FLICK_PROXY_KEY="$LITELLM_API_KEY" xcrun devicectl device process launch --terminate-existing --device "$1" "$bundle" >/dev/null 2>&1
fi
echo "Launched Flick. Check Settings for the saved key."
