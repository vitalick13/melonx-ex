#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PROJECT="$REPO_ROOT/src/Ryujinx.Headless.SDL2/Ryujinx.Headless.SDL2.csproj"
PUBLISH_DIR="$REPO_ROOT/src/Ryujinx.Headless.SDL2/bin/Release/net8.0/ios-arm64/publish"
DYLIB="$PUBLISH_DIR/Ryujinx.Headless.SDL2.dylib"
DESTINATION_DIR="$REPO_ROOT/src/MeloNX/MeloNX/Dependencies/Dynamic Libraries"

DOTNET="${DOTNET:-dotnet}"
if ! command -v "$DOTNET" >/dev/null 2>&1; then
    echo "error: .NET SDK not found. Install the .NET 8 SDK and the iOS workload." >&2
    exit 1
fi

"$DOTNET" clean "$PROJECT" -c Release
"$DOTNET" restore "$PROJECT"
"$DOTNET" publish "$PROJECT" -c Release -r ios-arm64 -p:ExtraDefineConstants=DISABLE_UPDATER --self-contained true

if [[ ! -s "$DYLIB" ]]; then
    echo "error: expected native library was not produced: $DYLIB" >&2
    exit 1
fi

mkdir -p "$DESTINATION_DIR"
install -m 755 "$DYLIB" "$DESTINATION_DIR/Ryujinx.Headless.SDL2.dylib"
echo "iOS native library copied to: $DESTINATION_DIR/Ryujinx.Headless.SDL2.dylib"
