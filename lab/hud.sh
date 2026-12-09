#!/usr/bin/env bash
# The HUD and tab completion on a lab server (crates/ghast/examples/hud.rs): the bot completes
# "/ti" (Bot::tab_complete), then the console shows it a boss bar (1.16+ /bossbar: add, value,
# colour, style, rename, remove), a title with times and a subtitle, and an action bar message.
# The vanilla servers have no command for the tab list's header and footer (not checked here).
# PASS = the completion lists "title"; the bot saw the bar with each change and its removal, the
# title with its subtitle, the action bar, and the title's countdown lasted fade-in + stay +
# fade-out - 1 ticks after the tick it arrived (the HUD counts down in that tick already).
#   ./hud.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4>
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example hud
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.3}"
BOT=${BOT:-GhastBot9}
bin="$EXAMPLES/hud"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example hud" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@" >/dev/null; }
bars=1; [ "$FAMILY" = 1.8 ] || [ "$FAMILY" = 1.12 ] && bars=0
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
echo "hud.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
log="$DIR/logs/hud.log"
since=$(date +%H:%M:%S)
# Commands once the bot is in and has asked for its completion (it waits 1 s after the join).
( sleep 8
  con "op $BOT"
  if [ $bars = 1 ]; then
    con 'bossbar add ghast:hud {"text":"Hud Bar"}' "bossbar set ghast:hud players $BOT"
    sleep 1; con "bossbar set ghast:hud value 50"
    sleep 0.5; con "bossbar set ghast:hud color red" "bossbar set ghast:hud style notched_10"
    sleep 0.5; con 'bossbar set ghast:hud name {"text":"Renamed"}'
  fi
  sleep 0.5
  con "title $BOT times 5 20 5" "title $BOT subtitle {\"text\":\"Sub\"}" "title $BOT title {\"text\":\"Hello\"}"
  sleep 0.5
  if [ "$FAMILY" = 1.8 ]; then
    # 1.8 has no action bar command: tellraw cannot target it either; the title path is checked.
    :
  else
    con "title $BOT actionbar {\"text\":\"Bar\"}"
  fi
  sleep 3
  [ $bars = 1 ] && con "bossbar remove ghast:hud"
) &
rc=0
timeout -s TERM 90 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 1 --watch 400 -v > "$log.out" 2> "$log" || rc=$?
wait
cat "$log.out"
out=$(cat "$log.out")
fail=0
check() { # check <description> <extended regex on the output>
  if grep -qE "$2" <<<"$out"; then echo "  ok   $1"; else echo "  FAIL $1"; fail=1; fi
}
check "tab completion lists title" '^TAB [0-9]+ [0-9]+ .*title'
check "title with its subtitle" '^HUD title "Hello" subtitle Some\("Sub"\)'
check "title countdown 5+20+5-1 ticks" '^TITLE_LIFE 29$'
[ "$FAMILY" = 1.8 ] || check "action bar" '^HUD actionbar "Bar"'
if [ $bars = 1 ]; then
  check "boss bar added" '^HUD bossbar .* "Hud Bar" 0\.00'
  check "boss bar value 50" '^HUD bossbar .* 0\.50'
  check "boss bar colour and style" '^HUD bossbar .* Red Notched10'
  check "boss bar renamed" '^HUD bossbar .* "Renamed"'
  check "boss bar removed" '^HUD bossbar removed'
fi
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $rc = 0 ] || { echo "  example exit $rc"; fail=1; }
[ $fail = 0 ] && echo "hud.sh $VER: PASS" || echo "hud.sh $VER: FAIL"
exit $fail
