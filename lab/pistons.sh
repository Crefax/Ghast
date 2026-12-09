#!/usr/bin/env bash
# Pistons under Grim on the legacy labs (crates/ghast/examples/piston_probe.rs): per layout the script
# builds pistons with console commands, places the bot, runs a clock (a power block set and removed
# every CLOCK_HALF seconds, default 1.5, for CLOCK_SECS, default 20), stops it retracted, then asks the
# server for the bot's position (a relative `tp NAME ~ ~ ~`) and compares it with the position the bot
# thinks the server has. Prints per layout: Grim flags (check names), the bot's teleports, the position
# difference. More teleports than a quiet run are setbacks: Grim's, or on 1.12 the server's own
# "moved wrongly" correction after its piston moved the player (logged as a WARN).
#
#   ./pistons.sh <1.8|1.12|1.16|26.1|26.2|26.3> [layout ...]      default: all layouts
#
# Layouts (all on the test pad, z -14 .. -6):
#   up up-sticky                standing on a piston facing up (sticky: on the block it pushes and pulls)
#   push-east push-west push-north push-south   standing in front of a piston: pushed along
#   push-wall                   a piston pushes a block into the bot, a glass wall behind the bot
#   down                        a piston above the bot extends down onto it
#   beside                      standing beside a block that a piston pushes past
#   row-walk row-sprint         walking / sprinting across a row of 10 clocked pistons facing up
#   slime-jump                  jumping on a slime block on a clocked sticky piston facing up
#   sticky-pull                 standing on a block that a sticky piston pulls away and pushes back
#   honey-jump honey-ride       1.16 / 26.x only: jumping on honey on a clocked sticky piston; riding honey pushed sideways
#   mobs                        cows (no AI) in front of a clocked piston and on one facing up, the bot
#                               beside them looking at them, entity tracking on (TRACK=1): the client moves
#                               its copies; the probe logs the drawn and the server positions at the end
#
# Starts the lab if it is not running (and stops it at the end in that case; KEEP=1 leaves it).
# Needs: cargo build -p ghast --release --example piston_probe
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"; shift
case "$FAMILY" in 1.8|1.12|1.16|26.1|26.2|26.3|26.4) ;; *) echo "pistons.sh: 1.8, 1.12, 1.16, 26.1, 26.2, 26.3 or 26.4" >&2; exit 2 ;; esac
# Block states in commands (1.16 and 26.x) instead of data values.
states() { [ "$FAMILY" = 1.16 ] || is_modern; }
bin="$EXAMPLES/piston_probe"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --example piston_probe" >&2; exit 2; }
BOT=${BOT:-GhastBot4}
half=${CLOCK_HALF:-1.5}; secs=${CLOCK_SECS:-20}
all=(up up-sticky push-east push-west push-north push-south push-wall down beside row-walk row-sprint slime-jump sticky-pull)
states && all+=(honey-jump honey-ride)
[ $# -gt 0 ] || set -- "${all[@]}"
con() { CMD_WAIT=${CW:-0.05} "$here/console.sh" "$VER" "$@" >/dev/null; }
P=minecraft:piston; S=minecraft:sticky_piston; RB=minecraft:redstone_block
# st <block> <facing 0-5>: a piston spec for setblock / fill (1.16: block states, else the data value).
st() {
  if states; then local f=(down up north south west east); echo "$1[facing=${f[$2]}]"
  else echo "$1 $2"; fi
}
SLIME=minecraft:slime; states && SLIME=minecraft:slime_block
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
logs="$DIR/logs/pistons"; mkdir -p "$logs"
fail=0; table=()
# Teleports of a quiet run: the join, the placement (1.12 sends it twice), the query.
base=3; [ "$FAMILY" = 1.12 ] && base=4; [ "$FAMILY" = 1.16 ] && base=3

# layout <name>: sets setup (commands), on / off (the clock's two states), tp (bot start), mode.
layout() {
  setup=(); after=(); on=(); off=(); named=(); mode=stand; turn=40; track=
  local y=4 z=-10 zc=-9.5
  case "$1" in
    up)        setup=("setblock 2 3 $z $(st $P 1)"); on=("setblock 2 2 $z $RB"); off=("setblock 2 2 $z minecraft:dirt")
               tp="2.5 4 $zc 0 0" ;;
    up-sticky) setup=("setblock 2 3 $z $(st $S 1)" "setblock 2 4 $z minecraft:stone"); on=("setblock 2 2 $z $RB")
               off=("setblock 2 2 $z minecraft:dirt"); tp="2.5 5 $zc 0 0" ;;
    push-east)  setup=("setblock 2 $y $z $(st $P 5)"); on=("setblock 1 $y $z $RB"); off=("setblock 1 $y $z minecraft:air"); tp="3.5 4 $zc 90 0" ;;
    push-west)  setup=("setblock 2 $y $z $(st $P 4)"); on=("setblock 3 $y $z $RB"); off=("setblock 3 $y $z minecraft:air"); tp="1.5 4 $zc -90 0" ;;
    push-south) setup=("setblock 2 $y $z $(st $P 3)"); on=("setblock 2 $y $((z - 1)) $RB"); off=("setblock 2 $y $((z - 1)) minecraft:air"); tp="2.5 4 -8.5 180 0" ;;
    push-north) setup=("setblock 2 $y $z $(st $P 2)"); on=("setblock 2 $y $((z + 1)) $RB"); off=("setblock 2 $y $((z + 1)) minecraft:air"); tp="2.5 4 -10.5 0 0" ;;
    push-wall) setup=("setblock 2 $y $z $(st $P 5)" "setblock 3 $y $z minecraft:stone" "fill 5 4 $((z - 1)) 5 6 $((z + 1)) minecraft:glass")
               on=("setblock 1 $y $z $RB"); off=("setblock 1 $y $z minecraft:air"); tp="4.5 4 $zc 90 0" ;;
    down)      setup=("setblock 2 6 $z $(st $P 0)"); on=("setblock 2 7 $z $RB"); off=("setblock 2 7 $z minecraft:air"); tp="2.5 4 $zc 0 0" ;;
    beside)    setup=("setblock 2 $y $z $(st $P 5)" "setblock 3 $y $z minecraft:stone"); on=("setblock 1 $y $z $RB")
               off=("setblock 1 $y $z minecraft:air"); tp="4.5 4 -8.7 0 0" ;;
    row-walk|row-sprint)
               setup=("fill 4 3 -14 13 3 -14 $(st $P 1)"); on=("fill 4 2 -14 13 2 -14 $RB"); off=("fill 4 2 -14 13 2 -14 minecraft:dirt")
               tp="2.5 4 -13.5 -90 0"; mode=${1#row-}; turn=60 ;;
    slime-jump) setup=("setblock 2 3 $z $(st $S 1)" "setblock 2 4 $z $SLIME"); on=("setblock 2 2 $z $RB")
               off=("setblock 2 2 $z minecraft:dirt"); tp="2.5 5 $zc 0 0"; mode=jump ;;
    sticky-pull) setup=("setblock 2 $y $z $(st $S 5)" "setblock 3 $y $z minecraft:stone"); on=("setblock 1 $y $z $RB")
               off=("setblock 1 $y $z minecraft:air"); tp="4.5 5 $zc 90 0" ;;
    honey-jump) # 1.16: jumping on a honey block on a clocked sticky piston facing up
               setup=("setblock 2 3 $z $(st $S 1)" "setblock 2 4 $z minecraft:honey_block"); on=("setblock 2 2 $z $RB")
               off=("setblock 2 2 $z minecraft:dirt"); tp="2.5 5 $zc 0 0"; mode=jump ;;
    honey-ride) # 1.16: standing on a honey block a sticky piston pushes sideways and pulls back (drag)
               setup=("setblock 2 $y $z $(st $S 5)" "setblock 3 $y $z minecraft:honey_block"); on=("setblock 1 $y $z $RB")
               off=("setblock 1 $y $z minecraft:air"); tp="3.5 5 $zc 90 0" ;;
    mobs)      # Named armor stands: the labs run with spawn-animals / spawn-monsters off, and CraftBukkit
               # cancels every non-plugin spawn of an animal or monster then, `summon` included (1.12
               # says "Unable to summon object", 1.16 says "Summoned" but the mob is gone at once).
               # Armor stands are neither, so they stay. Summoned once the bot is there (a summon into an
               # unloaded chunk fails).
               setup=("setblock 2 $y $z $(st $P 5)" "setblock 4 3 $z $(st $P 1)")
               local stand=armor_stand n1='{CustomName:"gm1"}' n2='{CustomName:"gm2"}'
               [ "$FAMILY" = 1.8 ] && stand=ArmorStand
               # 1.16: CustomName is a JSON string; 26.x reads a text component (a plain SNBT string;
               # the 1.16 form would name the stand with the quotes).
               [ "$FAMILY" = 1.16 ] && { n1="{CustomName:'\"gm1\"'}"; n2="{CustomName:'\"gm2\"'}"; }
               after=("summon $stand 3.5 4 $zc $n1" "summon $stand 4.5 4 $zc $n2"); named=(gm1 gm2)
               on=("setblock 1 $y $z $RB" "setblock 4 2 $z $RB"); off=("setblock 1 $y $z minecraft:air" "setblock 4 2 $z minecraft:dirt")
               tp="3.5 4 -7.5 180 20"; track=1 ;;
    *) echo "unknown layout $1" >&2; return 1 ;;
  esac
}

run() {
  local l=$1 log="$logs/$1.log" since pid server srv diff
  layout "$l" || return
  "$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
  con "kill @e[type=!Player]" "kill @e[type=!player]" "${setup[@]}"
  # sticky-pull: the piston extended (with its block) before the bot arrives.
  [ "$l" = sticky-pull ] && { sleep 0.5; con "${on[@]}"; sleep 1; }
  since=$(date +%H:%M:%S)
  TRACK=$track PROBE=$mode TURN=$turn timeout -s TERM $((secs + 60)) "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" \
    --version "$GAME" --minutes "$(python3 -c "print(($secs + 14) / 60)")" 2> "$log" &
  pid=$!
  sleep 3; con "tp $BOT $tp"; sleep 3
  [ ${#after[@]} -gt 0 ] && { con "${after[@]}"; sleep 1; }
  local t_end=$(( $(date +%s) + secs ))
  while [ "$(date +%s)" -lt "$t_end" ]; do
    con "${on[@]}"; sleep "$half"; con "${off[@]}"; sleep "$half"
  done
  con "${off[@]}"
  sleep 2
  local had
  if states; then
    # 1.16 / 26.x: a console `tp NAME ~ ~ ~` is relative to the console (world origin), so read the
    # position instead (no teleport); the bot's view is its end position.
    server=$(CMD_WAIT=0.5 "$here/console.sh" "$VER" "data get entity $BOT Pos" | grep -aoE 'entity data: \[[-0-9.Ed, ]+\]' | tail -1)
    wait "$pid"
    sleep 1
    srv=$(echo "$server" | sed -E 's/.*\[//; s/\]//; s/d//g; s/,//g')
    had=$(grep -a "end position" "$log" | tail -1 | sed -E 's/.*end position ([-0-9. ]+);.*/\1/')
  else
    server=$(CMD_WAIT=0.5 "$here/console.sh" "$VER" "tp $BOT ~ ~ ~" | grep -aoE 'Teleported [A-Za-z0-9_]+ to [-0-9.E, ]+' | tail -1)
    wait "$pid"
    sleep 1
    srv=$(echo "$server" | sed -E 's/.* to //; s/,//g')
    # The bot's view of what the server has, at the query's (last) teleport.
    had=$(grep -a "teleport [0-9]*:" "$log" | tail -1 | sed -E 's/.*server had ([-0-9. ]+), now.*/\1/')
  fi
  # Named entities (mobs): the server's position per name, after the bot left (the clock is off, they
  # rest), next to the client's drawn copy nearest to it (the probe's end lines).
  local n q
  for n in "${named[@]}"; do
    if states; then
      q=$(CMD_WAIT=0.5 "$here/console.sh" "$VER" "data get entity @e[name=$n,limit=1] Pos" | grep -aoE 'entity data: \[[-0-9.Ed, ]+\]' | tail -1 | sed -E 's/.*\[//; s/\]//; s/d//g; s/,//g')
    else
      q=$(CMD_WAIT=0.5 "$here/console.sh" "$VER" "tp @e[name=$n] ~ ~ ~" | grep -aoE 'Teleported [A-Za-z0-9_]+ to [-0-9.E, ]+' | tail -1 | sed -E 's/.* to //; s/,//g')
    fi
    table+=("$VER $l: $n server ${q:-none}; $(python3 - "$q" "$log" <<'PY'
import re, sys
try:
    s = list(map(float, sys.argv[1].split()))
except ValueError:
    s = []
best = None
for line in open(sys.argv[2], errors="replace"):
    m = re.search(r"entity (\d+) drawn ([-0-9.]+) ([-0-9.]+) ([-0-9.]+) server ([-0-9.]+) ([-0-9.]+) ([-0-9.]+)", line)
    if m and len(s) == 3:
        v = list(map(float, m.groups()[1:]))
        d = sum((a - b) ** 2 for a, b in zip(v[:3], s))
        if best is None or d < best[0]:
            best = (d, m.group(1), v)
if best is None:
    print("no tracked copy")
else:
    _, i, v = best
    print("entity %s drawn %.5f %.5f %.5f (diff %s), last sent %.5f %.5f %.5f (diff %s)" % (
        i, *v[:3], " ".join("%.5f" % (a - b) for a, b in zip(s, v[:3])),
        *v[3:], " ".join("%.5f" % (a - b) for a, b in zip(s, v[3:]))))
PY
)")
    echo "${table[-1]}"
  done
  diff=$(python3 -c "import sys; a=list(map(float,sys.argv[1].split())); b=list(map(float,sys.argv[2].split())); print(' '.join('%.5f' % (x-y) for x,y in zip(a,b)))" "$srv" "$had" 2>/dev/null || echo "?")
  local flags tps al
  flags=$("$here/alerts.sh" "$VER" --count --since "$since" | sed 's/^ *//' | paste -sd, -)
  tps=$(grep -ac "teleport [0-9]*:" "$log"); al=$(grep -ac ALERT "$log")
  [ -z "$flags" ] && [ "$al" = 0 ] && [ "$tps" -le "$base" ] || fail=1
  case "$diff" in "0.00000 0.00000 0.00000"|"-0.00000 0.00000 0.00000") ;; *) fail=1 ;; esac
  table+=("$VER $l ($mode): flags [${flags:-none}], bot teleports $tps (base $base: join, placement, query), alerts $al; server $srv, bot's server pose $had, diff $diff")
  echo "${table[-1]}"
}

for l in "$@"; do run "$l"; done
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
[ "$started" = 1 ] && [ -z "${KEEP:-}" ] && "$here/stop.sh" "$VER"
echo "--- $VER"; printf '%s\n' "${table[@]}"
[ "$fail" = 0 ] && echo "PASS: 0 Grim flags, no extra teleports, bot == server" || echo "FAIL (or flags to look at)"
exit "$fail"
