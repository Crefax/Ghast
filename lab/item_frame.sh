#!/usr/bin/env bash
# Item frames on a lab server (crates/ghast/examples/item_frame.rs, Bot::interact / Bot::attack):
# the script builds a wall block at (0, 5, 3) and summons an item frame on its north face (block
# (0, 5, 2), facing the bot at the spawn); the bot equips a diamond, right-clicks the frame (the
# diamond goes in), right-clicks again (the diamond turns) and left-clicks (the diamond drops).
# The server's side is read back with the bot's own op commands after each step: 26.x / 1.16
# `data get entity` (the frame's Item and ItemRotation, the dropped item), 1.8 / 1.12 `testfor`.
# PASS = every step printed, the server confirms each of them, the bot sees the dropped diamond,
# 0 Grim flags.
#   ./item_frame.sh <1.8|1.12|1.16|26.1|26.2|26.3>
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example item_frame
# Another project may hold a lab port (25618): move the server with both LAB_PORT=N and
# LAB_PROPS="server-port=N".
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.3}"
BOT=${BOT:-GhastBot9}
bin="$EXAMPLES/item_frame"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example item_frame" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@" >/dev/null; }
frame_nbt='{Facing:2b,TileX:0,TileY:5,TileZ:2,block_pos:[I;0,5,2]}'
case "$FAMILY" in
  1.8)
    frame=ItemFrame; item=Item
    check_put="testfor @e[type=ItemFrame] {Item:{id:\"minecraft:diamond\"}}"
    check_turn="testfor @e[type=ItemFrame] {ItemRotation:1b}"
    check_knock="testfor @e[type=Item] {Item:{id:\"minecraft:diamond\"}}"
    frame_nbt='{Facing:2b,TileX:0,TileY:5,TileZ:2}' ;;
  1.12)
    frame=item_frame; item=item
    check_put="testfor @e[type=item_frame] {Item:{id:\"minecraft:diamond\"}}"
    check_turn="testfor @e[type=item_frame] {ItemRotation:1b}"
    check_knock="testfor @e[type=item] {Item:{id:\"minecraft:diamond\"}}"
    frame_nbt='{Facing:2b,TileX:0,TileY:5,TileZ:2}' ;;
  *)
    frame=item_frame; item=item
    check_put="data get entity @e[type=item_frame,limit=1] Item"
    check_turn="data get entity @e[type=item_frame,limit=1] ItemRotation"
    check_knock="data get entity @e[type=item,limit=1,sort=nearest] Item" ;;
esac
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
echo "item_frame.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
log="$DIR/logs/item_frame.log"
since=$(date +%H:%M:%S)
# Once the bot is in (it waits 5 s after the join): op, the wall, the frame, a diamond.
( sleep 3
  con "op $BOT" "difficulty peaceful" "kill @e[type=$frame]" "kill @e[type=$item]" \
      "fill -2 4 -2 4 7 4 minecraft:air" "setblock 0 5 3 minecraft:stone" \
      "summon $frame 0 5 2 $frame_nbt" \
      "clear $BOT" "give $BOT minecraft:diamond 1" "tp $BOT 0.5 4 0.5"
) &
rc=0
timeout -s TERM 90 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 1 --held diamond \
  --check-put "$check_put" --check-turn "$check_turn" --check-knock "$check_knock" \
  -v > "$log.out" 2> "$log" || rc=$?
wait
cat "$log.out"
out=$(cat "$log.out")
fail=0
check() { # check <description> <extended regex on the output>
  if grep -qE "$2" <<<"$out"; then echo "  ok   $1"; else echo "  FAIL $1"; fail=1; fi
}
check "frame found" '^FRAME '
check "diamond put in (right click)" '^PUT$'
check "diamond turned (right click)" '^TURN$'
check "diamond knocked out (left click)" '^KNOCK$'
check "the bot sees the dropped diamond" '^DROP [0-9]+ 1$'
case "$FAMILY" in
  1.8|1.12)
    check "server: the frame holds the diamond" '^CHAT\[put\] .*(Found|commands.testfor.success)'
    check "server: the diamond turned once" '^CHAT\[turn\] .*(Found|commands.testfor.success)'
    check "server: the diamond dropped" '^CHAT\[knock\] .*(Found|commands.testfor.success)' ;;
  *)
    check "server: the frame holds the diamond" '^CHAT\[put\] .*diamond'
    check "server: the diamond turned once" '^CHAT\[turn\] .* 1b$'
    check "server: the dropped item is the diamond" '^CHAT\[knock\] .*diamond' ;;
esac
grep -q '^FAIL' <<<"$out" && { echo "  FAIL a step failed"; fail=1; }
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
[ -n "$f" ] && fail=1
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $rc = 0 ] || { echo "  example exit $rc"; fail=1; }
[ $fail = 0 ] && echo "item_frame.sh $VER: PASS" || echo "item_frame.sh $VER: FAIL"
exit $fail
