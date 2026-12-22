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
serve() { log="$out/$1.log"; shift; python3 "$here/smoke_server.py" --log "$log" "$@" & server=$!; n=0; }
expect() { bash "$here/expect.sh" "$log" "$@" || failed=1; }
# The first launch also watches a live channel: join it, go back, and carry on after a long pause.
expect_live() { # expect_live [simctl spawn <device>]
  [[ $n == 1 ]] || return 0
  bash "$here/expect.sh" "$log" 60 "native-live-joined now" || { failed=1; player_problems "$@"; }
  expect 30 "native-live-advanced"; expect 15 "native-live-went-back ok"
  expect 50 "native-live-resumed"
}
# A simulator's first launch can outlast the app's own page timeout, so start the app again then.
open_app() { # open_app <pages expected in the log>
  for attempt in 1 2 3 4 5; do
    xcrun simctl launch --terminate-running-process "$device" app.volt.media "${arguments[@]}"
    for ((i = 0; i < 90; i++)); do [[ $(grep -c "^page" "$log") -ge $1 ]] && return; sleep 1; done
    echo "the app has not opened its page yet (attempt $attempt)"
  done
}
# Shows why the app could not ask for alerts, if that happened.
alert_problems() { # alert_problems [simctl spawn <device>]
  "$@" log show --last 5m --style compact --predicate 'subsystem == "app.volt.media"' 2> /dev/null | grep "alerts" || true
}
# Shows what the player and Apple's media services did, when a broadcast did not start.
player_problems() { # player_problems [simctl spawn <device>]
  echo "The player's own log:"
  "$@" log show --last 2m --style compact --predicate 'subsystem == "app.volt.media" AND category == "player"' 2> /dev/null || true
  echo "Apple's media services:"
  "$@" log show --last 2m --style compact --predicate 'subsystem == "com.apple.coremedia" AND (messageType == error OR messageType == fault)' 2> /dev/null \
    | cut -c1-300 | tail -80 || true
}
# Alerts are on, as if the page had turned them on, so the app asks for them at launch.
arguments=(-voltServerAddress http://127.0.0.1:7199 -voltAlertsServer http://127.0.0.1:7199 -voltAlertsKey smoke-key)

echo "== Unit tests"
xcodebuild test -project "$project" -scheme Volt -destination "platform=macOS" -derivedDataPath "$build" \
  CODE_SIGN_IDENTITY=- CODE_SIGNING_REQUIRED=NO > "$out/tests.log" 2>&1 \
  || { grep -E "error:|failed|Failing" "$out/tests.log" | sort -u | head -60 || tail -50 "$out/tests.log"; failed=1; }
grep -E "Executed [0-9]+ tests" "$out/tests.log" | tail -1 || true

make "platform=macOS"
echo "== macOS"
"$build/Build/Products/Debug/Volt.app/Contents/MacOS/Volt" & app=$!
sleep 6; screencapture -x "$out/macos-setup.png" || true
kill $app; wait $app 2>/dev/null || true
serve macos
for cookie in no yes; do
  "$build/Build/Products/Debug/Volt.app/Contents/MacOS/Volt" "${arguments[@]}" & app=$!
  n=$((n + 1)); expect 60 "page cookie=$cookie"; expect 30 "feed smoke-key" $n; expect_live command; expect 60 "native-started-at (9|10)" $n
  expect 5 "media cookie=yes"; expect 30 "native-position 1[46] " $n; sleep 1
  screencapture -x "$out/macos-$cookie.png" || true
  kill $app; wait $app 2>/dev/null || true
done
alert_problems command
kill $server

make "generic/platform=iOS Simulator"
for kind in iPhone iPad; do
  echo "== $kind"
  device=$(xcrun simctl list devices available | grep -E "^ +$kind" | head -1 | grep -oE '[0-9A-F-]{36}')
  xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" > /dev/null
  xcrun simctl install "$device" "$build/Build/Products/Debug-iphonesimulator/Volt.app"
  xcrun simctl launch "$device" app.volt.media
  sleep 15; xcrun simctl io "$device" screenshot "$out/$kind-setup.png" || true
  xcrun simctl terminate "$device" app.volt.media || true
  serve "$kind"
  for cookie in no yes; do
    n=$((n + 1)); open_app $n; expect 1 "page cookie=$cookie"; expect 30 "feed smoke-key" $n; expect_live xcrun simctl spawn "$device"; expect 90 "native-started-at (9|10)" $n
    expect 5 "media cookie=yes"; expect 30 "native-position 14 visible" $n
    xcrun simctl io "$device" screenshot "$out/$kind-$cookie.png" || true
    # Another app comes to the front: the film and the page following it carry on.
    seen=$(grep -c "native-position .* hidden" "$log" || true)
    xcrun simctl launch "$device" com.apple.mobilesafari
    expect 60 "native-position .* hidden" $((seen + 5))
    # The next title starts there too.
    expect 60 "native-started-at 40" $n; expect 60 "native-position .* hidden next" $((n * 4))
    xcrun simctl terminate "$device" app.volt.media
  done
  alert_problems xcrun simctl spawn "$device"
  kill $server

  echo "== $kind: download, watch without the server, report afterwards"
  serve "$kind-downloads" --downloads
  open_app 1
  expect 90 "download episode:1 done"; expect 60 "download episode:2 done"
  expect 1 "file b from the start, breaking off"; expect 1 "file b from the middle"; expect 10 "file b released"
  kill $server; wait $server 2>/dev/null || true
  # The short episode ends by itself, and the next one follows in the same player.
  xcrun simctl launch --terminate-running-process "$device" app.volt.media "${arguments[@]}" -voltPlayDownload episode:1
  sleep 5; xcrun simctl io "$device" screenshot "$out/$kind-downloads.png" || true
  sleep 30; xcrun simctl io "$device" screenshot "$out/$kind-offline.png" || true
  serve "$kind-downloads" --downloads --append
  pages=$(grep -c "^page" "$log"); open_app $((pages + 1))
  expect 30 "offline-watched episode:1 1 of 1"; expect 10 "offline-watched episode:2 [1-9][0-9]* of 90"
  kill $server; xcrun simctl shutdown "$device"
done
exit $failed
