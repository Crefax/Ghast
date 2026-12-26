#!/usr/bin/env bash
# A sub-version lab (1.12.1, 1.16.2, 1.16.3, 1.16.4 under Grim; 26.4.1 on the vanilla server; any
# lab works), four phases:
#   afk    - stands for 100 s (the server's keep-alives answered, no time-out)
#   course - movement_course for 2 minutes (walk / sprint / jump / sneak / step-up / ice / slime /
#            soul sand / water laps)
#   dig    - dig_place for 60 s (breaks the grass next to the spawn, places dirt back; more than 20
#            blocks broken)
#   chest  - inventory_probe (opens a chest, clicks of every mode, compares the prediction)
# Per phase: exit code, the server's teleports other than the phase's own /tp (setbacks), Grim
# flags, and the server's disconnect lines for the bot (kicks show their reason there). A vanilla
# lab has no Grim: its movement check is the setbacks and the server's own "moved wrongly / too
# quickly" lines (alerts.sh --count), each of which fails the phase like a flag does.
#   ./subversion-check.sh <version> [afk course dig chest]
# Needs: cargo build -p ghast --release --example afk --example movement_course \
#          --example dig_place --example inventory_probe
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-}"; shift || true
phases=${*:-afk course dig chest}
ex="$EXAMPLES"
for b in afk movement_course dig_place inventory_probe; do
  [ -x "$ex/$b" ] || { echo "build it first: cargo build -p ghast --release --example $b" >&2; exit 2; }
done
q() { "$here/console.sh" "$VER" "$@" >/dev/null; }
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
if [ "$FAMILY" = 1.12 ]; then
  chest='setblock 0 4 2 chest 2 replace {Items:[{Slot:0b,id:"minecraft:stone",Count:64b},{Slot:1b,id:"minecraft:dirt",Count:5b},{Slot:2b,id:"minecraft:wool",Damage:1s,Count:10b},{Slot:3b,id:"minecraft:planks",Count:12b}]}'
elif is_modern; then # 1.20.5+ item stacks: an int `count`
  chest='setblock 0 4 2 minecraft:chest[facing=north]{Items:[{Slot:0b,id:"minecraft:stone",count:64},{Slot:1b,id:"minecraft:dirt",count:5},{Slot:2b,id:"minecraft:orange_wool",count:10},{Slot:3b,id:"minecraft:oak_planks",count:12}]}'
else
  chest='setblock 0 4 2 minecraft:chest[facing=north]{Items:[{Slot:0b,id:"minecraft:stone",Count:64b},{Slot:1b,id:"minecraft:dirt",Count:5b},{Slot:2b,id:"minecraft:orange_wool",Count:10b},{Slot:3b,id:"minecraft:oak_planks",Count:12b}]}'
fi
playerdata=world/playerdata; is_modern && playerdata=world/players/data
# Clientbound keep_alive (the afk phase counts them in the packet trace).
case "$FAMILY" in 26.1|26.2) keep_alive=0x2c ;; 26.3) keep_alive=0x2d ;; 26.4) keep_alive=0x2e ;; *) keep_alive=0x1f ;; esac
fail=0
clean="0 Grim flags"
# Grim on this build: its enable line in the current server log (old builds may fail to load it).
if is_vanilla; then
  clean="0 movement complaints"
  echo "vanilla server, no Grim: setbacks and the server's own movement complaints are the check"
elif grep -aq 'GrimAC\] Enabling GrimAC' "$DIR/logs/latest.log"; then echo "Grim: loaded"; else
  echo "Grim: NOT loaded (flags below mean nothing): $(grep -a 'GrimAC' "$DIR/logs/latest.log" | grep -a 'ERROR' | head -1)"; fail=1; fi
for phase in $phases; do
  "$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
  case $phase in
    afk) bot=GhastBot4; tp_to=none ;;
    course) bot=GhastBot2; tp_to="0.5 4.0 0.5" ;;
    dig) bot=GhastBot6; tp_to="0.5 4.0 0.5" ;;
    chest) bot=GhastBot3; tp_to="0.5 4.0 0.5" ;;
    *) echo "unknown phase $phase" >&2; continue ;;
  esac
  # Every phase joins at the spawn pad, not where an earlier run left the account.
  rm -f "$DIR/$playerdata/$(offline_uuid "$bot")".dat*
  log="$DIR/logs/subversion-$phase.log"
  since=$(date +%H:%M:%S)
  common=(--host 127.0.0.1 --port "$PORT" --username "$bot" --version "$GAME" -v)
  rc=0
  case $phase in
    afk)
      GHAST_TRACE=1 timeout -s TERM 160 "$ex/afk" "${common[@]}" --minutes 1.67 > "$log.out" 2> "$log" || rc=$? ;;
    course)
      # --grim-compat by default: the seed-7 laps hop from soul sand onto the grass edge, the
      # known vanilla step-up Grim 2.3.73 sets back (COURSE_ARGS= for the vanilla stream).
      timeout -s TERM 200 "$ex/movement_course" "${common[@]}" --seed 7 --minutes 2 ${COURSE_ARGS---grim-compat} \
        > "$log.out" 2> "$log" || rc=$? ;;
    dig)
      # The dirt must be in hand before the first place (dig_place starts digging at tick 30).
      when_joined "$bot" "gamemode survival $bot" "clear $bot" "give $bot dirt 64" &
      timeout -s TERM 120 "$ex/dig_place" "${common[@]}" --minutes 1 > "$log.out" 2> "$log" || rc=$?
      wait ;;
    chest)
      q "$chest"
      # Before the probe aims (it waits 40 ticks): yaw exactly 0, which its whole mouse steps keep.
      when_joined "$bot" "gamemode survival $bot" "clear $bot" "tp $bot 0.5 4 0.5 0 0" "give $bot stone 30" \
        "give $bot dirt 60" "give $bot diamond_helmet 1" "give $bot ender_pearl 10" &
      GHAST_TRACE=1 timeout -s TERM 120 "$ex/inventory_probe" "${common[@]}" > "$log.out" 2> "$log" || rc=$?
      wait
      q "setblock 0 4 2 air" ;;
  esac
  login=$(grep -a 'logged in to' "$log" | head -1 | sed 's/.*logged in to //')
  tps=$(grep -a 'teleport .* we had sent' "$log" | grep -avc "teleport $tp_to ")
  f=$("$here/alerts.sh" "$VER" --count --since "$since")
  echo "$phase ($bot): exit $rc; login ${login:-NONE}; setbacks $tps; ${f:-$clean}"
  case $phase in
    # A server kicks after 30 s without the answers.
    afk) echo "  server keep-alives received: $(grep -ac -- "<- $keep_alive " "$log"); $(grep -a 'session ended' "$log" | tail -1 | sed 's/.*INFO  //')" ;;
    course) echo "  legs arrived: $(grep -ac 'INFO  leg ' "$log"), alerts: $(grep -ac ALERT "$log")" ;;
    dig)
      grep -a 'time limit' "$log" | sed 's/^/  /'
      broken=$(grep -aoE 'time limit: [0-9]+ broken' "$log" | grep -oE '[0-9]+' | head -1)
      [ "${broken:-0}" -gt 20 ] || { echo "  FAIL: ${broken:-0} blocks broken (want more than 20)"; fail=1; } ;;
    chest) grep -a 'PASS\|FAIL\|accepted' "$log.out" | sed 's/^/  /' ;;
  esac
  awk -v s="[$since" 'substr($0, 1, length(s)) >= s' "$DIR/logs/latest.log" | grep -a "$bot lost connection\|$bot.*kick" | sed 's/^/  server: /'
  [ $rc = 0 ] && [ "$tps" = 0 ] && [ -z "$f" ] || fail=1
done
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $fail = 0 ] && echo "PASS: $GAME sub-version lab ($phases)" || echo "FAIL: $GAME"
exit $fail
