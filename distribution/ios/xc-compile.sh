#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$REPO_ROOT"

DOTNET_OUTPUT="$(./distribution/ios/get_dotnet.sh)"
if [[ -z "$DOTNET_OUTPUT" ]]; then
  echo "error: .NET SDK was not found." >&2
  exit 1
fi

DOTNET="$DOTNET_OUTPUT"
PROJECT="src/Ryujinx.Headless.SDL2/Ryujinx.Headless.SDL2.csproj"
EXPECTED_OUTPUT="src/Ryujinx.Headless.SDL2/bin/Release/net8.0/ios-arm64/native/Ryujinx.Headless.SDL2.dylib"
DESTINATION="src/MeloNX/MeloNX/Dependencies/Dynamic Libraries/Ryujinx.Headless.SDL2.dylib"

"$DOTNET" publish "$PROJECT" -c Release -r ios-arm64 \
  -p:ExtraDefineConstants=DISABLE_UPDATER --self-contained true

if [[ ! -s "$EXPECTED_OUTPUT" ]]; then
  echo "error: .NET publish completed without producing $EXPECTED_OUTPUT" >&2
  find src/Ryujinx.Headless.SDL2/bin/Release -type f -name '*.dylib' -print 2>/dev/null || true
  exit 1
fi

mkdir -p "$(dirname "$DESTINATION")"
cp "$EXPECTED_OUTPUT" "$DESTINATION"
xcrun --find lipo >/dev/null
lipo -verify_arch arm64 "$DESTINATION"
file "$DESTINATION"
echo "Prepared iOS native library: $DESTINATION"
