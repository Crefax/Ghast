#!/usr/bin/env bash
# The End's exit portal brings the bot home, twice, and on 26.x a vindicator's axe disables its
# shield (the end_and_shield example).
#   ./end-and-shield.sh <1.8|1.12|1.16|26.4|26.4.1>
# Starts the lab (with monsters on 26.x) and stops it at the end.
# Needs: cargo build -p ghast-ext --release --example end_and_shield
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
bin="$EXAMPLES/end_and_shield"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast-ext --release --example end_and_shield" >&2; exit 2; }
"$here/stop.sh" "$VER" >/dev/null 2>&1 || true
case "$FAMILY" in 26.*) LAB_PROPS="difficulty=easy spawn-monsters=true ${LAB_PROPS:-}"; export LAB_PROPS ;; esac
"$here/start.sh" "$VER" || exit 1
trap '"$here/stop.sh" "$VER"' EXIT
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
rc=0; timeout -s TERM 110 "$bin" 127.0.0.1 "$PORT" GhastBot2 "$GAME" || rc=1
[ "$rc" = 0 ] && echo "PASS: end and shield on $VER" || echo "FAIL: end and shield on $VER"
exit "$rc"
