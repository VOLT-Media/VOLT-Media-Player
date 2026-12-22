#!/usr/bin/env bash
# Builds the Apple app and opens it on this Mac, an iPhone and an iPad simulator: apple.sh <out-dir>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; project="$here/../../client/apps/apple-web/Volt.xcodeproj"
out="$1"; mkdir -p "$out"; build="$(mktemp -d)"; failed=0
make() { # make <destination>
  xcodebuild -project "$project" -scheme Volt -configuration Debug -destination "$1" \
    -derivedDataPath "$build" CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO build > "$out/build.log" 2>&1 \
    || { grep -E "error:|failed" "$out/build.log" || tail -50 "$out/build.log"; exit 1; }
  grep "warning:.*apple-web" "$out/build.log" | sort -u || true
}
serve() { log="$out/$1.log"; python3 "$here/smoke_server.py" --log "$log" & server=$!; n=0; }
expect() { bash "$here/expect.sh" "$log" "$@" || failed=1; }
arguments=(-voltServerAddress http://127.0.0.1:7199)

make "platform=macOS"
echo "== macOS"
serve macos
for cookie in no yes; do
  "$build/Build/Products/Debug/Volt.app/Contents/MacOS/Volt" "${arguments[@]}" & app=$!
  n=$((n + 1)); expect 60 "page cookie=$cookie"; expect 40 "web-playing" $n; sleep 3
  screencapture -x "$out/macos-$cookie.png" || true
  kill $app; wait $app 2>/dev/null || true
done
kill $server

make "generic/platform=iOS Simulator"
for kind in iPhone iPad; do
  echo "== $kind"
  device=$(xcrun simctl list devices available | grep -E "^ +$kind" | head -1 | grep -oE '[0-9A-F-]{36}')
  xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" > /dev/null
  xcrun simctl install "$device" "$build/Build/Products/Debug-iphonesimulator/Volt.app"
  serve "$kind"
  for cookie in no yes; do
    xcrun simctl launch "$device" app.volt.media "${arguments[@]}"
    n=$((n + 1)); expect 90 "page cookie=$cookie"; expect 60 "web-playing" $n; sleep 3
    xcrun simctl io "$device" screenshot "$out/$kind-$cookie.png" || true
    xcrun simctl terminate "$device" app.volt.media
  done
  kill $server; xcrun simctl shutdown "$device"
done
exit $failed
