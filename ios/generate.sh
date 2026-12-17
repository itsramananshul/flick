#!/bin/sh
set -eu
cd "$(dirname "$0")"
if command -v xcodegen >/dev/null; then
    exec xcodegen generate
fi
mkdir -p .build
if [ ! -x .build/xcodegen/bin/xcodegen ]; then
    curl -fsSL https://github.com/yonaskolb/XcodeGen/releases/download/2.49.1/xcodegen.zip -o .build/xcodegen.zip
    echo '85a9fc411a8d0c1679093b9cd56f6cc4d6b360758eb8a0819cc730e10730f63b  .build/xcodegen.zip' | shasum -a 256 -c -
    unzip -oq .build/xcodegen.zip -d .build
fi
exec .build/xcodegen/bin/xcodegen generate
