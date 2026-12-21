#!/usr/bin/env bash
# Framed maps on a lab server (crates/ghast/examples/item_frame.rs --draw-map / --framed-maps,
# Entity::framed_map / frame_facing / frame_rotation, Bot::framed_maps, Bot::wait_for_framed_map).
#  1. A red wool square (x 8..15, z -15..-8) on the grass pad; the bot gets an empty map and
#     uses it at the spawn: the server makes a scale-0 filled map centred on 0, 0 and draws it
#     while the bot holds it. The run prints the map id, the hash of its 128 x 128 colour bytes
#     and two of them: wool (75, 52) = 113 (red, 28 * 4 + 1) and grass (54, 54) = 5. The server
#     confirms the bot holds that map, then the console clears the bot's inventory.
#  2. The console summons three item frames: A = the map, facing north on a wall at (0, 5, 3),
#     rotation 0; B = the map, facing east on a wall at (-4, 5, 0), rotation 3; C = a diamond,
#     facing north on a wall at (4, 5, 3). Their entity data is read back from the console
#     (26.x / 1.16 `data get entity`, 1.8 / 1.12 `testfor` with the exact data).
#  3. A second session (the map no longer in its inventory, so its pixels can only come with
#     the frames) prints the frames it tracks, Bot::framed_maps() and per frame
#     Bot::wait_for_framed_map.
# PASS = the server confirms everything it created; the bot sees A and B with the server's
# position, block, facing, rotation and map id, not C (its wait times out); A's and B's pixels
# arrive and equal the picture of step 1 (hash, wool, grass); 0 Grim flags.
#   ./framed_map.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4>
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example item_frame
# Another project may hold a lab port (25618): move the server with LAB_PORT=N.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.4}"
BOT=${BOT:-GhastBot9}
bin="$EXAMPLES/item_frame"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example item_frame" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@"; }
pixels=(--pixel 75,52 --pixel 54,54)
# Per frame: name, wall block, frame block, expected entity position, facing (3-D id and the
# bot's name), rotation.
#            wall      block     position                 3-D  face  rot
frames=( "A  0 5 3   0 5 2    0.5 5.5 2.96875          2 North 0"
         "B  -4 5 0  -3 5 0   -2.96875 5.5 0.5         5 East  3"
         "C  4 5 3   4 5 2    4.5 5.5 2.96875          2 North 0" )
case "$FAMILY" in
  1.8)  frame=ItemFrame; item=Item; wool="minecraft:wool 14"; legacy=1 ;;
  1.12) frame=item_frame; item=item; wool="minecraft:wool 14"; legacy=1 ;;
  1.16) frame=item_frame; item=item; wool=minecraft:red_wool; legacy=0 ;;
  *)    frame=item_frame; item=item; wool=minecraft:red_wool; legacy=0 ;;
esac
# 1.8 / 1.12 store the horizontal index (0 south, 1 west, 2 north, 3 east) as Facing.
horiz() { case $1 in 2) echo 2 ;; 3) echo 0 ;; 4) echo 1 ;; 5) echo 3 ;; esac; }
map_item() { # map_item <id>: the item NBT of filled map <id>
  if [ $legacy = 1 ]; then echo "{id:\"minecraft:filled_map\",Count:1b,Damage:${1}s}"
  elif [ "$FAMILY" = 1.16 ]; then echo "{id:\"minecraft:filled_map\",Count:1b,tag:{map:$1}}"
  else echo "{id:\"minecraft:filled_map\",count:1,components:{\"minecraft:map_id\":$1}}"; fi
}
diamond_item() {
  if [ $legacy = 1 ] || [ "$FAMILY" = 1.16 ]; then echo '{id:"minecraft:diamond",Count:1b}'
  else echo '{id:"minecraft:diamond",count:1}'; fi
}
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
echo "framed_map.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
log="$DIR/logs/framed_map"
since=$(date +%H:%M:%S)
fail=0
ok() { echo "  ok   $1"; }
bad() { echo "  FAIL $1"; fail=1; }
same() { # same <description> <expected> <seen>
  if [ "$2" = "$3" ]; then ok "$1: $3"; else bad "$1: expected $2, seen ${3:-nothing}"; fi
}
finish() {
  f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
  [ -n "$f" ] && fail=1
  [ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
  [ $fail = 0 ] && echo "framed_map.sh $VER: PASS" || echo "framed_map.sh $VER: FAIL"
  exit $fail
}

# --- 1. draw the map -------------------------------------------------------------------------
con "op $BOT" "difficulty peaceful" "kill @e[type=$frame]" "kill @e[type=$item]" \
    "fill -6 4 -2 6 7 4 minecraft:air" "fill 8 3 -15 15 3 -8 $wool" >/dev/null
( sleep 3; con "clear $BOT" "give $BOT minecraft:map 1" "tp $BOT 0.5 4 0.5" >/dev/null ) &
timeout -s TERM 90 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 1.4 --draw-map "${pixels[@]}" -v > "$log.draw.out" 2> "$log.draw.log" &
drawer=$!
for _ in $(seq 60); do grep -qE '^(READY|FAIL)' "$log.draw.out" && break; sleep 1; done
held=$(grep -oE '^HELD -?[0-9]+' "$log.draw.out" | awk '{print $2}')
if [ -n "$held" ]; then
  if [ $legacy = 1 ]; then
    held_check=$(con "testfor $BOT {Inventory:[{id:\"minecraft:filled_map\",Damage:${held}s}]}")
    grep -qE "Found|commands.testfor.success" <<<"$held_check" && server_held=$held
  elif [ "$FAMILY" = 1.16 ]; then
    server_held=$(con "data get entity $BOT SelectedItem.tag.map" | grep -oE 'entity data: -?[0-9]+' | awk '{print $3}')
  else
    server_held=$(con "data get entity $BOT SelectedItem.components" | grep -oE '"minecraft:map_id": -?[0-9]+' | awk '{print $2}')
  fi
fi
con "clear $BOT" >/dev/null
wait $drawer; draw_rc=$?
wait
cat "$log.draw.out"
read -r _ _ draw_scale draw_pic <<<"$(grep -E '^MAP ' "$log.draw.out" | tail -1)"
same "the bot made a filled map (HELD)" "${held:-?}" "$held"
same "server: the bot holds map $held" "$held" "${server_held:-}"
same "the map's scale" 0 "$draw_scale"
same "the drawn picture's wool / grass bytes" "75,52=113 54,54=5" "${draw_pic#* }"
grep -q '^CLEARED' "$log.draw.out" || bad "the map left the bot's hand after the clear"
[ $draw_rc = 0 ] || bad "draw run exit $draw_rc"
[ -n "$held" ] && [ -n "$draw_pic" ] || { bad "no map to frame"; finish; }

# --- 2. the frames ---------------------------------------------------------------------------
cmds=()
for f in "${frames[@]}"; do
  read -r name wx wy wz bx by bz px py pz d3 _ rot <<<"$f"
  if [ $name = C ]; then it=$(diamond_item); else it=$(map_item "$held"); fi
  cmds+=("setblock $wx $wy $wz minecraft:stone")
  if [ $legacy = 1 ]; then
    nbt="{Facing:$(horiz $d3)b,TileX:$bx,TileY:$by,TileZ:$bz,ItemRotation:${rot}b,CustomName:\"ghast$name\",Item:$it}"
  else
    nbt="{Facing:${d3}b,TileX:$bx,TileY:$by,TileZ:$bz,block_pos:[I;$bx,$by,$bz],ItemRotation:${rot}b,Tags:[\"ghast$name\"],Item:$it}"
  fi
  # Summoned at the frame's own position: 1.8 keeps a summoned hanging entity at the command's
  # position (the tile is taken from the data) until its chunk reloads, while clients place it
  # from the tile, so the server's Pos would differ from every client's.
  cmds+=("summon $frame $px $py $pz $nbt")
done
con "${cmds[@]}" >/dev/null
declare -A spos sface srot smap sitem
for f in "${frames[@]}"; do
  read -r name _ _ _ _ _ _ px py pz d3 _ rot <<<"$f"
  if [ $name = C ]; then want="Item:{id:\"minecraft:diamond\"}"
  elif [ $legacy = 1 ]; then want="Item:{id:\"minecraft:filled_map\",Damage:${held}s}"; fi
  if [ $legacy = 1 ]; then
    # 1.8 / 1.12 cannot print entity data: test the exact data the frame was made with.
    r=$(con "testfor @e[type=$frame,name=ghast$name] {Pos:[${px}d,${py}d,${pz}d],Facing:$(horiz $d3)b,ItemRotation:${rot}b,$want}")
    if grep -qE "Found|commands.testfor.success" <<<"$r"; then
      spos[$name]="$px $py $pz"; sface[$name]=$d3; srot[$name]=$rot
      [ $name = C ] && sitem[$name]=diamond || { sitem[$name]=filled_map; smap[$name]=$held; }
    else echo "  server[$name]: $r"; fi
  else
    r=$(con "data get entity @e[type=$frame,tag=ghast$name,limit=1]")
    spos[$name]=$(grep -oE 'Pos: \[[^]]*\]' <<<"$r" | grep -oE -- '-?[0-9.E-]+d' | tr -d d | xargs)
    sface[$name]=$(grep -oE 'Facing: -?[0-9]+b' <<<"$r" | grep -oE -- '-?[0-9]+')
    srot[$name]=$(grep -oE 'ItemRotation: -?[0-9]+b' <<<"$r" | grep -oE -- '-?[0-9]+'); srot[$name]=${srot[$name]:-0}
    sitem[$name]=$(grep -oE 'id: "minecraft:(filled_map|diamond)"' <<<"$r" | grep -oE '(filled_map|diamond)' | head -1)
    smap[$name]=$(grep -oE '("minecraft:map_id"|map): -?[0-9]+' <<<"$r" | grep -oE -- '-?[0-9]+$')
  fi
  echo "  server[$name]: pos ${spos[$name]:-?} facing ${sface[$name]:-?} rotation ${srot[$name]:-?} item ${sitem[$name]:-?} map ${smap[$name]:--}"
  same "server: frame $name position" "$px $py $pz" "${spos[$name]:-}"
  same "server: frame $name facing" "$d3" "${sface[$name]:-}"
  same "server: frame $name rotation" "$rot" "${srot[$name]:-}"
  if [ $name = C ]; then same "server: frame $name item" diamond "${sitem[$name]:-}"
  else same "server: frame $name map id" "$held" "${smap[$name]:-}"; fi
done

# --- 3. what a new session sees --------------------------------------------------------------
( sleep 3; con "tp $BOT 0.5 4 0.5" >/dev/null ) &
rc=0
timeout -s TERM 90 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 1.4 --framed-maps "${pixels[@]}" -v > "$log.out" 2> "$log.log" || rc=$?
wait
cat "$log.out"
out=$(cat "$log.out")
grep -q '^FAIL' <<<"$out" && bad "a step failed"
for f in "${frames[@]}"; do
  read -r name _ _ _ bx by bz px py pz d3 face rot <<<"$f"
  # the bot's entity at the server's position
  id=$(awk -v p="${spos[$name]:-x}" '$1 == "ENTITY" && ($3" "$4" "$5) == p {print $2}' <<<"$out" | head -1)
  [ -n "$id" ] || { bad "frame $name: no tracked frame at the server's position ${spos[$name]:-?}"; continue; }
  ok "frame $name: entity $id at ${spos[$name]}"
  framed=$(awk -v i="$id" '$1 == "FRAMED" && $2 == i' <<<"$out")
  if [ $name = C ]; then
    same "frame $name (a diamond) not in framed_maps()" "" "$framed"
    grep -qE "^NOMAP $id " <<<"$out" && ok "frame $name: wait_for_framed_map timed out" \
      || bad "frame $name: wait_for_framed_map did not time out"
    continue
  fi
  read -r _ _ fbx fby fbz fface fmap frot fturns <<<"$framed"
  same "frame $name block" "$bx $by $bz" "${fbx:-} ${fby:-} ${fbz:-}"
  same "frame $name facing" "$face" "${fface:-}"
  same "frame $name map id" "${smap[$name]:-?}" "${fmap:-}"
  same "frame $name rotation" "${srot[$name]:-?}" "${frot:-}"
  same "frame $name quarter turns" "$(( ${srot[$name]:-0} % 4 ))" "${fturns:-}"
  read -r _ _ pmap pticks ppic <<<"$(grep -E "^PIXELS $id " <<<"$out")"
  same "frame $name: pixels of map $held arrive, scale + hash + wool + grass as drawn" \
    "$held $draw_scale $draw_pic" "${pmap:-} ${ppic:-}"
  [ -n "${pticks:-}" ] && echo "       (map data $pticks ticks after the wait began)"
done
[ $rc = 0 ] || bad "example exit $rc"
finish
