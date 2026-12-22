#!/usr/bin/env bash
# Installs one flavour on the running emulator and drives it: android.sh <mobile|television> <apk> <out-dir>
set -euo pipefail
flavor="$1"; apk="$2"; out="$3"; here="$(cd "$(dirname "$0")" && pwd)"
package=app.volt.media; [[ $flavor == television ]] && package=app.volt.media.tv
activity="$package/app.volt.media.PlayerActivity"; log="$out/$flavor.log"
mkdir -p "$out"
python3 "$here/smoke_server.py" --port 7199 --log "$log" & server=$!
finish() {
  local result=$?
  adb exec-out screencap -p > "$out/$flavor-last.png" || true
  adb logcat -d > "$out/$flavor-logcat.txt" || true
  adb shell dumpsys activity exit-info "$package" > "$out/$flavor-exits.txt" || true
  if [[ $result != 0 ]]; then
    echo "== Why Android last ended the app, and any crash"
    grep -m3 "reason=" "$out/$flavor-exits.txt" || true
    grep -A20 -E "FATAL EXCEPTION|Fatal signal|ANR in|am_crash" "$out/$flavor-logcat.txt" | head -80 || true
    grep -E "ActivityManager.*(Killing|died|$package)|ActivityTaskManager.*$package" "$out/$flavor-logcat.txt" | tail -30 || true
    echo "== What Android does with the app's jobs, such as downloads"
    grep -E "VoltDownloads|JobScheduler.*$package" "$out/$flavor-logcat.txt" | tail -20 || true
    adb shell dumpsys jobscheduler "$package" > "$out/$flavor-jobs.txt" || true
    grep -iE -A45 "^ *JOB #" "$out/$flavor-jobs.txt" | head -120 || true
    adb shell dumpsys connectivity | grep -E "Active default network|NetworkAgentInfo" | cut -c1-300 | head -5 || true
  fi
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

tap() { # tap <text>: press the first thing on the screen with this text
  for attempt in 1 2 3 4 5 6 7 8 9 10; do
    alive "looking for '$1'"
    adb shell uiautomator dump /sdcard/screen.xml > /dev/null 2>&1 || true
    bounds=$(adb shell cat /sdcard/screen.xml 2> /dev/null | grep -oE "(text|content-desc)=\"($1)\"[^>]*bounds=\"[^\"]*" | head -1 | grep -oE '[0-9]+' | tail -4 | tr '\n' ' ' || true)
    read -r x1 y1 x2 y2 <<< "$bounds" || true
    [[ -n "${y2:-}" ]] && { adb shell input tap $(((x1 + x2) / 2)) $(((y1 + y2) / 2)); return; }
    sleep 1
  done
  echo "::error::'$1' is not on the screen"; adb shell cat /sdcard/screen.xml; exit 1
}

# On a new emulator Play services restarts itself at any moment, and Android then ends every
# app whose WebView has borrowed a font from it. The app needs nothing else from it.
adb shell pm disable-user --user 0 com.google.android.gms || echo "::warning::$flavor: Play services could not be switched off"
adb reverse tcp:7199 tcp:7199
adb uninstall "$package" > /dev/null 2>&1 || true
adb install -r "$apk"
# A new emulator is busy with itself for a while. Whatever hangs then, even the home screen, gets an
# "isn't responding" window over the app, or is the app itself. So nothing opens before it is calm,
# and what hung until then is ended without that window.
adb shell settings put global hide_error_dialogs 1
calm=0
for attempt in {1..30}; do
  read -r total idle <<< "$(adb shell top -b -n 2 -d 2 | grep -oE '[0-9]+%(cpu|idle)' | tail -2 | tr -dc '0-9\n' | paste -sd' ')" || true
  if (( ${idle:-0} * 2 > ${total:-0} )); then calm=$((calm + 1)); else calm=0; fi
  [[ $calm == 2 ]] && break
done
[[ $calm == 2 ]] || echo "::warning::$flavor: the emulator is still busy (${idle:-?} of ${total:-?} idle)"
adb shell settings put global hide_error_dialogs 0
# Android 13 and later ask before an app may show notifications.
[[ $flavor == mobile ]] && { adb shell pm grant "$package" android.permission.POST_NOTIFICATIONS 2> /dev/null || true; }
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
  [[ $attempt == 5 ]] && { echo "::error::$flavor: could not type the server address"; adb shell cat /sdcard/setup.xml; exit 1; }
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
  # The media_session command can't press buttons before Android 12.
  press() { if (( $(adb shell getprop ro.build.version.sdk | tr -d '\r') >= 31 )); then adb shell cmd media_session dispatch "$1"; else adb shell input keyevent "KEYCODE_MEDIA_${1^^}"; fi; }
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
  press pause; expect 10 "native-pause" $((pauses + 1))
  press play; expect 10 "native-play$" $((plays + 1))
  press next; expect 10 "host-action nexttrack"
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
  expect 30 "feed smoke-key shown=$"
  for ((i = 0; i < 20; i++)); do
    adb shell dumpsys notification --noredact | tr -d '\r' > "$out/$flavor-alert.txt"
    grep -q "New episode of Smoke" "$out/$flavor-alert.txt" && break
    sleep 1
  done
  grep -q "New episode of Smoke" "$out/$flavor-alert.txt" || {
    echo "::error::the alert was not shown"
    grep -A12 "pkg=$package" "$out/$flavor-alert.txt" | head -60 || true
    adb logcat -d | grep -E "VoltAlerts|NotificationService|System.err|JobServiceContext" | tail -30 || true
    exit 1
  }
  adb shell cmd statusbar expand-notifications; sleep 3
  adb exec-out screencap -p > "$out/$flavor-alert.png"
  # The screen can only be read while nothing on it moves, and a playing film moves its progress bar.
  spot=
  for attempt in {1..10}; do
    # Something else on a busy emulator can close the list of alerts again.
    press pause; adb shell cmd statusbar expand-notifications; sleep 1
    adb shell uiautomator dump /sdcard/shade.xml > /dev/null 2>&1 || true
    spot=$(adb shell cat /sdcard/shade.xml 2> /dev/null | grep -oE 'text="New episode of Smoke"[^>]*bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' | head -1 | grep -oE '[0-9]+' | tail -4 | paste -sd' ' || true)
    [[ -n $spot ]] && break
    # Without Play services a dozen other apps complain, which can push this alert further down.
    adb shell input swipe 540 1600 540 1100 400
  done
  [[ -n $spot ]] || { echo "::error::could not find the alert on the screen"; adb shell cat /sdcard/shade.xml | grep -oE '(text|package)="[^"]+"' | uniq || true; exit 1; }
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
  # After a touch, a phone takes the first key press only as the end of touching.
  if [[ $flavor == mobile ]]; then tap "Connect|CONNECT"; else adb shell input keyevent KEYCODE_ENTER; fi
  expect 60 "page cookie=yes" 2
else echo "::warning::$flavor: could not kill the page's process on this image"; fi

if [[ $flavor == mobile ]]; then
  echo "== Downloads: fetch two episodes, one of them in two goes"
  restart_server() { kill $server; wait $server 2> /dev/null || true; python3 "$here/smoke_server.py" --port 7199 --log "$log" "$@" & server=$!; }
  shot() { adb exec-out screencap -p > "$out/$flavor-$1.png"; }
  playing() { # playing <title> <seconds>: the system reports it as playing
    for ((i = 0; i < $2; i++)); do
      state > "$out/$flavor-media-session.txt"
      grep -q "$1" "$out/$flavor-media-session.txt" && grep -qE "state=(PLAYING|3)|state=PlaybackState \{state=(PLAYING|3)" "$out/$flavor-media-session.txt" && return
      sleep 1
    done
    echo "::error::'$1' is not playing"; cat "$out/$flavor-media-session.txt"; exit 1
  }
  adb shell am force-stop "$package"
  # The system otherwise explains full screen over the player, which takes the first presses.
  adb shell settings put secure immersive_mode_confirmations confirmed
  restart_server --downloads
  adb shell am start -W -n "$activity"
  expect 60 "download episode:1 done"; expect 60 "file b from the start, breaking off"
  # Android ends the app halfway. The download carries on, and the list knows how it went.
  adb shell kill -9 $(adb shell pidof "$package" | tr -d '\r')
  sleep 2; adb shell am start -W -n "$activity"
  expect 60 "download episode:2 done"
  expect 1 "file a preparing"; expect 1 "file b from the start, breaking off"; expect 1 "file b from the middle"
  expect 10 "file a released"; expect 10 "file b released"

  echo "== Without the server: the library opens and both episodes play"
  adb shell am force-stop "$package"
  kill $server; wait $server 2> /dev/null || true
  adb reverse --remove tcp:7199; adb shell svc wifi disable; adb shell svc data disable
  adb shell am start -W -n "$activity"
  tap "WATCH DOWNLOADS|Watch downloads"; sleep 2; shot downloads
  tap "Short episode"
  # The short one ends by itself and the next one follows in the same player.
  playing "Long episode" 30; sleep 2; adb shell input tap 400 400; sleep 1; shot offline-player; sleep 6
  adb shell input keyevent KEYCODE_BACK; sleep 2; shot downloads-after

  echo "== The server is back: it hears what was watched, once"
  adb shell svc wifi enable; adb shell svc data enable; adb reverse tcp:7199 tcp:7199
  python3 "$here/smoke_server.py" --port 7199 --log "$log" --downloads --append & server=$!
  adb shell am force-stop "$package"
  adb shell am start -W -n "$activity"
  expect 60 "offline-watched episode:1 1 of 1"; expect 10 "offline-watched episode:2 [1-9][0-9]* of 90"
  adb shell am force-stop "$package"; reports=$(grep -c "offline-watched" "$log"); pages=$(grep -c "^page" "$log"); done=$(grep -c "download episode:2 done" "$log")
  adb shell am start -W -n "$activity"; expect 60 "^page" $((pages + 1)); expect 30 "download episode:2 done" $((done + 1)); sleep 3
  [[ $(grep -c "offline-watched" "$log") == "$reports" ]] || { echo "::error::progress was reported again"; cat "$log"; exit 1; }
fi
! adb logcat -d | grep -A12 "FATAL EXCEPTION" || { echo "::error::$flavor crashed"; exit 1; }
