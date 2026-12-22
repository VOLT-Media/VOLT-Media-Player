#!/usr/bin/env bash
# TEMPORARY: opens a live channel on fresh iPad simulators over and over, and shows why it hangs.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; project="$here/../../client/apps/apple-web/Volt.xcodeproj"
out="$1"; mkdir -p "$out"; build="$(mktemp -d)"
xcodebuild -project "$project" -scheme Volt -configuration Debug -destination "generic/platform=iOS Simulator" \
  -derivedDataPath "$build" CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO build > "$out/build.log" 2>&1 \
  || { grep -E "error:|failed" "$out/build.log"; exit 1; }
device=$(xcrun simctl list devices available | grep -E "^ +iPad" | head -1 | grep -oE '[0-9A-F-]{36}')
end=$((SECONDS + 2000)); cycle=0; hangs=0; good=0
while [[ $SECONDS -lt $end ]]; do
  cycle=$((cycle + 1)); echo "== boot $cycle at $SECONDS"
  xcrun simctl shutdown "$device" 2> /dev/null; xcrun simctl erase "$device"
  xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" > /dev/null
  xcrun simctl install "$device" "$build/Build/Products/Debug-iphonesimulator/Volt.app"
  for launch in 1; do
    log="$out/$cycle-$launch.log"; python3 "$here/smoke_server.py" --log "$log" & server=$!
    sleep 1; xcrun simctl launch --terminate-running-process "$device" app.volt.media -voltServerAddress http://127.0.0.1:7199 > /dev/null
    for ((i = 0; i < 90; i++)); do grep -q "^.*page cookie" "$log" && break; sleep 1; done
    for ((i = 0; i < 70; i++)); do grep -q "native-live-joined" "$log" && break; sleep 1; done
    if ! grep -q "page cookie" "$log"; then echo "NO PAGE $cycle-$launch $(uptime)"
    elif grep -q "RELOAD" "$log" || ! grep -q "native-live-joined" "$log"; then
      hangs=$((hangs + 1)); echo "HANG $cycle-$launch"; cut -c1-420 "$log"
      echo "-- system log"
      xcrun simctl spawn "$device" log show --last 90s --info --style compact --predicate 'process == "mediaserverd" OR process == "mediaplaybackd" OR subsystem == "com.apple.coremedia" OR (process == "ReportCrash")' 2> /dev/null \
        | cut -c1-300 | head -400
      echo "-- processes"; ps aux | grep -iE "media(server|playback)d|Volt.app" | cut -c1-160; uptime
    else good=$((good + 1)); uptime; echo "ok $cycle-$launch: $(grep -n 'live playlist' "$log" | wc -l) playlists"
      [[ $good == 1 ]] && cut -c1-420 "$log"
    fi
    xcrun simctl terminate "$device" app.volt.media; kill $server; wait $server 2> /dev/null
  done
  echo "== so far: $hangs hangs, $good ok"
done
