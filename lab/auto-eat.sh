#!/usr/bin/env bash
# AutoEat (ghast-plugins) under Grim: the auto_eat example walks back and forth with `goto`
# along z 30 of the field (x -12 <-> 44, over two block rows and two slab rows) while a strong
# hunger effect makes it hungry every few seconds; AutoEat takes the controls, eats and the
# walk goes on. Bread lies in the main inventory (not the hotbar: the window click path runs),
# rotten flesh in the selected hotbar slot (it must refuse it).
#   ./auto-eat.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4> [minutes, default 3] [scene, default walk]
# Scenes:
#   walk       as above
#   lowhealth  also, every 60 s, full health and two instant-damage hits (health 8): AutoEat eats urgently, the
#              reserved golden apple (main inventory) first
#   window     the bot first stands in a chest's window (up to 90 s): hungry, it must not eat
#              while the window is open; ~65 s in, two hits (health 8): AutoEat closes the
#              window itself and eats, then the walk starts
# The hunger effect ends 45 s before the end (food and saturation filled up) so the last legs
# run without meals.
# PASS = at least 3 meals, both ends reached after the last meal, no rotten flesh eaten (bot log
# and the server's count), the scene's own condition, 0 Grim flags (26.4: the vanilla server's
# "moved wrongly / too quickly") and 0 setbacks (server teleports other than the start /tp and
# the join noise of the first 2 s, see below).
# The difficulty is set to easy for the run (peaceful refills the food bar) and back to peaceful.
# Starts the lab if it is not running and stops it again in that case.
# Needs: cargo build -p ghast --release --features ext,pathfinder,plugins,viewer --example auto_eat
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"
mins=${2:-3}
scene=${3:-walk}
case "$scene" in walk|lowhealth|window) ;; *) echo "unknown scene $scene (walk|lowhealth|window)" >&2; exit 2 ;; esac
BOT=${BOT:-GhastBot2}
bin="$EXAMPLES/auto_eat"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext,pathfinder,plugins,viewer --example auto_eat" >&2; exit 2; }
secs=$(awk -v m="$mins" 'BEGIN { printf "%d", m * 60 }')
[ "$secs" -ge 90 ] || { echo "at least 1.5 minutes" >&2; exit 2; }

# Command syntax per family: effects, a slot's contents, block names.
if [ "$FAMILY" = 1.8 ] || [ "$FAMILY" = 1.12 ]; then
  effect() { echo "effect $BOT minecraft:$1 $2 $3"; }
  noeffects() { echo "effect $BOT clear"; }
  slot() { echo "replaceitem entity $BOT slot.$1 minecraft:$2 $3"; }
  count() { echo "clear $BOT minecraft:$1 -1 0"; }
  slab="minecraft:stone_slab 0"
  hunger_amp=5    # 0.025 exhaustion per level and tick before 1.9: 3 per second
else
  effect() { echo "effect give $BOT minecraft:$1 $2 $3"; }
  noeffects() { echo "effect clear $BOT"; }
  if is_modern; then slot() { echo "item replace entity $BOT $1 with minecraft:$2 $3"; }
  else slot() { echo "replaceitem entity $BOT $1 minecraft:$2 $3"; }; fi
  count() { echo "clear $BOT minecraft:$1 0"; }
  slab="minecraft:smooth_stone_slab[type=bottom]"
  hunger_amp=29   # 0.005 per level and tick since 1.9: 3 per second
fi
q() { "$here/console.sh" "$VER" "$@"; }

started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER"; started=1; fi
cleanup() {
  q "difficulty peaceful" >/dev/null 2>&1 || true
  if [ "$started" = 1 ]; then "$here/stop.sh" "$VER"; fi
}
trap cleanup EXIT
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
# The course (reset-field.sh clears it again): rows across the pad's north part (z 24..47),
# so going around costs more than going over.
q "fill 5 4 24 5 4 47 minecraft:stone" "fill 15 4 24 15 4 47 $slab" \
  "fill 25 4 24 25 4 47 minecraft:stone" "fill 35 4 24 35 4 47 $slab" \
  "setblock -14 4 30 minecraft:chest" "difficulty easy" >/dev/null

log="$DIR/logs/auto-eat-$scene.log"
since=$(date +%H:%M:%S)
args=(--from -12,30 --to 44,30 --viewer-port 0)
[ "$scene" = window ] && args+=(--chest -14,4,30 90)
hits() { q "$(effect instant_damage 1 0)" >/dev/null; sleep 1; q "$(effect instant_damage 1 0)" >/dev/null; }
( sleep 4
  # The inventory, full food and health, then the hunger (strong: a bread every ~15 s). The
  # items come before the teleport, so before the window scene's chest opens: Grim 2.3.73 does
  # not track the player inventory while a container is open, items given then stay unknown
  # to it, and its later resync (a full window items) ends the item use of a 1.8 client.
  q "gamemode survival $BOT" "clear $BOT" "$(noeffects)" \
    "$(slot hotbar.0 rotten_flesh 16)" "$(slot inventory.4 bread 32)" "$(slot inventory.13 bread 32)" \
    "$(slot inventory.8 golden_apple 1)" "tp $BOT -11.5 4 30.5 -90 0" \
    "$(effect saturation 1 19)" "$(effect instant_health 1 3)" >/dev/null
  sleep 1.5
  q "$(effect hunger 1000 "$hunger_amp")" >/dev/null
  t=6
  case "$scene" in
    lowhealth)
      # Full health and no absorption (a golden apple's) first, so the two hits always leave 8.
      while [ $((t + 80)) -lt "$secs" ]; do
        sleep 34; t=$((t + 34))
        q "$(noeffects)" "$(effect instant_health 1 3)" "$(effect hunger 1000 "$hunger_amp")" >/dev/null
        sleep 1; hits; sleep 24; t=$((t + 26))
      done ;;
    window) sleep 60; t=$((t + 60)); echo "$(date -u +%H:%M:%S) hits" > "$log.hits"; hits; t=$((t + 1)) ;;
  esac
  [ $((secs - 45 - t)) -gt 0 ] && sleep $((secs - 45 - t))
  # The end: no hunger, food and saturation full (sprint jumps over the rows still drain it).
  q "$(noeffects)" "$(effect saturation 1 19)" >/dev/null
  sleep 20
  q "$(count rotten_flesh)" > "$log.flesh" 2>&1 || true ) &
setup=$!
rc=0
timeout -s TERM $((secs + 90)) "$bin" "${args[@]}" --host 127.0.0.1 --port "$PORT" --username "$BOT" \
  --version "$GAME" --minutes "$mins" -v 2> "$log" || rc=$?
wait "$setup" || true
sleep 1
flags=$("$here/alerts.sh" "$VER" --count --since "$since")

# Meals, mid-walk interruptions, the ends reached after the last meal. The bot's log times are
# UTC wall-clock times (a VM whose clock is stepped shows gaps of a few seconds that never were).
ts() { awk '{ split($1, a, ":"); print a[1] * 3600 + a[2] * 60 + a[3] }'; }
meals=$(grep -ac 'auto-eat: Ate' "$log" || true)
items=$(grep -aoE 'auto-eat: Ate \{ item: "[a-z_]+"' "$log" | grep -aoE '"[a-z_]+"' | sort | uniq -c | tr -s ' ' | paste -sd, - || true)
flesh_eaten=$(grep -ac 'auto-eat: Ate { item: "rotten_flesh"' "$log" || true)
failed=$(grep -ac 'auto-eat: Failed' "$log" || true)
nofood=$(grep -ac 'auto-eat: NoFoodLeft' "$log" || true)
urgent=$(grep -a 'auto-eat: Started' "$log" | grep -aoE 'health [0-9.]+' | awk '$2 <= 10' | wc -l)
# A meal started more than 1.5 s after the last arrival interrupted a leg.
mid=$(grep -aE 'auto-eat: Started|INFO  arrived at' "$log" | awk '{ split($1, a, ":"); s = a[1]*3600 + a[2]*60 + a[3] }
  /arrived at/ { last = s } /Started/ { if (s - last > 1.5) n++ } END { print n + 0 }')
last_ate=$(grep -a 'auto-eat: Ate' "$log" | tail -1 | ts)
ends=$(grep -a 'INFO  arrived at' "$log" | awk -v t="${last_ate:-0}" '{ split($1, a, ":"); s = a[1]*3600 + a[2]*60 + a[3] }
  s > t { x = int($5); if (x > $5) x--; if (x == -12) w = 1; if (x == 44) e = 1 } END { print w + e }')
legs=$(grep -ac 'INFO  arrived at' "$log" || true)
walk_errs=$(grep -aE 'WARN ' "$log" | grep -avE 'viewer' | head -5 || true)
# Server teleports in the first 2 s (ticks 0-39, before the setup's /tp) are join noise, not
# setbacks: Paper 26.3 answers a join more than 10 blocks from the origin (the bot quits at x -11
# or 44) with "moved too quickly!" and a teleport to the same spot (lab/README.md), and Paper 1.8
# sometimes resends the join position. Printed apart.
tp_lines=$(grep -a 'teleport .* we had sent' "$log" | grep -av 'teleport -11.5 4.0 30.5 ' || true)
join_tps=$(echo "$tp_lines" | grep -acE '\] t([0-9]|[1-3][0-9]) teleport' || true)
tps=$(echo "$tp_lines" | grep -a . | grep -acvE '\] t([0-9]|[1-3][0-9]) teleport' || true)
flesh=$(grep -aoE '(Found|with|removing) [0-9]+|[0-9]+ (matching )?item' "$log.flesh" 2>/dev/null | grep -aoE '[0-9]+' | head -1 || true)

echo "$VER $scene: exit $rc; meals $meals ($items); mid-walk $mid; urgent starts $urgent; failed $failed;" \
  "no-food $nofood; legs $legs; ends after the last meal $ends/2; rotten flesh left ${flesh:-?}/16;" \
  "setbacks $tps; ${flags:-0 Grim flags}"
[ "$join_tps" = 0 ] || echo "  known noise: $join_tps server teleport(s) in the first 2 s after the join (not counted)"
[ -z "$walk_errs" ] || { echo "warnings:"; echo "$walk_errs" | sed 's/^/  /'; }
fail=0
[ "$rc" = 0 ] || fail=1
[ "$meals" -ge 3 ] || fail=1
[ "$ends" = 2 ] || fail=1
[ "$flesh_eaten" = 0 ] && [ "${flesh:-}" = 16 ] || fail=1
[ "$tps" = 0 ] && [ -z "$flags" ] || fail=1
case "$scene" in
  lowhealth) [ "$urgent" -ge 1 ] || fail=1 ;;
  window)
    # No meal while the window stood open before the hits; closed by AutoEat, then a meal.
    hit=$(ts < "$log.hits"); closed_line=$(grep -a 'window closed by someone else\|closing the window' "$log" | head -1)
    closed=$(echo "$closed_line" | ts)
    before=$(grep -a 'auto-eat: Ate' "$log" | ts | awk -v h="$hit" '$1 < h' | wc -l)
    # The lowest food level the bot had in the window before the hits (hungry: 15 or less).
    low=$(grep -a 'in the window: food' "$log" | awk -v h="$hit" '{ split($1, a, ":"); s = a[1]*3600 + a[2]*60 + a[3] }
      s < h { f = $7 + 0; if (m == "" || f < m) m = f } END { print m }')
    echo "  window: hits at $(cut -d' ' -f1 "$log.hits"), lowest food before them ${low:-?}," \
      "meals before them $before; $(echo "$closed_line" | cut -d' ' -f3-)"
    [ "$before" = 0 ] && [ "${low:-20}" -le 15 ] && echo "$closed_line" | grep -q 'someone else' && \
      awk -v c="$closed" -v h="$hit" 'BEGIN { exit !(c >= h) }' || fail=1 ;;
esac
[ "$fail" = 0 ] && echo "PASS: AutoEat $scene on $VER" || echo "FAIL: AutoEat $scene on $VER (log $log)"
exit "$fail"
