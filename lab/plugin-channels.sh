#!/usr/bin/env bash
# Plugin channels (custom payloads) against a real server: the lab plugin (plugins/labfly) reads
# `ghast:lab_in`, logs every payload (channel, length, hex) and echoes it on `ghast:lab_out`
# (Bukkit sends it only to a player that registered that channel), and logs the channels the
# player registered a second after the join. Two afk runs on one server start:
#   1. listed: --plugin-channels ghast:lab_out,<brand>,<register> (register_plugin_channels on)
#      and --plugin-send ghast:lab_in=<hex>: the bot announces its channels, prints every
#      plugin message (26.x: also those of the configuration state) and the server's channels;
#   2. control: only --plugin-send, nothing listed: the server gets the payload but the bot did
#      not register `ghast:lab_out`, so there is no echo, and the bot reads no payload at all.
# PASS = run 1: the server's "listening channels" line holds ghast:lab_out, the server logs the
# payload byte-exact and the bot prints the echo byte-exact, the server's brand / register
# payloads are printed; run 2: the payload logged, "not sent", no plugin message printed by the
# bot; both still connected at the end, 0 Grim flags. Not on 26.4 (vanilla: no lab plugin).
#
#   ./plugin-channels.sh <1.8|1.12|1.16|26.1|26.2|26.3> [hex payload]
# Needs: cargo build --release -p ghast --example afk (LAB_EXAMPLES=<dir> for another build).
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
is_vanilla && { echo "the $VER lab has no lab plugin" >&2; exit 2; }
ex="$EXAMPLES/afk"
[ -x "$ex" ] || { echo "build the example first: cargo build --release -p ghast --example afk" >&2; exit 2; }
payload=${2:-00017f80feff0a0d6768617374206c6162}
if [ "$GAME" = 1.8.9 ] || [ "$GAME" = 1.12.2 ] || [ "$VER" = 1.12.1 ]; then
  brand=MC\|Brand; register=REGISTER
else
  brand=minecraft:brand; register=minecraft:register
fi
user=GhastBot13
cleanup() { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
trap cleanup EXIT
"$here/stop.sh" "$VER" >/dev/null 2>&1 || true
"$here/start.sh" "$VER" || exit 1
since=$(date +%H:%M:%S)
fail=0
run() { # run <name> <afk options...>
  local name=$1 log="$DIR/logs/plugin-channels-$1.log" from; shift
  from=$(wc -l < "$DIR/logs/latest.log")
  timeout -s TERM 60 "$ex" --host 127.0.0.1 --port "$PORT" --username "$user" --version "$GAME" \
    --minutes "${PLUGIN_MINUTES:-0.15}" "$@" 2> "$log"
  echo "== $name: exit $?; $(grep -a 'session ended' "$log" | tail -1 | sed 's/^.*session ended/session ended/')"
  echo "client:"
  grep -aE 'plugin message|server channels' "$log" | sed 's/^[^ ]* [A-Z]* *//; s/^/  /'
  sleep 2 # the server logs the quit a moment later
  echo "server:"
  tail -n +"$((from + 1))" "$DIR/logs/latest.log" | grep -aE "\[lab\] (plugin|listening)|$user lost connection" \
    | sed 's/^.*\]: //; s/^/  /'
}
run listed --plugin-channels "ghast:lab_out,$brand,$register" --plugin-send "ghast:lab_in=$payload"
l1="$DIR/logs/plugin-channels-listed.log"
run control --plugin-send "ghast:lab_in=$payload"
l2="$DIR/logs/plugin-channels-control.log"
srv=$(grep -a '\[lab\] ' "$DIR/logs/latest.log")
check() { # check <description> <command...>
  if "${@:2}" >/dev/null; then echo "  ok   $1"; else echo "  FAIL $1"; fail=1; fi
}
echo "checks:"
check "server sees ghast:lab_out registered" grep -aE "listening channels $user .*ghast:lab_out" <<< "$srv"
check "server got the payload byte-exact" grep -aF "plugin message $user ghast:lab_in $((${#payload} / 2)) $payload" <<< "$srv"
check "echo sent" grep -aF "plugin echo $user ghast:lab_out $((${#payload} / 2)) sent" <<< "$srv"
check "bot got the echo byte-exact" grep -aF "plugin message: ghast:lab_out $((${#payload} / 2)) $payload" "$l1"
check "bot saw the server's brand" grep -aF "plugin message: $brand " "$l1"
check "bot saw the server's register" grep -aF "plugin message: $register " "$l1"
check "control: echo not sent" grep -aF "plugin echo $user ghast:lab_out $((${#payload} / 2)) not sent" <<< "$srv"
check "control: bot printed no plugin message" bash -c "! grep -aq 'plugin message:' '$l2'"
check "both sessions ended by the time limit" test "$(grep -ac 'session ended: Quit' "$l1" "$l2" | awk -F: '{s+=$2} END {print s}')" = 2
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "${f:-0 Grim flags}"
[ -z "$f" ] || fail=1
[ "$fail" = 0 ] && echo PASS || echo FAIL
exit "$fail"
