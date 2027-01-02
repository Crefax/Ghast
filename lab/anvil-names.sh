#!/usr/bin/env bash
# Items keep their names in the 26.x anvil (the anvil_names example; the server is asked).
#   ./anvil-names.sh <26.1|26.2|26.3|26.4>
# Starts the lab when it is not running (and stops it then).
# Needs: cargo build -p ghast-ext --release --example anvil_names
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
bin="$EXAMPLES/anvil_names"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast-ext --release --example anvil_names" >&2; exit 2; }
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; trap '"$here/stop.sh" "$VER"' EXIT; fi
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
rc=0; timeout -s TERM 110 "$bin" 127.0.0.1 "$PORT" GhastBot2 "$GAME" || rc=1
[ "$rc" = 0 ] && echo "PASS: anvil names on $VER" || echo "FAIL: anvil names on $VER"
exit "$rc"
