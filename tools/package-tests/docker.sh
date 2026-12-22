#!/usr/bin/env bash
# Runs a VOLT image the way the README says, replaces the container, and checks nothing is lost: docker.sh <image>
set -euo pipefail
image="$1"; here="$(cd "$(dirname "$0")" && pwd)"; url=http://127.0.0.1:7070
work="$(mktemp -d)"; mkdir "$work/media"; chmod 755 "$work" "$work/media"
trap 'status=$?; [[ $status == 0 ]] || docker logs --tail 60 volt || true; docker rm -f volt > /dev/null 2>&1 || true; docker volume rm volt-data > /dev/null 2>&1 || true; exit $status' EXIT
start() {
  docker run -d --name volt --restart unless-stopped -p 7070:7070 -v volt-data:/data -v "$work/media:/media:ro" "$image" > /dev/null
  for ((i = 0; i < 90; i++)); do curl -fsS -o /dev/null "$url/health" 2> /dev/null && return; sleep 1; done
  echo "::error::The container did not answer"; exit 1
}
check() { python3 "$here/check_server.py" "$@"; }

echo "== First start"
start
[[ "$(docker exec volt id -u)" == 10001 ]] || { echo "::error::The server runs as root"; exit 1; }
# Nobody else on the network may claim a new server.
status=$(curl -s -o /dev/null -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d '{"Name":"thief","Password":"Package-test-1"}' "$url/Startup/User")
[[ "$status" =~ ^40[13]$ ]] || { echo "::error::A visitor could claim the new server (HTTP $status)"; exit 1; }
printf 'Package-test-1\n' | docker exec -i volt /app/volt users bootstrap-owner --username owner --display-name Owner --password-stdin
check setup "$url" "$work/state.json" "$work/media" /media

if docker logs volt 2>&1 | grep -i "permission denied"; then echo "::error::Something in the image may not write where it wants to"; exit 1; fi

echo "== Restart"
started=$SECONDS; docker stop --time 30 volt > /dev/null; echo "stopped in $((SECONDS - started)) s"
code=$(docker inspect -f '{{.State.ExitCode}}' volt)
[[ "$code" == 0 ]] || { echo "::error::The server did not stop cleanly (exit code $code)"; exit 1; }
docker start volt > /dev/null
check verify "$url" "$work/state.json"

echo "== New container, same data"
docker rm -f volt > /dev/null
start
check verify "$url" "$work/state.json"
for ((i = 0; i < 60; i++)); do
  health=$(docker inspect -f '{{.State.Health.Status}}' volt); [[ "$health" == healthy ]] && break; sleep 1
done
echo "health: $health"; [[ "$health" == healthy ]] || exit 1

echo "== Data folder it cannot write to"
mkdir -m 755 "$work/data"
message=$(docker run --rm -v "$work/data:/data" "$image" 2>&1 || true)
grep -q "user 10001" <<< "$message" || { echo "::error::No help for an unwritable data folder: $message"; exit 1; }
echo "Every Docker check passed."
