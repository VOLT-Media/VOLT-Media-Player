#!/usr/bin/env bash
# Opens the Linux player twice against the stand-in server: linux.sh <out-dir>
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; out="$1"; mkdir -p "$out"; log="$out/linux.log"
python="${PYTHON:-/usr/bin/python3}"
python3 "$here/smoke_server.py" --log "$log" & server=$!
trap 'kill $server' EXIT
export HOME="$(mktemp -d)" WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1 no_proxy=127.0.0.1
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME
mkdir -p "$HOME/.config/volt"; echo "http://127.0.0.1:7199/player/" > "$HOME/.config/volt/player-url"
launch() { setsid xvfb-run -a "$python" "$here/../../client/apps/linux-web/volt.py" & app=$!; }
stop() { kill -- -$app 2>/dev/null || true; wait $app 2>/dev/null || true; }
launch; bash "$here/expect.sh" "$log" 30 "page cookie=no"; bash "$here/expect.sh" "$log" 20 "web-playing"; stop
launch; bash "$here/expect.sh" "$log" 30 "page cookie=yes"; stop
