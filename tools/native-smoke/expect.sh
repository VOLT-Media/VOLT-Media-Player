#!/usr/bin/env bash
# expect.sh <log> <seconds> <pattern> [count]: wait until the pattern was logged count times.
set -u
log="$1"; limit="$2"; pattern="$3"; count="${4:-1}"
for ((i = 0; i < limit * 2; i++)); do
  seen=$(grep -cE -- "$pattern" "$log" 2>/dev/null)
  if (( ${seen:-0} >= count )); then echo "ok: $pattern ($seen)"; exit 0; fi
  sleep 0.5
done
echo "::error::Expected '$pattern' ${count}x within ${limit}s. The app did this:"; cat "$log"; exit 1
