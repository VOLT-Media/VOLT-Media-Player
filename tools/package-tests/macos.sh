#!/usr/bin/env bash
# Installs, starts, upgrades and removes the macOS player and server: macos.sh <folder with the packages> <out-dir>
# There may be no released version to upgrade from, so an upgrade replaces the app with a fresh copy of itself.
set -euo pipefail
packages="$(cd "$1" && pwd)"; mkdir -p "$2"; out="$(cd "$2" && pwd)"
here="$(cd "$(dirname "$0")" && pwd)"; smoke="$here/../native-smoke"
running=(); trap 'for pid in ${running[@]+"${running[@]}"}; do kill "$pid" 2> /dev/null || true; done' EXIT
check() { python3 "$here/check_server.py" "$@" || { tail -60 "$out/server.log"; exit 1; }; }

echo "== VOLT Player"
app=/Applications/Volt.app
[[ ! -e "$app" ]] || { echo "::error::VOLT is already installed here"; exit 1; }
log="$out/player.log"; python3 "$smoke/smoke_server.py" --log "$log" & running+=($!)
install_player() {
  mount="$(mktemp -d)"; hdiutil attach -nobrowse -readonly -mountpoint "$mount" "$packages"/Volt-Player-*.dmg > /dev/null
  [[ "$(readlink "$mount/Applications")" == /Applications ]] || { echo "::error::The disk image has no Applications link"; exit 1; }
  rm -rf "$app"; cp -R "$mount/Volt.app" /Applications/; hdiutil detach "$mount" > /dev/null
  codesign --verify --deep --strict "$app"
}
for round in 1 2; do
  install_player
  # Through "open", as a double-click does it.
  open -n "$app" --args -voltServerAddress http://127.0.0.1:7199
  bash "$smoke/expect.sh" "$log" 90 '^page' "$round" || exit 1
  pkill -f "^$app/Contents/MacOS/Volt"
  for ((i = 0; i < 20; i++)); do pgrep -f "^$app/Contents/MacOS/Volt" > /dev/null || break; sleep 1; done
  echo "ok: the player opened its page (round $round)"
done
bash "$smoke/expect.sh" "$log" 1 '^page cookie=yes' || exit 1
rm -rf "$app"

echo "== VOLT Server"
export VOLT_DATA_DIR="$out/server data" VOLT_PORT=7075
state="$out/state.json"
for round in setup restart upgrade; do
  if [[ $round != restart ]]; then
    rm -rf "$out/installed"; mkdir "$out/installed"
    tar -C "$out/installed" -xzf "$packages"/Volt-Server-*.tar.gz
  fi
  tools="$out/installed/Volt-Server/resources/media-tools"
  for file in ffmpeg ffprobe licenses/ffmpeg/LICENSE.txt licenses/ffmpeg/SOURCE.txt; do
    [[ -s "$tools/$file" ]] || { echo "::error::The server package has no $file"; exit 1; }
  done
  [[ "$(lipo -archs "$tools/ffmpeg")" == *x86_64*arm64* || "$(lipo -archs "$tools/ffmpeg")" == *arm64*x86_64* ]] || { echo "::error::FFmpeg is not for both kinds of Mac"; exit 1; }
  # Finder starts it without the caller's PATH, so it can only use the FFmpeg that comes with it.
  env PATH=/usr/bin:/bin:/usr/sbin:/sbin "$out/installed/Volt-Server/start-volt-server.command" >> "$out/server.log" 2>&1 & server=$!; running+=("$server")
  if [[ $round == setup ]]; then check setup http://127.0.0.1:7075 "$state" "$out/films"
  else check verify http://127.0.0.1:7075 "$state"; fi
  kill -INT "$server"; code=0; wait "$server" || code=$?
  [[ $code == 0 ]] || { echo "::error::The server did not stop cleanly (exit code $code)"; exit 1; }
  echo "ok: $round"
done
rm -rf "$out/installed"
[[ -s "$VOLT_DATA_DIR/volt.sqlite3" ]] || { echo "::error::Removing the server took its data along"; exit 1; }
echo "Every macOS check passed."
