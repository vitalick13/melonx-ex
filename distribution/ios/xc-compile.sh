#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$REPO_ROOT"

PROJECT="$REPO_ROOT/src/Ryujinx.Headless.SDL2/Ryujinx.Headless.SDL2.csproj"
PUBLISH_DIR="$REPO_ROOT/src/Ryujinx.Headless.SDL2/bin/Release/net8.0/ios-arm64/publish"
DYLIB="$PUBLISH_DIR/Ryujinx.Headless.SDL2.dylib"

if ! DOTNET="$(./distribution/ios/get_dotnet.sh)"; then
    echo "error: .NET SDK not found. Install .NET 8 and the iOS workload." >&2
    exit 1
fi

if ! "$DOTNET" publish "$PROJECT" -c Release -r ios-arm64 -p:ExtraDefineConstants=DISABLE_UPDATER --self-contained true; then
    echo "warning: iOS native build failed; cleaning, restoring, and retrying once..." >&2
    "$DOTNET" clean "$PROJECT" -c Release
    "$DOTNET" restore "$PROJECT"
    "$DOTNET" publish "$PROJECT" -c Release -r ios-arm64 -p:ExtraDefineConstants=DISABLE_UPDATER --self-contained true
fi

if [[ ! -s "$DYLIB" ]]; then
    echo "error: iOS native build completed without producing $DYLIB" >&2
    exit 1
fi

echo "iOS native library built: $DYLIB"
