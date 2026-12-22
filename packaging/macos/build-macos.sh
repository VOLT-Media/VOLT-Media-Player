#!/usr/bin/env bash
# Builds the macOS release assets:
#   Volt-Player-<version>-macOS-universal.dmg      VOLT Player (WKWebView app)
#   Volt-Server-<version>-macOS-universal.tar.gz   VOLT Server (universal binary)
#
# Usage: packaging/macos/build-macos.sh <version> <build-number> <output-dir>
#
# The server needs target/universal/volt (lipo of the arm64 and x86_64 builds)
# and resources/web (cargo xtask web build) to exist already.
#
# Signing is optional. With MACOS_SIGN_IDENTITY set (a "Developer ID Application"
# identity in the default keychain) the app and server are signed with the
# hardened runtime; adding APPLE_ID, APPLE_TEAM_ID and APPLE_APP_PASSWORD also
# notarizes and staples the DMG. Without them the app is ad-hoc signed, which
# runs after the user right-clicks it and selects Open.
set -euo pipefail

version="$1"; build_number="$2"; output="$(mkdir -p "$3" && cd "$3" && pwd)"
repo="$(cd "$(dirname "$0")/../.." && pwd)"
work="$repo/.tmp/macos"
rm -rf "$work" && mkdir -p "$work"
identity="${MACOS_SIGN_IDENTITY:-}"

sign() { # sign <path> [entitlements]
  local args=(--force --timestamp --options runtime --sign "$identity")
  if [[ -z "$identity" ]]; then args=(--force --sign -); fi
  if [[ -n "${2:-}" ]]; then args+=(--entitlements "$2"); fi
  codesign "${args[@]}" "$1"
}

# ---------------------------------------------------------------- Player app
xcodebuild -project "$repo/client/apps/apple-web/Volt.xcodeproj" -scheme Volt \
  -configuration Release -destination 'generic/platform=macOS' \
  -derivedDataPath "$work/DerivedData" \
  ARCHS="arm64 x86_64" ONLY_ACTIVE_ARCH=NO \
  MARKETING_VERSION="$version" CURRENT_PROJECT_VERSION="$build_number" \
  CODE_SIGNING_ALLOWED=NO build
app="$work/DerivedData/Build/Products/Release/Volt.app"
[[ -d "$app" ]] || { echo "Volt.app was not produced" >&2; exit 1; }
sign "$app" "$repo/client/apps/apple-web/Volt/Volt.entitlements"
codesign --verify --deep --strict "$app"
lipo -archs "$app/Contents/MacOS/Volt"

stage="$work/dmg"
mkdir -p "$stage"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
find "$repo" -maxdepth 1 -name 'LICENSE*' -exec cp {} "$stage/" \;
dmg="$output/Volt-Player-$version-macOS-universal.dmg"
hdiutil create -volname "VOLT Player" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
if [[ -n "$identity" ]]; then sign "$dmg"; fi
if [[ -n "$identity" && -n "${APPLE_ID:-}" && -n "${APPLE_TEAM_ID:-}" && -n "${APPLE_APP_PASSWORD:-}" ]]; then
  xcrun notarytool submit "$dmg" --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" \
    --password "$APPLE_APP_PASSWORD" --wait
  xcrun stapler staple "$dmg"
fi

# ---------------------------------------------------------------- Server
server="$work/Volt-Server"
mkdir -p "$server/resources" "$server/tools/meilisearch"
install -m 0755 "$repo/target/universal/volt" "$server/volt"
cp -R "$repo/resources/web" "$server/resources/web"
cp -R "$repo/resources/media-fixtures" "$server/resources/media-fixtures"
cp "$repo/resources/web/THIRD-PARTY-NOTICES.txt" "$server/"
find "$repo" -maxdepth 1 -name 'LICENSE*' -exec cp {} "$server/" \;
python3 -I "$repo/tools/fetch-meilisearch.py" macos-aarch64 "$server/tools/meilisearch"
python3 -I "$repo/tools/fetch-meilisearch.py" macos-x86_64 "$server/tools/meilisearch"
for arch in aarch64 x86_64; do
  python3 -I "$repo/tools/fetch-media-tools.py" "macos-$arch" "$work/media-tools/$arch"
done
media_tools="$server/resources/media-tools"
mkdir -p "$media_tools"
cp -R "$work/media-tools/aarch64/licenses" "$media_tools/"
for tool in ffmpeg ffprobe; do
  lipo -create -output "$media_tools/$tool" "$work"/media-tools/{aarch64,x86_64}/$tool
done
cat > "$server/start-volt-server.command" <<'SH'
#!/bin/sh
# Starts VOLT Server on port 7070 and keeps its data in your user Library.
here="$(cd "$(dirname "$0")" && pwd)"
data="${VOLT_DATA_DIR:-$HOME/Library/Application Support/VOLT/Server}"
mkdir -p "$data"
export VOLT_DATABASE_PATH="${VOLT_DATABASE_PATH:-$data/volt.sqlite3}"
export VOLT_SEARCH_DATA_DIR="${VOLT_SEARCH_DATA_DIR:-$data/search/meili}"
export VOLT_PLAYBACK_HLS_ROOT_DIR="${VOLT_PLAYBACK_HLS_ROOT_DIR:-$data/playback/hls}"
export VOLT_SUBTITLE_ARTIFACTS_DIR="${VOLT_SUBTITLE_ARTIFACTS_DIR:-$data/artifacts/subtitles}"
export VOLT_TRICKPLAY_ARTIFACTS_DIR="${VOLT_TRICKPLAY_ARTIFACTS_DIR:-$data/artifacts/trickplay}"
export VOLT_WEB_ASSET_DIR="$here/resources/web"
export VOLT_SMG_BASE_URL="${VOLT_SMG_BASE_URL-https://smg.scryer.media/}"
export VOLT_MEDIA_FIXTURE_DIR="$here/resources/media-fixtures"
export VOLT_MEDIA_TOOLS_BUNDLE_DIR="${VOLT_MEDIA_TOOLS_BUNDLE_DIR:-$here/resources/media-tools}"
# Where Homebrew puts programs, which is not always on the PATH.
export PATH="$PATH:/opt/homebrew/bin:/usr/local/bin"
cd "$data"
echo "VOLT Server: open http://127.0.0.1:${VOLT_PORT:-7070}/admin/ to set it up."
exec "$here/volt" serve --listen "0.0.0.0:${VOLT_PORT:-7070}"
SH
chmod +x "$server/start-volt-server.command"
cat > "$server/Read me.txt" <<'TXT'
Double-click start-volt-server.command (or run it in Terminal) to start VOLT Server on port 7070.
Then open http://127.0.0.1:7070/admin/ to create the owner account and add libraries.
Data is kept in ~/Library/Application Support/VOLT/Server. Set VOLT_PORT to use another port.
FFmpeg, which reads and converts media, is included in resources/media-tools. It is a separate
program under the GNU GPL: see resources/media-tools/licenses.
If macOS blocks the download, run: xattr -dr com.apple.quarantine <this folder>
TXT
for binary in "$server/volt" "$server"/tools/meilisearch/* "$media_tools"/ff*; do sign "$binary"; done
tar -C "$work" -czf "$output/Volt-Server-$version-macOS-universal.tar.gz" Volt-Server
ls -l "$output"
