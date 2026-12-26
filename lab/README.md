# ghast lab

Local test servers, the mineflayer baseline, measurement and aarch64 (Raspberry Pi 5) cross-build
scripts. Server jars,
worlds, logs, the built plugin and npm deps live in git-ignored dirs (`lab/servers/`,
`lab/baseline/node_modules/`, `lab/results/`) and are downloaded on first use, never committed.

## Servers (localhost only)

| | 1.8 | 1.12 | 1.16 |
|---|---|---|---|
| Address | `127.0.0.1:25618` (protocol 47) | `127.0.0.1:25612` (protocol 340) | `127.0.0.1:25616` (protocol 754) |
| Server | Paper 1.8.8 build 445 | Paper 1.12.2 build 1620 | Paper 1.16.5 build 794 |
| Java | Temurin 21 (`-DIReallyKnowWhatIAmDoingISwear`) | Temurin 17 (`-DPaper.IgnoreJavaVersion=true`) | Temurin 17 (`-DPaper.IgnoreJavaVersion=true`) |
| Anticheat | GrimAC 2.3.73 (sha256-pinned) | GrimAC 2.3.73 | GrimAC 2.3.73 |

All: offline mode, `-Xmx896M` (`LAB_HEAP`), compression threshold 256, view distance 6, superflat
(bedrock, 2 dirt, grass: grass is y=3, players stand at y=4), spawn `0 4 0`, peaceful, no mobs.
Opped accounts (`LAB_OPS`): `GhastBot`..`GhastBot11`, `GhastBot13`, `Baseline`, `Baseline2`. Op does **not**
exempt from Grim. `GhastBot` and `GhastBot5` (`LAB_FLY`, read at server start) get allowFlight on join via the lab plugin (`/fly [player] [on|off]`,
source in `plugins/labfly`, built at start against the 1.8.8 API, loads on both servers; it also logs every resource
pack status a client sends, `[lab] resource pack status <name> <status>`, and echoes payloads on the plugin
channel `ghast:lab_in` back on `ghast:lab_out` for `plugin-channels.sh`).
Grim alerts and verbose flags are printed to the console (`config.yml` patched on first start).

Why Java 17 for 1.12.2 and 1.16.5: Grim 2.3.73 is Java 17 bytecode and those Paper builds refuse Java 17+
unless told to ignore it; they run fine. Only one lab server at a time in WSL (memory). Why `use-native-transport=false` on 1.8: its netty 4.0 epoll transport can't
read Java 21 direct buffers on x86_64 (every connection is reset with "Unable to access address of buffer").
1.8 survival join spawns are fuzzed by up to 5 blocks (hard-coded in 1.8); use `reset-field.sh 1.8 --tp`.

```
./start.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4   # idempotent; first run downloads + creates the world (restarts once to move the spawn chunks)
./stop.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4|all  # console "stop" (saves), SIGTERM/SIGKILL fallback
./console.sh 1.8 "list" "tp GhastBot 0.5 4 0.5"   # prints the log lines produced; no args = one command per stdin line
./alerts.sh 1.8              # follow Grim flags/setbacks/kicks; --all = all such lines in latest.log; --count = flags per player+check
./reset-field.sh 1.8 [--tp] [--fly]   # rules (time 6000, clear weather, no ticks) + rebuild the test pad
./pathfinder-course.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4 build|tp NAME|follow|clear   # parkour corridor + maze for the pathfinder (see the script)
./airborne-join.sh 26.1 [5]  # regression: log in 1 block above the ground N times, PASS = 0 Grim flags (any lab)
LAB_GRIM_JAR=<jar in servers/dl> ./start.sh 26.1   # run another Grim build instead of the pinned one (cross-checks)
./slime-drops.sh [26.2] [2]  # idle drops onto slime (8/12/20/30) and a bed; PASS = 0 flags except the expected Grim
                             # Simulation on the 26.2 / 26.3 20-block drop (corner case 3, vanilla-exact)
./spots-26.3.sh [26.3] [2] [3]  # 26.3 blocks: idle drops onto a shelf_mushroom / straw_bed / bed (8, 14, 20), then the
                             # movement course across a line of poplar signs, open gates / doors and straw beds; PASS = 0 flags
TP_EVERY=2.3 ./dig-place.sh 26.3   # dig-place with a server teleport onto the bot every 2.3 s (lands during held digs)
./transfer.sh                # 26.1: /transfer the bot back to the lab twice (--follow-transfers), PASS = both followed, 0 flags
./entities.sh [crowd|horse|villager|border|teams|boat|cart]  # 26.1 with summoned NoAI mobs (the lab spawns none): crowd + boat with entity tracking on/off, horse inventory, villager trade, shrinking world border, two bots with and without a collisionRule-never team; PASS = screens confirmed, 0 flags
./hud.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4   # HUD and tab completion (hud example): completes "/ti", then /bossbar (1.16+), /title
                             # times + subtitle + title, an action bar; PASS = all seen, title countdown 29 ticks, 0 flags
./sign_book_bed.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4   # sign_book_bed example: places a sign and writes 4 lines, edits
                             # a book and quill (Done) and signs it, sleeps in a bed at night and leaves it; the
                             # server's side read back with the bot's op commands; PASS = all confirmed, 0 flags
./item_frame.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4   # item_frame example: a frame summoned on a wall block in front
                             # of the bot; Bot::interact puts the held diamond in, again turns it, Bot::attack
                             # knocks it out; the server's frame and the dropped item read back with the bot's
                             # op commands; PASS = all confirmed, the bot sees the drop, 0 flags
./framed_map.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4   # framed maps (item_frame example, --draw-map /
                             # --framed-maps): the bot draws a filled map over a red wool square,
                             # the console clears it and summons two frames with that map (north,
                             # rotation 0; east, rotation 3) and one with a diamond; a new session
                             # prints Bot::framed_maps and Bot::wait_for_framed_map. PASS = position,
                             # block, facing, rotation, map id == the server's entity data, no entry
                             # for the diamond, the pixels arrive equal to the drawn ones, 0 flags
./mounts.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4 [scene ...]  # riding with the ghast-ext helpers (ride example): per
                             # scene a saddled / tamed mount summoned west of the spawn, Bot::mount, a course
                             # (horse square with a jump bar jump, horse over a slab and a block row, pig and
                             # strider (on lava) with stick boosts, camel sprinting with a dash, happy ghast
                             # flight, nautilus swim with a dash, boat), Bot::dismount; `regress` runs
                             # boats.sh + carts.sh (26.x: entities.sh boat cart). PASS = every side reached,
                             # 0 setbacks, 0 Grim flags. Legacy labs start with spawn-animals=true (Spigot
                             # removes summoned animals otherwise). Known flags, vanilla-identical (the real
                             # client sends the same packets; Grim-vs-vanilla cases (5), (6), (8) in
                             # crates/ghast-client/README.md): 1.8 one Simulation (0.0046) after a dismount
                             # above the ground; 26.x strider Simulation from lava onto land and after the dismount
./predict.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4  # block predictions (block_probe example): breaks / placements the server refuses
                             # (spawn-protection=16, a non-op account) and accepts (an op), a broken waterlogged block,
                             # a block a repeating command block puts back every tick, drop / swap hands; prints the bot's
                             # view after each action, the server's block and the Grim flags. PASS = bot == server, 0 flags
./resource-pack.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4 [url]  # the server announces a pack; the client's pack events,
                             # the lab plugin's status log (1.8 - 1.16), the server's kick (26.x with PACK_REQUIRE=1:
                             # require-resource-pack=true) and with PACK_SERVE=1 the requests a local HTTP server
                             # (pack-http.py) saw, headers included. PACK_ARGS passes the example's pack options
                             # (--packs decline|required|all, --pack-timing 0:10-20:30-40, --pack-download with
                             # the resource-pack-download feature). PASS = ACCEPTED + (DOWNLOADED +) SUCCESSFULLY_LOADED
                             # (a level:// url: FAILED_DOWNLOAD on 1.12+), still connected (kicked when a required
                             # pack is declined), 0 flags
./plugin-channels.sh 1.8|1.12|1.16|26.1|26.2|26.3 [hex]  # plugin channels (afk example with --plugin-channels /
                             # --plugin-send): the lab plugin echoes `ghast:lab_in` on `ghast:lab_out` and logs the
                             # payload and the player's registered channels; a second run without --plugin-channels is
                             # the control (no echo, nothing read). PASS = the server lists ghast:lab_out, payload
                             # and echo byte-exact, the server's brand / register seen, 0 Grim flags
./place-suppress.sh 1.8|1.12 # placements vanilla does not send (into the bot's own box: nothing written) and ones it
                             # sends that the server refuses (a cow in the spot: rolled back) or ignores (above the
                             # build limit); PASS = as described, 0 Grim flags
./nether-lava.sh             # 1.16.5: walk through a lava stream in the overworld and in the nether (faster lava push),
                             # fire resistance on; PASS = 0 Grim flags
./auto-eat.sh 1.8|1.12|1.16|26.1|26.2|26.3|26.4 [minutes] [walk|lowhealth|window]  # AutoEat plugin (auto_eat
                             # example): goto back and forth over block and slab rows under a strong hunger effect,
                             # bread in the main inventory, rotten flesh in the hand; lowhealth: hits to 8 health
                             # (urgent meals, the golden apple); window: hungry in a chest's window (no meal) until
                             # hits make AutoEat close it. PASS = >= 3 meals, both ends reached after the last one,
                             # no rotten flesh eaten, 0 setbacks, 0 Grim flags
LAB_PROPS="key=value ..." ./start.sh 26.1   # server.properties overrides for one start (e.g. spawn-protection=16)
./proxy-switch.sh [10]       # 26.1 reconfiguration: Velocity + two backends, N /server switches (own server set, see below)
./online-26.1.sh             # 26.1 online mode + signed chat against a local account stand-in (own server, see below)
# examples without a script (any 26.x lab, an opped bot):
#   dimension_tour [--tall]    nether, overworld, end (and a data-pack ghast:tall), death in the nether:
#                              at every stop the final pose == the server's `data get entity` Pos / Dimension
#   step_edge [--grim-compat]  bunny hops over the soul sand strip into the grass edge (force_step_position case)
#   soak                       ends standing still and compares its final pose with the server's Pos
#   click_probe (ghast-ext)    crafting clicks, furnace and smithing deposits (no false rejections), a
#                              spectator click (rejected), a slab and a candle merged in place; PASS = 0 failed
```

**26.x labs**: `26.1` is Paper 26.1.2 build 74 on `127.0.0.1:25626`, `26.2` is Paper 26.2 build 135
on `127.0.0.1:25634`, `26.3` is Paper 26.3 build 263 on `127.0.0.1:25636` (all sha256-pinned), each
with Grim 2.3.74 and Java 25, the same pad. The 26.x-only scripts (`elytra.sh`, `riptide.sh`,
`entities.sh`, `transfer.sh`) run on 26.1 by default and on 26.2 / 26.3 with `LAB_VER=26.2` /
`LAB_VER=26.3` (`proxy-switch.sh`, `online-26.1.sh` too); the others take the version as
their first argument.

**26.4 lab (vanilla)**: `26.4` is Mojang's own 26.4 server (`minecraft_server-26.4.jar`, fetched from
Mojang's download server and sha256-pinned) on `127.0.0.1:25638`, Java 25, the same template and pad.
There is no anticheat and no lab plugin: the labs run no unstable builds, and GrimAC for 26.4.x is
alpha, Paper 26.4 alpha (December 2026). So `/fly` and auto-fly do not exist there. The scripts accept `26.4` (or `LAB_VER=26.4`) like
the other 26.x labs, except `proxy-switch.sh` (Paper only). On this lab
`alerts.sh --count` counts the vanilla server's own "moved wrongly / too quickly" complaints instead
of Grim flags, so a script's "0 flags" is the vanilla movement check, not an anticheat run.
Checked on it: `movement_course` (2 min, seed 7: final pose equal to the server's `data get entity`
bit for bit, 0 complaints) and the pathfinder course (`pathfinder-course.sh 26.4` + `lab_course`:
0 failed legs, 0 setbacks, 0 complaints), `dimension_tour` (5 stops OK), a SOCKS5 join,
`transfer.sh` (2 transfers followed), `hud.sh` and `mounts.sh` (every 26.x scene and `regress`;
`regress` also needs the `entity_probe` example): all PASS, 0 setbacks, 0 complaints.

**Sub-version labs**: `1.12.1` (`:25611`), `1.16.2` (`:25642`), `1.16.3` (`:25643`), `1.16.4`
(`:25644`; Paper + Grim) and `26.4.1` (`:25641`, protocol 779; Mojang's vanilla server like the 26.4
lab, sha256-pinned: Grim for 26.4.x is alpha, Paper 26.4.1 beta). Each takes the template and the
field commands of its family (`FAMILY` in `common.sh`), so most scripts that accept the family accept it
(`26.4.1` too with `LAB_VER=26.4.1`; not `predict.sh` with `1.12.1` and `elytra-legacy-check.sh`). `./subversion-check.sh <version>` runs four phases (afk,
movement course, dig and place, chest clicks); on the vanilla lab setbacks and the server's own
movement complaints take the place of Grim flags.

SOCKS5 join (any lab): `socks5-proxy.py` is a minimal local proxy with username / password that
logs each CONNECT. The examples connect to local targets directly by default (`--policy
except-local`), so pass `--policy require`:

```
python3 socks5-proxy.py 25691 labuser labpass &
../target/release/examples/afk --host localhost --port 25638 --username GhastBot3 --version 26.4 \
  --policy require --proxy socks5h://labuser:labpass@127.0.0.1:25691 --minutes 1
# the proxy logs "auth user=labuser ok=True" and "CONNECT cmd=1 domain localhost:25638"
```

Known Paper 26.3 log noise: a join more than 10 blocks from x/y/z 0 logs "moved too quickly!" with
the absolute position (a few times, then normal). 26.3's `accept_teleportation` runs the movement
check against the listener's first-tick reference, still (0, 0, 0) because Paper handles packets
between ticks; vanilla handles them before the connection tick and never logs it. The real client
triggers it too: the real client's join sequence (oracle `joins`: the teleport confirm as soon as the
position arrives, `client_tick_end` every 50 ms, `player_loaded` + a position-and-look packet once
loaded), replayed with `GHAST_VANILLA_JOIN=1` and the `ghast-protocol` example `login_26_3`, logged
it on 3 of 8 first joins at 600, 4, 600 (ghast's client: 4 of 8; a burst in the join second, then
nothing). It is a race between the join and Paper's tick, not a ghast bug; Grim flags nothing.

Server sets with their own directories (each counts as the one lab set that may run; the scripts
refuse to start while another lab JVM runs and stop their servers by PID at the end):

- `proxy-switch.sh` — `servers/proxy-26.1/` (`LAB_VER=26.2` / `26.3`: `servers/proxy-26.2/` / `proxy-26.3/`, Paper 26.2 / 26.3 backends): Velocity 3.5.1 build 615 (26.3: Velocity 4.3.1 build 45, the first line that knows 26.3; both sha256-pinned) on
  `127.0.0.1:25629`, modern forwarding, backends `a` (`:25631`, vanilla overworld y -64..319) and
  `b` (`:25632`, a data pack overworld y -128..383, so the registries differ between them), both
  Paper 26.1.2 + Grim 2.3.74, `SWITCH_HEAP` (default 512M) each. The `server_switch` example walks,
  sends `/server a|b`, logs each backend's floor and its resident memory. PASS = every switch done,
  0 Grim flags on both backends, memory not growing by more than 15 % from the 2nd join to the last.
- `online-26.1.sh` — `servers/online-26.1/` (`LAB_VER=26.2`, `26.3`, `26.4`, `26.4.1`: `servers/online-<version>/`) on `127.0.0.1:25627`: Paper 26.1.2 + Grim (26.4 and 26.4.1: the vanilla server) with
  `online-mode=true` and `enforce-secure-profile=true`; its account services are
  `fake-session-server.py` on `127.0.0.1:25700` (authlib's `-Dminecraft.api.session.host`,
  `services.host`, `profiles.host` up to 26.2; 26.3's authlib only reads
  `-Dminecraft.api.discovery.host`, a document naming every endpoint, which the stand-in serves
  at `/discovery`; needs the Python `cryptography` module). The stand-in accepts
  the access token `fake:<profile id>`, records `join`, answers `hasJoined`, serves its own signing
  key at `/publickeys` and issues profile key pairs at `/player/certificates`. The `online_chat`
  example (feature `microsoft`) logs in through it, chats and runs `/say`, `/me`, `/msg`; a second
  run with `--unsigned` is the control (the server must refuse its chat). No real account is used.

Test pad (`reset-field.sh`): `x -16..47, z -16..47` cleared to grass; floor strips at y=3, `z 8..23`:
x 0..7 ice, 8..15 packed ice, 16..23 soul sand, 24..31 slime, 32..39 water (2 deep); x 40..47 step-up course
(z 8 bottom slab, z 10 full block, z 12 two-high wall, z 14 fence). Server files: `servers/<ver>/`, log
`servers/<ver>/logs/latest.log`. Each server uses up to `LAB_HEAP` of RAM; stop them when not needed.

## Measuring

```
./measure.sh <pid> <seconds> [interval=10]   # CPU % of ONE core (utime+stime of all threads), RSS, peak RSS, PSS
./bench-afk.sh [--warmup 30] [--secs 300] [--label L] -- <command...>   # start, settle, measure, stop
./bench-afk.sh --label mineflayer-afk-1.8 -- node baseline/afk.mjs --port 25618
cd baseline && npm install   # mineflayer 4.39.0
node baseline/afk.mjs [--host 127.0.0.1] [--port 25618] [--version 1.8.9] [--user Baseline] [--secs N]
```

`measure.sh` is plain bash/awk over `/proc` and runs unchanged on an aarch64 target.

## aarch64 (Raspberry Pi 5) builds and measurements

```
./build-pi.sh -p ghast --example afk           # cargo-zigbuild, aarch64-unknown-linux-gnu.2.39, -C target-cpu=cortex-a76
./build-pi.sh --benches -p ghast-protocol      # criterion bench binaries; run them on the target with --bench
```

Cross-compiling needs no sudo: `rustup target add aarch64-unknown-linux-gnu`, zig 0.14.1 in
`$HOME/.local/zig-0.14.1` (or on PATH) and `cargo install cargo-zigbuild --locked`. zig is the C compiler and
linker, so C dependencies (libdeflate) cross-build too. Output goes to `target/pi/` (separate target dir, so
it doesn't wait on the host build lock). The default glibc is 2.39 (Ubuntu 24.04; `PI_GLIBC` to change).
Building on the host keeps the target's CPU free for the bots.

To measure on the target, copy the binary, `measure.sh` and `baseline/` there, start both AFK bots side by
side against a lab server reachable from the target (with different accounts: lab accounts kick each other),
and run `measure.sh <pid> 300` for each after a warm-up.

## Results

ghast-protocol criterion benches, Pi 5 (Cortex-A76 @ 2.4 GHz, cross-built as above, `--warm-up-time 1
--measurement-time 3`) vs x86_64 WSL (same benches, earlier run on the dev machine):

| bench | Pi 5 | x86_64 |
|---|---|---|
| cfb8_64KiB/decrypt_batched | 366 µs (171 MiB/s) | 123 µs |
| cfb8_64KiB/decrypt_serial_cfb8_crate | 899 µs | 1017 µs |
| cfb8_64KiB/encrypt | 873 µs | 986 µs |
| inflate_chunk/libdeflater | 94 µs (1.94 GiB/s) | 55 µs |
| inflate_chunk/flate2_zlib_rs | 162 µs | 119 µs |
| frame_inflate/window_items_17k | 7.6 µs | 4.4 µs |
| decode/window_items_90_slots_lazy_nbt | 12.9 µs | 5.7 µs |
| decode/window_items_90_slots_parse_all_nbt | 118 µs | 58 µs |
| filter_busy_stream/decode_everything | 815 µs | 444 µs |
| filter_busy_stream/filtered_keepalive_only | 137 µs | 61 µs |
| frame_chunk/filter_drops_it | 4.0 µs | 2.6 µs |
| deflate_small/libdeflater_300B | 13.4 µs | 6.6 µs |
