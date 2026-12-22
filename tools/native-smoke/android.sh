#!/usr/bin/env bash
# Installs one flavour on the running emulator and drives it: android.sh <mobile|television> <apk> <out-dir>
set -euo pipefail
flavor="$1"; apk="$2"; out="$3"; here="$(cd "$(dirname "$0")" && pwd)"
package=app.volt.media; [[ $flavor == television ]] && package=app.volt.media.tv
activity="$package/app.volt.media.PlayerActivity"; log="$out/$flavor.log"
mkdir -p "$out"
python3 "$here/smoke_server.py" --port 7199 --log "$log" & server=$!
finish() { adb exec-out screencap -p > "$out/$flavor-last.png" || true
  adb logcat -d > "$out/$flavor-logcat.txt" || true; kill $server; }
trap finish EXIT
expect() { bash "$here/expect.sh" "$log" "$@"; }
alive() { adb shell pidof "$package" > /dev/null || { echo "::error::$flavor: the app is not running after: $1"; exit 1; }; }

adb reverse tcp:7199 tcp:7199
adb uninstall "$package" > /dev/null 2>&1 || true
adb install -r "$apk"
adb logcat -c

echo "== First run: type the server address, press Enter"
adb shell am start -W -n "$activity"
sleep 4
adb exec-out screencap -p > "$out/$flavor-setup.png"
adb shell input text "http://127.0.0.1:7199"
adb shell input keyevent KEYCODE_ENTER
expect 60 "page cookie=no"
if [[ $flavor == television ]]; then
  expect 30 "native-profile ok"; expect 60 "native-playing"; expect 30 "native-ended"
  expect 30 "native-seek-to-end-finished"
else
  expect 60 "web-playing"; expect 30 "web-ended"
fi
adb exec-out screencap -p > "$out/$flavor-player.png"

echo "== A theme change must not restart the player"
pages=$(grep -c "^page" "$log")
adb shell cmd uimode night yes; sleep 3; adb shell cmd uimode night no; sleep 3
[[ $(grep -c "^page" "$log") == "$pages" ]] || { echo "::error::$flavor: a theme change reloaded the player"; exit 1; }

echo "== Home, killed in the background, reopened: still signed in"
adb shell input keyevent KEYCODE_HOME; sleep 2
adb shell am force-stop "$package"
adb shell am start -W -n "$activity"
expect 60 "page cookie=yes"

echo "== The page's process is killed for memory: the app stays and recovers"
adb root > /dev/null 2>&1 || true; adb wait-for-device; adb reverse tcp:7199 tcp:7199
renderer=$(adb shell ps -A | tr -d '\r' | awk '/sandboxed_process/ {print $2}')
if [[ -n "$renderer" ]] && adb shell kill -9 $renderer; then
  sleep 4; alive "the page's process was killed"
  adb exec-out screencap -p > "$out/$flavor-recovery.png"
  adb shell input keyevent KEYCODE_ENTER
  expect 60 "page cookie=yes" 2
else echo "::warning::$flavor: could not kill the page's process on this image"; fi
! adb logcat -d | grep -A12 "FATAL EXCEPTION" || { echo "::error::$flavor crashed"; exit 1; }
