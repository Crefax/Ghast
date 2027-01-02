#!/usr/bin/env bash
# What the helpers do with a real server's answer (the answer_probe example): place and
# fill_bucket accepted and refused (spawn protection), dig on redstone ore, the hotbar slot after
# a respawn, the enchanting table's button, a door that opens and one the server keeps shut.
#   ./server-answers.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4>
# Passes when every check did and Grim flagged nothing. Restarts the lab and stops it at the end.
# Needs: cargo build -p ghast-ext --release --example answer_probe
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
BOT=GhastBot2
bin="$EXAMPLES/answer_probe"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast-ext --release --example answer_probe" >&2; exit 2; }
"$here/stop.sh" "$VER" >/dev/null 2>&1 || true
LAB_PROPS="spawn-protection=16 ${LAB_PROPS:-}" "$here/start.sh" "$VER"
trap '"$here/stop.sh" "$VER"' EXIT
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
since=$(date +%H:%M:%S)
rc=0
timeout -s TERM 230 "$bin" 127.0.0.1 "$PORT" "$BOT" "$GAME" || rc=$?
sleep 1
flags=$("$here/alerts.sh" "$VER" --count --since "$since")
[ -z "$flags" ] || { echo "FAIL: Grim flags:"; echo "$flags"; rc=1; }
[ "$rc" = 0 ] && echo "PASS: server answers on $VER, 0 Grim flags"
exit "$rc"
