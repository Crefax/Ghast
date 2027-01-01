#!/usr/bin/env bash
# Clicks that a plugin cancels (the cancelled_clicks example, the lab plugin's /labmenu): straight
# and through a proxy that delays both ways by DELAY ms, side by side with two accounts.
#   ./cancelled-clicks.sh <1.8|1.12|1.16>   (26.x has no confirms: another rule)
# Passes when every check of both did. Starts the lab when it is not running (and stops it then).
# Needs: cargo build -p ghast-ext --release --example cancelled_clicks
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
bin="$EXAMPLES/cancelled_clicks"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast-ext --release --example cancelled_clicks" >&2; exit 2; }
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; trap '"$here/stop.sh" "$VER"' EXIT; fi
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
out=$(mktemp -d); pport=${PROXY_PORT:-25790}
timeout 200 python3 "$here/socks5-proxy.py" "$pport" lab lab "${DELAY:-300}" > "$out/proxy" & proxy=$!
sleep 1
timeout -s TERM 130 "$bin" 127.0.0.1 "$PORT" GhastBot2 "$GAME" > "$out/straight" 2>&1 & a=$!
timeout -s TERM 130 "$bin" 127.0.0.1 "$PORT" GhastBot3 "$GAME" "socks5h://lab:lab@127.0.0.1:$pport" > "$out/slow" 2>&1 & b=$!
rc=0; wait "$a" || rc=1; wait "$b" || rc=1
kill "$proxy" 2>/dev/null
for f in straight slow; do echo "== $f"; cat "$out/$f"; grep -q '^DONE' "$out/$f" || rc=1; done
[ "$rc" = 0 ] && echo "PASS: cancelled clicks on $VER" || echo "FAIL: cancelled clicks on $VER"
exit "$rc"
