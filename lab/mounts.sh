#!/usr/bin/env bash
# Living mounts and boats under Grim with the ghast-ext riding helpers (crates/ghast/examples/ride.rs):
# per scene the script summons the mount west of the spawn (saddled / tamed / harnessed by
# console), puts the bot next to it, and the example boards it with a right click
# (Bot::mount), rides a course from the boarding point (8 blocks a side), gets off with the
# sneak key (Bot::dismount) and prints a RESULT line.
#   horse     square on grass, a jump bar jump (0.7) with forward held on the second side
#   step      horse, straight over a slab row and a full block row (step height 1), no jump
#   pig       square with a carrot on a stick, a boost per side (1.8: the server moves the pig)
#   strider   1.16+: square on a lava pool with a warped fungus on a stick, a boost per side
#   camel     26.x: square sprinting, a dash (full bar) on the second side
#   ghast     26.x: happy ghast with a harness, up 6 blocks, the square in the air, down again
#   nautilus  26.x: tame, saddled nautilus in a 3-deep pool, the square, a dash on side two
#   boat      square on a water pool, steered with the left / right keys and the look (1.8: one
#             side north: a 1.8 boat breaks on the bank)
#   regress   the boat / minecart regression scripts (boats.sh + carts.sh, 26.x: entities.sh boat cart)
# PASS per scene = RESULT PASS (boarded, every side reached, still seated at the end, got off,
# no server teleport while riding, no Grim alert in the chat) and 0 Grim flags in the log.
# Also printed: the server's vehicle corrections (vehicle_move, 1.12+) during the run.
#   ./mounts.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4> [scene ...]   (default: every scene of that version)
#   RIDE_EXTRA="--stick-first --record /tmp/pig.rec" ./mounts.sh 26.1 pig   (more example options)
#   NUDGE=0.25 ./mounts.sh 1.16 horse   (a mount that moves while the bot comes: its Motion set to
#             +-NUDGE blocks/tick along x by console every NUDGE_EVERY s (0.15), back and forth,
#             until the bot is on; a mount more than NUDGE_RADIUS blocks (2) from its summon point
#             is teleported back first, so the random walk cannot carry it out of reach)
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example ride
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.1}"; shift || true
BOT=${BOT:-GhastBot11}
bin="$EXAMPLES/ride"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example ride" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@"; }
q() { con "$@" >/dev/null; }
# Per family: entity names, the summon NBT that makes a mount rideable, items, the fluid blocks.
case "$FAMILY" in
  1.8)  all="horse step pig boat regress"; others='@e[type=!Player]'; fix=""
        horse() { echo "summon EntityHorse $1 {Tame:1b,Type:0,SaddleItem:{id:\"minecraft:saddle\",Count:1b,Damage:0s}}"; }
        pig() { echo "summon Pig $1 {Saddle:1b}"; }
        boat() { echo "summon Boat $1"; }
        water="minecraft:water 0"; slab="minecraft:stone_slab 0"; stick=carrot_on_a_stick
        give() { echo "give $BOT minecraft:$1 1"; }
        etype() { case $1 in horse) echo EntityHorse ;; boat) echo Boat ;; *) echo Pig ;; esac; }
        nudge() { echo "entitydata @e[type=$(etype "$1")] {Motion:[$2,0.0,0.0]}"; }
        recall() { echo "tp @e[type=$(etype "$1"),$(old_near "$2")] $2"; }
        players=world/playerdata ;;
  1.12) all="horse step pig boat regress"; others='@e[type=!player]'; fix=0x29
        horse() { echo "summon minecraft:horse $1 {Tame:1b,SaddleItem:{id:\"minecraft:saddle\",Count:1b}}"; }
        pig() { echo "summon minecraft:pig $1 {Saddle:1b}"; }
        boat() { echo "summon minecraft:boat $1"; }
        water="minecraft:water 0"; slab="minecraft:stone_slab 0"
        give() { echo "give $BOT minecraft:$1 1"; }
        nudge() { echo "entitydata @e[type=$1] {Motion:[${2}d,0.0d,0.0d]}"; }
        recall() { echo "tp @e[type=$1,$(old_near "$2")] $2"; }
        players=world/playerdata ;;
  1.16) all="horse step pig strider boat regress"; others='@e[type=!player]'; fix=0x2b
        horse() { echo "summon minecraft:horse $1 {Tame:1b,SaddleItem:{id:\"minecraft:saddle\",Count:1b}}"; }
        pig() { echo "summon minecraft:pig $1 {Saddle:1b}"; }
        strider() { echo "summon minecraft:strider $1 {Saddle:1b}"; }
        boat() { echo "summon minecraft:boat $1"; }
        water=minecraft:water; slab="minecraft:smooth_stone_slab[type=bottom]"
        give() { echo "give $BOT minecraft:$1 1"; }
        fire() { echo "effect give $BOT minecraft:fire_resistance 1000 0 true"; }
        nudge() { echo "data merge entity @e[type=$1,limit=1] {Motion:[${2}d,0.0d,0.0d]}"; }
        recall() { echo "tp @e[type=$1,$(new_near "$2")] $2"; }
        players=world/playerdata ;;
  26.*) all="horse step pig strider camel ghast nautilus boat regress"; others='@e[type=!player]'
        case "$FAMILY" in 26.3) fix=0x3a ;; 26.4) fix=0x3b ;; *) fix=0x39 ;; esac
        saddle() { echo "item replace entity @e[type=$1,limit=1] saddle with minecraft:saddle"; }
        horse() { echo "summon minecraft:horse $1 {Tame:1b}"; saddle horse; }
        pig() { echo "summon minecraft:pig $1"; saddle pig; }
        strider() { echo "summon minecraft:strider $1"; saddle strider; }
        camel() { echo "summon minecraft:camel $1 {Tame:1b}"; saddle camel; }
        ghast() { echo "summon minecraft:happy_ghast $1"
                  echo "item replace entity @e[type=happy_ghast,limit=1] armor.body with minecraft:white_harness"; }
        nautilus() { # tame = an owner (the bot), then the saddle
          local o; o=$(python3 -c 'import sys,uuid,struct; b=uuid.UUID(sys.argv[1]).bytes; print(",".join(str(v) for v in struct.unpack(">4i", b)))' "$(offline_uuid "$BOT")")
          echo "summon minecraft:nautilus $1 {Owner:[I;$o]}"; saddle nautilus; }
        boat() { echo "summon minecraft:oak_boat $1"; }
        water=minecraft:water; slab="minecraft:smooth_stone_slab[type=bottom]"
        give() { echo "give $BOT minecraft:$1 1"; }
        fire() { echo "effect give $BOT minecraft:fire_resistance 1000 0 true"; }
        nudge() { echo "data merge entity @e[type=$1,limit=1] {Motion:[${2}d,0.0d,0.0d]}"; }
        recall() { echo "tp @e[type=$1,$(new_near "$2")] $2"; }
        players=world/players/data ;;
esac
# NUDGE guard: the selector part "farther than NUDGE_RADIUS blocks from <x y z>" (1.8 - 1.12:
# integer selector coordinates and rm=; 1.13+: distance=R..).
old_near() { local x y z; read -r x y z <<<"$1"
  printf 'x=%d,y=%d,z=%d,rm=%s' "$(floor "$x")" "$(floor "$y")" "$(floor "$z")" "${NUDGE_RADIUS:-2}"; }
new_near() { local x y z; read -r x y z <<<"$1"; printf 'x=%s,y=%s,z=%s,distance=%s..' "$x" "$y" "$z" "${NUDGE_RADIUS:-2}"; }
floor() { awk -v v="$1" 'BEGIN { f = int(v); if (f > v) f--; print f }'; }
scenes=${*:-$all}
started=0
# Spigot 1.8 - 1.16.5 remove every animal (horses, pigs, striders) at once with
# spawn-animals=false, the lab default; 26.x keeps summoned ones. No natural spawns either way
# (the doMobSpawning game rule is off).
if ! lab_pid >/dev/null; then LAB_PROPS="${LAB_PROPS:-} spawn-animals=true" "$here/start.sh" "$VER" || exit 1; started=1
elif ! is_modern && ! grep -q '^spawn-animals=true' "$DIR/server.properties"; then
  echo "the $VER lab runs with spawn-animals=false (summoned animals vanish): ./stop.sh $VER first" >&2; exit 2
fi
echo "mounts.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
fail=0
for scene in $scenes; do
  if [ "$scene" = regress ]; then
    if is_modern; then LAB_VER=$VER "$here/entities.sh" boat cart || fail=1
    else "$here/boats.sh" "$VER" water || fail=1; "$here/carts.sh" "$VER" || fail=1; fi
    continue
  fi
  "$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
  q "kill $others"
  # The bot joins at the spawn, not where the last scene left it.
  rm -f "$DIR/$players/$(offline_uuid "$BOT")".dat*
  at="-4.5 4 -3.5"; stand="-4.5 4 -0.5"; setup=(); extra=(); late=(); args=(); opens=()
  home=$at # where the mount is summoned (the NUDGE guard pulls it back there)
  case $scene in
    horse) setup=("$(horse "$at")"); args=(--mount horse --jump 0.7) ;;
    step)  setup=("$(horse "$at")" "fill -8 4 -6 -1 4 -6 $slab" "fill -8 4 -9 -1 4 -9 minecraft:stone")
           args=(--mount horse --course line --leg 9) ;;
    pig)   setup=("$(pig "$at")"); extra=("$(give carrot_on_a_stick)")
           args=(--mount pig --stick carrot_on_a_stick --boost) ;;
    strider)
           setup=("fill -15 3 -15 -1 3 -2 minecraft:lava" "$(strider "-4.5 4 -3.5")")
           extra=("$(give warped_fungus_on_a_stick)" "$(fire)")
           args=(--mount strider --stick warped_fungus_on_a_stick --boost) ;;
    camel) setup=("$(camel "$at")"); args=(--mount camel --sprint --jump 1) ;;
    ghast) # An idle happy ghast drifts off: it waits in a glass cage (a gap at the bot's eye
           # height on the south side for the right click) that goes once the bot is on.
           stand="-4.5 4 0.5"; opens=("fill -8 4 -7 -2 9 -1 minecraft:air")
           setup=("fill -8 4 -7 -2 9 -1 minecraft:glass" "fill -7 4 -6 -3 8 -2 minecraft:air" "fill -7 4 -1 -3 5 -1 minecraft:air")
           mapfile -t late < <(ghast "$at"); args=(--mount happy_ghast --course fly) ;;
    nautilus) # It swims off: glass walls around it in the pool (the bank is the fourth side)
           # until the bot is on.
           stand="-4.5 4 -1.5"; walls=("-7 1 -7 -2 3 -7" "-7 1 -7 -7 3 -3" "-2 1 -7 -2 3 -3")
           setup=("fill -15 1 -15 -1 3 -3 $water")
           for w in "${walls[@]}"; do setup+=("fill $w minecraft:glass"); opens+=("fill $w $water"); done
           # Inside the walls one block deep, so it stays in reach.
           home="-4.5 3 -3.5"; setup+=("fill -6 1 -6 -3 2 -3 minecraft:dirt" "$(nautilus "$home")")
           args=(--mount nautilus --course swim --jump 1) ;;
    boat)  stand="-4.5 4 -1.5"; setup=("fill -15 2 -15 -1 3 -3 $water" "$(boat "-4.5 4 -3.5")")
           # 1.8: a boat that hits the bank faster than 0.2 breaks (vanilla), and it coasts far:
           # one short side north, then off (boats.sh covers the rest).
           args=(--mount boat); [ "$FAMILY" = 1.8 ] && args+=(--course line --leg 5 --boat-look) ;;
    *) echo "unknown scene $scene (this version: $all)" >&2; fail=1; continue ;;
  esac
  for c in "${setup[@]}"; do q "$c"; done
  since=$(date +%H:%M:%S)
  log="$DIR/logs/mounts-$scene.log"
  # The bot waits 140 ticks after the join (--settle) for this tp (a tp takes a rider off).
  ( sleep 3; q "gamemode survival $BOT" "clear $BOT" "tp $BOT $stand 180 20"
    for c in "${extra[@]}"; do q "$c"; done
    for c in "${late[@]}"; do q "$c"; done
    if [ -n "${NUDGE:-}" ] && [ ${#args[@]} -gt 1 ] && [ "${args[0]}" = --mount ]; then
      # Console latency makes the +/- pushes uneven, so the mount random-walks: the guard
      # teleports it back to its summon point whenever it is more than NUDGE_RADIUS blocks off
      # (it once drifted out of the bot's search range before the bot looked). CMD_WAIT=0: the
      # output is not read, and the default 0.7 s wait would stretch NUDGE_EVERY to ~0.9 s.
      ( sign=; for _ in $(seq 1 400); do grep -aq 'boarded\|FAIL' "$log" 2>/dev/null && break
          CMD_WAIT=0 q "$(recall "${args[1]}" "$home")" "$(nudge "${args[1]}" "$sign$NUDGE")"
          if [ -z "$sign" ]; then sign=-; else sign=; fi
          sleep "${NUDGE_EVERY:-0.15}"; done ) &
    fi
    if [ ${#opens[@]} -gt 0 ]; then
      for _ in $(seq 1 300); do grep -aq 'boarded\|FAIL' "$log" 2>/dev/null && break; sleep 0.1; done
      for c in "${opens[@]}"; do q "$c"; done
    fi ) &
  rc=0
  # shellcheck disable=SC2086 # RIDE_EXTRA: more example options, word-split on purpose
  GHAST_TRACE=1 timeout -s TERM 150 "$bin" "${args[@]}" ${RIDE_EXTRA:-} --host 127.0.0.1 --port "$PORT" \
    --username "$BOT" --version "$GAME" --minutes 2 --settle 140 -v > "$log.out" 2> "$log" || rc=$?
  wait
  res=$(grep -a '^RESULT' "$log.out" | tail -1)
  echo "$scene: exit $rc; ${res:-no RESULT line}"
  grep -aE 'FAIL|ALERT|boarded|jump bar|got off|did not arrive|boost:' "$log" | sed -E 's/^[0-9:.]+ +[A-Z]+ +/  /' | cut -c1-170
  [ -n "$fix" ] && echo "  server vehicle corrections (vehicle_move $fix): $(grep -ac -- "<- $fix " "$log")"
  f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
  [ $rc = 0 ] && [ -z "$f" ] && [[ "$res" == *PASS ]] || fail=1
  q "kill $others"
done
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $fail = 0 ] && echo "mounts.sh $VER: PASS" || echo "mounts.sh $VER: FAIL"
exit $fail
