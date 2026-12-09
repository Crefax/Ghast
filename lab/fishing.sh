#!/usr/bin/env bash
# Fishing on a lab server (crates/ghast/examples/fishing.rs): the bot stands north of the pad's
# water pool (x 32..39, z 8..23, two deep) with a Lure V fishing rod (given by the console: the
# fish bites within seconds), looks at the water, casts, waits for the bite, reels in and ends
# with the catch in its inventory. The bite comes from the bobber's synced `biting` flag on
# 1.16.5 / 26.x and from the bobber splash sound on 1.8.9 / 1.12.2 (see ghast-client
# `fishing`).
# PASS = cast, bobber bobbing, bite, bobber gone, at least one item caught, 0 Grim flags.
#   ./fishing.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4> [catches]
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example fishing
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.3}"
catches=${2:-2}
BOT=${BOT:-GhastBot9}
bin="$EXAMPLES/fishing"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example fishing" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@" >/dev/null; }
case "$FAMILY" in
  1.8|1.12) rod="minecraft:fishing_rod 1 0 {ench:[{id:62,lvl:5}]}" ;;
  1.16) rod="minecraft:fishing_rod{Enchantments:[{id:\"minecraft:lure\",lvl:5}]} 1" ;;
  *) rod="minecraft:fishing_rod[minecraft:enchantments={\"minecraft:lure\":5}] 1" ;;
esac
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
echo "fishing.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
log="$DIR/logs/fishing.log"
since=$(date +%H:%M:%S)
# Once the bot is in (it waits 5 s after the join): its rod, no mobs, day, right at the pool's
# edge facing south (the pool starts at z 8): a catch that falls short into the water still
# floats within the player's pickup reach.
( sleep 3
  con "difficulty peaceful" "time set 6000" "clear $BOT" "give $BOT $rod" \
      "tp $BOT 35.5 4 7.65 0 0"
) &
rc=0
timeout -s TERM 240 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 4 --water 35.5 3.9 12.5 --catches "$catches" --wait 1200 \
  -v > "$log.out" 2> "$log" || rc=$?
wait
cat "$log.out"
out=$(cat "$log.out")
fail=0
check() { # check <description> <extended regex on the output>
  if grep -qE "$2" <<<"$out"; then echo "  ok   $1"; else echo "  FAIL $1"; fail=1; fi
}
check "bobber cast" '^CAST [0-9]+'
check "bobber bobbing in the pool" '^STATE [0-9]+ Bobbing 3[2-9]\.'
check "bite" '^BITE [0-9]+'
check "bobber gone after the reel-in" '^GONE [0-9]+'
check "a catch in the inventory" '^CATCH [1-9]'
check "every attempt caught something" "^CAUGHT $catches\$"
grep -q '^FAIL' <<<"$out" && { echo "  FAIL a step failed"; fail=1; }
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
[ -n "$f" ] && fail=1
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $rc = 0 ] || { echo "  example exit $rc"; fail=1; }
[ $fail = 0 ] && echo "fishing.sh $VER: PASS" || echo "fishing.sh $VER: FAIL"
exit $fail
