#!/usr/bin/env bash
# Combat and hands scenarios under Grim (crates/ghast/examples/combat_probe.rs), one probe run per
# scenario; each prints its Grim flags, the bots' setbacks / alerts and a summary line.
#
#   ./combat.sh <1.8|1.12|1.16> [scenario ...]      default: all scenarios
#
# Scenarios:
#   sprint-mob plain-mob        sprint / walking attacks on a NoAI cow (1000 health)
#   sprint-player plain-player  the same on a second bot that walks in a square (knockback while walking)
#   crowd                       sprint attacks into three walking bots (entity picking at drawn positions)
#   miss                        left presses at the sky with gaps of 2..15 ticks while walking
#   equip equip-walk            right-click two armor sets from the hotbar (standing / walking)
#   eat eat-sprint              golden apples while walking / sprinting
#   bow bow-sprint              bow drawn 25 ticks, released, while walking / sprinting
#   block block-sprint          1.8: sword block; 1.12 / 1.16: shield; while walking / sprinting
#   inventory                   own inventory opened with movement keys held (+ two clicks, close)
#   inventory-repress           the same, the keys let go for a tick and pressed again while it is
#                               open (1.16.5 walks and sprints on: InventoryScreen passes the keys)
#   clicks<N> clicks<N>-mob     queued left clicks (TickContext::press) at N per second (e.g.
#                               clicks12, clicks20) while strafing and turning, on a walking bot
#                               (resistance) or on the NoAI cow (-mob)
#
# Starts the lab if it is not running (and stops it at the end in that case). Run time: about
# 40 s per scenario. MINUTES (default 0.5) sets each run's length; KEEP=1 leaves a lab it started
# running; COW_NBT adds tags to the cow (e.g. COW_NBT=Invulnerable:1b: the hits do not land).
# Needs: cargo build -p ghast --release --example combat_probe
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"; shift
bin="$EXAMPLES/combat_probe"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --example combat_probe" >&2; exit 2; }
mins=${MINUTES:-0.5}
A=${ATTACKER:-GhastBot2}
V=(GhastBot3 GhastBot4 GhastBot13)
all=(sprint-mob plain-mob sprint-player plain-player crowd miss equip equip-walk eat eat-sprint bow bow-sprint block block-sprint inventory inventory-repress)
[ $# -gt 0 ] || set -- "${all[@]}"
con() { "$here/console.sh" "$VER" "$@" >/dev/null; }

PLAYER=player; [ "$FAMILY" = 1.8 ] && PLAYER=Player   # 1.8 entity names are capitalised
case "$FAMILY" in
  1.8)  cow="Cow"; nbt='{NoAI:1,Silent:1,PersistenceRequired:1,Attributes:[{Name:"generic.maxHealth",Base:1000.0}],Health:1000.0f}'
        eff() { echo "effect $1 $2 1000 $3 true"; }; inv0() { echo "replaceitem entity $1 slot.inventory.0 $2"; } ;;
  1.12) cow="cow"; nbt='{NoAI:1b,Silent:1b,PersistenceRequired:1b,Attributes:[{Name:"generic.maxHealth",Base:1000.0}],Health:1000.0f}'
        eff() { echo "effect $1 $2 1000 $3 true"; }; inv0() { echo "replaceitem entity $1 slot.inventory.0 $2"; } ;;
  *)    cow="cow"; nbt='{NoAI:1b,Silent:1b,PersistenceRequired:1b,Attributes:[{Name:"generic.max_health",Base:1000.0}],Health:1000.0f}'
        eff() { echo "effect give $1 minecraft:$2 1000 $3 true"; }; inv0() { echo "replaceitem entity $1 inventory.0 $2"; } ;;
esac

# Animals (the target cow) need spawn-animals=true: the lab template has it off, and 1.8 / 1.12 /
# 1.16 remove every animal in such a world at once. Restart the lab with it when it runs without.
started=0
if lab_pid >/dev/null && ! grep -q '^spawn-animals=true' "$DIR/server.properties"; then "$here/stop.sh" "$VER" >/dev/null; fi
if ! lab_pid >/dev/null; then LAB_PROPS="spawn-animals=true ${LAB_PROPS:-}" "$here/start.sh" "$VER" || exit 1; started=1; fi
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
con "gamerule naturalRegeneration true" "kill @e[type=!$PLAYER]"
logs_base="$DIR/logs/combat"; mkdir -p "$logs_base"; runs=0
fail=0; table=()

# probe <name> <user> <env...>: one bot in the background, its pid in $!
probe() {
  local name=$1 user=$2; shift 2
  env "$@" timeout -s TERM $(( ${mins%.*} * 60 + 90 )) "$bin" --host 127.0.0.1 --port "$PORT" \
    --username "$user" --version "$GAME" --minutes "$mins" ${PROBE_ARGS:-} 2> "$logs/$name-$user.log" &
}

run() {
  local s=$1 pids=() victims=() t
  local since; since=$(date +%H:%M:%S)
  # Each run its own log directory (a repeated scenario keeps the earlier logs).
  runs=$((runs + 1)); logs="$logs_base/$(date +%H%M%S)-$runs"; mkdir -p "$logs"
  con "kill @e[type=!$PLAYER]"
  case "$s" in
    sprint-mob|plain-mob)
      con "summon $cow 5.5 4 -6.5 ${nbt%\}}${COW_NBT:+,$COW_NBT}}"
      t=0; [ "$s" = sprint-mob ] && t=1
      probe "$s" "$A" PROBE=attack TARGET=mob SPRINT=$t; pids+=($!) ;;
    sprint-player|plain-player|crowd)
      local n=1; [ "$s" = crowd ] && n=3
      for ((i = 0; i < n; i++)); do victims+=("${V[$i]}"); probe "$s" "${V[$i]}" PROBE=victim; pids+=($!); done
      t=0; [ "$s" != plain-player ] && t=1
      probe "$s" "$A" PROBE=attack TARGET=player SPRINT=$t; pids+=($!) ;;
    miss) probe "$s" "$A" PROBE=miss; pids+=($!) ;;
    equip|equip-walk)
      t=0; [ "$s" = equip-walk ] && t=1
      probe "$s" "$A" PROBE=equip WALK=$t; pids+=($!) ;;
    eat|eat-sprint|bow|bow-sprint|block|block-sprint)
      t=0; [ "${s#*-}" = sprint ] && t=1
      local hold=40; [ "${s%-*}" = bow ] && hold=25
      probe "$s" "$A" PROBE=use SPRINT=$t HOLD=$hold; pids+=($!) ;;
    inventory) probe "$s" "$A" PROBE=inventory; pids+=($!) ;;
    inventory-repress) probe "$s" "$A" PROBE=inventory REPRESS=1; pids+=($!) ;;
    clicks*)
      local cps=${s#clicks}; cps=${cps%-mob}
      if [ "${s%-mob}" != "$s" ]; then
        con "summon $cow 5.5 4 -6.5 ${nbt%\}}${COW_NBT:+,$COW_NBT}}"
        probe "$s" "$A" PROBE=clicks TARGET=mob CPS="$cps"; pids+=($!)
      else
        victims+=("${V[0]}"); probe "$s" "${V[0]}" PROBE=victim; pids+=($!)
        probe "$s" "$A" PROBE=clicks TARGET=player CPS="$cps"; pids+=($!)
      fi ;;
    *) echo "unknown scenario $s" >&2; return ;;
  esac
  sleep 4
  # Place the bots and hand out the items once they are online.
  # Items lying around (arrows of an earlier run) would be picked up between the commands.
  local cmds=("kill @e[type=Item]" "kill @e[type=item]" "kill @e[type=Arrow]" "kill @e[type=arrow]" "clear $A" "tp $A 5.5 4 -12.5 0 0")
  for ((i = 0; i < ${#victims[@]}; i++)); do
    cmds+=("clear ${victims[$i]}" "tp ${victims[$i]} $((4 + i)).5 4 -6.5 180 0" "$(eff "${victims[$i]}" resistance 4)")
  done
  case "$s" in
    equip*) cmds+=("give $A minecraft:iron_helmet" "give $A minecraft:iron_chestplate" "give $A minecraft:iron_leggings"
                   "give $A minecraft:iron_boots" "give $A minecraft:diamond_helmet" "give $A minecraft:diamond_chestplate"
                   "give $A minecraft:diamond_leggings" "give $A minecraft:diamond_boots") ;;
    eat*) cmds+=("give $A minecraft:golden_apple 64") ;;
    bow*) cmds+=("give $A minecraft:bow" "give $A minecraft:arrow 64") ;;
    block*) if [ "$FAMILY" = 1.8 ]; then cmds+=("give $A minecraft:diamond_sword"); else cmds+=("give $A minecraft:shield"); fi ;;
    inventory*) cmds+=("$(inv0 "$A" minecraft:stone\ 10)") ;;
  esac
  con "${cmds[@]}"
  for p in "${pids[@]}"; do wait "$p"; done
  sleep 1
  local flags summ al
  flags=$("$here/alerts.sh" "$VER" --count --since "$since" | sed 's/^ *//' | paste -sd, -)
  summ=$(grep -ah "summary mode" "$logs/$s-$A.log" | tail -1 | sed 's/.*summary mode //')
  al=$(cat "$logs/$s"-*.log | grep -ac "ALERT")
  [ -n "$summ" ] || { summ="NO SUMMARY (see $logs/$s-$A.log)"; fail=1; }
  for v in "${victims[@]}"; do summ+=" | $v: $(grep -ah 'summary mode' "$logs/$s-$v.log" | tail -1 | grep -aoE 'hurts [0-9]+|setbacks [0-9]+' | paste -sd' ' -)"; done
  [ -z "$flags" ] && [ "$al" = 0 ] || fail=1
  table+=("$VER $s: flags [${flags:-none}] bot alerts $al; $summ")
  echo "${table[-1]}"
}

for s in "$@"; do run "$s"; done
con "kill @e[type=!$PLAYER]"
[ "$started" = 1 ] && [ -z "${KEEP:-}" ] && "$here/stop.sh" "$VER"
echo "--- $VER"; printf '%s\n' "${table[@]}"
[ "$fail" = 0 ] && echo "PASS: 0 Grim flags, 0 bot alerts" || echo "FAIL (or flags to look at)"
exit "$fail"
