#!/usr/bin/env bash
# Sign editing, book and quill editing and sleeping on a lab server
# (crates/ghast/examples/sign_book_bed.rs): the bot places a sign on the pad and writes four lines
# into the editor the server opens; edits its book and quill (Done), then signs it; right-clicks
# a bed at night, sleeps 60 ticks and leaves the bed. The server's side is read back with the
# bot's own op commands: the sign's text (26.x / 1.16 `data get block`, 1.8 / 1.12 `blockdata`),
# the written book (title, author), the sleeping player (26.x / 1.16 `SleepingX`, 1.8 / 1.12
# `testfor {Sleeping:1b}`).
# PASS = every step printed, the server shows the lines / the book / the sleeper, 0 Grim flags.
#   ./sign_book_bed.sh <1.8|1.12|1.16|26.1|26.2|26.3|26.4>
# Starts the lab if it is not running and stops it again in that case. Needs:
#   cargo build -p ghast --release --features ext --example sign_book_bed
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; . "$here/common.sh"
lab_select "${1:-26.3}"
BOT=${BOT:-GhastBot9}
bin="$EXAMPLES/sign_book_bed"
[ -x "$bin" ] || { echo "build it first: cargo build -p ghast --release --features ext --example sign_book_bed" >&2; exit 2; }
con() { "$here/console.sh" "$VER" "$@" >/dev/null; }
legacy=0; [ "$FAMILY" = 1.8 ] || [ "$FAMILY" = 1.12 ] && legacy=1
if [ $legacy = 1 ]; then
  sign_item=sign
  bed_foot="minecraft:bed 0"; bed_head="minecraft:bed 8"
  # (the 1.8 client cuts chat at 100 characters: short commands; the sign is also read back
  # from the console after the run: `blockdata 2 4 0 {}` fails when nothing changes, and
  # CraftBukkit 1.8.8's VanillaCommandWrapper reports a failed vanilla command to the other ops
  # and the console only, never to the player who ran it, so the bot sees no answer there —
  # the packet trace shows no chat packet at all after it; `WAIT[sign] no line` is expected)
  check_sign="blockdata 2 4 0 {}"
  check_book="testfor $BOT {Inventory:[{tag:{title:\"Ghast Book\",author:\"$BOT\"}}]}"
  check_sleep="testfor $BOT {Sleeping:1b}"
else
  sign_item=oak_sign
  bed_foot="minecraft:red_bed[facing=south,part=foot]"; bed_head="minecraft:red_bed[facing=south,part=head]"
  check_book="data get entity $BOT SelectedItem"
  if is_modern; then
    check_sign="data get block 2 4 0 front_text"; check_sleep="data get entity $BOT sleeping_pos"
  else
    check_sign="data get block 2 4 0"; check_sleep="data get entity $BOT SleepingX"
  fi
fi
started=0
if ! lab_pid >/dev/null; then "$here/start.sh" "$VER" || exit 1; started=1; fi
echo "sign_book_bed.sh $VER at $(git -C "$here/.." rev-parse --short HEAD)$(git -C "$here/.." diff --quiet HEAD -- crates || echo ' (+ uncommitted crate edits)')"
"$here/reset-field.sh" "$VER" >/dev/null 2>&1 || true
log="$DIR/logs/sign_book_bed.log"
since=$(date +%H:%M:%S)
# Once the bot is in (it waits 5 s after the join): op, its items, the pad cleared, the bed, night.
( sleep 3
  con "op $BOT" "difficulty peaceful" "fill -2 4 -2 4 6 4 minecraft:air" \
      "setblock 0 4 2 $bed_foot" "setblock 0 4 3 $bed_head" "time set 18000" \
      "clear $BOT" "give $BOT minecraft:$sign_item 1" "give $BOT minecraft:writable_book 1" \
      "tp $BOT 0.5 4 0.5"
) &
rc=0
timeout -s TERM 90 "$bin" --host 127.0.0.1 --port "$PORT" --username "$BOT" --version "$GAME" \
  --minutes 1 --sign 2 3 0 --sign-item "$sign_item" --bed 0 4 3 --sleep 60 \
  --check-sign "$check_sign" --check-book "$check_book" --check-sleep "$check_sleep" \
  -v > "$log.out" 2> "$log" || rc=$?
wait
# 1.8 / 1.12: the sign's NBT from the console as well (blockdata prints it when nothing changes)
[ $legacy = 1 ] && "$here/console.sh" "$VER" "blockdata 2 4 0 {}" | sed 's/^/CHAT[console] /' >> "$log.out"
cat "$log.out"
out=$(cat "$log.out")
fail=0
check() { # check <description> <extended regex on the output>
  if grep -qE "$2" <<<"$out"; then echo "  ok   $1"; else echo "  FAIL $1"; fail=1; fi
}
check "sign editor opened and answered" '^SIGN 2 4 0 front=true'
check "server: sign line 1" '^CHAT\[(sign|console)\] .*Hello'
check "server: sign line 2" '^CHAT\[(sign|console)\] .*from ghast'
check "server: sign line 4 (escaped '<' decoded)" '^CHAT\[(sign|console)\] .*line (<|\\+u003c)4'
check "book edited and signed" '^BOOK signed'
check "the server's written book in the hand" '^HELD written_book'
if [ $legacy = 1 ]; then
  check "server: written book with title and author" "^CHAT\[book\] .*(Found|commands.testfor.success) $BOT"
else
  check "server: written book title" '^CHAT\[book\] .*Ghast Book'
  check "server: written book page" '^CHAT\[book\] .*Page one'
fi
check "asleep in the bed" '^SLEEP 0 4 3'
if [ $legacy = 1 ]; then
  check "sleep timer, look kept" '^SLEEP_TICKS (6[0-9]|[7-9][0-9]|100) '
  check "server: sleeping" "^CHAT\[sleep\] .*(Found|commands.testfor.success) $BOT"
else
  check "sleep timer, pitch levelled" '^SLEEP_TICKS (6[0-9]|[7-9][0-9]|100) pitch 0$'
  check "server: sleeping position" '^CHAT\[sleep\] .*(has the following entity data|commands.data.entity.query)'
fi
check "left the bed" '^WOKE'
grep -q '^FAIL' <<<"$out" && { echo "  FAIL a step failed"; fail=1; }
f=$("$here/alerts.sh" "$VER" --count --since "$since"); echo "  ${f:-0 Grim flags}"
[ -n "$f" ] && fail=1
[ $started = 1 ] && { "$here/stop.sh" "$VER" >/dev/null 2>&1 || true; }
[ $rc = 0 ] || { echo "  example exit $rc"; fail=1; }
[ $fail = 0 ] && echo "sign_book_bed.sh $VER: PASS" || echo "sign_book_bed.sh $VER: FAIL"
exit $fail
