#!/usr/bin/env bash
# Installs one flavour on the running emulator and drives it: android.sh <mobile|television> <apk> <out-dir>
set -euo pipefail
flavor="$1"; apk="$2"; out="$3"; here="$(cd "$(dirname "$0")" && pwd)"
package=app.volt.media; [[ $flavor == television ]] && package=app.volt.media.tv
activity="$package/app.volt.media.PlayerActivity"; log="$out/$flavor.log"
mkdir -p "$out"
python3 "$here/smoke_server.py" --port 7199 --log "$log" & server=$!
finish() {
  adb exec-out screencap -p > "$out/$flavor-last.png" || true
  adb logcat -d > "$out/$flavor-logcat.txt" || true
  adb shell dumpsys activity exit-info "$package" > "$out/$flavor-exits.txt" || true
  kill $server
}
trap finish EXIT
expect() { bash "$here/expect.sh" "$log" "$@"; }
alive() {
  adb shell pidof "$package" > /dev/null && return
  # WebView borrows fonts from Google Play services, which restarts itself on a new emulator
  # and takes every app that uses it along. That is not the app's failure, so open it again.
  if adb shell dumpsys activity exit-info "$package" | grep -m1 "reason=" | grep -q "DEPENDENCY DIED"; then
    echo "::warning::$flavor: Android ended the app because Play services restarted; opening it again"
    adb shell am start -W -n "$activity"; return
  fi
  echo "::error::$flavor: the app is not running after: $1"; exit 1
}

adb reverse tcp:7199 tcp:7199
adb uninstall "$package" > /dev/null 2>&1 || true
adb install -r "$apk"
[[ $flavor == mobile ]] && adb shell pm grant "$package" android.permission.POST_NOTIFICATIONS
adb logcat -c

echo "== First run: type the server address, press Enter"
adb shell am start -W -n "$activity"
sleep 4
adb exec-out screencap -p > "$out/$flavor-setup.png"
# A busy emulator can swap typed letters, so read the address back before pressing Enter.
for attempt in 1 2 3 4 5; do
  adb shell input text "http://127.0.0.1:7199"; sleep 1
  adb shell uiautomator dump /sdcard/setup.xml > /dev/null 2>&1 || true
  adb shell cat /sdcard/setup.xml 2> /dev/null | grep -q 'text="http://127.0.0.1:7199"' && break
  [[ $attempt == 5 ]] && { echo "::error::$flavor: could not type the server address"; exit 1; }
  echo "typed text did not match, trying again"
  adb shell input keyevent KEYCODE_MOVE_END; adb shell input keyevent $(printf 'KEYCODE_DEL %.0s' {1..40})
done
adb shell input keyevent KEYCODE_ENTER
expect 60 "page cookie=no"
expect 30 "native-profile ok"; expect 60 "native-playing"; expect 30 "native-ended"
expect 30 "native-seek-to-end-finished"
echo "== A live channel: join it, go back, and carry on after a long pause"
expect 30 "native-live-joined now"; expect 30 "native-live-advanced"; expect 15 "native-live-went-back ok"
adb exec-out screencap -p > "$out/$flavor-live.png"
expect 50 "native-live-resumed"
if [[ $flavor == mobile ]]; then
  expect 30 "native-started-at (9|10)"; expect 5 "media cookie=yes"; expect 30 "native-position .* visible" 2
fi
adb exec-out screencap -p > "$out/$flavor-player.png"

if [[ $flavor == mobile ]]; then
  echo "== Home and screen off: keeps playing, with lock-screen controls"
  state() { adb shell dumpsys media_session | tr -d '\r' | grep -A25 "$package" || true; }
  adb shell input keyevent KEYCODE_HOME
  expect 30 "native-position .* hidden" 3
  adb shell input keyevent KEYCODE_SLEEP; sleep 2
  state > "$out/$flavor-media-session.txt"
  adb shell dumpsys activity services "$package" | tr -d '\r' > "$out/$flavor-services.txt"
  grep -q "Smoke film" "$out/$flavor-media-session.txt" || { echo "::error::the lock screen has no title"; cat "$out/$flavor-media-session.txt"; exit 1; }
  grep -q "isForeground=true" "$out/$flavor-services.txt" || { echo "::error::playback is not a foreground service"; cat "$out/$flavor-services.txt"; exit 1; }
  adb shell input keyevent KEYCODE_WAKEUP; adb shell cmd statusbar expand-notifications; sleep 3
  adb exec-out screencap -p > "$out/$flavor-lock-screen.png"
  adb shell cmd statusbar collapse
  pauses=$(grep -c "native-pause" "$log" || true); plays=$(grep -c "native-play$" "$log" || true)
  adb shell cmd media_session dispatch pause; expect 10 "native-pause" $((pauses + 1))
  adb shell cmd media_session dispatch play; expect 10 "native-play$" $((plays + 1))
  adb shell cmd media_session dispatch next; expect 10 "host-action nexttrack"
  # The next title takes over with the app still in the background.
  expect 30 "native-started-at 40"; expect 30 "native-position .* hidden next" 4
  state > "$out/$flavor-media-session.txt"
  grep -q "Next film" "$out/$flavor-media-session.txt" || { echo "::error::the lock screen kept the old title"; cat "$out/$flavor-media-session.txt"; exit 1; }
  adb shell wm dismiss-keyguard; adb shell am start -W -n "$activity"; sleep 2
  [[ $(grep -c "^page" "$log") == 1 ]] || { echo "::error::returning to the app reloaded the page"; exit 1; }
fi

echo "== A theme change must not restart the player"
pages=$(grep -c "^page" "$log")
adb shell cmd uimode night yes; sleep 3; adb shell cmd uimode night no; sleep 3
[[ $(grep -c "^page" "$log") == "$pages" ]] || { echo "::error::$flavor: a theme change reloaded the player"; exit 1; }

echo "== Home, killed in the background, reopened: still signed in"
adb shell input keyevent KEYCODE_HOME; sleep 2
adb shell am force-stop "$package"
adb shell am start -W -n "$activity"
expect 60 "page cookie=yes"

if [[ $flavor == mobile ]]; then
  echo "== An alert arrives while the app is closed, and opens its page"
  expect 5 "alerts-now on"; expect 5 "alerts-before on"
  adb shell input keyevent KEYCODE_HOME; sleep 2
  adb shell cmd jobscheduler run -f "$package" 1
  expect 30 "feed smoke-key shown=$"; sleep 2
  adb shell dumpsys notification --noredact | tr -d '\r' > "$out/$flavor-alert.txt"
  grep -q "New episode of Smoke" "$out/$flavor-alert.txt" || { echo "::error::the alert was not shown"; exit 1; }
  adb shell cmd statusbar expand-notifications; sleep 3
  adb exec-out screencap -p > "$out/$flavor-alert.png"
  # The screen can only be read while nothing on it moves, and a playing film moves its progress bar.
  spot=
  for attempt in {1..6}; do
    adb shell cmd media_session dispatch pause; sleep 1
    adb shell uiautomator dump /sdcard/shade.xml > /dev/null 2>&1 || true
    spot=$(adb shell cat /sdcard/shade.xml 2> /dev/null | grep -oE 'text="New episode of Smoke"[^>]*bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | head -1 | grep -oE '[0-9]+' | tail -4 | paste -sd' ' || true)
    [[ -n $spot ]] && break
  done
  [[ -n $spot ]] || { echo "::error::could not find the alert on the screen"; exit 1; }
  read -r left top right bottom <<< "$spot"
  adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
  expect 20 "alert-opened /player/open/series:1"
  adb shell cmd jobscheduler run -f "$package" 1
  expect 30 "feed smoke-key shown=alert-1"
fi

echo "== The page's process is killed for memory: the app stays and recovers"
adb root > /dev/null 2>&1 || true; adb wait-for-device; adb reverse tcp:7199 tcp:7199
renderer=$(adb shell ps -A | tr -d '\r' | awk '/sandboxed_process/ {print $2}')
if [[ -n "$renderer" ]] && adb shell kill -9 $renderer; then
  # The app notices when Android tells it, which takes longer on a busy emulator.
  shown=
  for attempt in {1..15}; do
    sleep 1; alive "the page's process was killed"
    adb shell uiautomator dump /sdcard/recovery.xml > /dev/null 2>&1 || true
    adb shell cat /sdcard/recovery.xml 2> /dev/null | grep -q "Choose Connect to reopen it" && { shown=1; break; }
  done
  adb exec-out screencap -p > "$out/$flavor-recovery.png"
  if [[ -z $shown ]]; then
    echo "::error::$flavor: the app did not offer to reopen the page after its process was killed"
    adb shell cat /sdcard/recovery.xml | grep -o 'text="[^"]\+"' || true
    adb logcat -d | grep -iE "render|sandboxed|$package" | tail -40 || true
    exit 1
  fi
  adb shell input keyevent KEYCODE_ENTER
  expect 60 "page cookie=yes" 2
else echo "::warning::$flavor: could not kill the page's process on this image"; fi
! adb logcat -d | grep -A12 "FATAL EXCEPTION" || { echo "::error::$flavor crashed"; exit 1; }
