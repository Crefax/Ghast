#!/usr/bin/env bash
# Server resource packs on any lab: the server announces a pack (server.properties resource-pack=,
# by default an address nothing listens on) and the bot (afk example) answers per PACK_ARGS.
#   - 1.8 / 1.12 / 1.16: the lab plugin logs every status the client sends;
#   - 26.x: PACK_REQUIRE=1 sets require-resource-pack=true (the server sends the pack in the
#     configuration state and disconnects a client that declines it or fails to load it);
#   - PACK_SERVE=1: a local HTTP server (pack-http.py, port PACK_PORT, default 25692) serves a small
#     pack and logs each request's headers; resource-pack-sha1 is set to its hash (PACK_SHA1 to
#     announce another one), so a --pack-download run shows what the client sent (the lab's
#     pack hosts are local: the script adds --pack-download-local, which the client needs to
#     reach them).
# Prints the client's pack events, what the server saw, the HTTP requests and the Grim flags.
# PASS = the expected statuses, connected at the end (kicked when a required pack is declined),
# 0 Grim flags.
#
#   [PACK_SERVE=1] [PACK_REQUIRE=1] [PACK_ARGS="--packs all --pack-timing 0:10-20:30-40 --pack-download"] \
#     ./resource-pack.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4> [url]
# Needs: cargo build --release -p ghast --example afk (--features resource-pack-download for
# --pack-download; LAB_EXAMPLES=<dir> for another build).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
ex="$EXAMPLES/afk"
[ -x "$ex" ] || { echo "build the example first: cargo build --release -p ghast --example afk" >&2; exit 2; }
port=${PACK_PORT:-25692}
http_pid=
props="require-resource-pack=$([ "${PACK_REQUIRE:-0}" = 1 ] && echo true || echo false)"
if [ "${PACK_SERVE:-0}" = 1 ]; then
  mkdir -p "$DIR/pack-http"
  pack="$DIR/pack-http/lab-pack.zip"
  # Not a real zip: the server only hands out the URL and the hash.
  printf 'ghast lab resource pack %s\n' "$VER" > "$pack"
  sha=${PACK_SHA1:-$(sha1sum "$pack" | cut -d' ' -f1)}
  python3 "$here/pack-http.py" "$port" "$pack" > "$DIR/logs/pack-http.log" 2>&1 &
  http_pid=$!
  url=${2:-http://127.0.0.1:$port/lab-pack.zip}
  props="$props resource-pack-sha1=$sha"
else
  url=${2:-http://127.0.0.1:9/lab-pack.zip}
  props="$props resource-pack-sha1="
fi
cleanup() { [ -n "$http_pid" ] && kill "$http_pid" 2>/dev/null; "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
trap cleanup EXIT
"$here/stop.sh" "$VER" >/dev/null 2>&1 || true
LAB_PROPS="resource-pack=$url $props ${LAB_PROPS:-}" "$here/start.sh" "$VER" || exit 1
since=$(date +%H:%M:%S)
log="$DIR/logs/resource-pack.log"
# shellcheck disable=SC2086 # PACK_ARGS is a list of options
timeout -s TERM 60 "$ex" --host 127.0.0.1 --port "$PORT" --username GhastBot13 --version "$GAME" \
  --minutes "${PACK_MINUTES:-0.3}" ${PACK_ARGS:-} --pack-download-local -v 2> "$log"
echo "exit $?; session: $(grep -a 'session ended' "$log" | tail -1)"
echo "client events:"
grep -a 'resource pack: ' "$log" | sed 's/^.*resource pack: /  /'
echo "server saw:"
grep -aiE '\[lab\] resource pack status|resource ?pack|GhastBot13 lost connection' "$DIR/logs/latest.log" \
  | grep -av 'Preparing\|Loading' | sed 's/^/  /' | tail -20
if [ -n "$http_pid" ]; then echo "http requests:"; sed 's/^/  /' "$DIR/logs/pack-http.log"; fi
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "${f:-0 Grim flags}"
