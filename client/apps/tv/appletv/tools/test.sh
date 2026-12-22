#!/usr/bin/env bash
# Tests the Apple TV app on a Mac: test.sh <volt program> <empty folder for screenshots and logs>
# Runs the tests without a screen, then the remote-control tests in an Apple TV simulator,
# both against a real server.
set -uo pipefail
app="$(cd "$(dirname "$0")/.." && pwd)"; volt="$1"; mkdir -p "$2"; out="$(cd "$2" && pwd)"; build="$out/build"; failed=0
problems() { grep -E "error:|failed|Failing" "$1" | sort -u | head -60 || true; }

python3 "$app/tools/test_server.py" "$volt" "$(mktemp -d)" > "$out/server.log" 2>&1 & server=$!
trap 'kill $server' EXIT

xcodebuild build-for-testing -project "$app/VoltTV.xcodeproj" -scheme VoltTV -destination "generic/platform=tvOS Simulator" \
  -derivedDataPath "$build" CODE_SIGN_IDENTITY=- > "$out/build.log" 2>&1 || { problems "$out/build.log"; tail -30 "$out/build.log"; exit 1; }
grep "warning:.*appletv/" "$out/build.log" | sort -u || true

for ((i = 0; i < 120; i++)); do grep -q "^ready" "$out/server.log" && break; sleep 1; done
grep -q "^ready" "$out/server.log" || { cat "$out/server.log"; exit 1; }

echo "== Without a screen"
VOLT_TEST_SERVER=http://127.0.0.1:7199 swift test --package-path "$app" --scratch-path "$out/core" > "$out/core.log" 2>&1 || { problems "$out/core.log"; failed=1; }
grep -E "Executed [0-9]+ tests" "$out/core.log" | tail -1

echo "== With the remote"
device=$(xcrun simctl list devices available | grep "Apple TV" | grep -oE '[0-9A-F-]{36}' | head -1)
xcrun simctl boot "$device"; xcrun simctl bootstatus "$device" > /dev/null
mkdir -p "$out/screenshots"
TEST_RUNNER_VOLT_SCREENSHOTS="$out/screenshots" xcodebuild test-without-building -project "$app/VoltTV.xcodeproj" -scheme VoltTV \
  -destination "id=$device" -derivedDataPath "$build" ${ONLY:+-only-testing:VoltTVUITests/RemoteTests/$ONLY} > "$out/remote.log" 2>&1 || { problems "$out/remote.log"; failed=1; }
grep -E "^Test Case.*(passed|failed)|Executed [0-9]+ tests" "$out/remote.log" | sort -u
exit $failed
