# ghast oracle — vanilla movement as ground truth

A small Java harness that runs the **real** Minecraft client movement code headless on a fake world and
writes what it did as golden vectors. `ghast-physics` must reproduce those vectors bit for bit; the
committed vectors let plain `cargo test` check that without Java.

Nothing from Mojang is in this repository. On first use the oracle downloads the vanilla client jar
(Mojang launcher manifest, SHA-1 checked), its libraries, and Legacy Fabric's **Legacy Yarn** mappings
(CC0) into the git-ignored `oracle/cache/`, and remaps the jar to Yarn names there. The harness is our
own code that *calls* vanilla; only Yarn / intermediary names appear in it.

## Quick start

Requirements: a JDK 17+ (`JAVA_HOME` or `java` on `PATH`; the committed vectors were made with JDK 21,
and a JDK 17 run reproduced them) and, on the first run, network access to piston-meta.mojang.com,
libraries.minecraft.net, maven.legacyfabric.net, maven.fabricmc.net and Maven Central (~25 MB, cached).

```sh
oracle/run.sh            # fetch + remap (first run only) + build + regenerate tests/golden/1.8.9/
oracle/run.sh verify     # regenerate into a temp dir, compare content with tests/golden/1.8.9/
oracle/run.sh selftest   # determinism: two runs, reverse order, read-back replay must all match
```

`oracle/run.sh golden --out DIR` writes the whole golden set into `DIR` instead of `tests/golden/<mc>/`
(every version). A relative `--out` path (of any command) is taken from the caller's directory;
up to 0.5.8 it was resolved in `oracle/`, where the JVM runs.
Before 0.4.1 `run.sh golden` dropped its arguments and always overwrote `tests/golden/<mc>/`.

`run.sh` uses `./gradlew` (Gradle 8.5, downloaded by the wrapper) unless `GRADLE=/path/to/gradle` is
set. Other commands (`oracle/run.sh help` lists them):

| Command | What it does |
|---|---|
| `fuzz --seed S --count N --ticks T [--use-item true] [--edges true] [--out F]` | N random cases (streamed; default `cache/1.8.9/fuzz/…jsonl.gz`). ~20k ticks/s. `--use-item true` adds random spans of the `use` key (cases get a `_use` suffix; everything else is the same case). `--extras true` (1.8.9, 1.12.2; 1.16.5 see its section) additionally sprinkles server speed modifiers (ops 0/1/2), depth strider boots and spectator mode from a separate random stream (cases get an `_x` suffix). `--palette edges` (or `--edges true`; every version) switches to the edge generator: strips of partial-height blocks (soul sand, slabs, snow layers, farmland, carpets, stairs, trapdoors, …) next to each other, to full blocks and to one-block steps, crossed with mostly forward + jump input, so landings and step-ups at small height differences are frequent (cases `edge_s<seed>_<i>`). |
| `scenarios [--only NAME] [--out F]` | the hand-written scenarios |
| `replay --in F [--out F]` | read cases in the golden format (header + tick `input`s) and run them in vanilla |
| `boxes [--out F]` | the collision box dump |
| `boxes-far [--out F]` | the far-position collision box dump |
| `selection [--out F]` / `rays [--seed --worlds --rays --out]` | crosshair data: 1.8.9 / 1.12.2 ray bounds and raytrace vectors; 1.16.5 / 26.1 outline + interaction shapes per state and pick vectors with entities (see "Crosshair pick (1.16.5 and 26.1)") |
| `voxels [--out F]` | 1.16.5 voxel grids of all collision shapes (`MC=1.16.5`) |
| `clicks [--seed S --count N --out F]` | window click vectors (`ClickDump`, both versions): N random cases of a screen handler + contents + 1–10 clicks through the real `ClientPlayerInteractionManager.clickSlot`; default `cache/<mc>/clicks/…`. The golden set has 3000 cases (`tests/golden/<mc>/clicks_seed1.jsonl.gz`), replayed by `crates/ghast-inventory/tests/oracle_clicks.rs`. `--menu M` (1.8.9, 1.12.2, 1.16.5: `brewing`, `enchanting`, `anvil`, `beacon`, `merchant`, `horse`, `furnace` (1.16.5 also `blast_furnace`, `smoker`, `smithing`, `stonecutter`, `grindstone`, `loom`, `cartography` and `beacon_datapack`, `furnace_datapack`, `horse_datapack` under a data pack's item tags; 1.12.2 also `shulker`), or `all`): the special menus (`MenuClickDump`): a facts line with the menu slots' `canInsert` over every item id × damage 0..15, then cases over menu-biased contents and clicks; golden `clicks_menus_seed1.jsonl.gz` (300 cases per menu). |
| `interp [--seed S --cases N --out F]` | 1.8.9, 1.12.2: other entities' client-side interpolation (`InterpDump`): players, zombies and an armor stand spawned by real packets, random relative-move, look, move-look, bare `entity` and teleport packets (some within 1/32 of the drawn position) handled by the real `ClientPlayNetworkHandler`, `World.tickEntities()` every tick; per tick the packet bodies and every entity's position and rotation → `tests/golden/<mc>/interp.jsonl.gz` (40 cases × 60 ticks; then 40 vehicle cases with boats and minecarts; then, on 1.8.9, 1.12.2 and 1.16.5, 30 mob vehicle cases: pigs, cows, spiders, cave spiders, slimes, horses and, per version, skeleton horses, donkeys, hoglins, ravagers carrying players, zombies, skeletons, silverfish, chickens, piglins and each other in chains, seated and unseated by attach / set-passengers packets), replayed bit for bit by `crates/ghast-entity/tests/oracle_interp.rs` (`Entity::drawn_position` / `drawn_rotation`). |
| `recipes [--out F]` | 1.8.9: the client's crafting recipes in match order (`RecipeDump`) → `tests/golden/1.8.9/recipes.jsonl.gz` |
| `list` | names and descriptions of the hand-written scenarios |
| `compare DIR_A DIR_B` | compare decompressed content of golden files |
| `coverage` | regenerate `YARN_COVERAGE.md` |
| `decompile` | decompile the Yarn jar into `cache/1.8.9/decompiled/` for local reading (never commit it) |

`gradle printClasspath` prints the harness runtime classpath (for an IDE or a profiler run).

`replay` is the way for other tools (the Rust tests, a case minimiser) to ask vanilla about their own
cases: write a header line and tick lines with only `input`, and the oracle returns the full records.

## Layout

```
oracle/
  run.sh                     entry point
  build.gradle               source sets: setup (fetch/remap), common (version-agnostic), mc_1_8_9
  versions/1.8.9.properties  what to download for 1.8.9 (manifest, mapping coordinates, harness)
  versions/1.8.9.coverage    class list + notes for YARN_COVERAGE.md
  src/setup/                 Setup (download, SHA-1, tiny-remapper), Coverage (report generator)
  src/common/                Scenario model, JSON writer (bit-exact floats), SplitMix64 RNG
  src/mc_1_8_9/              the 1.8.9 harness (Harness, Recorder, Scenarios, Fuzz, CollisionDump, …)
  src/mc_1_12_2/             the 1.12.2 harness (same structure as 1.8.9, see "1.12.2" below)
  src/mc_1_16_5/             the 1.16.5 harness
  src/modern/                the shared modern (26.x) harness, compiled once per modern version (see
                             "Modern versions: one shared harness")
  src/mc_26_1/, src/mc_26_2/ the per-version shims of the modern harness (`Compat`: calls whose shape
                             differs between versions)
  cache/                     (git-ignored) jars, libraries, mappings, remapped jar, fuzz output
tests/golden/1.8.9/
  scenarios.jsonl.gz         hand-written scenarios
  fuzz_seed1.jsonl.gz        100 random cases x 60 ticks (seed 1)
  collision_boxes.jsonl.gz   collision boxes for every block id/meta + neighbour configurations
  collision_boxes_far.jsonl.gz  the alone/settled boxes again at 3 far positions, absolute coordinates
  fuzz_edges_seed1.jsonl.gz  100 edge-mode cases x 60 ticks (partial-height blocks, landings, step-ups)
  selection_boxes.jsonl.gz   ray-test bounds + canCollide for every block id/meta (crosshair)
  raytrace.jsonl.gz          crosshair raytrace vectors (50 worlds x 40 viewpoints)
  entity_sizes.jsonl.gz      entity widths / heights / eye heights / boxes per spawn path + metadata variants
  entity_data_names.jsonl.gz (26.x) the accessor constant and serializer of every entity data index of every type
  boats.jsonl.gz             riding a boat the client simulates (hand cases + 100 fuzz cases)
  minecarts.jsonl.gz         sitting in a minecart the server moves (hand cases + 100 fuzz cases)
  boat_solids.jsonl.gz       walking next to a boat (solid) and a minecart (not solid) (8 hand cases)
  mounts.jsonl.gz            riding a horse (any kind) or a pig the server moves (hand cases + 60 fuzz cases)
  entity_tracking.jsonl.gz   (26.1) random entity packets through the real client, entity state per tick
  entity_boxes.jsonl.gz      item frames, paintings, leash knots, shulkers (26.x also interactions, wind charges): boxes per tick
  nonliving_tracking.jsonl.gz projectiles / items / orbs / TNT / falling blocks under entity packets, client physics per tick
  joins.jsonl.gz             (26.1) joins through the level-load gate (delayed load)
  net_crypto.jsonl.gz        (26.1) login encryption: session hash, hello / key packets, AES/CFB8
  chat_signing.jsonl.gz      (26.1) signed chat: session update, chat / command packets, acks
```

The version is a parameter (`MC=1.16.5 oracle/run.sh …` → `-Pmc=1.16.5`): `Setup` and `Coverage` are
version-agnostic, a version needs `versions/<mc>.properties` + `versions/<mc>.coverage` and its own
harness source set (`src/mc_x_y_z`) compiled against that version's named jar. Implemented: 1.8.9,
1.16.5 (see "1.16.5" below), 1.12.2 (see "1.12.2" below), 26.1 (see "26.1" below), 26.2 (see
"26.2" below), 26.3 (see "26.3" below) and 26.4 (see "26.4" below). The modern versions share one harness tree instead of one copy each (next section).

## Modern versions: one shared harness

`src/modern/` (package `ghast.oracle.modern`) is the whole harness for 26.x: every generator and
dump. `versions/<mc>.properties` names it with `harness.shared=modern`, and `harness.sourceSet`
names the version's shim set (`src/mc_26_1/`, `src/mc_26_2/`). Gradle compiles the shared tree plus
that one shim set against that version's jar, so each version is checked by `javac` against its own
classes. The shim is one class, `Compat`, with the same static methods in every version: the calls
whose shape changed (moved or renamed classes, changed constructors, stand-ins for subclassed
client systems). Constant holders that move between versions are avoided altogether: the harness
looks entity types and items up by id (`Reg`), which reaches the same objects in every version.
`harness.label` lets a patch release run against an existing row (26.1.1 and 26.1.2 write `26.1`
headers and `verify` compares them with `tests/golden/26.1/`).

`harness.shared` is a comma-separated list: after the shared tree come trees that a range of versions
shares. `src/modern_pre_26_4/` holds the two dumps written against API that 26.4 removed (`NetCryptoDump`:
the RSA login; `ChatSigningDump`: the old command tree); 26.1 - 26.3 list it
(`harness.shared=modern,modern_pre_26_4`), and 26.4 has its own versions of both in its shim set.

The restructuring was checked by regenerating every 26.1 golden file: all 28 are content-identical
to the ones the per-version 26.1 harness wrote, and `selftest` passes.

## How a run works (1.8.9)

What is real vanilla code:
- `ClientWorld` with its `ClientChunkProvider`; chunk columns are loaded with the real
  `ClientWorld.handleChunk` and filled by writing raw `id << 4 | meta` values into `ChunkSection`s, i.e.
  exactly what chunk data packets decode to (a meta a block does not use decodes to **air**).
- `ClientPlayerEntity`, created by the real `ClientPlayerInteractionManager` the way
  `MinecraftClient.connect` does it (`createPlayer`, `flipPlayer`, `afterSpawn`, `spawnEntity`,
  `KeyboardInput`, `copyAbilities`, camera entity, `setGameMode`).
- Input is a set of held keys, fed through `KeyBinding.setKeyPressed` (what the LWJGL keyboard loop
  calls) and read by the real `KeyboardInput`. So sprint double-tap, creative double-tap-jump flight
  toggle, sneak scaling etc. are vanilla.
- Each tick calls the real `World.tickEntities()`, which runs the chunk bookkeeping and
  `ClientPlayerEntity.tick()`: `tickMovement` (sprint/fly toggles, pushOutOfBlocks, jump, travel with
  friction / water / lava / ladders, `Entity.move` with collisions, step-up, sneak edge clipping, block
  contact effects — web, soul sand, slime) and then `sendMovementPackets`.

What is faked (and why it does not change movement):
- `MinecraftClient` is allocated without its constructor; only `options`, `world`, `player`,
  `interactionManager`, `cameraEntity`, `soundManager` (a silent subclass) and the static instance are
  set. The tick only touches those.
- `ClientPlayNetworkHandler` is the real class with `sendPacket` overridden to capture packets.
- Server packets used for setup and events are applied the way their client handlers do it:
  position/look (no relative flags: velocity zeroed, `updatePositionAndAngles`), abilities, entity
  velocity (`setVelocityClient(v / 8000)`), movement speed attribute base value (entity properties),
  status effects (`addStatusEffect`; on the client this does **not** add attribute modifiers — speed
  effects reach the client only as attribute modifiers, jump boost / blindness are read directly).

Order inside one tick (matches `MinecraftClient.tick`): scenario events (inbound packets) → key states
→ yaw/pitch (the renderer applies mouse look between ticks) → `world.tickEntities()` → record state and
the packets sent during the tick.

Setup: after the position packet the oracle does the chunk bookkeeping an earlier tick would have done
(`checkChunk(player, false)`), so tick 1 is a normal tick. Tick 0 in the output is the state after
setup; **initialise the Rust state from the tick 0 record**, not from the header.

Block bounds: 1.8 blocks keep their shape in mutable per-`Block` fields. The harness snapshots them
after bootstrap and restores them before every run (and every collision-dump query), so each case sees
fresh-JVM state no matter what ran before. See "History-dependent shapes" below for the three blocks
where that state decides the collision box.

### Item use

If any tick of a case holds the `use` key, the player gets a diamond sword (item 276) in hotbar slot 0
at setup. Before the world tick (where `MinecraftClient.tick` handles the use key): a rising edge while
not using calls the real `ClientPlayerInteractionManager.interactItem` (sends `block_place`; the sword
starts blocking for 72000 ticks), a falling edge while using calls `stopUsingItem` (sends `block_dig`
status 5). While using, `tickMovement` scales the input by 0.2, resets the sprint double-tap timer and
blocks sprint starts; forward 0.2 < 0.8 also stops an active sprint.

### Boats (`boats.jsonl.gz`, 1.8.9)

`oracle/run.sh boats` (18 hand cases + 100 fuzz cases × 60 ticks of seed 1) and `fuzz --boats true`
(`Boats.fuzz`, cases `…_bo`). Setup `setup.ext.boat` (`pos`, `yaw`): the server spawns boat 100
with the real spawn-object handler (fixed-point position, angle byte, no motion); the player's
entity id is set to 1 (the JVM-wide entity counter would otherwise reach 100 in long runs). Events:
`{"type":"ride","on"}` is the attach-entity packet (`onEntityAttach` for the local player minus
its overlay text, which needs the HUD: the boat's "empty" flag is cleared, the player starts
riding; `on: false` sends holding entity -1 and the player stays where it sat),
`boat_teleport` (`x`, `y`, `z` fixed point, `yaw` / `pitch` angle bytes, `on_ground`),
`boat_move` (`dx`, `dy`, `dz` bytes, `on_ground`), `boat_velocity` (1/8000) — each written as wire
bytes, decoded by the packet's `read` and applied by the real handler. In 1.8 the client simulates
the boat its player rides (the physics branch of `BoatEntity.tick`); the server's teleport snaps
it and zeroes its motion, a relative move only restores the server's last motion when the boat is
more than a block off, both set its ground flag. Tick records add `vehicle` (the boat after the
tick: position, motion, rotation, box, flags, fall distance, web, removed, empty flag, speed
factor, lerp steps, the server motion it keeps) and `jvm`: the boat calls `Math.sin` /
`Math.cos` (the rider's input angle, the seat angle), whose last bit is the JVM's; the harness
computes the same expressions with the same JVM (`in_arg`, `in_sin`, `in_cos` before the world
tick from the rider's yaw and sideways speed; `seat_arg`, `seat_cos`, `seat_sin` from the boat's
yaw after it) so a replay can use the JVM's values. Packets while riding: `look`, `steer_vehicle`.
Cases: still water (paddle, turns, look steering), land, ice, drops into water and onto land,
walls at speed, flowing water, under a water roof, a slab and soul sand, slime, lily pads and snow
layers (removed by the client), cobwebs, lava, rider keys on water and land, server moves, a
server dismount. Fuzz: pools, land patches (stone, grass, ice, packed ice, soul sand, slime, sand,
lava, snow layers, flowing water, lily pads, cobwebs), walls, water roofs, random keys and looks,
server teleports, relative moves and motion, a dismount near the end. After the fuzz cases
(`Boats.extra`): a boat falling into the void (removed below y = -64 under its rider). What is
faked: nothing beyond the attach handler's HUD text. Cached run (`oracle/cache/1.8.9/fuzz-boats/`, 1,000,000
ticks, 0 diffs):

```sh
for s in 81 82 83 84 85; do oracle/run.sh fuzz --boats true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.8.9/fuzz-boats/boats_s$s.jsonl.gz"; done
```

### Boats beside the walking player (`boat_solids.jsonl.gz`, 1.8.9)

`oracle/run.sh boat-solids [--only NAME]` (`Boats.solids`, 8 hand cases). The setup is the boat
cases' (`setup.ext.boat`, `minecart: true` for a minecart), but the player never boards: no `ride`
event. `World.doesBoxCollide` adds the `getBox` of the entities in the query box grown by 0.25
(spectators left out) after the block boxes; only a boat's is not null (minecarts return null),
and the player's own `getHardCollisionBox` is null. The boat is never moved by the server, so it
stays where it spawned on the client (an empty boat without interpolation steps moves by its zero
motion); tick records carry it as `vehicle` with `riding: false`. Cases: walking into a boat on
stone (its 0.6 top is within the step-up), a boat hanging 0.75 up as a wall (walk, sprint, slide),
jumping onto one hanging 0.5 up, dropping onto and standing on one high in the air, sneaking to
its four edges (the edge guard's query meets the boat), the head hitting a boat's bottom, a swim
to a bank with a boat on its edge (the jump-out test), and a minecart walked through. What is
faked: nothing.

### Minecarts (`minecarts.jsonl.gz`, 1.8.9)

`oracle/run.sh minecarts` (7 hand cases + 100 fuzz cases × 60 ticks of seed 1) and
`fuzz --minecarts true` (`Boats.cartFuzz`, cases `…_mc`): the boat cases' setup with
`setup.ext.boat.minecart` (spawn-object type 10, a rideable cart) and the same events, which the
server sends for the cart: `boat_move` (1/32 deltas), `boat_teleport` (near and far),
`boat_velocity` (a minecart's client motion does not move it). The 1.8 client only interpolates a
minecart (3 + 2 steps). Tick records add `vehicle` (the cart: position, rotation, box,
interpolation steps left). Packets while riding: `look`, `steer_vehicle`; the client never gets off
by itself. Cases: idle with looks and keys, rolled and stopped, sparse moves with teleports and a
zero move, under a ceiling against a wall, through water, down a step, the server's dismount.
What is faked: nothing beyond the boat cases'. Cached run (`oracle/cache/1.8.9/fuzz-minecarts/`,
1,000,000 ticks, 0 diffs):

```sh
for s in 91 92 93 94 95; do oracle/run.sh fuzz --minecarts true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.8.9/fuzz-minecarts/minecarts_s$s.jsonl.gz"; done
```

### Living mounts (`mounts.jsonl.gz`, 1.8.9)

`oracle/run.sh mounts` (19 hand cases + 60 fuzz cases × 60 ticks of seed 1) and `fuzz --mounts
true` (`Mounts.fuzz`, cases `…_mt`): the mob is spawned at setup by the real spawn-mob handler from
wire bytes with its entity data (`setup.ext.mount`: `kind` horse / pig, `horse_type` 0-4 = horse,
donkey, mule, zombie, skeleton horse, `flags` = entity data 16: horse flags 2 tame, 4 saddled, 64
rearing, or the pig's saddle byte; `carrot`: the player holds a carrot on a stick). The player
boards it by the attach-entity packet (`ride`, as the boat cases). Events, all real packets for
the mob: `mount_teleport`, `mount_move` (relative move), `mount_move_look`, `mount_look`,
`mount_idle` (the bare entity packet), `mount_head_yaw`, `mount_velocity`, `mount_flags` (entity
data 16). The 1.8 client does not move a living mob (`LivingEntity.travel` runs on the server
only): it interpolates the server's positions (3 steps); a saddled horse takes the rider's yaw
and half its pitch in its own `travel`; `BodyControl` turns the body; the rearing animation
lifts and shifts the seat (`HorseBaseEntity.updatePassengerPosition`). The rider's tick is the
boat rider's (`look` + `steer_vehicle`); on a saddled horse it charges the jump bar and sends
`entity_action` `riding_jump` with its `jump_boost` (bar × 100) when the jump key is let go.
Tick records add `vehicle` (the mob: position, rotation, head and body yaw, box, height, ground
flag, interpolation steps and target, the body clock, entity data, the rearing animation) and
`jump_bar` (the player's counter and strength). Cases: walking and turning, jump bar holds of
1-40 ticks and a re-press inside the cooldown, rearing saddled and untamed, each horse kind, the
saddle removed mid-charge, pigs with and without a carrot on a stick, a low ceiling, water,
slabs and drops, every server packet, dismounts (also with the bar charged and a re-board
inside the cooldown), a creative rider's double-tap jump, sprint and sneak keys. The fuzz adds
random terrain (slabs, water, lava, soul sand, cobwebs, ladders, fences, ceilings), horse kinds
and data, pigs, creative riders, jump holds, server moves every 1-4 ticks, teleports, looks,
head yaw, velocity, entity data changes, dismounts and re-boards. What is faked: nothing
beyond the boat cases' (the attach handler's HUD text). Cached run (`oracle/cache/1.8.9/fuzz-mounts/`,
1,000,000 ticks, 0 diffs):

```sh
for s in 71 72 73 74 75; do oracle/run.sh fuzz --mounts true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.8.9/fuzz-mounts/mounts_s$s.jsonl.gz"; done
```

## History-dependent shapes (anvil, chest, trapped chest)

In 1.8.9 the collision of anvils (145), chests (54) and trapped chests (146) uses the block's mutable
bounds as they were left by the last shape update of *any* block of that type (`setBoundingBox(world,
pos)`, run e.g. by the crosshair raytrace); collision itself never recomputes them. Without a shape
update the bounds are the constructor ones: anvil = full cube, chest = 1/16-inset single chest even
next to another chest.

**Policy: ghast models the "settled" shape** — the bounds the block's own update sets from its state
and neighbours (anvil by orientation, chest by double-chest connection). Grim, the judge on real
servers, models these blocks by state/connection, and a real client has almost always refreshed the
bounds of nearby blocks.

In `collision_boxes.jsonl.gz` lines for these blocks carry `shape_source`:
- `"settled"` (config `settled`): `setBoundingBox(world, pos)` is called right before the collision
  query — every meta alone, and chests with a chest of each meta on each side (plus a chest of the other
  kind, which does not connect). **These are the reference for ghast.**
- `"constructor"` (configs `alone`, `chest_neighbour`): no shape update, i.e. what the oracle's movement
  harness would see. Kept for reference; not the ghast policy.

The movement harness does not settle bounds before each tick, so anvils and chests are left out of the
fuzz palette and of the hand-written scenarios.

Not covered (port these from elsewhere or add them later):
- `ClientPlayerInteractionManager.tick` (held-item sync, block breaking), depth strider (no
  inventory), riding, sleeping, portals, nausea. Item use is covered only as the `use` key with a
  sword (blocking, never finishes); eating/drinking (which end via a server packet) is not.
- Other entities (no entity collision boxes or pushing), server corrections. (Spectator mode works: the
  harness builds the tab-list entry `isSpectator` reads, like the player list packet would.)
- `ClientWorld.tick()` (time, weather, lighting, random display ticks) — no effect on movement.

## Golden file format

JSON lines, UTF-8. `.gz` files are plain gzip (`zcat` to read). A file is a sequence of cases; each
case is one `scenario` line followed by its `tick` lines (`t` = 0, 1, …, N). The collision dump has its
own line types (below).

### Floats

Every `f64`/`f32` value is a two-element array `[decimal, "hex"]`. `hex` is the raw IEEE bits
(`f64::from_bits(u64::from_str_radix(hex, 16))`, 16 digits; `f32::from_bits`, 8 digits) and is
authoritative; `decimal` is Java's shortest round-trip form for humans and `null` for NaN/∞. Integers
and booleans are plain JSON.

### `scenario` line

| key | meaning |
|---|---|
| `type` | `"scenario"` |
| `format` | `1` |
| `version` | `"1.8.9"` |
| `name`, `description` | identifier and text |
| `outside` | `"air"`: every chunk in `loaded_chunks` is loaded, all unlisted blocks are air; `"unloaded"`: only the listed chunk columns are loaded |
| `loaded_chunks` | list of inclusive chunk rectangles `[cx0, cz0, cx1, cz1]`; columns outside are **not loaded** (an `EmptyChunk`: no blocks, no collision; see quirks) |
| `fills` | world edits in order: `[x0, y0, z0, x1, y1, z1, id, meta]`, inclusive, later fills overwrite earlier ones; every other position is air |
| `setup` | the inputs that built the initial state: `game_mode` (`survival`/`creative`/`adventure`), `pos` (f64×3, feet), `yaw`, `pitch` (f32), `vel` (f64×3), `on_ground`, `fall_distance`, `sprinting`, `flying`, `allow_flying` (optional, else from game mode), `fly_speed`, `walk_speed`, `movement_speed_base` (f64), `food_level`, `effects` `[[id, amplifier], …]`; optional (1.8.9 and 1.16.5) `speed_modifiers` `[[amount (f64), operation 0/1/2], …]` (applied like the entity properties packet: base value set, all modifiers replaced, one UUID per modifier; the client's own sprint modifier is added on top while sprinting) and `depth_strider` (diamond boots with that level in the armor slot); optional `bb` (f64×6: the exact box set after the position packet instead of the one derived from `pos` — use it to restart a recorded state bit for bit, since the box carries rounding history the position does not) and, 1.16.5 only, optional `pose` (set before `bb`) |
| `ticks` | number of tick records after tick 0 |

### `tick` line

| key | meaning |
|---|---|
| `type`, `t` | `"tick"`, tick number (0 = after setup) |
| `input` | absent for `t = 0`. `keys`: comma-separated held keys from `forward,back,left,right,jump,sneak,sprint,use` (empty string = none; `use` = use key held while the crosshair hits nothing, on 1.16.5 an entity under it is clicked, see "Item use"); `yaw`, `pitch` (f32) set before the tick; optional `events` (applied first, in order): `{"type":"velocity","x","y","z"}` (raw 1/8000 units, ints), `{"type":"teleport","pos":[f64×3],"yaw","pitch","flags"?}` (`flags` = the packet's relative-flags byte: bit 0 x, 1 y, 2 z, 3 yaw, 4 pitch; set bits make the value relative, absent/0 = absolute), `{"type":"abilities","invulnerable","flying","allow_flying","creative","fly_speed","walk_speed"}`, `{"type":"speed_attribute","base":f64,"modifiers":[["<uuid>", f64, op], …]}` (entity properties packet for the movement speed: base set, ALL modifiers replaced in that order — if the server's list lacks the sprint modifier `662a6b8d-da3e-4c1c-8813-96ea6097278d`, the sprint bonus is gone until sprinting restarts, as in vanilla), `{"type":"effects","effects":[[id, amplifier], …]}` (the full active effect set after an add/remove effect packet: missing ids are removed, listed ones added/updated), `{"type":"explosion","center":[f64×3],"radius":f32,"knockback":[3]}` (explosion packet with no destroyed blocks; `knockback` is the player push the client adds to its velocity: f32 on 1.8.9 / 1.12.2 / 1.16.5 as the packet carries it, f64 on 26.x; see "Explosion cases") |
| `state` | player state **after** the tick (below) |
| `packets` | packets the client sent during the tick, in order (below) |

`state` fields (Yarn name of the vanilla field in parentheses where it is not obvious):

| key | type | meaning |
|---|---|---|
| `pos` | f64×3 | `x`, `y`, `z` (feet). After a move these are derived from the box: x = (minX+maxX)/2, y = minY, z = (minZ+maxZ)/2 |
| `bb` | f64×6 | bounding box `minX, minY, minZ, maxX, maxY, maxZ` — the real position state |
| `vel` | f64×3 | `velocityX/Y/Z` after the tick |
| `yaw`, `pitch` | f32 | |
| `on_ground`, `horizontal_collision`, `vertical_collision`, `colliding` | bool | results of the last move (`colliding` = either) |
| `velocity_dirty` | bool | set by jumps/knockback; informational |
| `fall_distance` | f32 | |
| `in_web` | bool | set by cobweb contact after the move, consumed by the next move |
| `touching_water` | bool | (`touchingWater`) |
| `touching_lava`, `climbing` | bool | `isTouchingLava()`, `isClimbing()` evaluated after the tick |
| `sprinting`, `sneaking` | bool | `isSprinting()`, `isSneaking()` (sneak = held sneak key) |
| `outside_world_border` | bool | entity flag maintained by the collision query (world border handling) |
| `no_clip`, `step_height` | bool, f32 | constant here (false, 0.6) |
| `flying`, `allow_flying`, `creative`, `invulnerable`, `fly_speed`, `walk_speed` | | `PlayerAbilities` |
| `jump_cooldown` | int | (`jumpingCooldown`) |
| `jumping` | bool | jump input copied into the entity this tick |
| `forward_speed`, `sideways_speed` | f32 | entity input after the ×0.98 of travel |
| `flying_speed` | f32 | (`flyingSpeed`) air acceleration for the **next** tick (0.02, or 0.026 sprinting) |
| `movement_speed` | f32 | `LivingEntity.movementSpeed` field (set from the attribute after travel; players read the attribute directly) |
| `movement_speed_attr` | f64 | movement speed attribute value incl. modifiers (sprint ×1.3) |
| `fly_toggle_timer` | int | (`abilityResyncCountdown`) creative double-tap window |
| `sprint_toggle_timer` | int | (`field_1763`) sprint double-tap window |
| `sprinting_ticks_left` | int | (`ticksSinceSprintingChanged`) counts down from 600 while sprinting |
| `food_level`, `ticks_alive` | int | |
| `using_item` | bool | `isUsingItem()`; **only present in cases that hold the `use` key** |
| `input` | object | `KeyboardInput` after this tick: `forward`, `sideways` (f32, sneak-scaled), `jump`, `sneak`. The next tick compares against these for the toggles |
| `sent` | object | what the server was last told (`sendMovementPackets` bookkeeping): `pos` (f64×3: x, bb.minY, z), `yaw`, `pitch`, `sprinting`, `sneaking`, `ticks_since_pos` (position forced at ≥ 20) |

`packets` entries, named like minecraft-data's 1.8 `play.toServer` packets:
`{"name":"flying","on_ground"}`, `{"name":"position","pos","on_ground"}`, `{"name":"look","yaw","pitch","on_ground"}`,
`{"name":"position_look","pos","yaw","pitch","on_ground"}` (`pos` y is the box minY),
`{"name":"entity_action","action":id,"action_name"}` (0 start_sneaking, 1 stop_sneaking, 3 start_sprinting, 4 stop_sprinting),
`{"name":"abilities","invulnerable","flying","allow_flying","creative","fly_speed","walk_speed"}`,
`{"name":"block_place","location":[-1,-1,-1],"direction":255,"item":276}` (start using the held item),
`{"name":"block_dig","status":5,"status_name":"release_use_item"}` (stop using). A
`teleport` event also records the `position_look` reply that the client's position handler sends.

### `collision_boxes.jsonl.gz`

`{"type":"block", "id", "name", "slipperiness" (f32), "full_cube", "normal_block", "full_block",
"render_as_normal_block", "has_collision", "material_blocks_movement", "material_fluid",
"material_solid", "material_opaque", "material_replaceable", "climbable"}` — one per registered id
(Yarn semantics: `full_cube` = `Block.isFullCube()` = opaque material, normal render, not a power
source; `normal_block` = `Block.isNormalBlock()`; see YARN_COVERAGE.md).

`{"type":"boxes", "id", "meta", "config", "neighbours", "state", "boxes", "exact", "history_dependent"?,
"history_metas"?}` — the boxes `Block.appendCollisionBoxes` adds for the raw value `id << 4 | meta`
placed at (0, 64, 0), with the listed neighbours `[dx, dy, dz, id, meta]` (everything else air).
`state` is the decoded block state string, `null` when the meta decodes to air. `boxes` are relative to
the block position (f64×6 each, `[minX, minY, minZ, maxX, maxY, maxZ]`); `exact` = adding the position
back reproduces vanilla's absolute values bit for bit (true for every line). `config` = `alone` (all
id/meta pairs, with the history check), `stone_sides`, `one_side`, `self_*` (fences, panes, bars,
walls), `stair_neighbour`, `settled` (anvils and chests, see below), `door_lower_with_upper` / `door_upper_with_lower`, `chest_neighbour`,
`gate_between_walls`. `history_dependent` means the result changes after the same block computed its
shape elsewhere (another meta, alone or next to a copy of itself): anvils, chests, trapped chests; their
lines also carry `shape_source` (`constructor` / `settled`, see "History-dependent shapes").

Note: the box values are floats widened to double (`0.1F` → `0.10000000149011612`), and vanilla adds
them to the integer block position in double precision.

### `collision_boxes_far.jsonl.gz`

Some blocks build their collision box in **float** arithmetic on the block position
(`pos.getX() + 0.0625F` is an int + float sum), so far from the origin the box is not
`(double) pos + local shape`. This file repeats the `alone` lines (and the `settled` lines of anvils
and chests) at three far reference positions: (29999000, 200, -29999000), (-1234567, 5, 7654321) and
(-16777217, 100, -16777219) (just past 2^24, where floats no longer hold every integer).

`{"type":"boxes_abs", "id", "meta", "config" ("alone"/"settled"), "pos": [x, y, z], "state", "boxes",
"same_as_local", "shape_source"?}` — `boxes` are **absolute** (f64×6 each, `[decimal, "hex"]`);
`same_as_local` = every coordinate equals the local shape from `collision_boxes.jsonl.gz` added to `pos` in
double precision, bit for bit.

Result: `same_as_local` is false only for **cactus (81), cake (92) and all fence gates (107, 183–187)**,
at all three positions; e.g. a cactus at x = 29999000 has minX = maxX = 29999000.0 (the 0.0625 inset is
lost in float). Soul sand and snow layers also use float arithmetic, but only on y, which is exact for
y ≤ 255, so they always match. Reproduce the float sums exactly in Rust for those blocks:
`(pos.x as f32 + 0.0625f32) as f64` etc.

### Explosion cases (every version's `scenarios.jsonl.gz`)

`explosion_*` scenarios (`oracle/src/common/.../ExplosionCases.java`, appended to each version's
hand-written list, the same cases everywhere) prove the explosion packet's player push: on ground,
at a sprint-jump's peak into a wall, in water (still, swimming up, sneaking), flying in creative,
together with a velocity packet in the same tick (both orders; the velocity sets, the explosion
adds), several explosions in one tick, pushes below the movement thresholds, and 12 seeded random
cases (strength 0.01 – 4 blocks per tick in any direction while random keys are held). The legacy
harnesses run the body of `ClientPlayNetworkHandler.onExplosion` (1.8.9 / 1.12.2: `Explosion
.affectWorld(true)` then the three float components added to the velocity) or the handler itself
(1.16.5, the packet through its wire form); 26.x runs `ClientPacketListener.handleExplosion` with the
packet round-tripped through its codec (26.1 / 26.2 `addDeltaMovement`, 26.3 `pushFromExplosion`);
26.4 moved the knockback out of the explosion packet: `Compat.explode` sends an `add_entity_motion`
(`handleAddEntityMotion`: `lerpMotion(motion + impulse)`) first and then the explosion packet, in the
order `ServerExplosion` / `ServerLevel.explode` send them.
The Rust replays add the knockback as ghast-client's sim does; the 26.x engine replay
(`explosions_match_the_oracle`) feeds it as `Inbound::ExplosionPush`.

### Landing step-up cases (1.8.9 `scenarios.jsonl.gz`)

`landing_*` scenarios cover the 1.8.9 step-up that runs while landing (`Entity.move`: step-up when x/z
was clipped and the entity was on ground **or** the move's dy was clipped while falling): soul sand
into grass (bunny hop, sprint-jump, walking off 1/2/3-block ledges), 1..7 snow layers into an edge at
most 0.5 higher, farmland (collides as a full block in 1.8.9) into a slab-topped block, carpet into a
slab, slabs into a full block. For the `landing_*` variants after `landing_step_carpet_ledge`, the
spawn offset, yaw (0..30°), strip width and arrival (walk / sprint / hop) were chosen by running
vanilla until the case contains a landing step-up; the result is an ordinary fixed scenario.

### `selection_boxes.jsonl.gz` and `raytrace.jsonl.gz` (1.8.9, crosshair)

`{"type":"selection", "id", "meta", "config", "neighbours", "state", "bounds", "can_collide",
"can_collide_liquid", "has_collision_box"}` — `bounds` (f64×6, block-local) are the block's bounds
right after `setBoundingBox(world, pos)`, which is what `Block.rayTrace` tests (and what the outline
box `getSelectionBox` adds to the position); `can_collide` / `can_collide_liquid` =
`Block.canCollide(state, false / true)` — `World.rayTrace` skips blocks for which it is false (air,
fire, liquids without the liquid flag, portals, …); `has_collision_box` matters for the
`ignoreBlockWithoutBoundingBox` flag. Configs: every id/meta `alone`, plus the neighbour sets of
`collision_boxes.jsonl.gz` (fences, panes, bars, walls, stairs, doors, chests) and tripwire over stone.
Stairs are special: their ray test runs 8 passes over half-cube sub-boxes (stateful fields of the
block, reset between runs), so use the raytrace vectors for them rather than `bounds`.

`raytrace.jsonl.gz`: 50 worlds (the `fuzz_seed1` terrain generator, header = the usual `scenario`
line) with 40 viewpoints each: `{"type":"ray", "k", "feet" (f64×3), "yaw", "pitch", "head_yaw"
(f32), "sneaking", "eye_height" (f32), "reach" (4.5 survival / 5.0 creative), "eyes", "look"
(f64×3), "pick", "ray_fff"}`. `pick` is the real crosshair pick `Entity.rayTrace(reach, 1.0F)`
(= `World.rayTrace(eyes, eyes + look * reach, false, false, true)`, which also reports the last
non-collidable block on a miss); `ray_fff` is `World.rayTrace(…, false, false, false)`. Results:
`{"type": "block" | "miss" | "null", "block": [x, y, z], "side", "hit": f64×3}`. Note: at tick delta
1.0 the look vector of a living entity uses `pitch` and **`headYaw`** (the client's tick-time pick runs
before the world tick, so `headYaw` is the previous tick's yaw); `eyes` = feet + 1.62 (− 0.08 sneaking).

### `entity_sizes.jsonl.gz` (1.8.9 and 1.16.5)

Entity dimensions as the client sees them. Common fields of `{"type":"entity_size", …}`: "id", "name",
"variant", "width", "height", "eye_height" (f32), "box" (f64×6); `{"type":"entity_size", …, "error"}` marks
something the client could not construct (none at present).

**1.8.9** — every entity is built the way the client builds it from its spawn packet, at feet
(0.5, 64, 0.5) or block (0, 64, 0):
- `"spawn":"mob"` (spawn_mob): `EntityType.createInstanceFromRawId(type)` + `updatePositionAndAngles`, as in
  `ClientPlayNetworkHandler.onMobSpawn`. One line per non-abstract living registry id (Pig = 90 included;
  "Mob" 48 / "Monster" 49 are abstract and never spawned).
- `"spawn":"object"` (spawn_entity): the per-type constructors of `onEntitySpawn`, with `"object_type"`
  (packet type: 1 boat, 2 item, 10 minecart, 50 TNT, … 90 fishing bobber) and `"data"` (packet data: the
  minecart type 0..6, the item frame facing, the potion value, …; -1 for the fishing bobber, whose data
  is its owner's entity id). These differ from the registry
  constructors (e.g. the XP orb is 0.5 here, 0.25 via the registry). Item frames have one line per
  facing (`"facing"`, `"block_pos"`).
- `"spawn":"xp_orb"`, `"spawn":"painting"` (one line per motive × facing: `"motive"`, `"facing"`,
  `"facing_id"`, `"block_pos"`; the box depends on both, width/height stay 0.5),
  `"spawn":"global"` (lightning, not in the registry), `"spawn":"player"` (another player,
  `OtherClientPlayerEntity`), `"spawn":"client_player"`.
- "id" is the registry id (`EntityType` class → id map), -1 when the entity has none (lightning,
  fishing bobber, players). "pos" (f64×3) is the entity position after spawning.
- "collision_border" = `getTargetingMargin` (the 0.1 growth used when picking entities).

Variants start from a freshly spawned entity; metadata goes through `DataTracker.writeUpdatedEntries`
(what the entity metadata packet does, including the entity's tracked-data hook). `"applied"` says when
the client changes the size: `metadata` (immediately), `next_tick` (the size is set in a client tick
method — passive babies in `tickMovement`, wither skeleton in `tickMovement`, armor stand marker in
`tick()` — and the dump runs that step), `input` (client player sneak), `server` (not a client path).
- `baby`: passive mobs incl. horses (metadata 12 = -1). Zombies / zombie pigmen (metadata 12 = 1): **the
  1.8.9 client never resizes them** — a baby zombie keeps the adult 0.6 × 1.95 box (only the eye height
  changes); `baby_server` (`setBaby(true)`) is the server's 0.3 × 0.975. `villager` (zombie metadata 13):
  no size change.
- `wither` (skeleton type 1: 0.72 × 2.535). A type-0 skeleton on the client is 0.6 × **1.8** (the client
  never applies the server's 0.6 × 1.95). `elder` (guardian flags bit 2: 1.9975). `size_1..4` (slime /
  magma cube metadata 16; `default` is the constructor size before any metadata). Armor stand `small`
  (halves only the eye height), `marker` / `small_marker` (0 × 0). Player `sneaking` (eye height only).
- Horse types (metadata 19) and zombie villagers do not change the size in 1.8.9; horse types have no
  lines.
- **Boxes after a size change are not centred**: `Entity.setBounds` keeps the box's min corner, so a
  resized entity's box runs from the old min corner until its next `updatePosition` (any move or
  interpolation step) recentres it. The dumped "box" is the state right after the change; recentre with
  "pos" ± width / 2 if you need the steady state. Some objects already spawn off-centre: small fireballs
  and wither skulls are positioned with the 1.0 fireball box and shrunk to 0.3125 afterwards, so their
  box starts at pos - 0.5.

**1.16.5** — `{"type":"entity_type", "id", "name", "width", "height", "fixed"}` (the type's registered
dimensions) for every type, including those without a client instance (player, fishing bobber,
lightning; the client player is measured separately as "minecraft:player (client player)"), and
`entity_size` lines with "box" at feet (0.5, 64, 0.5), "targeting_margin", "pose", "fixed",
"poses": {pose: [width, height, eye_height]}. Variants: `baby` (passive mobs via the age setter; zombies,
piglins, … via `setBaby`), `size_1..4` (slime, magma cube), armor stand `small` / `marker` /
`small_marker`.

## Determinism and verification

- All outputs are written atomically (a `.<name>.partial` file in the same directory, then renamed), so
  a test run reading `tests/golden/` never sees a half-written file. Keep anything that must survive
  a session (replay cases, big fuzz runs) under `oracle/cache/…`, not in a temporary directory.
- `selftest`: the golden set generated twice in one JVM; every hand-written and golden-fuzz case rerun
  in reverse order after the collision dump has disturbed block state; and the written files read back
  with `replay` — all must reproduce identical content. Last result: pass. The full set now takes about
  6 minutes per generation on 26.x, so a whole `selftest` runs longer than one command should: the same
  check in two parts is two separate `golden --out` runs compared file by file, then
  `selftest-rerun --golden DIR` (the reverse-order reruns and the replays, about 1.5 minutes) on one of
  them.
- `verify`: a fresh JVM regenerates the golden set and compares it with `tests/golden/1.8.9/`.
- Compare *decompressed* content across machines: gzip bytes may differ between zlib builds.
- Hand-kept: `tests/golden/26.2/dialog_answers.txt`, `tests/golden/26.3/dialog_answers.txt` and
  `tests/golden/26.4/dialog_answers.txt` are not part of the golden set, so `golden` does not write them and `verify` does not compare
  them. They come from `oracle/dialogs/DialogVectors.java` over `oracle/dialogs/cases.txt`, a
  standalone program outside the Gradle harness (no `Harness.Run`: it only needs the version's
  jar on the classpath and reads the cases from stdin; how to run it is in its header). It
  rebuilds the GUI controls' value getters (they cannot run headless) from the vanilla helpers
  they call, so it is a different kind of check than the harness dumps. Regenerate both files
  by hand after a dialog change or a new modern version; `cargo test` (`ghast-client`
  `tests/dialogs.rs`, the `dialog` unit tests) checks the client against them.

## 1.16.5 (second version)

Run everything with `MC=1.16.5`, e.g. `MC=1.16.5 oracle/run.sh`, `MC=1.16.5 oracle/run.sh verify`,
`MC=1.16.5 oracle/run.sh fuzz --seed 7 --count 1000`. Mappings: Fabric **Yarn** `1.16.5+build.10`
(CC0, mergedv2). Mojang's official mappings are not used. Name report: `YARN_COVERAGE_1.16.5.md`.
Output: `tests/golden/1.16.5/` — `scenarios.jsonl.gz` (79 cases, 18 of them the explosion cases), `fuzz_seed1.jsonl.gz` and
`fuzz_edges_seed1.jsonl.gz` (100 x 60 each), `entities.jsonl.gz`, `nether.jsonl.gz`,
`riptide.jsonl.gz`, `elytra.jsonl.gz`, `boats.jsonl.gz`, `minecarts.jsonl.gz`, `collision_shapes.jsonl.gz`, `collision_shapes_far.jsonl.gz`,
`voxel_shapes.jsonl.gz`.

Setup note: some 1.16.5 classes carry parameter-annotation tables that do not match their descriptor
and javac refuses to compile against them, so `prepareVanilla` drops parameter annotations from the
remapped jar (`remap.stripParameterAnnotations`; nothing reads them at run time).

### How a 1.16.5 run works

More of the client is real than in 1.8.9:
- **Inbound packets are real.** Setup and events are encoded into bytes and decoded by the real packet
  classes, then given to the real `ClientPlayNetworkHandler` handlers: player abilities, entity
  properties (movement speed base + modifiers), health/food, status effects, equipment (boots),
  position/look (which sends the real `teleport_confirm` + `position_look` reply), entity velocity.
- **Chunks arrive as chunk data packets.** Each column is built like a server holds it, serialised with
  `ChunkDataS2CPacket` and decoded by `ClientChunkManager.loadChunkFromPacket` (palette, biomes).
- **Tags are vanilla.** The client gets block/fluid tags from the server; the oracle builds them with
  the vanilla tag loader from the data pack inside the jar and applies them like the tag packet does
  (ladders/vines/scaffolding climbable, water/lava fluid tags, soul speed blocks).
- **The connection captures everything sent**, also packets sent outside the handler's `sendPacket`.
- Faked: `MinecraftClient` (allocated; options, sound manager (silent), tutorial manager, thread,
  game renderer camera, world renderer (no-op), world, player, interaction manager, camera entity),
  `GameOptions` (allocated: its constructor creates key bindings through `InputUtil`, whose static
  initialiser loads the GLFW native library; the movement key bindings are allocated directly, sprint
  and sneak as hold-mode `StickyKeyBinding`s), and the tab-list entry (gives `isSpectator`).
- The player list entry is built for the game mode, so **spectator mode works** (no-clip flight).
- Item use (`use` key): a **shield** in the main hand (swords no longer block; a riptide case
  holds its trident instead). The use key as `MinecraftClient.tick` handles it with the
  real entity pick (`GameRenderer.updateTargetedEntity`: an entity under the crosshair gets
  `interactEntityAtLocation` / `interactEntity` first, an accepted one ends the click) and blocks
  taken as a miss (a block under the crosshair is not clicked): the item use cooldown counts down,
  a press → `doItemUse` → `interactItem` → `use_item` packet, a held key retries once the 4-tick cooldown has run out
  (before 0.4.5 only the press used the item: the same for a shield, which never refuses), a
  release → `stopUsingItem` → `block_dig` status 5.
- Chunks carry the `WORLD_SURFACE` and `MOTION_BLOCKING` height maps a server sends
  (`Heightmap.populateHeightmaps` before the chunk data packet; before 0.4.5 they were empty,
  which only rain reads).
- `auto_jump` is a setup field (vanilla's option default is on; bots turn it off; the scenarios use
  off except `auto_jump`).
- Not covered: elytra / fall flying (the 1.16.5 client starts gliding itself — `checkFallFlying` sets
  the flag when an elytra is in the chest slot — but only the server clears it; no case equips one),
  boats and other vehicles, pistons pushing the player, a non-default or moving world border,
  powder snow (1.17), held-item packets, `ClientWorld.tick()`, light (no light packets are
  sent: the client's sky light reads 15 everywhere in a dimension with sky light).
- Order inside one tick: inbound packets → the tick's yaw / pitch (the renderer turns the player
  between ticks, `Mouse.updateMouse` after the frame's ticks, so the key handling sees it too) →
  keys → use key → `world.tickEntities()`. Before 0.4.5 the rotation was set after the use key;
  no golden file changed (nothing the use key did read it).

### 1.16.5 fuzz

`fuzz` takes the same options as 1.8.9 / 1.12.2; what they generate in 1.16.5:
- plain (`Fuzz.one`): random terrain from a palette of movement-relevant blocks, each in a random one
  of its states; pools, deep water, climbable walls (ladder / vine / scaffolding), ceilings; creative
  flight, initial velocity, low food, an op-2 speed modifier, jump boost / levitation / slow falling /
  dolphin's grace, soul speed / depth strider boots, auto-jump, velocity events.
- `--palette edges` (`Fuzz.edge`, cases `edge_s<seed>_<i>`): strips of partial-height 1.16 blocks
  (soul sand / soil, slabs, snow layers, farmland, grass paths, carpets, honey, slime, stairs,
  trapdoors, scaffolding, sea pickles, lanterns, lily pads, stonecutters, chests, campfires, bells,
  fences, walls, ice kinds, water, cobwebs, berry bushes, bamboo, …) next to each other and to one-block
  steps, mostly forward + jump input; now and then auto-jump, soul speed boots, jump boost and a low
  ceiling (stone, slabs or scaffolding three or four blocks up).
- `--extras true` (`Fuzz.withExtras`, the plain case plus a separate stream, cases `…_x`): speed
  modifiers of every operation, another movement speed base, depth strider / soul speed up to level 5,
  food 5–7, fly speeds, the client-read effects (jump boost, blindness, levitation, slow falling,
  dolphin's grace), spectator mode, a pool with a bubble column through the spawn, the whole case
  moved next to the world border (mostly just inside it, facing it), and inbound packets during the
  case: entity properties (sometimes echoing the client's sprint modifier), effect changes, abilities
  (a spectator may be sent `flying` false), teleports with random relative flags. Combines with
  `--use-item true` (spectators cannot use items: `interactItem` passes).

Big runs (git-ignored `oracle/cache/1.16.5/`, ~4.4 M ticks, ~1 GB; replayed by the Rust large-fuzz
test, all at 0 diffs):

```sh
for s in 11 12 13 14 15 16 17 18 19 20; do MC=1.16.5 oracle/run.sh fuzz --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz/physics_s$s.jsonl.gz"; done
MC=1.16.5 oracle/run.sh fuzz --seed 21 --count 2000 --ticks 100 --use-item true --out "$PWD/oracle/cache/1.16.5/fuzz/physics_use_s21.jsonl.gz"
for s in 31 32 33 34 35; do MC=1.16.5 oracle/run.sh fuzz --palette edges --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-edges/edges_s$s.jsonl.gz"; done
for s in 41 42 43 44 45; do MC=1.16.5 oracle/run.sh fuzz --extras true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-extras/extras_s$s.jsonl.gz"; done
MC=1.16.5 oracle/run.sh fuzz --extras true --use-item true --seed 46 --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-extras/extras_use_s46.jsonl.gz"
```

### 1.16.5 movement beyond the plain player (`Ext`)

`Ext.Setup` (a subclass of the entity cases' `Ents.Setup`, header `setup.ext`) adds:

**`nether`** (8 cases + 100 fuzz, `nether.jsonl.gz`, `MC=1.16.5 oracle/run.sh nether`): the client
world built with the `the_nether` dimension type and world key (`setup.ext.dimension`;
`ClientWorld` gets them as `onGameJoin` does from the join packet; biome `nether_wastes`):
`Entity.updateWaterState` pushes with lava's flow at 0.007 instead of 0.0023333333333333335 in
an ultrawarm dimension. Nothing else on the 1.16.5 player's movement path reads the dimension
type (`LavaFluid`'s flow speed, level decrease and tick rate only change how the server spreads
lava; the client light provider has no sky light there, which only rain would read). Cases:
still and flowing lava, a fall into flowing lava, a lava slope against the flow, deep lava with
falling lava on top, creative flight through lava, the bottom and the top of the world, water in
the nether. Fuzz (`Ext.netherFuzz`, `fuzz --nether true`, cases `…_x_ne`): the `withExtras` case
in the nether with still, flowing and falling lava pools around the spawn. Cached run
(`oracle/cache/1.16.5/fuzz-nether/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 51 52 53 54 55; do MC=1.16.5 oracle/run.sh fuzz --nether true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-nether/nether_s$s.jsonl.gz"; done
```

**`riptide`** (18 cases + 100 fuzz, `riptide.jsonl.gz`, `MC=1.16.5 oracle/run.sh riptide`): a
trident with riptide I-III in the selected slot (`setup.ext.hand` `trident`, `riptide`), rain
(`setup.ext.raining`: the server's rain-started and rain-gradient game state packets) and the
server's spin flag (event `{"type":"living_flags","set","clear"}`: an entity data packet for the
player's living entity flags, index 7, with the use bits 1 and 2 as the client has them, then
the masks; 4 is the spin). Cases: in water, held too short, on dry land (refused, retried every
4 ticks), walking into the pool with the key held (the retry starts the use), in the rain on
open ground (the 1.2-block move up), under a roof and under glass, into a wall, levels 1-3
straight up, the spin pose under a ceiling, the spin flag on land (walking, sneaking,
sprinting in the pose), into a zombie and an armor stand (the hit: counter 0, motion ×−0.2),
an item at the wall (not living: the wall does not end the counter while it is in the swept
box), into a boat, rain in the nether (no sky light). Tick records of these cases add
`ext: {riptide_ticks, spin_attack, living_flags, item_use_time}`; cases with other entities
(`setup.ext.with_entities`) also the `entities` records. Fuzz (`Ext.riptideFuzz`,
`fuzz --riptide true`, cases `…_x_rt`): the `withExtras` case with a trident, often a pool at
the spawn and rain, use spans of 3-25 ticks, pitch changes, spin flag events, and in a quarter
of the cases 1-3 entities (mobs, armor stands, items, boats) around. Quirks: the launch reads
the tick's rotation (the mouse turns before the key handling) and happens before any entity
ticks (so before the pushes of the entities that tick before the player); rain needs the
`MOTION_BLOCKING` height map to be at or below the block (feet or head) and is off below y 0.
Cached run (`oracle/cache/1.16.5/fuzz-riptide/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 61 62 63 64 65; do MC=1.16.5 oracle/run.sh fuzz --riptide true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-riptide/riptide_s$s.jsonl.gz"; done
```

**`elytra`** (29 cases + 100 fuzz, `elytra.jsonl.gz`, `MC=1.16.5 oracle/run.sh elytra`): an
elytra in the chest slot (`setup.ext.chest`, `chest_damage`; the equipment packet at setup),
`setup.ext.glide` (marks the kind), `setup.ext.fall_flying` (the server's shared flag 7 in the
setup entity data) and events `{"type":"shared_flags","set","clear"}` (entity data for the
player's shared flags byte, index 0: 8 sprinting, 16 swimming, 128 fall flying),
`{"type":"equip","slot","item","damage"}` (equipment packet) and `{"type":"firework","id"}`: the
rocket the server spawns for a gliding player, built with the server's own constructor
(`new FireworkRocketEntity(world, stack, player)`) and sent as the spawn packet (no motion; a
rocket with a shooter takes the shooter's) plus its entity data (the shooter id); the server's
destroy packet (`remove_entity`) ends it (its random life is the case's choice). Glide cases
always list the client world's entities in tick order (`entities`), so the rockets' order
around the player (the iteration order of the client world's entity map) and whether each
ticks (its chunk loaded) come with each record; tick records add `ext: {fall_flying,
shared_flags}`. Cases: the glide start, a jump from the ground and pressed again in the air,
pressed while still rising (1.16 has no falling check), broken (431) and worn (430) elytra, no
chest item, a chestplate, water, gliding into water and lava, the landing (the client glides
on until the server clears flag 7), landing on soul sand (no speed factor while gliding; the
glide pose left after the flag slows the input for one tick), a ladder (no start while
climbing), vines, a wall, creative double taps, flag 7 set while flying (one glide travel, then
the flight clears it), levitation, slow falling, a low ceiling, two rockets, twelve rockets
with ids on both sides of the player's in the entity map, a rocket on a player who is not
gliding, a rocket used from the hand (`use_item`; on the ground nothing), the server's sprint /
swim / glide bits, joining gliding, the elytra taken off and put back, a rocket left in an
unloaded chunk (it stops ticking), straight down and up. Fuzz (`Ext.elytraFuzz`,
`fuzz --elytra true`, cases `…_x_el`): the `withExtras` case with an elytra (sometimes broken or
missing), often raised and started gliding, jump flips, wide pitch changes, flag 7 cleared and
set, sprint / swim bits, rockets with ids 2-60 or 1000-5000 alive 1-25 ticks, the chest item
swapped. What the harness fakes beyond the base harness: nothing (the rocket's server-side
random motion and life are replaced by a zero motion and the case's destroy packet). Cached
run (`oracle/cache/1.16.5/fuzz-elytra/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 71 72 73 74 75; do MC=1.16.5 oracle/run.sh fuzz --elytra true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-elytra/elytra_s$s.jsonl.gz"; done
```

Appended after the fuzz cases (`GlideSpin`, same schema, `setup.ext` also carrying `hand`
`trident`, `riptide` and `raining`): 4 cases of riptide and gliding together: a launch released
mid-glide, gliding started during a spin, the server's spin and glide flags toggled against each
other, a launch out of water while the glide flag is still set (the gliding / spin attack pose
changes rebuild the box from its minimum corner).

**`boats`** (14 cases + 100 fuzz, `boats.jsonl.gz`, `MC=1.16.5 oracle/run.sh boats`): the player
rides a boat (entity 100, spawned at setup) that it boards in the first tick
(`{"type":"ride","vehicle","passengers"}`: `onEntityPassengersSet` minus its overlay text, which
needs the sneak key's GLFW name: the vehicle's passengers leave, the listed ones start riding);
`{"type":"vehicle_move","pos","yaw","pitch"}` is the server's correction (`onVehicleMove`, real).
The mouse turn of a passenger is clamped by the vehicle (`onPassengerLookAround`) after the tick's
rotation is set. `setup.ext.ride` marks the kind; tick records add `vehicle` (the boat after the
tick: position, motion, rotation, box, flags, fall distance, location / last location, yaw
velocity, ticks under water, water level, land friction, fall velocity, paddle input and paddles,
lerp steps) and list the entities. Packets: `steer_boat`, `look`, `steer_vehicle`,
`vehicle_move`. Cases: paddling on water, turning while looking around, land, packed / blue ice,
a drop into water, walls, flowing water, under water, a slab and soul sand, another boat, server
corrections, a server dismount, jump / sprint / sneak keys while riding (the 1.16.5 client gets
off by itself on sneak), lily pads. Fuzz (`Ext.boatsFuzz`, `fuzz --boats true`, cases
`fuzz_s<seed>_<i>_bo`): pools, land patches of many blocks, walls, water roofs, random keys and
looks, corrections, other boats, dismounts. Cached run (`oracle/cache/1.16.5/fuzz-boats/`,
1,000,000 ticks, 0 diffs):

```sh
for s in 81 82 83 84 85; do MC=1.16.5 oracle/run.sh fuzz --boats true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-boats/boats_s$s.jsonl.gz"; done
```

Appended after the fuzz cases (`RideBlocks`, same schema): `boats.jsonl.gz` gets 8 boat cases
(cobwebs on land, above water and in a fall; sweet berry bushes; a drop onto beds; bubble columns
under a water roof, at the surface and in a drop) and `mounts.jsonl.gz` 11 mount cases (a horse in
cobwebs, sweet berry bushes, against a vine and a ladder wall, falling into twisting vines, in
upward and downward bubble columns and deep in a downward one, dropped onto beds; a steered pig
through bushes and cobwebs and up a vine and ladder wall: horses never climb, pigs do).

**`minecarts`** (8 cases + 100 fuzz, `minecarts.jsonl.gz`, `MC=1.16.5 oracle/run.sh minecarts`): the
player sits in a minecart (entity 100, spawned at setup) that it boards in the first tick (the same
`ride` event as boats). The server moves the cart: `entity_rel` (relative moves in 1/4096, no
rotation), `entity_look` (yaw angle byte `(int) (yaw * 256 / 360)`, pitch 0) and `entity_move`
(teleport), all through the real `onEntityUpdate` / `onEntityPosition`. Tick records add `vehicle`
(the cart after the tick: position, rotation, box, interpolation steps left). Packets while riding:
`look`, `steer_vehicle` (no `vehicle_move`: a minecart has no controlling passenger). Cases: idle
with looks and keys, rolled every tick and stopped, moves every third tick with a teleport and a
look, rolled under a ceiling against a wall, through water (the passenger touches it), dropped
down a step, the client's own dismount on sneak, the server's dismount. Fuzz (`Ext.minecartsFuzz`,
`fuzz --minecarts true`, cases `…_mc`): patches of water, stone, slabs, glass, soul sand, cobwebs,
lava, ladders and air, ceilings, the server's relative moves (every 1-4 ticks), looks and
teleports, random keys and looks, server dismounts. What is faked: nothing beyond the boat cases'.
Cached run (`oracle/cache/1.16.5/fuzz-minecarts/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 91 92 93 94 95; do MC=1.16.5 oracle/run.sh fuzz --minecarts true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.16.5/fuzz-minecarts/minecarts_s$s.jsonl.gz"; done
```

Entity spawns (`Ents`) send an entity's velocity right after its spawn and entity data when its
type always updates velocity (`EntityTrackerEntry.sendPackets`; not with a mob spawn packet).
Before 0.4.5 they did not, and the client's item entities kept the random velocity of their
constructor: `entities.jsonl.gz` differed from run to run in the item records only (the
player's records were always the same).

### 1.16.5 format differences

- `fills` entries are `[x0, y0, z0, x1, y1, z1, state]` with the **global block state id**
  (`Block.STATE_IDS`, the id chunk/block packets use); the header adds `"states": {"id": "name[...]"}`
  for every id used.
- `setup` adds `speed_modifiers` (`[[amount, operation], …]` as an entity properties packet sends them),
  `auto_jump`, `soul_speed`, `depth_strider` (boots enchantment levels).
- Teleport events get ids 1, 2, … (the setup teleport is id 0).
- `state` fields: `pos`, `bb`, `vel`, `yaw`, `pitch`, `on_ground`, `horizontal_collision`,
  `vertical_collision`, `fall_distance`, `movement_multiplier` (f64×3, cobweb / berry bush slowdown for
  the next move), `pose` (`standing`/`crouching`/`swimming`/…), `width`, `height`, `eye_height`,
  `touching_water`, `submerged_in_water`, `water_height`, `lava_height` (f64), `in_lava`, `first_update`,
  `climbing`, `swimming`, `sprinting`, `sneaking`, `in_sneaking_pose`, `fall_flying`, `using_item`,
  `no_clip`, `step_height`, abilities (`flying`, `allow_flying`, `creative`, `invulnerable`, `fly_speed`,
  `walk_speed`), `jump_cooldown`, `jumping`, `forward_speed`, `sideways_speed`, `upward_speed`,
  `flying_speed`, `movement_speed`, `movement_speed_attr` (f64), `last_block_pos`,
  `fly_toggle_timer`, `sprint_toggle_timer` (`ticksLeftToDoubleTapSprint`),
  `ticks_since_sprinting_changed` (counts up), `auto_jump_enabled`, `ticks_to_next_autojump`,
  `food_level`, `age`, `velocity_modified`, `submerged_fluid` (eye fluid tag: `water`/`lava`/null),
  `input` (1.8.9 fields plus `pressing_forward/back/left/right`) and `sent` (adds `on_ground`).
- `packets` use minecraft-data 1.16.2 names: `flying`, `position`, `look`, `position_look` (`pos` y is
  the feet y), `entity_action` (0 press_shift_key, 1 release_shift_key, 3 start_sprinting,
  4 stop_sprinting, 8 start_fall_flying), `abilities` (`flying` only), `teleport_confirm`
  (`teleport_id`), `use_item` (`hand`), `block_dig` (`status`), `held_item_slot`.

### `collision_shapes.jsonl.gz` / `collision_shapes_far.jsonl.gz` (1.16.5)

- `{"type":"block", "name", "first_state", "states", "default_state", "slipperiness",
  "velocity_multiplier", "jump_velocity_multiplier", "collidable", "climbable", "soul_speed_block",
  "offset_type"}` for every block (f32 values as `[decimal, "hex"]`).
- `{"type":"shape", "id", "state", "boxes", "full_cube", "solid_block", "suffocates", "fluid"
  (null/"water"/"lava"), "fluid_level"?, "fluid_still"?, "fluid_height"?, "contexts"?}` for every one of
  the 17112 states, placed at (0, 64, 0): `boxes` = `getCollisionShape(world, pos, ShapeContext.absent())`
  as its box list (block-local).
- **Entity-context policy:** shapes are state-driven in 1.16, but the collision query passes the moving
  entity. The dump evaluates five player contexts — feet `below` (y - 1.8), `inside` (y + 0.5),
  `above` (y + 1), `above_descending`, `inside_descending` (descending = sneaking) — and adds
  `contexts: {name: boxes}` only for states where some context differs from the context-free shape.
  Result: only **scaffolding** (32 states) depends on the context (solid top only when the feet are
  above it and not sneaking; the bottom-flag "collision shape" when above). Fluids' "walk on fluid" shape
  is empty for players in every context.
- Far file: `{"type":"shape_abs","id","pos","boxes","same_as_local"}` — the shape offset to three far
  positions (as `BlockCollisionSpliterator` offsets it). Only **bamboo** (random per-position model
  offset) differs from local + pos. The 1.8.9 float-arithmetic blocks (cactus, cake, fence gates) are
  exact in 1.16 (VoxelShapes in double).

### `voxel_shapes.jsonl.gz` (1.16.5)

The collision code of 1.16 works on voxel grids (`VoxelShape.calculateMaxDistance` walks grid cells),
so this file records the grids themselves, deduplicated:

- `{"type":"block", "name", "first_state", "states", "default_state", "slipperiness",
  "velocity_multiplier", "jump_velocity_multiplier" (f32), "tags": {"climbable", "fences", "walls",
  "fence_gates", "trapdoors", "soul_speed_blocks", "fire"}}`.
- `{"type":"voxel_shape", "sid", "class", "sizes": [nx, ny, nz], "points_x", "points_y", "points_z",
  "filled", "empty", "boxes"}` — every distinct shape once (before the first state that uses it).
  `class` = `simple` (`SimpleVoxelShape`: points are i/n of `sizes`, coordinate index = floor(c * n)
  clamped) or `array` (`ArrayVoxelShape`: explicit points) or `sliced`; `points_*` = the shape's
  `getPointPositions(axis)` as f64 `[decimal, "hex"]` (n + 1 values); `filled` = one `0`/`1` per cell,
  cell (x, y, z) at index `(x * ny + y) * nz + z` (the `BitSetVoxelSet` order); `boxes` =
  `getBoundingBoxes()` for convenience.
- `{"type":"context", "name", "feet_dy", "feet_y" (f64), "block_y", "descending"}` — the player
  contexts used for `context_shapes`: `below` (dy -1.8), `inside` (0.5), `above` (1.0),
  `above_descending`, `inside_descending`, and `feet_<dy>` / `feet_<dy>_descending` for dy = -0.1,
  -2.0E-5, -1.0E-6, 0.0, 1.0E-6, 0.01, 0.05, 0.1, 0.124, 0.125, 0.13, 0.999, 0.99998, 0.999995, 1.0
  (feet y = 64 + dy in double; the block is at y = 64).
- `{"type":"state", "id", "state", "collision_shape": sid, "context_shapes"?: {context name: sid},
  "full_cube_identity", "empty_identity", "exceeds_cube", "should_suffocate", "is_air",
  "has_dynamic_bounds", "material", "material_blocks_movement", "material_liquid", "material_solid",
  "material_replaceable", "side_solid_full_square": [N, E, S, W], "side_solid_up", "side_solid_down",
  "fluid": null | {"kind", "level", "falling", "still", "height", "height_fluid_above"}}` for every
  state id. `collision_shape` is the context-free shape
  (`ShapeContext.absent()`); `context_shapes` appear only where a player context differs (scaffolding:
  feet `below` = y - 1.8, `inside` = y + 0.5, `above` = y + 1; `_descending` = sneaking; the held item
  only changes the outline shape). Scaffolding thresholds seen in the `feet_*` contexts: the
  bottom-flag shape (0..0.125) applies once the feet are above `y - 1.0E-5F` (empty at dy -2.0E-5,
  bottom shape from dy -1.0E-6 on); the full scaffolding shape applies only when the feet are above
  `y + 1 - 1.0E-5F` and the player is not descending (dy 0.99998 → bottom shape, 0.999995 → full).
  `empty_identity` = the shape object is `VoxelShapes.empty()`; `full_cube_identity` = the shape object is `VoxelShapes.fullCube()`
  (the fast path of `BlockCollisionSpliterator`); `has_dynamic_bounds` = no shape cache; `material` =
  the Yarn field name of the `Material` (`ice`, `dense_ice`, …); fluid heights are f32
  (`FluidState.getHeight` alone and with the same fluid above). Moving pistons and shulker boxes are
  dumped without block entities.

### 1.16.5 quirks (observed in the vectors)

- `ClientWorld.isChunkLoaded` is always true: the client player always ticks and the 1.8.9
  "unloaded column ⇒ velocityY = -0.1" rule never applies (`walk_into_unloaded`: normal gravity, no
  collision in the empty column).
- No idle `flying` packets: a bare on-ground packet is sent only when `on_ground` changed; position is
  still forced every 20 ticks.
- `teleport` → `teleport_confirm` then `position_look` with `on_ground` false, before the tick's own
  packets.
- Sneaking = crouching pose (height 1.5), input ×0.3 whenever `in_sneaking_pose` (also when the gap
  above is too low to stand). A 1-high space gives the swimming pose (height 0.6) on land.
- Soul speed: the client only removes soul sand's 0.4 velocity multiplier; the speed boost is a
  server-side attribute modifier (`soul_speed_server_boost` sends it like the server:
  `(double)(0.03F * (1 + 0.35F * level))`, operation 0).
- Default world border radius 29,999,984 (collides like a wall: `world_border`).
- Sliding down a honey wall caps the falling speed (`honey_wall_slide`); berry bushes / cobwebs set
  `movement_multiplier`, consumed by the next move.

### Shulker boxes and shulkers (1.16.5, 1.12.2 and 26.x: `shulker_boxes.jsonl.gz`, `shulker_mobs.jsonl.gz`)

`ShulkerBoxes.java` (one per legacy version, one in the shared modern harness;
`MC=<v> oracle/run.sh shulker-boxes` / `shulker-mobs`). The 26.x sets are the 1.16.5 ones plus
two reach distances past the swept part of a lid (1.79, 1.81), a box placed by a block update
after the join, and scaled shulkers (`entity_attribute` events of `scale` 0.5 to 4, the same event
as the mount cases'); their tick records hold the 26.x names' stage ordinals (`AnimationStatus`:
the same order).
`shulker_boxes` cases are piston cases (same header `ext.pistons`, same `block_action` /
`block_change` events) with `ext.pistons.lids: true`: the block event of a shulker box is type 1
with the viewer count as data, and every tick record's `pistons` object adds `lids`, the shulker
box block entities of the client world that are not at rest (stage ordinal 0 closed, 1 opening,
2 opened, 3 closing; `progress` / `last_progress` as f32), in ticking order (replays compare
them by position: the ticking order follows chunk data, which the model does not see).
On 1.12.2 the lids cases first create the chunks' block entities the way the client's chunk
data handler does (`ShulkerBoxes.blockEntityTags`: one `World.getBlockEntity` with a fresh
position per block-entity tag, then the tag): 1.12's chunk keeps the position it was first
asked with as its map key, and a collision query's pooled mutable position would make later
lookups miss and create more, closed block entities. `shulker-boxes --probe true [--only
NAME]` prints the player's collision queries and the shulker block entities per tick on
stderr (debugging only; the golden is unchanged).
`shulker_mobs` cases are entity cases with a `shulker_data` event (`id`, `face`, `peek`, -1 =
not sent; 1.12.2 also `attached`, the attached block, which the plain entity cases never send):
the server's entity data of a shulker, as wire bytes through the real handler.

## 1.12.2 (third version)

Run everything with `MC=1.12.2`, e.g. `MC=1.12.2 oracle/run.sh`, `MC=1.12.2 oracle/run.sh verify`,
`MC=1.12.2 oracle/run.sh fuzz --seed 7 --count 1000`. Mappings: Legacy Fabric **Legacy Yarn**
`1.12.2+build.604` (CC0, mergedv2). Name report: `YARN_COVERAGE_1.12.2.md` (1.12.2 Legacy Yarn leaves
much of the movement code unnamed: `travel` is `LivingEntity.method_2657`, the input acceleration is
`Entity.method_2492`; see its "Names to read carefully" table). Output: `tests/golden/1.12.2/` with the
same file names as 1.8.9 (`scenarios` 140 cases, `fuzz_seed1` and `fuzz_edges_seed1` 100 x 60,
`collision_boxes`, `collision_boxes_far`, `selection_boxes`, `raytrace`, `entity_sizes`, `recipes`,
`clicks_seed1`, `clicks_craft_seed1` 3000 cases each) plus the 1.12-only `face_shapes`,
`entities` (see "1.12.2 entities"), `elytra`, `boats`, `minecarts` and `mounts` (see "1.12.2 elytra", "1.12.2 boats",
"1.12.2 minecarts", "1.12.2 living mounts").

Setup: the remapped jar needs `remap.stripParameterAnnotations` (javac rejects some inner-class
constructor annotation tables), `remap.fixPackageAccess` and `remap.publicProtected` (protected members
become public: after moving the single official package into Yarn packages, protected calls on another
instance from a subclass in a different package fail verification, e.g. horses at bootstrap).
`Bootstrap.initialize` redirects `System.out` / `System.err` into its logger; the harness restores them.

### How a 1.12.2 run works

The harness is the 1.8.9 one (same structure, same scenario model) with these differences:
- Blocks are written as states: a raw `id << 4 | meta` value goes through `Block.BLOCK_STATES.fromId`
  and becomes air when no state has it — exactly what the chunk palette does on the wire (global palette
  and section palettes both map an unknown id to air). The raw → state table is built from every state
  of every block (`id << 4 | getData(state)`, the last state per raw value wins); tripwire registers
  metas 0–14 only.
- 1.12 blocks keep no mutable bounds: there are no history-dependent shapes (anvils and chests are in
  the fuzz palette).
- The auto-jump option is off (`GameOptions.field_14902 = false`; vanilla's default is on, bots never
  auto-jump). `ClientPlayerEntity.field_14951`, the per-tick copy of that option, starts true and is only
  refreshed at the end of `sendMovementPackets`; the harness sets it to false at setup (as if an earlier
  tick had copied the option), otherwise the first tick of a case could still auto-jump. The tutorial manager is set (no tutorial step: no effect).
- Teleport events: the position handler's reply is recorded as `teleport_confirm` (ids 1, 2, … per
  case) followed by `position_look` (`on_ground` false), before the tick's own packets. Positions are
  clamped to ±3.0E7 and the pitch to ±90 by `updatePositionAndAngles`.
- Item use (`use` key): a **shield** in the main hand (swords no longer block). Rising edge →
  `interactItem` (`method_12234`, sends `use_item` with the hand); falling edge → `stopUsingItem`
  (`block_dig` status 5). While the hand is active the input is ×0.2.
- Effects are sent by id like 1.8.9; 25 = levitation (in the fuzz and the `levitation*` scenarios).
- Not covered: vehicles other than boats, minecarts and living mounts (riding), frost walker,
  auto-jump on. Elytra: "1.12.2
  elytra"; boats: "1.12.2 boats" below. Other entities around the player (pushes, boat and shulker collisions): see
  "1.12.2 entities" below.

### 1.12.2 format differences (vs 1.8.9)

- Header `version` `"1.12.2"`; `fills` keep `[x0, y0, z0, x1, y1, z1, id, meta]` (1.12 ids 0–255).
- `state` adds `width`, `height` (f32; 0.6 × 1.65 while sneaking, see quirks) and `upward_speed`
  (Legacy Yarn `LivingEntity.forwardSpeed`, which is the vertical travel input, always 0);
  `forward_speed` is `field_16513` (the forward input). `sprinting_ticks_left` keeps its key but holds
  `ticksSinceSprintingChanged`, which **counts up** in 1.12 (reset to 0 by every sprint change).
  `using_item` (only in cases using the `use` key) is "a hand is active" (`method_13061`).
  `sent` adds `on_ground` (`field_13457`, the last on_ground sent).
- `packets` use minecraft-data 1.12.2 names: `flying`, `position`, `look`, `position_look`,
  `entity_action` (0 start_sneaking, 1 stop_sneaking, 3 start_sprinting, 4 stop_sprinting, 8
  start_fall_flying), `abilities`, `teleport_confirm` (`teleport_id`), `use_item` (`hand`: 0 main,
  1 off; Legacy Yarn calls the class `SwingHandC2SPacket`), `arm_animation` (`hand`), `held_item_slot`
  (`slot`), `block_place` (`location`, `direction`, `hand`), `block_dig` (`status`, `status_name`).
- `collision_boxes.jsonl.gz`: `{"type":"block", "id", "name", "slipperiness", "has_collision",
  "material" (Yarn `Material` field name), "material_blocks_movement", "material_fluid",
  "material_solid", "material_opaque", "material_replaceable", "climbable"}`; the per-state flags moved
  to the `"alone"` box lines: `full_cube` (`method_11730`), `normal_cube` (`method_11734`, the
  pushOutOfBlocks test), `block_normal_cube` (`method_11733`), `top_solid` (`method_11739`),
  `opaque_cube` (`isFullBoundsCubeForCulling`), `full_block`, `causes_suffocation` (`method_13763`),
  `material`. Every box line has `actual_state` (the neighbour-aware state) when registered. Boxes come
  from `BlockState.appendCollisionBoxes(world, pos, mask, list, player, false)` — what the world's
  collision query calls. Configs: `alone`, `stone_sides`, `one_side` (55 neighbour kinds, incl. slabs,
  stairs, trapdoors, shulker boxes, concrete: 1.12 connects fences / panes / walls by the neighbour's
  face shape), `self_south`, `self_north_south`, `self_all`, `self_north_south_stone_above`,
  `self_east_west_wall_above`, `stair_neighbour` (oak, stone, purpur stairs), `door_lower_with_upper` /
  `door_upper_with_lower` (oak, iron, spruce), `door_stack` (oak, iron, spruce: each of the 12 metas
  with each of the 12 metas of the same door, and of another door kind, directly above and directly
  below — the actual state reads the other half's decoded properties whenever the neighbour is the same
  door, whatever half it is), `chest_neighbour` / `chest_other_kind`,
  `gate_between_walls` / `gate_between_walls_ns`, `chorus_sides` (all 64 combinations of chorus plants
  around a chorus plant) and `chorus_one_side`. No `shape_source` / `history_*` fields.
- `collision_boxes_far.jsonl.gz`: `boxes_abs` lines for every id × meta `alone` (no "settled").
- `selection_boxes.jsonl.gz`: same schema as 1.8.9; `bounds` = the state's outline box (Legacy Yarn
  `BlockState.getCollisionBox(view, pos)`, which is NOT the collision box), `has_collision_box` =
  `method_11726(view, pos) != null`. `raytrace.jsonl.gz` as 1.8.9.
- `entity_sizes.jsonl.gz`: as 1.8.9, `name` is the registry identifier's path (`"zombie"`,
  `"armor_stand"`; lightning `"lightning_bolt"`, players `"player"`); object types of 1.12 (3 area effect
  cloud, 67 shulker bullet, 68 llama spit, 79 evoker fangs, 91 spectral arrow, 93 dragon fireball);
  variants `baby` (passive mobs and zombies — 1.9+ clients resize zombies on the metadata too), slime
  `size_1..4`, armor stand `small` / `marker` / `small_marker` (`next_tick`), players `sneaking`
  (1.65 high, applied by the next tick's size update).
- Clicks: `inv` has 41 entries (main 0–35, armor 36–39 feet first, offhand 40); window 0 has 46 slots
  (45 = offhand, clickable directly). Mode numbers are `ItemAction` ordinals (0 pickup, 1 quick move,
  2 swap, 4 throw, 6 pickup all). The 1.12 client **never computes crafting results itself**
  (`ScreenHandler.method_14205` only runs on the server); in `--craft` cases the harness puts the
  server's result (`RecipeDispatcher.matches`) into the result slot once after filling the grid, as the
  server's set_slot would; it is not recomputed after clicks (a vanilla client keeps the stale result
  until the server answers).
- `face_shapes.jsonl.gz` (`faces` command, 1.12.2 only): the face shape 1.12 fences / panes / walls
  connect by. `{"type":"faces_block", "id", "name", "fence_excluded", "wall_excluded", "pane_excluded"}`
  per registered block (the real static exclusion tests `FenceBlock.method_14325`,
  `WallBlock.method_14353`, `PaneBlock.method_14348`, called by reflection), then
  `{"type":"faces", "id", "meta", "config", "neighbours", "state", "faces":{"down", "up", "north",
  "south", "west", "east"}}` for every id × meta `alone` (air neighbours, same position as the collision
  dump) and for every `stair_neighbour` configuration of the collision dump (the centre stairs' faces).
  Values are the enum names of `BlockState.getRenderLayer(view, pos, direction)` (Legacy Yarn calls
  1.12's face-shape enum `BlockRenderLayer`: `SOLID`, `BOWL`, `CENTER_SMALL`, `MIDDLE_POLE_THIN`,
  `CENTER`, `MIDDLE_POLE`, `CENTER_BIG`, `MIDDLE_POLE_THICK`, `UNDEFINED`).
- `recipes.jsonl.gz`: `{"i", "name", "type":"shaped", "w", "h", "in":[[[id,data]…]…], "out":hex}`,
  `{"i", "name", "type":"shapeless", "in":…, "out":hex}`, `{"i", "name", "type":"special", "class"}` in
  `RecipeDispatcher.REGISTRY` order (the order `matches` tries); every ingredient is the list of stacks
  it accepts (empty list = empty cell), data 32767 = any.

### 1.12.2 entities (`entities.jsonl.gz`)

Vanilla 1.12.2 pushes the local player on the client: `LivingEntity.tickMovement` ends with
`tickCramming()` (no client guard), whose `EntityPredicate.method_13025` lets exactly the main
player through on the client; `OtherClientPlayerEntity.tickMovement` and `BoatEntity.tick` push
the same way. Boats and live shulkers are solid for the player (`getBox`, added by
`World.doesBoxCollide`). Command: `MC=1.12.2 oracle/run.sh entities [--only NAME]` (the hand
cases) and `fuzz --entities true` (`EntityCases.fuzz`, cases `…_x_en`). The golden file has the 23
hand cases and 60 fuzz cases × 60 ticks (seed 1).

What is real: every entity arrives as a real server packet, built as wire bytes and decoded by the
packet's own `read`, then handled by the real `ClientPlayNetworkHandler` (`onMobSpawn`,
`onEntitySpawn` for boats / items / minecarts / armor stands, `onPlayerSpawn` after an
`onPlayerList` entry, `onEntityPosition`, `onEntityUpdate` for relative moves,
`onEntitiesDestroy`, `onPlayerList` game mode updates, `onTeam`); the client then ticks them in
`World.tickEntities` after the player. What is faked: `MinecraftClient.currentThread` is set to the
harness thread while a packet is handled (`NetworkThreadUtils.forceMainThread`); the player gets
entity id 1 (the join packet's id) in cases with entities. No entity metadata is sent: entities
keep their client defaults (adult, default slime size, a closed shulker without an attached
block; shulkers are spawned at block centres and never moved, a server moves them by their
attached block). Riding is not covered.

Format: header `setup.entities` lists the setup events, ticks carry them in `input.events`:
`{"type":"spawn","id","entity","pos","yaw"}` (`entity`: registry path, e.g. `zombie`,
`villager_golem`, `boat`, or `player` with UUID `706c6179-…` and name `p<id>`; other entities
have UUID `656e74-…`), `entity_move` (teleport: `pos`, `yaw`, `on_ground`), `entity_rel_move`
(`dx`, `dy`, `dz` in 1/4096, `on_ground`), `remove_entity`, `tab` (`id`, `add`, `game_mode`) and
`team` (`name`, `mode` 0 create / 1 remove / 2 update / 3 add / 4 remove members, `rule`,
`members`: scoreboard names, `oracle` for the player). Tick records add `entities`: the world's
entity list in tick order (the player as `{"id":1,"player":true}`), each with `type`, `pre` (box
before the tick), `post`, `pos` (after it) and `alive`; an entity removed by a packet before the
tick is listed with `removed` and no `post`. Cases: a zombie overlapping the player, crowds and
mobs of several sizes, walking into cows and an iron golem, armor stands / bats / parrots / items /
minecarts (no push, no collision), boats (collide, push, standing on a boat that drives away),
shulkers, mobs moved by teleports, by relative moves and by teleports under 1/32 block, a ladder,
the player as a spectator, sneaking, in water, mobs spawned and removed mid-case, other players
(creative, spectator, game mode changes), and the team collision rules (`never` on either side,
`pushOtherTeams`, `pushOwnTeam`, rule and member changes). Quirks:

- Interpolation: living entities and other players move to a teleport or relative move target
  over 3 ticks, boats over 10; a teleport within 1/32 block (1/64 vertically) of the client
  position keeps that position and ends the interpolation; shulkers ignore position packets.
- `Entity.pushAwayFrom` takes the root with `MathHelper.sqrt(double)`, which rounds to `float`.
- The rule names read inverted in `method_13025`: `pushOtherTeams` (HIDE_FOR_OTHER_TEAMS) lets only
  the same team push, `pushOwnTeam` (HIDE_FOR_OWN_TEAM) stops pushes within the team.
- A boat removed by a packet before the tick still collides with the player in that tick (it is
  still in its chunk's entity list until the world's entity loop reaches it).
- A boat's tick (`checkBlockCollision`) breaks the lily pads its box touches in the client's
  world (`LilyPadBlock.onEntityCollision`).
- More than 23 entities in one box would make `tickCramming` draw from the pusher's random (the
  cramming damage); the cases stay below that.

Big runs (git-ignored, replayed by the Rust large-fuzz test and by the ignored engine test
`entities_cache_match_the_oracle_1_12_2`):

```sh
for s in 51 52 53 54 55 56 57 58 59 60; do MC=1.12.2 oracle/run.sh fuzz --entities true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-entities/entities_s$s.jsonl.gz"; done
```

### 1.12.2 elytra (`elytra.jsonl.gz`)

`MC=1.12.2 oracle/run.sh elytra` (25 hand cases + 100 fuzz cases × 60 ticks of seed 1) and
`fuzz --elytra true` (`Elytra.fuzz`, cases `…_x_el`). In 1.12 the client only asks to glide
(`entity_action` `start_fall_flying` on a jump press while falling and not on the ground, with a
usable elytra; no water or levitation check); the server starts the glide by setting shared flag
7, so the hand cases send flag 7 the tick after the request, and the fuzz sets and clears it at
random (no server logic). Setup (`setup.ext`, an `Ent.Setup` subclass: entity id 1, tick records
list the world's entities): `glide`, `chest` / `chest_damage` (an equipment packet), `fall_flying`
(flag 7 at setup), `hand` (`fireworks` instead of the shield). Events: `shared_flags` (entity
data index 0, `set` / `clear` masks), `equip`, `firework` (the server's
`new FireworkRocketEntity(world, stack, player)` as a spawn-object packet, type 76, no motion,
plus its entity data with the shooter id; `remove_entity` ends it). Tick records add `ext:
{fall_flying, shared_flags}`. What is faked beyond the entity harness: nothing (the rocket's
server-side random motion and life are replaced by a zero motion and the case's destroy packet).
Quirks: rockets tick after the player (added later to the world's entity list) and also over
columns the client has not loaded (`isChunkLoaded(..., true)` is always true on the client); the
glide's climb term divides by the look's horizontal length without checking it (pitch -90); the
client player keeps ticking below y = -64 (the void damage that replaces the removal of living
entities is refused on the client).

```sh
for s in 71 72 73 74 75; do MC=1.12.2 oracle/run.sh fuzz --elytra true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-elytra/elytra_s$s.jsonl.gz"; done
```

### 1.12.2 boats (`boats.jsonl.gz`)

`MC=1.12.2 oracle/run.sh boats` (22 hand cases + 100 fuzz cases × 60 ticks of seed 1) and
`fuzz --boats true` (`Boats.fuzz`, cases `…_bo`). The player rides a boat it controls (entity 100,
a spawn-object packet at setup) and boards it in the first tick: `{"type":"ride","vehicle",
"passengers"}` is the set-passengers packet, decoded by its own `read` and applied as
`onSetPassengers` does it minus the overlay text (it needs the language storage); an empty list
is the server's dismount. `{"type":"vehicle_move","pos","yaw","pitch"}` is the server's
correction, applied as `onVehicleMove` does it; its answer (`vehicle_move`, sent to the
connection directly in vanilla) is captured with the tick's packets. The mouse turn of a
passenger is clamped by the boat (`onPassengerLookAround`) after the tick's rotation is set (one
render frame per tick). `setup.ext.ride` marks the kind; tick records add `vehicle` (the boat after
the tick: position, motion, rotation, box, flags, fall distance, location / last location, yaw
velocity, ticks under water, water level, land friction, fall velocity, paddle input, paddles,
lerp steps) and list the entities. Packets per tick: `steer_boat` (from the boat's tick), `look`,
`steer_vehicle`, `vehicle_move`. The 1.12 client never gets off by itself: sneak only reaches the
server in `steer_vehicle`. Cases: paddling on still water, turning while looking around (the
105-degree clamp), land, packed ice / ice, drops into water and onto land, walls, flowing water,
under a water roof, a slab and soul sand, slime, another boat, a zombie, a minecart (blocks), an
armor stand and a bat (do not), a zombie in a ladder (climbing: does not block), lava, server
corrections, a server dismount, jump / sprint / sneak while riding on water and on land, lily
pads (broken in the client's world by the boat's block contacts), cobwebs. Fuzz: pools, land
patches (stone, grass, ice, packed ice, soul sand, slime, sand, magma, lava, flowing water, lily
pads, cobwebs), walls, water roofs, random keys and looks, corrections, other entities (boats,
zombie, pig, minecart, armor stand, bat, item), server dismounts. After the fuzz cases
(`Boats.extra`): a boat falling into the void (removed below y = -64 under its rider) and one
dropped onto beds. What is faked beyond the entity harness: nothing (the two handlers above are the vanilla steps without their side effects on the
HUD and the connection). Cached run (`oracle/cache/1.12.2/fuzz-boats/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 81 82 83 84 85; do MC=1.12.2 oracle/run.sh fuzz --boats true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-boats/boats_s$s.jsonl.gz"; done
```

### 1.12.2 minecarts (`minecarts.jsonl.gz`)

`MC=1.12.2 oracle/run.sh minecarts` (7 hand cases + 100 fuzz cases × 60 ticks of seed 1) and
`fuzz --minecarts true` (`Boats.cartFuzz`, cases `…_mc`): the boat cases' setup and `ride` event
with a minecart (spawn-object type 10) the server moves by `entity_rel_move` (1/4096 deltas) and
`entity_move` (teleports, near and far) through the real handlers. Tick records add `vehicle` (the
cart: position, rotation, box, interpolation steps left). Packets while riding: `look`,
`steer_vehicle` (no `vehicle_move`); the 1.12 client never gets off by itself. Cases: idle with
looks and keys, rolled and stopped, sparse moves with teleports and a zero move, under a ceiling
against a wall, through water, down a step, the server's dismount. Fuzz: patches of water, stone,
slabs, glass, soul sand, cobwebs, lava, ladders and air, ceilings, moves every 1-4 ticks,
teleports, keys and looks, server dismounts. What is faked: nothing beyond the boat cases'. Cached
run (`oracle/cache/1.12.2/fuzz-minecarts/`, 1,000,000 ticks, 0 diffs):

```sh
for s in 91 92 93 94 95; do MC=1.12.2 oracle/run.sh fuzz --minecarts true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-minecarts/minecarts_s$s.jsonl.gz"; done
```

### 1.12.2 living mounts (`mounts.jsonl.gz`)

`MC=1.12.2 oracle/run.sh mounts` (25 hand cases + 80 fuzz cases × 80 ticks of seed 1) and
`fuzz --mounts true` (`Mounts.fuzz`, cases `…_mo`). The player rides a living mount (entity 100):
`{"type":"mount","id","entity","pos","yaw","flags","saddle","speed","jump"}` in `setup.entities` is
the spawn-mob packet with the mount's entity data (built from a template entity of that type, so
it carries what a server entity in that state sends: the horse status byte `flags`, the pig's
`saddle`) followed by the entity-properties packet (movement speed base, the horse family's
`horse.jumpStrength`); it boards in the first tick by the boat cases' `ride` event.
`{"type":"horse_flags","id","flags"}` and `{"type":"pig_boost","id","time"}` are entity-data
packets of the status byte and of the pig's boost time; `equip` (the elytra cases' event, slots
`mainhand` / `offhand`) gives the player its carrot on a stick; `vehicle_move`, `entity_move` and
`entity_rel_move` are the server's correction and moves of the mount. `setup.ext.mount` marks the
kind; tick records add `vehicle` (the mount after the tick: position, motion, rotation, body and
head yaw, box, flags, fall distance, water and cobweb contact, step height, speed field, air
acceleration, jump cool-down, its own input, the speed attribute, `steers` = `method_13003`,
`controlled` = `canBeControlledByRider`, the body-rotation state; the horse family's status byte,
jump strength, jump power, jumping, stand-sliding, rearing counter and amounts; the pig's saddle
and boost) and `rider` (the player's jump bar `field_6450` and its counter `field_6449`); a
`start_riding_jump` `entity_action` carries `jump_boost`. Packets while riding a mount the client
moves: `start_riding_jump` (on a release), `look`, `steer_vehicle`, `vehicle_move`; for a llama or
an unsteered pig no `vehicle_move`. Cases: walking, strafing, backing, turning on a saddled horse;
the jump bar held 1-40 ticks standing and running, re-taps in the cool-down, a strength 2.0 /
speed 0.3375 horse; one-block steps, slab on block, stairs, a fence; water, ice, soul sand, slime,
cobwebs, packed ice; a cliff, a low ceiling; donkey, mule, skeleton and zombie horse; no saddle,
the saddle removed and given back, the server's rearing bit, corrections, a dismount; a llama
moved by the server; a pig with a carrot on a stick (steps, walls), boosts, without the carrot
(moved by the server), the carrot arriving / moving to the off hand / leaving, a ladder, water.
Fuzz: patches of stone, slabs, stairs, water, ice, packed ice, soul sand, slime, cobwebs, fences,
holes, ladders, lava, snow, ceilings; a random mount kind, saddle, speed and jump strength (or a pig
with or without the carrot); random keys with held and tapped jumps, looks, corrections, status
and boost changes, hand changes, the server's moves of the mount (followed or ignored), boats,
zombies and items near it, server dismounts. What is faked beyond the boat cases': the mount's
ambient sound timer is held back for the case (the client plays a mob's ambient sound when its
unseeded entity random says so, and a horse's ambient sound makes it rear one time in ten, which
no replay can predict); the server's own entity-data echoes (the rearing bit after a riding jump)
are not sent. Cached run (`oracle/cache/1.12.2/fuzz-mounts/`, 1,500,000 ticks, 0 diffs, also
through the engine):

```sh
MC=1.12.2 oracle/run.sh fuzz --mounts true --seed 7 --count 15000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-mounts/fuzz-mounts-seed7-n15000.jsonl.gz"
```

### 1.12.2 quirks (observed in the vectors)

- No idle `flying` packets: a bare on-ground packet is sent only when `on_ground` changed
  (`idle_on_ground_only`); the position is forced every **20** ticks (the counter is incremented before
  the test; 1.8.9: 21).
- Player size: at the end of `PlayerEntity.tick` (after the move, before the packets) the size follows
  the sneak key: 0.6 × 1.65 sneaking, 0.6 × 1.8 standing, applied only if the new box is free
  (`sneak_low_ceiling`: sneaking fits under a 1.75 gap, releasing sneak there keeps the small box).
  The box is rebuilt from its min corner (`minX + width`, …), so the max corner gets new rounding.
- Sneak edge guard probes `stepHeight` (0.6) down instead of 1.0: a sneaking player walks down a 0.5
  drop (`sneak_edge_small_drop`).
- Velocity cut-off 0.003 (1.8.9: 0.005); the input acceleration (`method_2492`) converts the yaw with `yaw * 0.017453292F`.
- Above an unloaded column (`floor(x)`, `floor(z)`; 1.8.9 truncated) the client still ticks and gets
  `velocityY = -0.1` (`unloaded_negative_column`).
- Climbing also on an open trapdoor above a ladder with the same facing (`trapdoor_ladder_climb`).
- Beds bounce (`vy = -vy * 0.66F` unless sneaking, `bed_bounce`); levitation replaces gravity
  (`vy += (0.05 * (amp + 1) - vy) * 0.2`, `levitation`).
- Creative flight while sneaking divides the input by 0.3 again (`flying_sneak_horizontal`).
- Collision shapes: fences are a post plus one box per arm, panes/bars a post plus arms; ladders 3/16;
  farmland and grass paths 15/16; lily pads 1/16 inset, 0.09375 high; piston head arms 1.25 long.

Big fuzz runs (git-ignored `oracle/cache/1.12.2/`, replayed by the Rust large-fuzz test):

```sh
for s in 11 12 13 14 15; do MC=1.12.2 oracle/run.sh fuzz --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz/physics_s$s.jsonl.gz"; done
MC=1.12.2 oracle/run.sh fuzz --seed 21 --count 2000 --ticks 100 --use-item true --out "$PWD/oracle/cache/1.12.2/fuzz/physics_use_s21.jsonl.gz"
for s in 31 32 33 34 35; do MC=1.12.2 oracle/run.sh fuzz --edges true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-edges/edges_s$s.jsonl.gz"; done
for s in 41 42 43 44 45; do MC=1.12.2 oracle/run.sh fuzz --extras true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/1.12.2/fuzz-extras/extras_s$s.jsonl.gz"; done
```

The 1.12.2 fuzz palette is the 1.8.9 one plus frosted ice, grass paths, magma, bone blocks, concrete
(powder), glazed terracotta, purpur blocks / slabs / stairs / pillars, observers, shulker boxes, end rods,
chorus plants / flowers, beds, anvils, chests, doors, more fences / gates, hay, barriers, structure voids,
open trapdoors above ladders, and the levitation effect.

## 26.1 (fourth version, protocol 775)

Run everything with `MC=26.1`, e.g. `MC=26.1 oracle/run.sh`, `MC=26.1 oracle/run.sh verify`,
`MC=26.1 oracle/run.sh selftest`, `MC=26.1 oracle/run.sh fuzz --seed 7 --count 1000 --ticks 100`.
Output: `tests/golden/26.1/` — `scenarios.jsonl.gz` (91 cases: the 79 of 1.16.5 plus 12 for 26.1
mechanics), `fuzz_seed1.jsonl.gz` (100 × 60), `collision_shapes.jsonl.gz`, `collision_shapes_far.jsonl.gz`,
`voxel_shapes.jsonl.gz`, `entity_sizes.jsonl.gz`. Commands: `golden`, `scenarios`, `fuzz` (plain and
`--use-item true`), `replay`, `boxes`, `boxes-far`, `voxels`, `entity-sizes`, `list`, `selftest`, `compare`,
`clicks` (see "Window clicks (26.1)"). `fuzz` takes `--palette edges` and `--extras true` (see "26.1 fuzz" below); the
golden set adds `fuzz_edges_seed1.jsonl.gz` and `fuzz_extras_seed1.jsonl.gz` (100 × 60 each).

Setup: **26.1 ships unobfuscated** — its version json has no `client_mappings` download and the classes
carry their real names (`net.minecraft.client.player.LocalPlayer`, …). There is nothing to remap:
`versions/26.1.properties` has no `mappings.repo`, `prepareVanilla` only fetches the jar and libraries
(SHA-1 checked) and the harness compiles against `client-official.jar` in the git-ignored cache. So the
harness is written against the jar's own names (it only calls vanilla; nothing from the jar is copied
into the repository). There is no name coverage report (`coverage` refuses). The jar is Java 25 class
files: `java.version=25` makes Gradle compile and run this harness with a Java 25 toolchain (detected,
or downloaded through the foojay resolver plugin in `settings.gradle`); Gradle itself and the other
versions keep the JDK Gradle runs on (17 or 21; Gradle 8.5 cannot run on 25).

### How a 26.1 run works

Real vanilla code:
- **Configuration phase.** The vanilla data pack inside the jar is loaded with the server's own loaders
  in `WorldLoader.load` order (static-registry tags, worldgen registries, dimension registries; the
  reloadable server resources — recipes, loot, advancements, functions — are not part of the
  configuration phase and are not loaded). The server's registry sync (`RegistrySynchronization.
  packRegistries`, no packs known to the client, so every element is sent in full) and tag sync
  (`TagNetworkSerialization`) are encoded into real `ClientboundRegistryDataPacket` /
  `ClientboundUpdateTagsPacket` bytes, decoded, and handed to the real `RegistryDataCollector`, which
  builds the client's registry access as `handleConfigurationFinished` does for a remote connection
  (this also binds the block / fluid / item / entity tags the movement code reads: climbable, water,
  lava, soul speed blocks, …). Dimension type, biomes, enchantments, damage types come from there.
- A real `ClientPacketListener` per run (constructed from a `CommonListenerCookie`), the movement part of
  its `handleLogin` (game mode object, `ClientLevel` with the overworld dimension type, `LocalPlayer`
  from `MultiPlayerGameMode.createPlayer`, `resetPos`, `addEntity`, `KeyboardInput`, `adjustPlayer`,
  camera entity, `setLocalMode`), and real inbound packets, each encoded with its `STREAM_CODEC` and
  decoded again before its real handler runs: player info (tab list entry: game mode, so spectator
  works), chunk cache centre, abilities, update attributes, health / food, mob effects, equipment,
  player position (`handleMovePlayer`, which sends the real `teleport_confirm` + `position_look`), entity
  motion.
- **Chunks** are built like a server holds them (`LevelChunk` sections, primed heightmaps), serialised as
  `ClientboundLevelChunkPacketData` and decoded by `ClientChunkCache.replaceWithPacketData`.
- Real `Options` (constructed on an empty directory: vanilla defaults — auto-jump off, sprint window 7,
  hold-to-sneak / sprint) and real `KeyMapping` / `ToggleKeyMapping`s. A key press is `setDown` plus a
  queued click, as the keyboard handler does.
- Each tick runs the movement part of `Minecraft.tick` in its order: inbound packets (events), keys,
  yaw / pitch (mouse look happens between ticks), `tickRateManager().tick()`, `MultiPlayerGameMode.tick`
  (held-item sync), the use-key part of `handleKeybinds` (release while using; queued clicks and the
  held key with the 4-tick right-click delay start `MultiPlayerGameMode.useItem` with the crosshair on
  nothing), `ClientLevel.tickEntities()` (the whole `LocalPlayer.tick`: input, sprint / fly toggles,
  pose, travel, collisions, block effects, movement packets, the player-input packet), then the
  `ServerboundClientTickEndPacket` that `Minecraft.tick` sends.

Faked, and why it does not change movement:
- `Minecraft` is allocated without its constructor (no window, GL, sound device). Set: the instance,
  game thread + packet processor (packet handlers check the thread), options, tutorial (real, never
  started), user properties / profile futures and offline services (read by the chat abilities of a new
  player and by the player info handler), a game renderer holding only a real `Camera` (camera entity,
  sound / particle distance), a `Gui` holding an allocated debug overlay (the packet listener's
  constructor asks it for a ping logger), and the stand-ins below. The tick paths that run only read
  these fields.
- Stand-ins (allocated subclasses whose reachable hooks are no-ops): sound manager, particle engine,
  level renderer, block entity render dispatcher, player social manager. None of them returns anything
  the movement code reads (the particle engine returns no particle; particles and sounds draw from the
  level / entity randoms, which are seeded with 0 instead of the time so every run is identical).
- The `Connection` is the real class with no channel; `send` captures every packet in order.
- The rest of `handleLogin` (level loading screen, debug renderer, chat session, telemetry, toasts) is
  not run. The level counts as loaded right after setup: the harness calls the listener's own
  `notifyPlayerLoaded` (sends `player_loaded`), so the player ticks from tick 1 — a real client keeps
  the player frozen until `LevelLoadTracker` reports the level ready.
- Light is not sent (no light packet): no movement code reads light.

Weakest points (where it could differ from a real session): (1) the login is a hand-picked subset of
`handleLogin` — a future change that puts movement state into one of the skipped calls would be missed;
(2) attributes, depth strider and soul speed reach a 26.1 client only as server-sent attribute
modifiers; the harness sends what a server would send at setup (soul speed's *location-dependent*
modifiers are server-side and only appear when a scenario lists them in `attribute_modifiers`); (3) the
server always sends the full registry contents (no known packs) — a real vanilla server with a vanilla
client sends references to the client's own copy of the same data pack, which gives the same values;
(4) `Minecraft.tick` steps that are skipped (gui, screen, `ClientLevel.tick` time / weather, particles,
`gameRenderer.tick`) were read and found not to touch the player's movement state.

### 26.1 format differences

- Header: `fills` are `[x0, y0, z0, x1, y1, z1, state]` with the **26.1** global block state id;
  `states` names every state id a fill uses (also fills that later fills overwrite). `setup` adds
  `attribute_bases` (`{attribute id: base}`, e.g. `minecraft:step_height`, `minecraft:gravity`,
  `minecraft:scale`) and `attribute_modifiers` (`[[attribute id, modifier id, amount, operation], …]`),
  sent in the setup attributes packet. `effects` are `[[26.1 registry id, amplifier, name], …]`
  (registry ids are 0-based: jump boost 7, blindness 14, levitation 24, slow falling 27, dolphin's grace
  29). `soul_speed` / `depth_strider`: diamond boots with that enchantment; the enchantment's
  `minecraft:attributes` effects (depth strider: `water_movement_efficiency`) are sent as the server
  sends them. Velocity events keep the 1/8000 units; 26.1 sends the vector as an `LpVec3` (lossy).
  Speed attribute events: modifier UUIDs become `oracle:<uuid>` identifiers (the sprint UUID is
  `minecraft:sprinting`).
- `state` fields: as 1.16.5 where the concept exists (`pos`, `bb`, `vel`, `yaw`, `pitch`, `on_ground`,
  `horizontal_collision`, `vertical_collision`, `velocity_modified` (`hurtMarked`), `movement_multiplier`
  (`stuckSpeedMultiplier`, **zero** when unset), `pose`, `width`, `height`, `eye_height`,
  `touching_water` (`isInWater`), `submerged_in_water` (`isUnderWater`), `submerged_fluid`,
  `water_height`, `lava_height`, `in_lava`, `first_update` (`firstTick`), `climbing` (`onClimbable`),
  `swimming`, `sprinting`, `sneaking` (shift key), `in_sneaking_pose` (`LocalPlayer.crouching`),
  `fall_flying`, `using_item`, `no_clip`, `step_height` (`maxUpStep`), abilities, `jump_cooldown`
  (`noJumpDelay`), `jumping`, `forward_speed` (`zza`), `sideways_speed` (`xxa`), `upward_speed` (`yya`),
  `flying_speed` (`Player.getFlyingSpeed()`, computed live in 26.1), `movement_speed` (`getSpeed()`),
  `movement_speed_attr`, `last_block_pos`, `fly_toggle_timer` (`jumpTriggerTime`), `sprint_toggle_timer`
  (`sprintTriggerTime`), `auto_jump_enabled`, `ticks_to_next_autojump` (`autoJumpTime`), `food_level`,
  `age` (`tickCount`)), with these changes: `fall_distance` is **f64** (26.1 keeps it in a double), no
  `ticks_since_sprinting_changed`; new: `minor_horizontal_collision`, `vertical_collision_below`,
  `supporting_block` (`mainSupportingBlockPos`, `[x, y, z]` or null), `on_ground_no_blocks`,
  `in_powder_snow`, `was_in_powder_snow`, `visually_crawling`, `attributes` (values of movement_speed,
  step_height, gravity, jump_strength, sneaking_speed, movement_efficiency, water_movement_efficiency,
  scale, safe_fall_distance). `input` is `{"move_vector": [x (left), y (forward)] f32, "keys": {forward,
  backward, left, right, jump, shift, sprint}}` (26.1's `ClientInput`); `sent` has `pos` (`xLast`,
  `yLast`, `zLast`), `yaw`, `pitch`, `on_ground`, `horizontal_collision`, `sprinting` (`wasSprinting`),
  `ticks_since_pos` (`positionReminder`) and `input` (`lastSentInput`).
- `packets` use minecraft-data 1.21.x names: `flying` / `position` / `look` / `position_look` (now with
  `horizontal_collision`), `entity_action` (`ServerboundPlayerCommandPacket`: the sprint actions;
  sneaking is no longer an entity action), `player_input` (the seven key flags, sent when they change),
  `tick_end` (every tick), `player_loaded`, `abilities` (`flying`), `teleport_confirm`, `use_item`
  (`hand`, `sequence`, `yaw`, `pitch`), `block_dig` (`status`, `sequence`), `held_item_slot`,
  `arm_animation`.
- `collision_shapes.jsonl.gz`: as 1.16.5; block lines have `offset` (the block has an offset function)
  instead of `offset_type`; contexts add `above_falling` / `inside_falling` (fall distance 3) and
  `above_leather_boots` / `above_leather_boots_descending` — powder snow reads both from the entity.
  Context-dependent states: scaffolding (32) and powder snow.
- `voxel_shapes.jsonl.gz`: as 1.16.5 (same `simple` / `array` / `sliced` class names for
  `CubeVoxelShape` / `ArrayVoxelShape` / `SliceShape`); 26.1 has no block materials, so the `material*`
  fields are replaced by `blocks_motion`, `liquid`, `solid`, `replaceable`, `has_offset`; context lines
  add `fall_distance`, `leather_boots`.
- `entity_sizes.jsonl.gz`: as 1.16.5; `entity_type` lines add `eye_height`; instances are created with
  `EntityType.create(level, EntitySpawnReason.LOAD)` (what the add-entity handler does). Every
  `entity_size` line carries `poses`: per `Pose` the instance's width, height, eye height and
  `fixed` after `setPose(pose)` (the cached dimensions the client refreshes on a pose update; some
  types look at their own pose, e.g. the digging warden), and (last key, since 2026-12-08)
  `attachments`: per `Pose` the riding attachment points of `getDimensions(pose).attachments()` at
  yRot 0 as `[decimal, hex]` doubles, `{"passenger": [[x, y, z], ...], "vehicle": [x, y, z]}` (the
  `PASSENGER` list `positionRider` reads by passenger index, and `VEHICLE[0]`). The `default` line adds `living`
  (`instanceof LivingEntity`), `interpolation` (steps of the instance's `InterpolationHandler`,
  `-1` = none: position packets snap the entity; `0` = displays), `pickable` (`isPickable()` of the
  fresh instance), and for mobs `mob`, `max_head_y_rot` and `body_control` (the simple class name of
  its `BodyRotationControl`). Variant lines add `meta`: the synched data entries
  that differ from the default instance, `[index, serializer id, value]` (the baby flag, slime size,
  armor stand client flags: the metadata that selects the variant).
- `entity_data_names.jsonl.gz`: one `serializer` line per `EntityDataSerializers` constant (`id`, `name`),
  then one `entity_data` line per entity type (`id`, `name`): `fields` lists the `EntityDataAccessor`
  constants along the class chain of the client instance by index, `[index, serializer id, class,
  constant]`. `ghast-codegen-data` turns it into ghast-entity's table of field names.

### 26.1 fuzz

- plain (`Fuzz.one`): the 1.16.5 generator (same palette and random stream; `grass_path` is
  `dirt_path` and `chain` is `iron_chain` in 26.1) with 26.1 effect ids. Same-named block states of
  both versions have identical collision geometry (only the box decomposition of 938 states —
  stairs, beds, anvils, … — differs) and identical slipperiness / speed / jump factors.
- `--palette edges` (`Fuzz.edge`, cases `edge_s<seed>_<i>`): the 1.16.5 strips of partial-height
  blocks with the palette extended by 26.x blocks (powder snow, mud, pointed dripstone, big
  dripleaf, sculk sensors / shrieker, decorated pot, copper grate / chain / lantern / trapdoor,
  moss carpets, mangrove roots, amethyst, candles, lightning rod, heavy core, vault, trial spawner,
  azalea, dried ghast, shelves, creaking heart, cave vines, sniffer egg, copper golem statue, …);
  sometimes leather boots, a step height (0 – 2), a scale (0.25 – 2), a jump strength, auto-jump,
  soul speed, jump boost, a low ceiling (stone, slabs, scaffolding, powder snow).
- `--extras true` (`Fuzz.withExtras`, the plain case plus a separate stream, cases `…_x`): speed
  modifiers of every operation and another speed base; bases and modifiers of all three operations
  for step height, gravity, jump strength, sneaking speed, movement / water movement efficiency,
  scale (0.0625 – 16) and safe fall distance; depth strider / soul speed up to V; leather boots; with
  `--use-item true` an item with its own `use_effects` (can sprint, speed multiplier 0 – 1); the
  sprint window option (0 – 10); food 5 – 7; fly speeds; the client-read effects (jump boost,
  blindness, levitation, slow falling, dolphin's grace, weaving); spectator or adventure mode; 26.x
  partial blocks and powder snow around the spawn; a bubble-column pool; the case moved next to
  the world border; and inbound packets during the case: movement-speed attributes (sometimes
  echoing the sprint modifier), other attribute packets (also scale: the box is rebuilt at the end
  of that tick), effect changes, abilities, motion packets up to 3 blocks per tick (the
  fall-distance raycast of `Entity.move`), teleports with all nine relative flags (position,
  rotation, delta, rotate-delta).
- Header additions (only when set): `leather_boots`, `use_effects` `{can_sprint, speed_multiplier}`,
  `sprint_window`; event `{"type":"attribute", "attribute", "base", "modifiers": [[id, amount, op],
  …]}` (an attributes packet entry for any attribute).
- `replay` maps fill state ids through the header's `states` names, so a file written by 26.1 replays
  on a jar that numbers states differently (used for the family check, below).

Big runs (git-ignored `oracle/cache/26.1/`, replayed by the Rust large-fuzz test):

```sh
for s in 11 12 13 14 15 16 17 18; do MC=26.1 oracle/run.sh fuzz --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/26.1/fuzz/physics_s$s.jsonl.gz"; done
MC=26.1 oracle/run.sh fuzz --seed 22 --count 2000 --ticks 100 --use-item true --out "$PWD/oracle/cache/26.1/fuzz/physics_use_s22.jsonl.gz"
for s in 31 32 33 34 35; do MC=26.1 oracle/run.sh fuzz --palette edges --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/26.1/fuzz-edges/edges_s$s.jsonl.gz"; done
for s in 41 42 43 44 45; do MC=26.1 oracle/run.sh fuzz --extras true --seed $s --count 2000 --ticks 100 --out "$PWD/oracle/cache/26.1/fuzz-extras/extras_s$s.jsonl.gz"; done
MC=26.1 oracle/run.sh fuzz --extras true --use-item true --seed 46 --count 2000 --ticks 100 --out "$PWD/oracle/cache/26.1/fuzz-extras/extras_use_s46.jsonl.gz"
```

(`physics_s11` of the first 26.1 run holds 1600 cases, `physics_use_s21` 400.)

### 26.1 joins through the level-load gate (`joins.jsonl.gz`)

Scenarios with `setup.delayed_load: true` start like a real join: the harness does not call
`notifyPlayerLoaded`; `handleLogin`'s `LevelLoadTracker.startClientLoad` runs (the multiplayer
tracker of `ConnectScreen`, no close delay) and every step runs the level-load part of
`ClientPacketListener.tick` where `MultiPlayerGameMode.tick` calls it (after the tick's packets,
before the entities tick). Events drive it: `level_chunks_load_start` (the server's game event 13,
through the real `handleGameEvent`), `section_compiled` (what the stub level renderer's
`isSectionCompiledAndVisible` returns from then on: the real renderer compiles the player's section
some frames after its chunk arrived, which a scenario places at a tick), `load_timeout` (the 30 s
wall-clock deadline of the tracker's client state set to 0). While the level is not loaded the
harness does not turn the player (the loading screen holds the mouse; it closes during the gate
tick). Tick lines add `client_loaded` (`hasClientLoaded()`), and the first record keeps what the
client sent during setup (teleport confirm + position/look). Cases: feet on the ground, 1, 1.5 and
5 blocks above it, in water; section compiled 0, 1, 5, 20 ticks after the load start; compiled
before the load start; the timeout; a second position packet while loading; no load start; dead at
join (`setup.health` 0, the set-health packet's value: the tracker lets a dead player in without
the section).

### 26.1 teleports with delta movement (`teleports.jsonl.gz`)

26.1's position packet (`PositionMoveRotation`) carries a delta movement next to the position and
rotation, and nine relative bits (x, y, z, yaw, pitch, delta x / y / z, rotate delta). Teleport
events record it as `delta: [x, y, z]` (omitted when zero, so older files are unchanged).
`teleports.jsonl.gz` (`teleports`, in `golden`) holds 13 hand-written cases (delta under the bit
sets 0, 0x20, 0x40, 0x80, 0xE0, 0x100, 0x1E0, 0x118, 0x1FF, 0x07; entity motion before / after the
position packet in the same tick; rotate delta while falling) and 100 cases of
`Fuzz.withTeleports` (`fuzz --teleports true`): the plain case plus 1–5 position packets with
random bits (biased towards the delta bits) and deltas up to ±20, and entity-motion packets in the
same tick (either order) or the neighbouring ticks. Replayed by `golden_26_1.rs`
(`teleports_26_1`); cached `fuzz-teleports` seeds 51 and 52 (204k ticks) also at 0 diffs.

Fresh fluid shapes per case (both modern versions): `FlowingFluid.getShape` caches one shape per
fluid state for the whole JVM, with the height of the first block it was built for (a water
source, amount 8, first clipped with water above keeps a full-block shape for every later
source). The fall-distance raycast of `Entity.move` clips with `Fluid.WATER`, so in a long run a
case could reset its fall distance on the top ninth of a source cell because of an earlier case.
`Harness.Run` empties the caches at the start of every case; within a case they work as in
vanilla. (Found from three 26.2 `teleports_s52` cases: a fresh-JVM replay and a debugger
watchpoint on `Entity.fallDistance` showed no reset, regenerating the seed in one JVM did.)

### net_crypto.jsonl.gz (26.1)

`MC=26.1 oracle/run.sh net-crypto` (`NetCryptoDump`): login encryption as
`ClientHandshakePacketListenerImpl.handleHello` does it, with the real `Crypt` and packet codecs.
One line per case (`type: "case"`): `server_id`, `should_authenticate`, the server's RSA key
(`server_public_der`, `server_private_pkcs8`, base64; 1024 bits like the vanilla server, every
sixth case 2048), `shared_secret` and `challenge` (hex), `server_hash`
(`new BigInteger(Crypt.digestData(…)).toString(16)`), `hello_body` (`ClientboundHelloPacket`
bytes), `key_body` (a `ServerboundKeyPacket` through its codec, encrypted with the same RSA PKCS#1
v1.5 cipher as `Crypt.encryptUsingKey` but with seeded padding; the dump also checks that the real
constructor's packet decrypts to the secret and the challenge; the reader decrypts with the private
key), and `encrypt` / `decrypt`: `[input hex, output hex]` chunks through one `Crypt.getCipher`
stream per direction (AES/CFB8). Deterministic (seeded `SHA1PRNG`s, `Rng` for the rest).
Read by `crates/ghast-client/src/version/modern_chat_golden.rs`.

### net_crypto.jsonl.gz (26.4)

26.4 replaced the RSA login with an X25519 key exchange (`src/mc_26_4/…/NetCryptoDump.java`, the real
`SessionKeyExchange`, `SessionKeys`, `StreamCryptoUtils` and key packet codecs on both sides, checked to
agree). The server (side A; a vanilla server names itself `"server"`) sends `ClientboundKeyPacket` (salt,
server name, X.509 X25519 key, should-authenticate); the client (side B, named by the player's name)
derives the keys from the shared secret with HKDF-SHA256 (salt = the packet's salt, then a fixed 24-byte
salt; info `a_to_b;…`, `b_to_a;…` (16-byte AES keys), `authenticate;…`, `verify;…` (32-byte HMAC keys)),
answers with `ServerboundKeyPacket` (its X.509 key and the integrity digest), and both seed the IVs from
that digest. One line per case (`type: "case"`, 12 cases): `protocol` (778), `salt`, `server_name`,
`client_name`, `should_authenticate`, both key pairs (`server_public_x509`, `server_private_pkcs8`,
`client_public_x509`, `client_private_pkcs8`, base64), `x25519_shared`, the four derived keys
(`key_a_to_b`, `key_b_to_a`, `key_authenticate`, `key_verify`, hex), `integrity_digest`
(`computeIntegrityDigest`), `session_digest` (`computeKeysAuthenticationDigest`, the server id the client
passes to the session server), `iv_server_to_client` / `iv_client_to_server` (`IVGenerator`: a
`java.util.Random` seeded with `Arrays.hashCode(integrity_digest)`, 16 bytes each in that order),
`clientbound_key_body` / `serverbound_key_body` (packet bodies, hex), and `encrypt` (the client's outbound
stream: `key_b_to_a`, client-to-server IV) / `decrypt` (inbound: `key_a_to_b`, server-to-client IV) as
`[input hex, output hex]` chunks through one AES/CFB8 cipher each. Deterministic (seeded `SHA1PRNG` key
pairs, `Rng` for the rest).

### chat_signing.jsonl.gz (26.1)

`MC=26.1 oracle/run.sh chat-signing` (`ChatSigningDump`): signed chat with the real client
classes, mirroring `ClientPacketListener.setKeyPair` / `sendChat` / `sendCommand` /
`markMessageAsProcessed`; only `Instant.now()` and the salt are chosen by the dump. Lines:

- `type: "session"`: `profile_id`, `session_id`, the profile key pair (`private_pkcs8`,
  `public_spki`, base64; 2048 bits), `expires_at_ms`, `key_signature` (signed by a dump-made
  "services" key, `services_public_spki`), `session_update_body` (`ServerboundChatSessionUpdatePacket`).
- `type: "commands"`: `body`, the `ClientboundCommandsPacket` an operator gets from
  `Commands(DEDICATED)` (`fillUsableCommands` at level 4); the client dispatcher is built from it
  by `handleCommands`' node builder.
- `type: "chain"` (14): `index`, `signed` (the session's encoder or `Encoder.UNSIGNED`),
  `op_level` (entity event `24 + level` before the chain: selectors need 2), and `events`, each one
  of: `recv` (a 256-byte signature, base64) + `shown` → `addPending`, with `ack_body` when the
  `ServerboundChatAckPacket` follows (offset > 64); `chat` + `timestamp_ms` + `salt` + `body`
  (`ServerboundChatPacket` after `generateAndApplyUpdate` and the encoder); `command` +
  `signable` (`[name, value]` of `SignableCommand.of(dispatcher.parse(…))`) + `packet`
  (`chat_command` or `chat_command_signed`) + `body` (+ `timestamp_ms`, `salt` when signed).

Deterministic. Read by `crates/ghast-client/src/version/modern_chat_golden.rs` (every body
byte-identical).

### 26.1 movement mechanics beyond the plain player (`Ext`, `ExtCases`)

One golden file per mechanic, `tests/golden/26.1/<mechanic>.jsonl.gz` (hand-written cases + 100
golden fuzz cases, part of `golden` / `verify` / `selftest`); `MC=26.1 oracle/run.sh <mechanic>`
writes it, `ext-fuzz --mechanic <m> --seed S --count N --ticks T --out F` writes cached fuzz
(`oracle/cache/26.1/fuzz-<m>/`, replayed by the Rust large-fuzz test). A case uses this only when
it has a version setup (`setup.ext` in the header), so older files keep their bytes. Server packets
of these cases (all through the real `ClientPacketListener`):

- `{"type":"shared_flags","set","clear"}`: `set_entity_data` of the player's shared flags byte
  (the client's current byte with `clear` cleared and `set` set; bit 3 sprinting, 4 swimming, 7
  fall flying).
- `{"type":"equipment","slot","item","damage"?}`: `set_equipment` for the player.
- `{"type":"firework","id"}`: the server's rocket for a gliding player — a `FireworkRocketEntity`
  built with the server constructor (at the player, attached to it, owned by it), sent as
  `add_entity` (owner id as its data) + its non-default entity data. `{"type":"remove_entity","id"}`:
  `remove_entities`.
- `{"type":"entity_event","id","event"}`: `entity_event` for that entity (cache mechanic
  `boats-bubble`: 71 / 72 for the player's boat).

`setup.ext`: `chest` (`elytra`) and `chest_damage`, `hand` (the use-key item instead of the shield,
e.g. `firework_rocket`: never "in use"), `fall_flying` (flag 7 in the setup entity data),
`left_handed` (the player's main-hand entity data).

**`elytra`** (23 cases + 100 fuzz): start (jump in the air: `entity_action` `start_fall_flying`),
not on the ground / in water / with levitation / creative flight / a broken elytra (damage 431),
glide physics at every pitch, landing (the client keeps gliding until the server clears flag 7),
a ladder stops it client-side, vines (`#can_glide_through`) do not, walls, ceilings, slow
falling, rockets (one to three, used with the use key, attached to a player who does not glide,
crossing into an unloaded chunk with either arm), server sprint / swim / glide bits, joining
while gliding, the elytra taken off. Fuzz (`ExtCases.elytraFuzz`, cases `…_x_el`): the
`withExtras` case with an elytra (sometimes broken or missing), raised spawns, glide at the start,
jump presses, pitch changes, flag events, rockets and chest swaps. Quirks seen in the vectors:

- A rocket is an entity: it ticks only in a loaded chunk (a rocket spawned where the client has
  no chunk never boosts) and is discarded more than 64 blocks below the world.
- `Math.cos` (glide lift) is HotSpot x86-64's intrinsic, not the correctly rounded cosine:
  `jdk-cos --out F` writes it for every float in `[0, pi/2]` for the Rust table (see
  `crates/ghast-physics/src/modern/jdk_math.rs`). Likewise `jdk-drop-trig --out F` writes
  `Math.cos` and `Math.sin` of every item drop angle `k / 2^24 * (float) (2 pi)` (16 bytes per
  `k`, 268 MB) for `crates/ghast-physics/src/jdk_trig.rs` (every version's drop spread).
- An attached rocket's ray that hits a big dripleaf tilts it on the client (`onProjectileHit`
  runs client-side); the elytra fuzz removes big dripleaf from its terrain because the physics
  does not model that block change.

**`riptide`** (12 cases + 100 fuzz, then 9 cases + 10 fuzz with other entities; 26.x): a trident with riptide I-III in the hand (`setup.ext.hand`
`trident`, `riptide`), the use key held 6-12 ticks and released (`block_dig`
`release_use_item`): in water, too short, on dry land (the use itself fails), in the rain on open
ground (`setup.ext.raining`: the server's start-raining and rain-level game events) and under a
roof, into a wall, straight up and back into the pool, the spin pose under a ceiling, riptide
then gliding, and in the rain on a minecart (`setup.ext.entities`, event `ride`: the use starts,
the release launches nothing — `TridentItem.releaseUsing` refuses a passenger). Event `{"type":"living_flags","set","clear"}`: `set_entity_data` of the player's
living entity flags (index 8) — the client's byte with the item use bits (1, 2) as the server
sees them (a server that cleared bit 1 would stop the client's use), then the masks (4: spin
attack). Fuzz (`ExtCases.riptideFuzz`, cases `…_x_rt`): the `withExtras` case, often a pool at
the spawn and rain, use spans of 3-25 ticks, pitch changes, spin flag events, sometimes an elytra.
Appended after the fuzz cases (`ExtCases.riptideTouch`): the spin running into a zombie, an armor
stand and a cow, through a minecart, a boat with a zombie behind it, a zombie beside the path,
and a launch at an angle into a wall that slides into a zombie, with and without a minecart
where it meets the wall (`checkAutoSpinAttack`: any entity in the swept box keeps the wall from
ending the counter, so only the minecart case hits the zombie); then 10 fuzz cases
(`ExtCases.riptideTouchFuzz`, cases `…_x_rte`): the riptide fuzz with 1-8 entities of a mixed pool
within about six blocks, some moved by teleports.
Quirk: the launch reads the rotation the tick's mouse turning set (key handling runs after it).

**`entities`** (19 cases + 100 fuzz): other entities through real `add_entity` (event / setup
`{"type":"spawn","id","entity","pos","yaw"}`, spawned after the player so they tick after it,
UUID `UUID(0x656e74, id)`), `teleport_entity` (`{"type":"entity_move","id","pos","yaw","on_ground"}`;
the client interpolates), `remove_entities` and `set_player_team` (`{"type":"team","name","mode",
"rule"?,"members","body"}`: mode 0 create, 1 remove, 2 update the rule, 3 / 4 add / remove one
member; members are scoreboard names, the player's `oracle` or a mob's UUID string; `body` is the
packet body as the version's server codec writes it, hex). The `team_*` cases put the player in a
1 x 1 cell with mobs overlapping it and change the teams of both sides through `never`,
`pushOwnTeam`, `pushOtherTeams` and `always` (`EntitySelector.pushableBy`; a boat among the
pushers, a `never` player still colliding with a boat). Cases: a zombie overlapping the player, a crowd of four mobs, walking into
cows and an iron golem, armor stands / bats / parrots (they do not push players), boats and rafts
(collide like blocks, push from their own tick), shulkers to stand and jump on, minecarts, a
zombie walking through the player, a ladder (not pushable), a spectator, a boat moving away under
the player, mobs spawned and removed mid-case, a scale-16 player at an entity-section edge among
mobs and boats (`push_large_scale_section_reach`). Fuzz (`ExtCases.entitiesFuzz`, cases `…_x_en`):
the `withExtras` case with 1-6 entities of a mixed pool within two blocks, moved, spawned and
removed during the case. Cache-only mechanic `entities-large` (`ext-fuzz --mechanic
entities-large`, `ExtCases.entitiesLargeFuzz`, cases `…_x_enl`, no golden file): the same with the
player's scale base 2-16 (30 % exactly 16, the attribute's maximum) and 1-8 entities spread over
its box. Tick records of these cases add `entities`: every ticking entity in the
client's tick order (the player as `{"id":1,"player":true}`), each with `type`, `pre` (box before
the player's tick), `post` (box after the entity tick), `pos`, `alive` and `query_order` (its
place in the level's own `getEntities` order around the player). Quirks:

- On the client only the local player is pushable; the other entities' ticks push it (mobs from
  `pushEntities` over their box, boats over their box grown by 0.2 / shrunk by 0.01 when the
  player's feet are not above the boat's bottom).
- A boat finds the player with `Level.getEntities`, which visits only the entity sections of the
  query box grown by 2 blocks horizontally and 4 downwards (`EntitySectionStorage
  .forEachAccessibleNonEmptySection`): a scaled-up player overlapping a boat far from the section
  of its position is not pushed by it. Mobs use `ClientLevel.getPushableEntities`, which tests the
  local player's box directly, so they push it wherever the boxes overlap.
- Entity collision shapes come in the level's `getEntities` order (by section, then the order
  entities entered it), and that order is observable: `Shapes.collide` returns 0 once the
  remaining distance is below `1e-7`, so a shape that leaves a sub-`1e-7` gap decides only when it
  is the last one.
- The collision list found for the movement is reused for the step-up query, and auto-jump's
  obstacle search sees entity boxes before blocks.

**`nether`** (4 cases + 100 fuzz): the level built with the `the_nether` dimension type
(`setup.ext.dimension`; `Level.NETHER`): its `fast_lava` environment attribute (lava pushes with
0.007 instead of 0.0023), build height 0-255. Cases: still and flowing lava, a fall into lava,
the bottom and the top of the world. Fuzz (`ExtCases.netherFuzz`, cases `…_x_ne`): the
`withExtras` case in the nether with still and flowing lava pools around the spawn.

**`border`** (4 cases + 100 fuzz): real `set_border_center`, `set_border_size` and
`set_border_lerp_size` packets (events `border_center {x, z}`, `border_size {size}`,
`border_lerp {from, to, ticks}`, built from a server `WorldBorder`); cases with `setup.ext.border`
also run `ClientLevel.tick`'s border step after the entities. Cases: shrinking and growing around
the player, static changes, a player outside a growing border. Fuzz (`ExtCases.borderFuzz`, cases
`…_x_wb`): the `withExtras` case with a small border near the spawn, lerps of 0-120 ticks, size and
centre changes. Quirks:

- A moving border's collision uses its size before the last tick's step (`getMinX(0.0F)` lerps
  from the previous size).
- 26.1 clamps each bound to ±29,999,984 on both sides; a border whose block-rounded inside is
  thinner than `1e-7` (both bounds clamped together) collides as `Shapes.INFINITY`: an entity inside
  it is never stopped, but every "does the box fit" test fails.

**`boats`** (11 cases + 100 fuzz): a boat spawned by `add_entity` and boarded through the real
`set_passengers` packet (event `ride {vehicle, passengers}`; an empty list takes the player off);
server corrections are real `move_vehicle` packets (event `vehicle_move {pos, yaw, pitch}`). Mouse
turning of a passenger goes through `onPassengerTurned` (the harness sets the rotation, then the
vehicle clamps it, as `Entity.turn` does). Tick records add `vehicle`: the boat's position, motion,
rotation, box, flags, status / old status, turn speed, out-of-control counter, water level, land
friction, last vertical motion, paddle input and paddles. Packets add `vehicle_move` and
`steer_boat`. Cases: paddling on still water, a raft turning while the player looks around, a chest
boat on land, packed and blue ice, a drop into water, walls, flowing water, a boat held under water,
slabs and soul sand, another boat in the way, server corrections, sneaking and a dismount. Fuzz
(`ExtCases.boatsFuzz`, cases `…_bo`): pools, land patches (ice, soul sand, slime, honey, magma, sand,
lily pads), walls and water roofs around a boat of a random kind; random paddling keys, looks,
corrections, other boats and dismounts. Cache-only mechanics (`ext-fuzz --mechanic …`, no golden
file): `boats-bubble` (`ExtCases.boatsBubbleFuzz`, cases `…_bob`) adds a pool with 1-3 bubble
columns (soul sand up, magma down) under the boat and, where `Compat.boatBubbleEvents()` (26.3:
the client applies `handleBubbleColumnEffect` itself), the server's entity events 71 / 72 for the
boat at random ticks; `elytra-lava` (`ExtCases.elytraLavaFuzz`, cases `…_x_ell`) is the elytra
fuzz with an elytra on and a lava pool around and under the spawn (glide starts attempted in
lava: 26.3's `tryToStartFallFlying` tests `isInLiquid`, earlier versions `isInWater`). Quirks:

- The boat ticks before its passenger and paddles with the keys the player held in the previous
  tick (`LocalPlayer.rideTick` hands them over after the passenger's tick).
- The paddle sound check calls `getStatus()` again: where a stroke's sound would play, the water
  level and the land friction are re-read (the land friction is then not halved that tick).
- A non-player entity's water current is normalized, not averaged (`Tracker.applyCurrentTo`).
- `Shapes.joinIsNotEmpty` merges points closer than `1e-7`: a block touching the boat's friction
  probe by less than that does not count.
- Every tick of the passenger runs the whole player tick (travel included) before the boat seats
  it; its own ground / collision flags go out in the rotation packet.
- Fixed with this mechanic: the first record of a case with entities listed the previous case's
  last entity tick (static lists); `entities.jsonl.gz` changed in its `t = 0` records only.

**`minecarts`** (5 cases + 100 fuzz): a minecart (all five kinds) on a rail line, boarded through
`set_passengers`, moved by real `teleport_entity` packets (the client interpolates it; it is not
the client's to move). Tick records add `vehicle` with the cart's position, rotation and box after
its tick and `authoritative: false`. Cases: keys and looks while sitting, a cart moved along the
rails, against a wall and through water, a dismount. Fuzz (`ExtCases.minecartsFuzz`, cases `…_mc`):
obstacles next to and above the rails (walls, water, cobwebs, slabs, soul sand, ladders), the cart
moved along and off the rails with random speeds and rotations, random keys and looks, dismounts.
The passenger's own move and collisions still run every tick (its flags go out in the rotation
packet); the seat is 0.1875 above the cart.

Appended after the fuzz cases of `boats`, `minecarts` and `mounts` (`ExtBoard`, same schema): the
server puts the player on a vehicle at a later tick while it crouches, crawls, swims under water or
glides (4 boat cases, 2 minecart cases, 2 horse cases). `startRiding` stands the player up; the
player's tick then takes the swimming or gliding pose again, and those poses' dimensions carry no
vehicle attachment: the player sits 0.6 higher than in the standing pose. A boat boarded after it
ticked unridden has that tick's status as its old status.

### 26.1.1 and 26.1.2 (same protocol 775): one physics row

`versions/26.1.1.properties` and `versions/26.1.2.properties` run the 26.1 harness on those jars.
Replaying the committed 26.1 goldens (scenarios, `fuzz_seed1`, `fuzz_edges_seed1`,
`fuzz_extras_seed1`) and the cached `physics_s11` + `physics_use_s21` (200k ticks) on 26.1.2, and the
goldens on 26.1.1, gave tick records identical to 26.1's, byte for byte (state and packets):

```sh
MC=26.1.2 oracle/run.sh replay --in "$PWD/tests/golden/26.1/fuzz_extras_seed1.jsonl.gz" --out /tmp/x.jsonl.gz
```

26.2 (protocol 776) has its own row (see "26.2" below).

### 26.4.1 (protocol 779): served by the 26.4 row

`versions/26.4.1.properties` runs the 26.4 harness on the 26.4.1 jar with `harness.label=26.4`.
Result (2026-12-26): of the 64 files of the golden set, 63 are content-identical to
`tests/golden/26.4/`. The one that differs, `net_crypto.jsonl.gz`, has to: the login key exchange
mixes the protocol number into the stream keys and the integrity digest, so every case has other
keys, IVs and cipher bytes under 779 than under 778 (`session_digest` and the shared secret are the
same). With the version object of the 26.4.1 jar answering 778, its classes write the 26.4 file byte
for byte. 26.4.1's own vectors are committed as `tests/golden/26.4.1/net_crypto.jsonl.gz`, the only
file there; the Rust tests replay both files. The properties file names the file in
`harness.differs`, and `oracle/check-sub-versions.sh 26.4.1` accepts exactly this difference, with
the regenerated file equal to the committed one (`verify` alone reports it and exits 1).

A normalized bytecode comparison of the two client jars backs it: 56 classes changed and one was
added (a world data fixer); none of them is movement, collision, entity, block or item code.
Mojang's data generator writes the same reports and data for both servers.

### Sub-versions of the legacy rows (1.8.2 - 1.8.8, 1.12.1, 1.16.2 - 1.16.4)

`versions/<mc>.properties` of these releases run their row's harness (`harness.sourceSet`) with
`harness.label` set to the row, so `verify` compares with `tests/golden/<row>/`. For 1.8.2 - 1.8.8
and 1.16.2 - 1.16.4 `mappings.names=<row>` gives the jar the row's names: Setup remaps official ->
intermediary with the release's own Yarn build, then intermediary -> named with the row's
mappings, so every class both jars share gets exactly the row's names and the row's harness
compiles unchanged. Legacy Fabric has no mappings for 1.12.1; its official jar uses the same
obfuscated names as 1.12.2 (3,260 of 3,310 classes byte-identical, the other 50 the same classes
changed), so the 1.12.2 mappings are applied to it directly. `oracle/check-sub-versions.sh`
re-runs `verify` for every such release.

Result (2026-11-16): every golden file of the row is content-identical on each release (14 for
1.8.9, 17 for 1.12.2 and 1.16.5), and 1.0 M fuzz ticks per release (1.8.x, 1.16.2, 1.16.3:
`physics_s11`/`s12`, `edges_s31`, `extras_s41`/`s42`; 1.12.1: 1.2 M with `physics_s13`; 1.16.4:
1.8 M) gave records identical to the row's cached files with the same seeds, and replay at 0
diffs with the row's Rust rules (`GHAST_FUZZ=oracle/cache/<mc>/<dir>`; the fuzz-cache test reads
a sub-version's directory as its row's). A normalized bytecode comparison of the remapped jars
(`javap -c -p`, constant-pool indices dropped) backs it: the client movement, collision and
block classes are identical between each release and its row; what differs does not touch
player movement, with one exception: before 1.8.5 the movement speed attribute has no upper
bound (1.8.5+: 1024; ghast caps at 1024), which matters only for values above 1024.

Not covered: 1.8 and 1.8.1. Their Legacy Yarn builds leave about 900 classes unnamed, their
intermediary is not the one 1.8.2 - 1.8.9 share, and the jars have no generic signatures, so the
1.8.9 harness does not compile against them; a name-free comparison of method bodies shows real
differences (1.8: `Entity.move`, soul sand; 1.8.1: `Entity.isInsideWall`, lighting). They connect
with the 1.8.9 code (same protocol) without an oracle check.

### 26.1 quirks (observed in the vectors)

- Position packets are sent when the squared move exceeds `(2.0E-4)^2` (1.16.5: 9.0E-4) or every 20
  ticks; a bare on-ground packet when `on_ground` or `horizontal_collision` changed.
- Every tick ends with `tick_end`; key state changes produce `player_input` after the movement packet.
- The position handler sets the position but not `xLast` / `yLast` / `zLast`: the tick after a teleport
  sends a position again.
- The bounding box is derived from the position after every move (`setPos` → `makeBoundingBox`), not
  moved by the offset; differs from 1.16.5 in the last bit.
- Soul sand slows a player with soul speed boots unless the server sends `movement_efficiency`
  (`soul_speed_boots` vs `attr_movement_efficiency`).
- Unloaded columns: `ClientLevel.hasChunk` is always true, so gravity is normal everywhere
  (`travelInAir` never takes its `-0.1` branch on the client); block collision skips unloaded
  chunks (`getChunkForCollisions` is null there); and the fluid sweep (`EntityFluidInteraction`) sees
  **no fluid at all** when any chunk of the box's columns widened by one block is unloaded.
- Flying players are never on a climbable (`Player.onClimbable`) and are never stuck in cobwebs,
  berry bushes or powder snow (`Player.makeStuckInBlock`).
- Attribute modifiers of one operation are summed in the iteration order of a fastutil
  `Object2ObjectOpenHashMap` with its default 32 slots (`HashCommon.mix(Identifier.hashCode())`,
  linear probing, iterated from the last slot down); the order decides the last bit with several
  modifiers.
- A scale change rebuilds the box at the end of the tick that applied the attributes packet
  (`refreshDirtyAttributes` in `LivingEntity.tick`), from the position.

### 26.x pistons (`pistons.jsonl.gz`, `piston_facts`, `piston_entities`, `piston_shapes`, `moving_shapes`)

`Pistons.java` (shared harness, 26.1 and 26.2). Block-event, block-update and set-time packets go
through their stream codecs and the real `ClientPacketListener`; the client runs
`PistonBaseBlock.triggerEvent` on the block in its own level (real `PistonStructureResolver`,
`PistonMovingBlockEntity`s, shape updates through the level's neighbour updater). After
`tickEntities` each tick runs `Level.tickBlockEntities()` and `ClientLevel.tick`'s game-time step.

- Faked: level events draw nothing (break particles and sounds of what a push destroys); a set-time
  packet sets the level's game time (the handler's telemetry and clock parts do not touch movement);
  of `ClientLevel.tick` only the game-time step runs.
- Header `setup.ext.pistons.watch`: the region whose block changes are recorded. Tick records add
  `pistons.moving` (live piston block entities in ticking order: `pos`, `pushed` state id,
  `facing`, `extending`, `source`, `progress`, `last_progress`, `hold` = `deathTicks`) and
  `pistons.changes` (`[x, y, z, state]` of watched blocks changed during the tick). Cases with other
  entities add `entities_mid` (each other entity when the block entities start: position, box,
  ground flag, step height, collidable, pushable, push reaction, entity section, authoritative),
  `query` (`Level.getEntities` order at that moment, the player is id 1) and `player_section`;
  the `entities` list (Ext) gives every entity's box after the whole tick.
- Events: `block_action` (`pos`, `action` 0 extend / 1 retract / 2 retract without pulling,
  `data` facing, `block` registry id), `block_change` (`pos`, `raw` state id), `world_time`.
- 106 hand cases (pushes in every direction, sticky pulls, fast retracts, slime launches, honey
  drag, cobwebs, two pistons in one tick, set-time packets mid-push, 18 non-full blocks pushed
  sideways and up, the shape-update cases of 1.16.5 with 26.x states, six cases with mobs, boats,
  shulkers, armor stands and minecarts) and 100 driven fuzz cases (`_pi`: 1-4 pistons aimed at the
  player's cells, a palette with slime and honey, a quarter with non-full blocks, half with 1-3
  other entities; the driver sends extends / retracts, echo updates, set-time packets and foreign
  block updates in lockstep with the client level). `pistons-fuzz --seed N --count N --ticks N`
  writes cache sets (`cache/<mc>/fuzz-pistons`).
- After the chunk cases (appended later; older records unchanged): `self_colliding_*` and
  `self_colliding_honey_*` (slime and honey structures whose sticky branches run into blocks
  already in the push, pushed and pulled facing east, up and north),
  `shape_update_stair_corners*` (a stairs block pushed between stairs it turns into corners),
  `shape_update_coral_supports` (dead coral wall fans and dead corals whose support moves away
  or is a pushed slab) and `piston_ride_*` (the player boarding an oak boat, a minecart or a pig
  in the first tick while pistons push a zombie beside it, a block at its head height, the
  vehicle and a block into the vehicle; the physics replay leaves them to the engine's), then
  `piston_web_*` / `piston_berry_*` (a zombie, a cow and an oak boat pushed up or sideways into
  cobwebs and ripe sweet berry bushes), `piston_web_parked_oak_boat` (an unridden boat standing in
  cobwebs, pushed: a piston move is not scaled by the stuck multiplier on 26.x),
  `shape_update_chest_neighbours` (cells beside a double, a single and a trapped chest change)
  and `shape_update_chorus` (end stone pushed under a chorus plant held by its neighbour and
  pulled away, a plant destroyed by a push, a plant whose end stone is pushed away) and
  `double_extender` (a sticky piston pushes a retracted sticky piston and its stone: a moving
  piston that is not a source, the player walking along), then `piston_ride_<kind>_lid_near` /
  `_lid_pushed` (the player rides an oak boat, a minecart or a pig while a shulker box lid opens
  beside the vehicle or into it; the header has `lids`), and last
  `piston_ride_oak_boat_lid_pushed` (the lid pushes the boat the client moves itself: the engine
  flags that tick as uncertain instead of moving the boat).
- After the fuzz cases, 7 `chunk_moving_*` cases: moving pistons that arrive in chunk data (the
  player joins next to a piston in motion). Header `setup.ext.pistons.chunk_moving` lists them
  (`pos`, `pushed` state id, `facing`, `progress`, `extending`, `source`); the harness puts a real
  `PistonMovingBlockEntity` (with that progress) into the server-side column before it is
  serialised, so its update tag travels in the chunk packet. The client keeps none of them
  (`MovingPistonBlock.newBlockEntity` is null, so `LevelChunk.replaceWithPacketData` has nothing to
  load the tag into): `pistons.moving` stays empty and the player stands in, walks through and
  sneaks next to the cells (empty collision shape) until a block update replaces them.
- `piston_facts` per block: push reaction, destroy time -1, block entity, the class declaring
  `updateShape`, the connection tags (`#walls`, `#fences`, `#wooden_fences`,
  `#wall_post_override`, `Block.isExceptionForConnection`, `#snow`). `piston_entities` per entity
  type (a fresh client instance): step height, push reaction, `isPushable`, `canBeCollidedWith`,
  attached to a block, living. `piston_shapes`: `PistonMovingBlockEntity.getCollisionShape` of the
  piston's own parts (head, base, sticky base; every facing; progress 0 / 0.5 / 1);
  `moving_shapes`: the same for every distinct movable multi-box shape (extending or retracting).
  26.2 dumps the same shapes as 26.1.

The legacy piston goldens (1.8.9, 1.12.2, 1.16.5) use the same record layout. Appended after
their fuzz cases (older records unchanged): `self_colliding_*` (slime structures whose sticky
branches run into blocks already in the push, pushed and pulled facing east, up and north),
1.8.9 `shared_bounds_kinds_*` (every stairs, fence, pane, slab and trapdoor block pushed in lanes),
1.12.2 `stair_corners_*` (stairs pairs making inner and outer corners pushed into the player) and
1.16.5 `self_colliding_honey_*`, `shape_update_stair_corners*` (a stairs block pushed between
stairs it turns into corners), `shape_update_chest_pairing`, `shape_update_coral_chorus` (dead
coral wall fans, dead corals on moved blocks and slabs, a chorus plant held sideways) and
`piston_ride_*` (the player boarding a boat, a minecart or a pig in the first tick: the
`setup.ext.ride` layout of the boat cases; the physics replay leaves them to the engine's), then
1.16.5 `piston_web_*` / `piston_berry_*` (a zombie, a cow and a boat pushed up or sideways into
cobwebs and ripe sweet berry bushes: the slowed next piston move; an unridden boat's own client
tick checks its block contacts too, so a boat standing in a cobweb is slowed from the first push).
`piston_entities` (1.8.9, 1.12.2) appends `piston_ride_*`: the local player seated on a boat, a
minecart or a saddled pig (attach / set-passengers packet) while pistons push a zombie beside it,
a block at the rider's head height, the vehicle itself and a block into the vehicle. 1.12.2 then
appends `piston_entity_web_parked_zombie` (a zombie standing in cobwebs, pushed), then
`piston_entity_web_parked_boat` and `piston_entity_web_boat` (a boat standing in a cobweb is in
the web from its own tick: `BoatEntity.tick` calls `checkBlockCollision`, so the first push is
slowed).

### 26.x pigs, striders and camels (`mounts_steer.jsonl.gz`, `mounts_camel.jsonl.gz`)

`MountsSteer` (pig, strider) and `MountsCamel` (camel, camel husk) build on `Mounts` (the mount
from a real add-entity packet, its saddle from the equipment packet, its attributes, boarding by
`set_passengers`). New events: `boost` (the boost-time entity data `DATA_BOOST_TIME`, what the
server sends after the rider used the stick), `game_time` (the set-time packet: its game time goes
to `ClientLevel.setTimeFromServer` — the telemetry and world clock parts of `handleSetTime` are not
set up headless — and from then on the level runs its own `tickTime` after the entities, as
`ClientLevel.tick` does), `camel_pose` (`DATA_POSE` and `LAST_POSE_CHANGE_TICK` in one entity-data
packet), `camel_dash` (`DASH`); the off hand item comes from the real equipment packet. The
`vehicle` record adds `boosting`, `boost_time`, `movement_speed` (pig, strider), `suffocating`,
`walk_speed`, `walk_pos` (strider) and `camel_dash_cooldown`, `camel_dashing`, `sitting_pose`,
`last_pose_tick`, `game_time`, `refuse_to_move`, `eye_height` (camel). Commands:
`MC=26.x oracle/run.sh mounts-steer` / `mounts-camel` (golden files) and `mounts-steer-fuzz` /
`mounts-camel-fuzz --seed N --count N --ticks N` (into `cache/<mc>/fuzz-mounts-steer/`,
`fuzz-mounts-camel/`; fuzz cases are suffixed `_st` / `_ca`).

### 26.x happy ghast and nautili (`mounts_ghast.jsonl.gz`, `mounts_nautilus.jsonl.gz`)

`MountsFly` builds on `Mounts` (the mount from a real add-entity packet, its harness or saddle from
the equipment packet, its attributes, boarding by `set_passengers`; armor stands spawned by the
real add-entity handler as other passengers). New events, each from a real entity-data packet and
recorded with the accessor's index in the version (`index`): `stays_still` (`HappyGhast.STAYS_STILL`,
what the server sets while a player stands on top or after a rider got off), `tame_flags`
(`TamableAnimal.DATA_FLAGS_ID`), `dash` (`AbstractNautilus.DASH`, the server's echo of a dash). The
`vehicle` record has the generic living-mount fields of `Mounts` plus `harnessed`, `stays_still`,
`seat` (happy ghast) and `saddled`, `tame`, `dash`, `dash_cooldown`, `jump_pending` (nautilus).
Hand cases: flying by pitch and jump, walls and ceilings, water and lava, soul sand / honey /
slime / cobwebs / powder snow, flying speed and step height changes, no harness, the still flag,
harness off and on, a second seat behind an armor stand, server corrections, dismounts, a player
standing on an unridden ghast; swimming by pitch, dashes of several charges and during the
cooldown, the server's dash echo, land and the shore, the zombie nautilus, lava, bubble columns and
kelp, untamed and unsaddled, speed and saddle changes, corrections and dismounts. What is faked:
nothing beyond `Mounts`. Commands: `MC=26.x oracle/run.sh mounts-ghast` / `mounts-nautilus`
(golden files: 14 + 5 fuzz cases, 11 + 5 fuzz cases × 60 ticks of seed 1) and
`mounts-ghast-fuzz` / `mounts-nautilus-fuzz --seed N --count N --ticks N` (into
`cache/<mc>/fuzz-mounts-ghast/`, `fuzz-mounts-nautilus/`; fuzz cases are suffixed `_hg` / `_na`).
Cached runs: seed 2, 1,000 cases × 200 ticks each on 26.1, 26.2 and 26.3, 0 diffs.

### 26.x projectiles (`projectiles.jsonl.gz`, `projectile_launch.jsonl.gz`)

`Projectiles.java` (shared harness, 26.1 / 26.2 / 26.3). One entity per case: a thrown item
(`snowball`, `egg`, `ender_pearl`, `experience_bottle`, `splash_potion`, `lingering_potion`), a
hurting projectile (`wind_charge`, `small_fireball`, `fireball`, `dragon_fireball`,
`wither_skull`), an arrow (`arrow`, `spectral_arrow`, `trident`), a `fishing_bobber`, an `item`,
an `experience_orb`, a primed `tnt` or a `falling_block`. The world is built by `Harness.Run`
(real chunk data, real client level); the REAL entity is created in that level
(`EntityType.create`, `snapTo`, motion, kind fields, its random replaced by
`RandomSource.create(random_seed)`) and ticked with the level's own `tickNonPassenger` (26.3:
`commonTick` + `tick`). No other entity is in reach: the run's player is a spectator at y 300
(a bobber's owner: creative, flying, holding a fishing rod 20 blocks away), never ticked. The
run's level is a subclass whose `clipIncludingBorder` reports its result (`Compat.newRecordingLevel`,
`Harness.recordClips`): the tick's block hit is the one the entity's own code computed.

Sides (header `entity.side`). `client`: the real client tick. `server`: the same level with
`Level.isClientSide` set to `false`, so every `isClientSide()` branch takes its server path;
`instanceof ServerLevel` branches (sounds, particles, game events, damage, explosions, loot) are
not taken. None of those moves the entity, except: (1) a server removes a thrown or hurting
projectile on its first block hit (some kinds only inside an `instanceof ServerLevel` branch):
the case ends at the hit with `removed: true`; (2) lava damage does not run, so server cases keep
orbs and items that are not fire resistant (and arrows) out of lava; (3) a server bobber in
water starts bite timers that need the server level: its case ends when it starts bobbing.
Neither side ticks an entity whose chunk is not loaded (the client level reports every chunk as
present): a case ends when the entity's block position leaves the loaded area. Falling blocks
are client-only (the server's landing places the block).

Differences between the sides found in the vectors: thrown / hurting projectiles are removed on
the first block hit by the server, a client's copy keeps ticking from the hit point; only the
server counts an arrow's despawn timer in the ground and lets it fall when nothing holds it
(`shouldFall`, three random draws); only the server pushes an item or orb out of a block
(`moveTowardsClosestSpace`, one random draw) and counts the fall distance (an item falling more
than 2.5 blocks lands on powder snow on the server, sinks into it on a client); a client updates
the ground / vertical-collision flags only when the entity moved vertically and (26.1, 26.2)
does not run the collision response: 26.1 no slime / bed bounce, 26.2 no restitution at all, so
a client's item keeps its speed into walls and floats differently in water; 26.3 makes
projectiles, items, orbs, TNT and falling blocks `MoveSimulationType.SERVER_AND_CLIENT`, so both
sides run it; a client skips an orb's first tick; a server bobber is removed when its owner is
more than 32 blocks away or holds no rod. Version differences: 26.2 `getAirDrag()` (items, TNT,
falling blocks drag by the float `0.98F`) and restitution; 26.3 client simulation and the
bobber's default gravity `0.03F`. Also found: an ender pearl answers bubble columns with the
clamped `Entity` pushes, other projectiles with unclamped ones; `180.0F / (float)Math.PI` is
the float constant `57.295776F` in the class files (the decompiler prints the expression).

Header: the player scenario header of `Recorder` (`loaded_chunks`, `fills`, `states`) plus
`entity`: `kind`, `side`, `desc`, `id`, `random_seed`, `size` (`[width, height]` f32), `pos`,
`vel`, `yaw`, `pitch`, `on_ground`, `fall_distance`, and per kind `acceleration_power`,
`dangerous`, `item` / `fire_immune`, `fuse`, `block` (state id), `owner` / `owner_pos`. Tick
records (tick 0 = the state after setup) hold the hex half only of every float: `pos`, `vel`
(16 hex digits each), `rot` (yaw, pitch: 8 hex digits), `ground`, `water` (`isInWater`),
`removed`, `clip` when the tick's clip hit a block (`pos`, `face`, `loc`, `inside`, `border`),
arrows `in_ground`, `in_ground_time`, `life`; items `age`, `no_physics`; orbs `age`; bobbers
`state` (0 flying, 2 bobbing), `life`; TNT `fuse`; falling blocks `time`; entities that move by
`Entity.move` `fall`, `hcol`, `vcol`.

Cases: 64 hand cases (both sides where the server is covered: 125 runs) and 40 seeded random
cases × 40 ticks of seed 1 (`Projectiles.fuzz`: a random stone floor with patches of ice, slime,
honey, soul sand, water, lava, powder snow, slabs ..., random obstacles, pools with bubble
columns, flowing water, walls and ceilings; a random kind, side, start and motion; projectile-
inert blocks only). The random set never puts powder snow next to burning kinds or falling
blocks (see the Rust crate docs). `projectile_launch.jsonl.gz`: 200 `launch` lines
(`shootFromRotation` from the run's player with a random rotation, pitch offset, power,
uncertainty, known motion and on-ground flag; `vel` with uncertainty 0, `vel_spread` with the
seeded spread, `rot_yaw` / `rot_pitch`) and 200 `drop` lines (`createItemStackToDrop` with a
seeded player random, from the hand or random).

Appended after the seeded cases: `arrow_unstuck_*` (an arrow stuck in a wall, a floor, a ceiling
and lone blocks, whose block is set to air at tick 5, 10 or 25; tick records carry `set_blocks`
as in the legacy files). Only a server's arrow tests whether it should fall; the client's copy
stays in the ground. After them `border_*` (`Projectiles.bordered`, both sides): arrows, a trident,
a snowball, an egg, a fireball and a bobber crossing a small world border (size 8.5 to 10, one
off-centre), whose header also carries `border` (`center` `[x, z]`, `size`; the replay's world
border). A move from inside to outside ends at the border's face (`clip.border`); arrows,
tridents and bobbers then bounce (`ProjectileDeflection.REVERSE`: motion x -0.5, yaw and old yaw
+ 170..190 degrees from the entity's random, then motion x 0.2; 26.3 deflects on the server only,
the client's copy flies on), the others hit it as a block.

Commands: `MC=26.x oracle/run.sh projectiles [--only NAME]`, `projectile-launch`, and
`projectiles-fuzz --seed N --count N --ticks N` (into `cache/<mc>/fuzz-projectiles/`). Cached
runs: seeds 2-8, 2,000 cases × 100 ticks each on 26.1, 26.2, 26.3 and 26.4 (1.10 M entity ticks
per version), 0 diffs (`cargo test --release -p ghast-physics --features oracle-cache --test
projectiles_cache`).

### 26.x non-living entities under server packets (`nonliving_tracking.jsonl.gz`)

`NonLivingTrackDump.java`: the client's own ticks of projectiles, item entities, orbs, primed
TNT and falling blocks while server packets correct them. Each case loads a square of columns
(stone floor at y 63, `outside: air`) with water pools, slippery or slow patches and walls
(stone, glass, planks, fences, slabs, cobwebs) as fills; the player is a spectator at y 300
(no orb follows it, nothing hits it). Per tick: 0 – 2 random packets (4 on tick 0) built as
wire bytes, decoded with their own stream codecs and handled by the real
`ClientPacketListener` — `add_entity` (an item gets its stack, a TNT maybe a fuse, a hurting
projectile maybe a `projectile_power`; a bobber's owner is the player; a falling block's state
is sand, gravel or an anvil), `move_entity_*`, `entity_position_sync`, `teleport_entity`
(absolute; sometimes with motion or relative motion), `set_entity_motion`, `set_entity_data`
(an arrow's `IN_GROUND`, a TNT fuse, a wither skull's `DANGEROUS`), `projectile_power`,
`remove_entities` — then the line is written and the client ticks (`Harness.Run.step`: the level's
`tickEntities`, each entity's `commonTick` and `tick`).

Faked / left out: a case holds either projectiles nothing can hit, or the pickable kinds (TNT,
falling blocks) without projectiles, or one fireball or wind charge at a time among items and
orbs, so no projectile hits an entity (entity hits are not modelled). Each spawned entity's
random is reseeded with `RandomSource.create(id)` (a client entity's random is unseeded; the
Rust client seeds it with the id). No `NO_GRAVITY` entity data is sent.

Header: the scenario header (`loaded_chunks`, `fills`, `states`) plus `"tracking": {case,
seed, player_id}`. Tick line: `{type: "tick", tick, packets: [[name, body hex]], entities:
[{id, type, pos: [x, y, z] (f64 hex), vel: [..] (f64 hex), rot: [yaw, pitch] (f32 hex),
ground}]}` — every non-player entity after the tick's packets, before its tick, by id.

**Orb cases** (`nonliving_orbs_<k>`, a third as many as `--cases`, after them): experience
orbs follow the nearest non-spectating player within 8 blocks on the client too
(`followNearbyPlayer`). Our player stands still on the floor at (0.5, 64, 0.5) in survival;
orbs (and some items) spawn around it and around up to three other players. Those get a
`player_info_update` (add with a game mode, sometimes again: a new tab-list object) and an
`add_entity`, then relative moves, syncs and teleports (interpolated by the client), entity
data with the shared flags and the matching pose (crouching, gliding, swimming, standing — as
a server sends them together), game mode changes (spectator and back), health 0 and back
(`isDeadOrDying`) and `remove_entities`; a removed player may spawn again under its id (a new
object: an orb keeps following the old one). Each other player keeps to its own half-plane
away from our player, so no position or interpolation step pushes ours. Their header's
`tracking` adds `orbs: true` and `own_x`/`own_y`/`own_z`; their tick lines add `own` (our
player's position: it must not move) and `players: [{id, pos, eye (f32 hex), spectator,
dead}]` (the other players before the tick).

**Pickup cases** (`nonliving_pickup_<k>`, a third as many as `--cases`, after the orb cases):
the plain setup with items, orbs, arrows, tridents and a snowball, and `take_item_entity`
packets among the others (`ClientPacketListener.handleTakeItemEntity`: an item's stack shrinks
by the amount and the item goes once it is empty, an orb is never removed, anything else is).
The collector is our player, another player standing at y 250 (listed and spawned on tick 0, out
of every orb's reach) or an unknown id (the client falls back to its own player); 8 % of the
pickups name an id that may be gone. Amounts: an item's client count, a smaller or larger one
(the server sends the count it held) or 0; otherwise 1, now and then 0 – 3. The server's
follow-up in vanilla order: a full pickup, an arrow's or an orb's discard is a
`remove_entities` right after the take or on the next tick; a partial pickup may be followed by
the stack's new `set_entity_data` (a merge). Their header's `tracking` adds `pickup: true` and
`collector`; their tick lines add `count` (the stack size, `ItemStack.getCount`) to items.

Command: `MC=26.x oracle/run.sh nonliving-tracking [--seed N] [--cases N] [--ticks N] [--out
FILE]` (golden: seed 1, 12 cases × 48 ticks plus 4 orb and 4 pickup cases). Replayed through the client's sim by
`engine::tests_26_x::nonliving` (`GHAST_NONLIVING_26_x=FILE` replays one larger run).
Cached runs: `oracle/cache/<v>/fuzz-nonliving/*.jsonl.gz` (git-ignored; `s2-c300-t60`: seed 2,
300 cases plus 100 orb cases × 60 ticks; `s5-c240-t80`: seed 5, 240 + 80 orb cases × 80
ticks), replayed one line at a time by the ignored test `nonliving_cache_matches_the_oracle`
(see the legacy section for the command): 720 cases, 260,195 entity states per version, 0
diffs on 26.1, 26.2 and 26.3.

### Legacy non-living entities under server packets (`nonliving_tracking.jsonl.gz`)

The same dump per legacy harness (`NonLivingTrackDump.java` in each source set), with the
version's packets built as wire bytes, read by the packet class and applied by the real
`ClientPlayNetworkHandler` / `NetHandlerPlayClient`; the client ticks with `Harness.Run.step`.
Packet names in the tick lines: `spawn_entity` (`spawn_entity_experience_orb` for orbs),
`entity_velocity`, `rel_entity_move`, `entity_look`, `entity_move_look`, `entity` (the bare
packet: only the ground flag), `entity_teleport`, `entity_metadata`, `entity_destroy`.
Differences from 26.x:

- every spawn is followed by the entity data a server sends with it (an item's stack, maybe a
  TNT fuse or an arrow colour) and by the velocity packet (always for items, orbs and TNT,
  whose client constructors draw a motion from the unseeded entity random; 70 % for the
  others): what `EntityTrackerEntry.sendPackets` sends;
- entity data: `NO_GRAVITY`, a TNT fuse, a wither skull's charged flag, an arrow's colour
  (tipped: the client's particles draw from the random), an item stack (netherite: fire-proof);
  no arrow no-clip flag and no hooked bobber;
- a case with projectiles holds no item entity (a fishing bobber hits items); a bobber's
  owner is always the player (another owner: vanilla creates no bobber);
- 1.16.5's potion entity is `potion` (splash or lingering by its stack; same physics);
- 1.12.2: object spawns carry the data a server sends (an arrow's shooter id + 1 or 0, a
  thrown item's or an item entity's 0 or 1, a falling block's `id | meta << 12`), so the
  client's "motion only for data above 0" rule runs both ways; a third of the teleports lands
  within 1/32 of the client's own position (the client keeps its position); a hurting
  projectile always has a spawn motion (the 1.12 constructor divides by its length); the
  player has entity id 1; an entity a destroy packet removed is not listed (it leaves the
  world's list at the next tick);
- 1.8.9: the same, with positions in 1/32 blocks (relative moves of ±40/32, teleports near
  the tracked position or within 1/32 of the client's own), no uuid, the spawn's motion only
  with object data above 0, an item's stack (entity data 10) after its spawn and a wither
  skull's dangerous byte (entity data 10) as the only entity data with a physics effect; no
  spectral arrows, tridents or dragon fireballs exist;
- orb cases as on 26.x, with `player_info` (add, game mode update) and `named_entity_spawn`
  (1.8.9 / 1.12.2 with the entity flags), the flags (0x02 sneaking; 1.12.2 also 0x80 gliding,
  whose box follows at the player's next tick; 1.16.5 with the matching pose) and no health
  changes (no legacy orb checks it); `players` entries have no `dead`. 1.8.9 / 1.12.2 other
  players sometimes move into the floor (a box that cannot grow keeps its height in 1.12.2);
- pickup cases as on 26.x with the `collect` packet (the collector spawned with
  `named_entity_spawn`; Legacy Yarn names the 1.8.9 / 1.12.2 packet
  `ChunkRenderDistanceCenterS2CPacket` and its handler `onChunkRenderDistanceCenter`):
  1.16.5 `onItemPickupAnimation` shrinks an item's stack by the amount (removed once empty) and
  removes anything else, orbs included; 1.12.2 sets an item's stack size to the amount (for the
  particle) and removes the entity, whatever it is; 1.8.9's packet has no amount and the entity
  is always removed. Pools: 1.16.5 as 26.x, 1.12.2 a spectral arrow for the trident, 1.8.9
  neither. The pickup particle is dropped by a particle manager stub (drawn only);
- one last case `nonliving_falling_own_block` (`tracking.own_block`): falling sand,
  gravel and an anvil spawned at rest on cells holding their own block (a sand pillar, a floor
  cell, a floating block, an anvil), a falling gravel inside sand and, at tick 12, a falling sand
  on a cell already cleared; 1.8.9 / 1.12.2 add a falling red sand on sand (the same block,
  another meta: cleared). `FallingBlockEntity.tick`'s first tick (`timeFalling` is never
  synced, so it is 0 on the client) removes the cell's block from the CLIENT world
  (`World.removeBlock` on 1.16.5, `World.setAir` before 1.13) when it is the entity's own block,
  then moves without colliding with it. Tick lines add `cells`: the client's block state id
  (1.16.5 `Block.getRawIdFromState`, 1.8.9 / 1.12.2 `Block.BLOCK_STATES`, `id << 4 | meta`) at
  each of the case's cells, before the tick. The replay compares the entities and the client
  world's cells.

Command: `MC=<v> oracle/run.sh nonliving-tracking [--seed N] [--cases N] [--ticks N] [--out
FILE]` (golden: seed 1, 12 cases × 48 ticks plus 4 orb and 4 pickup cases and the own-block
case, at the end of the golden set; 26.x has no own-block case). Replayed by
`engine::tests_nonliving_legacy` (`GHAST_NONLIVING_1_16_5=FILE`, `GHAST_NONLIVING_1_12_2=FILE`,
`GHAST_NONLIVING_1_8_9=FILE` replay one larger run). Cached runs:
`oracle/cache/<v>/fuzz-nonliving/` (git-ignored) with `s2-c300-t60` (seed 2, 300 + 100 orb
cases × 60 ticks), `s3-c150-t96` (seed 3, 150 + 50 orb cases × 96 ticks) and `s5-c240-t80`
(seed 5, 240 + 80 orb cases × 80 ticks): 920 cases, 373,599 (1.8.9), 366,128 (1.12.2) and
374,143 (1.16.5) entity states, 0 diffs. All six versions' caches:

```sh
cargo test -p ghast-client --lib nonliving_cache -- --ignored --nocapture --test-threads=2
```

### Legacy projectiles (1.8.9, 1.12.2, 1.16.5: `projectiles.jsonl.gz`, `projectile_launch.jsonl.gz`)

`Projectiles.java` in each legacy source set (same structure, cases and record format as the
26.x harness above). Kinds: thrown `snowball`, `egg`, `ender_pearl`, `experience_bottle`,
`splash_potion` (1.12.2+: `lingering_potion`); `arrow` (1.12.2+: `tipped_arrow`, `spectral_arrow`;
1.16.5: `trident`); hurting `small_fireball`, `fireball`, `wither_skull` (1.12.2+:
`dragon_fireball`); `fishing_bobber`; `item`; `experience_orb`; primed `tnt`; `falling_block`.
The world is built by the version's `Harness.Run` (real chunks, real `ClientWorld`; with
`Harness.recordClips` the world is a `ClientWorld` subclass whose block ray trace —
`rayTrace(start, end, liquids, ignoreNoBox, returnLast)` on 1.8.9 / 1.12.2, `raycast(context)` on
1.16.5 — reports its result, so a tick's `clip` is the hit the entity's own code computed). The
REAL entity is built with the constructor the client's spawn handler uses (position-only thrown /
arrow constructors, `(world)` for fireballs, the owner constructor for bobbers), its id set, its
random replaced by `new java.util.Random(random_seed)`, then `refreshPositionAndAngles`, motion,
on-ground flag, fall distance and kind fields, and it is spawned (`spawnEntity`, 1.16.5
`addEntity(id, e)`). Each tick is the world's own per-entity tick: `World.checkChunk(e, true)` on
1.8.9 / 1.12.2, `ClientWorld.tickEntity(e)` on 1.16.5 (previous position and rotation, age
counter, `tick()`, chunk bookkeeping). The run's player is a spectator at y 300 (a bobber's owner:
creative, flying, holding a fishing rod, 20 blocks away), never ticked.

Sides (`entity.side`): `client` is the real client; `server` is the same world with the final
field `World.isClient` set to `false`. Legacy entity code decides almost everything by `isClient`,
so the server paths run for real: removal of thrown / hurting projectiles on a hit (with the hit's
side effects: explosions, fire, area clouds), lava, fire and cactus damage, despawn timers, a
falling block's landing (it places its block, or is removed at once when its block is not at its
start position), a bobber's owner checks. What cannot run outside a `ServerWorld` ends a server
case before that tick (the tick is not recorded): the bobber's bite logic in water (all three
versions) and, on 1.16.5, a bubble column surface's particles. A case also ends when the entity's
chunk leaves the loaded area (`loaded_chunks`; the client world reports every chunk as present on
1.8.9 / 1.12.2, a server would stop ticking it), when it comes within 3 blocks of the player, and
when a bobber hooks an entity. The removal tick of a server `fireball` (large) includes the push
of its own explosion (vanilla explodes it with no source entity, so it pushes itself): compare only
`removed` there. The `clip` of a tick is the last block ray trace of that tick; the only kind
with a second one is server concrete powder falling faster than 1 block per tick (1.12.2, 1.16.5:
its water check), whose `clip` is that trace.

Header: the version's player scenario header (`loaded_chunks`, `fills` — 1.8.9 / 1.12.2 `[x0, y0,
z0, x1, y1, z1, id, meta]`, 1.16.5 global state ids) plus `entity`: `kind`, `side`, `desc`, `id`,
`random_seed`, `size` (`[width, height]` f32), `pos`, `vel`, `yaw`, `pitch`, `on_ground`,
`fall_distance`, `no_gravity` (1.12.2+), and per kind `power` (hurting projectiles: the
acceleration vector `powerX/Y/Z`; legacy has no scalar `acceleration_power`), `dangerous`, `item` /
`fire_immune`, `fuse`, `block` (1.8.9 / 1.12.2 `[id, meta]`, 1.16.5 state id) / `block_at_start`
(the falling block's own block was placed at its start cell; the fill is in `fills`), `owner` /
`owner_pos`. Tick records as for 26.x (hex only: `pos`, `vel` 16 digits, `rot` 8 digits, `ground`,
`water`, `removed`, `clip` with `pos`, `face`, `loc` and on 1.16.5 `inside`; no `border`), arrows
`in_ground`, `life` (ticks in the ground) and 1.12.2+ `in_ground_time`; items `age`, `no_physics`;
orbs `age`; bobbers 1.8.9 `in_ground` / `life` (its in-ground removal timer), 1.12.2 `state` /
`in_ground` / `life`, 1.16.5 `state` / `life`; TNT `fuse` (the countdown, `fuseTimer`; not the
synced start value); falling blocks `time`; entities that move by `Entity.move` (bobber, item, orb, TNT, falling block) `fall` (f32, 8 hex digits), `hcol`,
`vcol`. A tick record may carry `set_blocks`: fills in the header's format the world's own
`setBlockState` applied before that tick (the block an arrow is stuck in set to air).

Appended after the seeded cases (older records unchanged): `arrow_unstuck_*` (an arrow stuck in a
wall, a floor and a ceiling, then in a lone block, whose block is set to air at tick 5, 10 or 25;
1.8.9 has the first three kinds) and, on 1.12.2 and 1.16.5, `falling_concrete_powder_high_*`
(concrete powder dropped from y 100 to 130 into a water pool, faster than a block per tick when it
gets there), both sides. Then, on 1.12.2 and 1.16.5, `burning_*` (arrows, a spectral arrow and,
on 1.16.5, a trident through a one-block lava layer into a water pool, both sides: the server's
copy catches fire in the lava and the water puts it out), then items falling at five speeds
through lava lying on a water pool (1.16.5: stone and a fire-resistant netherite ingot; 1.12.2:
stone, which burns up there, and falling gravel), then on 1.12.2 `burning_item_fire_*`: a stone
item falling at five speeds through a layer of fire blocks lying on water (a fire block costs one
health a tick, so the server's item reaches the water burning and its move puts it out).

Cases: per version 59-74 hand cases on both sides (1.8.9: 117 runs, 1.12.2: 128, 1.16.5: 148)
and 40 seeded random cases × 40 ticks of seed 1 (the 26.x generator with the version's blocks:
projectile-inert blocks only). `projectile_launch.jsonl.gz`: `launch` lines (1.8.9: the shooting
constructors `ThrowableEntity(world, shooter)`, `AbstractArrowEntity(world, shooter, power)`,
`FishingBobberEntity(world, player)` with the spread replaced by none in `vel` and drawn from the
seeded random in `vel_spread`; 1.12.2: `ThrowableEntity.setProperties` /
`AbstractArrowEntity.method_13278`; 1.16.5: `ProjectileEntity.setProperties`, both with random
rotation, pitch offset, power, uncertainty, shooter motion and on-ground flag), 1.12.2 / 1.16.5
`bobber` lines (the casting constructor), `aimed` lines (the fireball constructors with a shooter
and a direction) and `drop` lines (`PlayerEntity.dropStack` / `dropItem` with a seeded player
random).

Commands: `MC=<v> oracle/run.sh projectiles [--only NAME]`, `projectile-launch`,
`projectiles-fuzz --seed N --count N --ticks N` (into `cache/<mc>/fuzz-projectiles/`). Cached
runs: seeds 2-8, 2,000 cases × 100 ticks each per version (about 1.1 M entity ticks per version).

### Fishing bobbers on the client (`fishing.jsonl.gz`: 1.12.2, 1.16.5, 26.x)

The projectile cases' format (`Projectiles.java` of each source set), client side only, for a
fishing bobber with its owner near: what the client's packet handlers do to the bobber between
ticks. Before each tick the harness sets the world's game time (`method_29089` on 1.16.5,
`setTimeFromServer` on 26.x: the bobber seeds its "synchronized" random from the UUID's least
significant bits and the game time at the start of its tick), applies entity data the client's
way (`writeUpdatedEntries` on 1.16.5, `assignValues` on 26.x, `DataTracker.set` on 1.12.2, so
`onTrackedDataSet` / `onSyncedDataUpdated` run: the bite's jerk, the hooked entity), and moves
an armor stand (id 200) the bobber is hooked to by a random walk, or removes it from the world.
The header's `entity` adds `uuid_lsb` and `game_time` (1.16.5, 26.x). A tick record adds `pre`:
`game_time` (1.16.5, 26.x), `biting` when the flag changed before the tick (1.16.5 `CAUGHT_FISH`,
26.x `DATA_BITING`), `hook` while hooked: `pos` (hex doubles; 1.12.2 the bottom of the stand's
box as y), `height` (hex float), `removed`. `state` is the `State` / `FishHookState` ordinal
(0 flying, 1 hooked, 2 bobbing).

Cases: hand-written bites while bobbing and while still flying, a hook while flying (the stand
walks, then is removed: the bobber flies again), a hook while bobbing (the state stays
bobbing), then 40 seeded random cases (a pool or open ground, up to three bite toggles, a random
hook and removal tick; 1.12.2: hooks only, it has no bite flag). Commands: `MC=<v>
oracle/run.sh fishing`, `fishing-fuzz --seed N --count N --ticks N` (into
`cache/<mc>/fuzz-fishing/`).

### Sleeping (every version: `sleep.jsonl.gz`)

`Sleep.java` in each source set (`mc_1_8_9`, `mc_1_12_2`, `mc_1_16_5`, `modern`). The run is the
version's `Harness.Run` (real chunks, real client world and player, the real tick); the server's
packets go through their real read and handler: 1.8.9 / 1.12.2 the bed packet
(`BedSleepS2CPacket` → `onBedSleep` → `attemptSleep` on the client) and animation 2
(`awaken(false, false, false)`); 1.16.5 and 26.x our entity data as `LivingEntity.sleep` /
`startSleeping` and `wakeUp` / `stopSleeping` dirty it, the pose and the sleeping position in one
packet (1.16.5 indices 6 / 13, 26.x `DATA_POSE` / `SLEEPING_POS_ID`); block updates for a broken
bed; the player's velocity packet. Every wake-up is followed by the server's position packet in
the same tick (`ServerPlayerEntity.awaken` / `wakeUp` / `stopSleepInBed` send it), so the
client's own stand-up position (`BedBlock.findSpawnablePos` / `findWakeUpPosition`) is never
the result.

What is faked: the sleep screen. `MinecraftClient.tick` opens `SleepingChatScreen` /
`InBedChatScreen` while the player sleeps (before the world tick) and the open screen takes the
keyboard and the mouse; the harness releases every key and keeps the look on ticks that start
asleep, and applies the case's keys and look again once the player is awake (a bot pressing
them; a real keyboard delivers no new press for a key held through the screen on 1.8 / 1.12). The
leave-bed button's `STOP_SLEEPING` packet is built and sent the way the screen does it.

Cases (11 per version, 15 on 1.16.5, 13 on 26.x): asleep in a bed facing each way, with and without stone
behind the head and beside it at head height (`sleep_<facing>`, `sleep_walled_<facing>`; keys
forward + left + jump + sneak held and the look turning while asleep, a server push at tick 10,
woken at tick 24 and walking off), `sleep_leave` (the leave-bed packet, woken two ticks later),
`sleep_bed_broken` (both halves set to air while asleep: no version's client wakes itself, the
server wakes it three ticks later), `sleep_long` (the timer stops at 100, then counts on to 110
after the wake-up), 26.x `sleep_no_bed` (a sleeping position without a bed: the client does not
move the player, but it sleeps), 1.16.5 `sleep_respawn` / `sleep_respawn_keep` (the server's
respawn and position packets while asleep, through the real `onPlayerRespawn`: the sleeping
position comes with the entity data, the timer starts again, and the new player's first tick puts
it back on the bed), 1.16.5 and 26.x `sleep_animation` (the wake-up as the server really orders it:
the animation packet, 2 or since 26.3 0, and the position at once, the entity data four ticks later:
awake from the animation on) and 1.16.5 `sleep_animation_respawn` (the respawn between the two: the
new player is awake).

Tick records: `input` (`keys`, `yaw`, `pitch`, `events`: `bed` `pos`, `wake`, `leave_bed`,
`block` `pos` + `id` / `meta` (legacy) or `state`, `velocity`, `teleport`, `wire` a packet's `id`
and body `hex`, 26.x `animation` with its `action`), `state` (the
version's `Recorder.state`), `sleep` (`sleeping`, `timer`, `eye_height` f32, `width`, `height`,
1.16.5+ `pose`) and `packets`. Command: `MC=<v> oracle/run.sh sleep [--out FILE]`.

## 26.2 (fifth version, protocol 776)

Run with `MC=26.2` (`versions/26.2.properties`: the unobfuscated 26.2 client jar, Java 25). Output:
`tests/golden/26.2/`, the same 28 files as 26.1 plus `fuzz_restitution_seed1.jsonl.gz`. The harness
is the shared modern tree (see "Modern versions: one shared harness"); the 26.2 shim
(`src/mc_26_2/…/Compat.java`) covers what moved for the harness:

- the client level reports block and section changes to a `LevelExtractor` (split out of
  `LevelRenderer`): the stand-in is an allocated extractor with no-op hooks;
- the level-load tracker no longer polls the renderer: once the player's section is compiled the
  extractor runs `ClientPacketListener.getPlayerCompiledSectionCallback()`, which sets the
  tracker's `playerSectionReady` flag for good. A scenario's `section_compiled` event makes the
  stand-in run that callback in the frame before the next tick (a `false` after a `true` does not
  undo it, as in the real client);
- `GameRenderer.getMainCamera()` is `mainCamera()`; the debug overlay lives in `Gui.hud`, the open
  screen in `Gui` (`Gui.screen()`); slimes, magma cubes and the new sulfur cube share
  `monster.cubemob.AbstractCubeMob`; the social manager's constructor takes friend services;
- entity type constants moved from `EntityType` to `EntityTypes` (the shared tree looks types and
  items up by id instead).

What 26.2 changed in the game, and where the vectors cover it:

- **Collision restitution** (`Entity.restituteMovementAfterCollisions`, replacing the zeroed axes
  of `Entity.move` and `Block.updateEntityMovementAfterFallOn`): each colliding axis becomes
  `-v * restitution`; the restitution is the new `bounciness` attribute (living entities, default 0,
  so a plain collision leaves a signed zero), on landing the larger of that and the block's bounce
  restitution (slime block 1, beds 0.75, times 0.8 for an entity that is not living), none when
  falling slower than the effective gravity, while the bounce is suppressed (sneaking) or on a
  block tagged `suppresses_bounce` (honey). The vertical rebound compensates gravity and drag for
  the part of the tick after the impact (`portion = moved.y / v.y`,
  `((portion * gravity) - v.y) * lerp(portion, 1, getAirDrag()) * restitution`; a boat's air drag
  is 1). The slime block and bed overrides are gone, so a slime ceiling now stops an upward move.
- **Movement attributes** `friction_modifier`, `air_drag_modifier` (both 1, 0 – 2048) and
  `bounciness` (0, 0 – 1): `LivingEntity.computeModifiedFriction` (`clamp(1 - (1 - f) * m, 0, 1)`
  in float) on the block friction and on the 0.91 / 0.98 air drags; `getFrictionInfluencedSpeed`
  only scales the walk speed when the friction is above 0.6. At their defaults all of this is the
  26.1 arithmetic bit for bit. Recorded in tick records' `attributes` (only where the version has
  them).
- **New blocks** (sulfur, potent sulfur, sulfur spike and the sulfur / cinnabar stone families: 28
  blocks, 2,493 states) and the sulfur cube; the shapes and properties of all 29,873 earlier states
  are unchanged.
- Vectors: `scenarios.jsonl.gz` adds 35 cases (`ScenariosRestitution`: bounciness against walls,
  floors, ceilings, while sneaking, on honey, with slow falling; slime ceiling, low drops, sneaking
  landings, slime with bounciness, a high bed drop; idle drops of 6–30 blocks onto a superflat
  slime floor until the bounce dies out (500 / 700 ticks), one with a tiny horizontal drift, and a
  20-block bed drop; friction and air drag modifiers; the new blocks). In the 20-block slime drop
  the landing at tick 286 moves 6.2e-5 (below the position threshold): the real client sends only
  `flying` with on_ground true, then a position at the bounce. `fuzz_restitution_seed1.jsonl.gz` (`Fuzz.withRestitution`, cases `…_x_r`, 100 × 60): the
  extras case plus the three attributes (bases, modifiers, packets during the case), the new and
  the bouncing blocks around the spawn, ceilings and drops. `entity_sizes.jsonl.gz`: cube mobs have
  a baby form in 26.2 and still their sizes (both are dumped).
- Data dumps (compared by name with 26.1): 34 entity size lines differ (e.g. the bee, the baby armadillo); tool rules of
  shears (new `shears_*_breaking_speed` tags; the `leaves` / `wool` mining tags are gone); the
  attribute registry has five new entries (ids shift); a new biome (`sulfur_caves`).

`fuzz --restitution true` generates the restitution stream for big runs.

## 26.3 (sixth version, protocol 777)

Run with `MC=26.3` (`versions/26.3.properties`: the unobfuscated 26.3 client jar, Java 25). Output:
`tests/golden/26.3/`, the same 35 files as 26.2. The 26.3 shim (`src/mc_26_3/…/Compat.java`, started from the 26.2 one)
carries the API seams 26.3 reshaped; the 26.1 / 26.2 shims keep the old shapes, so their output is
unchanged:

- authlib's `ServicesKeySet` left the `yggdrasil` package; `createPlayer` takes the player's
  `ItemActivation`; the chunk packet data is a stream-codec record that the chunk cache takes whole;
  `MoveVehicle` packets carry a `PositionAndRotation`; push reactions are renamed (`IMMOVEABLE`,
  `POPPED`); `hurtMarked` is `syncVelocity`; `blocksMotion()` is gone (the heightmaps read the
  `blocks_motion_in_heightmap` tag, which `voxel_shapes` records as `blocks_motion`); the world
  registry layer is `WORLD`; component patches hold a `Removed` marker instead of an `Optional`;
  signed chat packets take an `Optional` signature; recipes are a reloadable data-pack registry
  (`Compat.loadRecipes`: `ReloadableServerRegistries.reload`, then a `RecipeManager` over its
  lookup, as `ReloadableServerResources` does);
- `LocalPlayer.tick` ticks the first-person hands state, which asks the item models about swap
  animations, and breaking particles look their sprite up in the model manager: allocated
  stand-ins answer as for an item / block without a model (visual only).

What 26.3 changed in the game that the harness follows:

- **Tick order**: the player's packets left `LocalPlayer.tick`. `Minecraft.tick` calls
  `LocalPlayer.sendChanges` (player input, vehicle move or the movement packet) after the level's
  entities and block entities ticked (`Compat.afterBlockEntities`, before the border / time step).
- **Packets**: a teleport is answered by one `accept_teleportation` that echoes the position and
  rotation the client took (no extra `PosRot`; recorded as `pos` / `yaw` / `pitch` after the id);
  the arm-swing packet is gone (swinging sends nothing; an attack sends a hand-less `punch`);
  `use_item` success marks the item used and swings only for a `PREDICTED` source; relative entity
  moves carry `onGround | steps << 1` and a `VecDelta` (linear, or stepped: per step varint ticks
  and three chained short deltas), the rotation packet sends on-ground first;
  `entity_position_sync` carries a position path (linear or stepped) and no velocity.
  `entity_tracking` has 16 extra cases (24–39, `"stepped":true` on the case line) whose moves and
  syncs carry stepped paths 60 % of the time, mostly on living entities: a server sends them when
  a living entity bounced (`Entity.syncPosition`) between two sends of its update interval
  (`SteppedInterpolationTracker`), as a move packet (steps chained from the last sent position) or,
  when on-ground flipped or a delta is too big, as a position sync with absolute steps.
- **Entity interpolation**: every entity has a handler (`NO_OP` for those that follow packets
  directly); living entities use the new `SteppedInterpolationHandler` (steps from the type's update
  interval), boats / minecarts / displays a linear one (`entity_sizes` records `interpolation_kind`).
- **Furnace / brewing slots** (`clicks`): fuel = the `cooking_fuel` component; the brewing
  fuel slot = the `brewing_fuel` component; the ingredient slot = the synced `brewing_reagent`
  recipe property set; the three potion slots (and their shift-click route) = the synced
  `brewing_input` set or the `brewing_potion_inputs` item tag (before 26.3: potion, splash,
  lingering potion, glass bottle), recorded per item as `brewing_potion_input` (26.3 only). The
  brewing stand menu has 4 data slots (adds total brewing ticks and total fuel).
- **Digging** spawns breaking particles when a dig starts (they draw from the level's random); the
  dig cases skip states with an empty outline, which no player can target (vanilla throws there).
- **New content**: poplar wood set, concrete / wool slabs and stairs, straw bed, red shrub, shelf
  mushroom (state ids shift), the cushion entity (a sittable block-attached entity) and poplar boats.

Big runs (git-ignored `oracle/cache/26.3/`, replayed by the Rust large-fuzz test with
`--features oracle-cache,v26_3`): the 26.2 set with the same seeds and sizes, plus the two
cache-only mechanics above (only the cache covers them; no golden file exercises a glide start in
lava or a boat bubble column event):

```sh
for s in 12 13 14 15 16 17 18; do MC=26.3 oracle/run.sh fuzz --seed $s --count 5000 --ticks 100 --out "$PWD/oracle/cache/26.3/fuzz/physics_s$s.jsonl.gz"; done
# … s11 (2000), s19 (3000), --use-item s21 (2000); edges s31-32, extras s41 / --use-item s46,
# --restitution s131 / --use-item s132, --teleports s51-52 (5000 each); ext-fuzz elytra s61-62,
# riptide s71-72, entities s81-82, entities-large s91-95 (2000), nether s91-92, border s101-102,
# boats s111-112, minecarts s121-122; pistons-fuzz s71-75 (2000)
MC=26.3 oracle/run.sh ext-fuzz --mechanic elytra-lava --seed 63 --count 5000 --ticks 100 --out "$PWD/oracle/cache/26.3/fuzz-elytra/elytra_lava_s63.jsonl.gz"
MC=26.3 oracle/run.sh ext-fuzz --mechanic boats-bubble --seed 113 --count 5000 --ticks 100 --out "$PWD/oracle/cache/26.3/fuzz-boats/boats_bubble_s113.jsonl.gz"
```

## 26.4 (seventh version, protocol 778)

Run with `MC=26.4` (`versions/26.4.properties`: the unobfuscated 26.4 client jar, Java 25). Output:
`tests/golden/26.4/`, the same files as 26.3 (63 + `dialog_answers.txt`). The 26.4 shim
(`src/mc_26_4/`, started from the 26.3 one) carries the seams 26.4 reshaped; the 26.1 - 26.3 shims got
the same methods with the old shapes, and their goldens are unchanged:

- `ClientLevel` lost the debug-world flag and the seed; the listener cookie carries a `SuggestionBox`;
  `RegistryFriendlyByteBuf` holds a holder provider and an id provider instead of a `RegistryAccess`
  (`Compat.access`); menu slots name their `Slot.Section`; `AttributeModifier.Operation.BY_ID` is gone
  (`Harness.operation`); the creative screen clicks `SlotWidget`s, each with its own item mouse action
  (`Compat.creativeSlotClicked`, none: bundles are not modelled, as before);
- fluids: one type per liquid (`water`, `lava`) with `source` and `level` (1-8) properties instead of a
  source and a flowing type with `falling`; falling = not a source at level 8 (`Compat.falling`; the
  block-state to fluid mapping is the same as before);
- the login (RSA → X25519, see "net_crypto.jsonl.gz (26.4)") and the command tree (`Commands` builds a
  `SuggestionBox` / `ParseBox`; the client parses with `SuggestionBox.parse(…).signables()`) are new: 26.4
  has its own `NetCryptoDump` and `ChatSigningDump` in the shim set (the chat chains equal 26.3's).

What 26.4 changed in the game that the harness follows:

- **Explosions**: the knockback is an `add_entity_motion` sent before the explosion packet (see
  "Explosion cases").
- **Entity packets**: `entity_position_sync` carries the head rotation (`Compat.syncHeadRot`: half the
  living-entity syncs turn the head up to 60 degrees off the body; non-living entities send 0, their
  `getYHeadRot`); a stepped path (move or sync) carries a `start_immediately` flag after the step count
  (`Compat.startImmediately`, 30 %; a server sets it when the entity's velocity was pushed, and the client
  then drops the interpolation in progress). The stepped interpolation now spreads each step by its weight.
- **Experience orbs in lava** jump with a random seeded from the UUID's low bits xor the game time
  (`Entity.setSynchronizedRandomSeed`), so the `orb_lava` projectile case fixes and records both
  (`uuid_lsb`, `game_time`, as the fishing cases do); so does every `projectiles-fuzz` orb case
  with lava on 26.4 (values derived from the seed and index, not drawn from the case's random, so
  every other case is unchanged).
- **New cases** (only where the 26.4 blocks exist, appended after the older ones, so the earlier cases
  and the older versions' files are unchanged): `Scenarios264` in `scenarios.jsonl.gz` (brittle ice of
  every age and breaking under the player as block updates, packed ice bricks / snow bricks / chiseled
  packed ice floors and shapes, icicles, ice crystals, the Freezing effect as the server's
  `powder_snow` speed modifier, water and lava currents together, the thinnest flowing water, walking
  into a wall in water / lava without jumping, falls into water, lava and falling water, a fall through
  and a fall past a berry bush), two ice ball projectile cases.

`selftest`: two separate `golden` runs identical (63 of 63), `selftest-rerun` passes (1878 scenarios,
500 click and 300 creative click cases rerun in reverse order; 18 files replayed).

## Crosshair pick (1.16.5 and 26.1)

`SelectionDump` in both harnesses (`selection`, `rays`; both part of `golden`). Replayed by
`crates/ghast-physics/tests/pick.rs`; generated tables in `crates/ghast-data/src/generated/<v>/selection.rs`.

### `selection_shapes.jsonl.gz`

`voxel_shape` lines (own sid space, same fields as `voxel_shapes.jsonl.gz` plus `boxes` =
`toAabbs()` / `getBoundingBoxes()` in vanilla's order), then one `state` line per state:

| field | meaning |
|---|---|
| `outline` | sid of `getShape` / `getOutlineShape(level, pos, CollisionContext.of(player))`, empty hand, at (0, 64, 0) |
| `outline_empty_context` | only when the context-free outline differs (never so far; the pick always has the player's context) |
| `outline_holding_own_item` | only when it differs: the outline while the main hand holds the block's own item (scaffolding; 26.1 also light) |
| `interaction` | sid of `getInteractionShape` (26.1) / `getRaycastShape` (1.16.5) |
| `outline_base`, `offset_at_dump` | for outlines moved by the model offset (flowers, bamboo, 26.1 pointed dripstone, eyeblossoms, mangrove propagules): the unshifted shape (rebuilt from the `OffsetDoubleList` delegates) and the offset at the dump position |
| `position_independent` | the same shapes (or base) at a second position (3, 66, 5) |

Grass, ferns and tall plants have an offset model but an unshifted outline in both versions.

### `raytrace.jsonl.gz`

16 worlds × 200 viewpoints (seed 1). A `ray_world` line: `region` (inclusive box filled at random
density with random states: a uniform pick of all states except shulker boxes and moving pistons,
mixed with a list of partial / special shapes), `blocks` (`[x, y, z, state id]`, air omitted),
`states` (id → name, so readers can check ids), `entities` (4–21 client-side entities of varied
types: `id`, `type`, `bb`, `pick_radius`, `pickable` = the pick's predicate; listed in the level's
iteration order, which the pick follows). A `ray` line: `feet`, `yaw`, `pitch`, `pose`,
`eye_height`, `held` (main-hand item or null), `bb` (player box), `eyes`, `view`, and:

- 26.1: `old` (xo/yo/zo; the eye is `lerp(1, old, pos)`), `block_range` / `entity_range` (attribute
  values, randomised incl. 0 and the clamp at 64), `clip` = `Entity.pick(max(ranges), 1, false)`, and
  `pick` = `LocalPlayer.raycastHitResult(1.0F, player)` (what `Minecraft.pick` stores);
- 1.16.5: `reach` (random, incl. 4.5 / 5.0) with `pick` = `Entity.raycast(reach, 1.0F, false)`, and
  `creative` with `target` = the crosshair after the real `GameRenderer.updateTargetedEntity(1.0F)`
  (reach 4.5 / 5.0, entity reach 3 / 6).

Hit objects: `type` (`block` / `miss` / `entity`), `location`, and `block`, `face`, `inside` for
block results or `entity` (id) for entity results. About 45 % of the viewpoints aim at an entity
(15 % of those stand inside it); 25 % of entities overlap the previous one. 1.16.5 appends four
riding worlds: the player rides a boat (sometimes with a zombie as second passenger) or a pig; their
entities carry `same_root` (`getRootVehicle()` equal to the player's), 70 % of their rays start
from the seat (half aimed at the vehicle or its other passenger) and the head yaw is set to the yaw
(a passenger's view vector reads the head yaw).

Cached sets: `rays --seed 2..6 --worlds 100 --rays 400 --out cache/<v>/rays/…` (200k rays per
version, ~75 MB each), replayed with `cargo test -p ghast-physics --features oracle-cache --test pick`.

Findings (both versions, bit-identical in the replay): the block traversal, `VoxelShape.clip`,
`AABB.clip` and the entity loop are the same code in 1.16.5 and 26.1; 26.1.2 gives the same
selection and raytrace dumps as 26.1. The 26.1 eye position interpolates even at partial tick 1
(`xo + 1 * (x - xo)`, not always `x`); 1.16.5 does not. A hit inside a shape's first test point is
`from + (to - from) * 0.001` facing against the ray. In 26.1 a hit beyond the block range (or an
entity beyond the entity range) becomes a miss at that point.

## `items.jsonl.gz` (26.1): item and dig facts

`ItemDump` (`items`, part of `golden`), from the live registries with the harness's real tag load.
`item` lines: `id`, `name`, `max_stack_size`, `max_damage`, `food` (`nutrition`, `saturation`,
`can_always_eat`), `block` (a `BlockItem`'s block), `tool` (the default `minecraft:tool`: `rules`
with `tag` or `blocks`, optional `speed` / `correct_for_drops`, `default_mining_speed`,
`damage_per_block`, `can_destroy_blocks_in_creative`), and the rule logic's result through the real
stack on every block's default state (`speed_blocks`: speed ≠ 1 per block id, `correct_blocks`).
`tag` lines: each block tag a tool rule names, resolved (`blocks` = ids). `block` lines: `id`,
`name`, `destroy_time`, `requires_correct_tool`, `differing_states` (states whose destroy time or
correct-tool flag differ from the default state: none in 26.1), `item` (`Block.asItem`).
Generated into `crates/ghast-data/src/generated/v26_1/items.rs`; cross-checked with
minecraft-data (ids, names, stack sizes, durabilities, hardness: all equal) and, in tests, with the
Mojang item-component report when `.cache/mojang/26.1.2` is present.

## `dig.jsonl.gz` (26.1): block breaking through the real client

`DigDump` (`dig [--seed --count]`, part of `golden`: 3000 cases, seed 1). Per case a random block
state (80 % with destroy time ≤ 5), held item (empty / a tool / any other item), and conditions:
`mining_efficiency`, `block_break_speed`, `submerged_mining_speed` attribute bases, haste / conduit
power / mining fatigue amplifiers (`-1` = none; added as `handleUpdateMobEffect` does), eyes in
water (water blocks around the player, fluid tracker updated), on ground, creative. Recorded:
`destroy_speed` (`Player.getDestroySpeed`), `correct_tool` (`hasCorrectToolForDrops`), `progress`
(`BlockState.getDestroyProgress`), and `first`: the dig driven like `Minecraft.handleKeybinds`
(`startDestroyBlock`, then `continueDestroyBlock` in the start tick and once per later tick, up to
2000 calls) with `result` (`instant` = the start packet broke it, `ticks` = `STOP_DESTROY_BLOCK`
went out on call `calls`, `none` = not within the limit) — and, for 15 % of the cases that
finished, a second dig of the same block right after (the client's 5-call destroy delay). Level
events (break particles / sounds) are no-ops in this dump (they need the renderer's models).
Replayed by `crates/ghast-data/src/v26_1/tests.rs` (`dig_matches_the_client`); a 40k-case run
(seed 2) also matched.

## `held_dig.jsonl.gz` (26.x): held buttons, turning, and the packets they send

`HeldDig` (`held-dig`, part of `golden`, last: it leaves the client's attack state and the 26.1 /
26.2 renderer stubs set): 26 hand-written cases and 240 random ones (seed 1, 60 ticks each). The
world: a stone floor at y 63 and three target blocks around the player at (0.5, 64, 0.5) — A (1, 65, 2)
with its north and west faces in view, B (−1, 65, 2), C (0, 67, 1) seen from below; the three attack
cases add a zombie at (0.5, 64, 2). Each tick sets a look at a point on one of those faces (random
cases: jittered), at the zombie, or at the sky, and the attack / use
buttons (`keys`: `attack`, `use`). Per tick, after the tick's server packets and the usual movement
part of `Minecraft.tick`'s start (`gameMode.tick`): the real `Minecraft.pick(1.0F)`, then the tail of
`Minecraft.handleKeybinds` written out — a hotbar key followed by the game mode's slot sync (what
ghast's `select_slot` promises; vanilla alone sends it at the next sync), the swap and drop keys
(drop: 26.1 / 26.2 `LocalPlayer.drop` and its swing, 26.3 `MultiPlayerGameMode.dropItem`), the attack
clicks (real `startAttack`), the use clicks and the held use (real `startUseItem`), the held attack
(real `continueAttack`), then the miss delay counts down. Then the player tick as everywhere.

Header and tick records are the scenario format (`scenarios.jsonl.gz`), with two additions. Events
(`input.events`): `{"type":"wire","name":<official packet name>,"hex":<body>}` — a server packet
(`block_update`, `container_set_slot`, `set_held_slot`, `player_position`, `game_event`,
`player_abilities`, `add_entity`) that the real `ClientPacketListener` handles before the tick; `{"type":"hotbar",
"slot":n}`; `{"type":"drop"}`, `{"type":"swap"}` (key presses); `{"type":"clicks","n":n}` — n clicks
of the attack button between the ticks besides its held state (`KeyMapping.clickCount`, which
`consumeClick` hands out; cases `attack_mob_clicks`, `attack_mob_clicks_creative`: several attacks
in one tick, misses whose delay holds back the rest). Each tick record carries `wire`:
every packet the client sent in that tick as `[official name, body hex]`, in order (bodies from the
packets' own stream codecs). Faked: crack particles of the held dig (dropped; 26.1 / 26.2 get a
stand-in model manager and block colours for their constructor) and the first-person item renderer
(26.1 / 26.2 `itemUsed`). Replayed through the engine by
`crates/ghast-client/src/engine/tests/modern_dig.rs` (`held_dig_matches_the_oracle`, per version).

## `cooldowns.jsonl.gz` (1.12.2, 1.16.5, 26.x): item cooldowns

1.12.2 / 1.16.5: `Combat.cooldownGolden` (`cooldowns`, part of `golden`), 11 cases in the attack
format of `attacks.jsonl.gz` (setup: the held stack in hotbar slot 0, an optional off-hand stack,
health and food; per tick the keys — the use key over given tick ranges, standing still at pitch
10 (the air ahead) or 70 (the floor within reach) — and the server packets of that tick:
`set_cooldown`, slot updates, entity status). Compared: the packets sent, the velocity and the
hands. Cases: held ender pearls, the server's pearl cooldown echoed the tick after each throw,
snowballs in the off hand while the pearl cools down, creative, pearls clicked on the floor, server
cooldowns on snowballs set / replaced / removed mid-hold and on another item, chorus fruit, a
disabled shield, a block item on a cooldown, and stone held on the floor without one (one placed
ahead, then its north face clicked: the block would go into the player, refused without a swing;
1.8.9 has the same case as `use_block_into_player` in `item_use.jsonl.gz`).

26.x: `Cooldowns` (`cooldowns`, part of `golden`), in the `held_dig.jsonl.gz` format (its world,
keys and `wire` events; the stacks are `container_set_slot` events with their components), with
two more fields per tick record: `cooldowns` — the player's `ItemCooldowns` after the tick,
`[[group, ticks left, duration], ...]` sorted by group (`endTime − tickCount`, `endTime −
startTime`) — and `hands` — `[main, off]`, each `[item id, count]` or `null`. Cases (32 on 26.1 /
26.2, 33 on 26.3 / 26.4):

- the client's `use_cooldown` after an instant use: held ender pearls, the server's pearl echo,
  snowballs in the off hand, pearls clicked on a block, wind charges, a custom group two items
  share (hotbar switches, the server's removal of the group), a component without a group, a
  removed component;
- server `cooldown` packets: snowballs mid-hold (set, replaced, removed, another group), a disabled
  shield (with entity event 30), a block item;
- a finished use: chorus fruit finished by entity event 9, with and without the server's cooldown;
- goat horns (`InstrumentItem.use`, the instrument's `use_duration` as the horn's own cooldown):
  a registry instrument (7 s, re-pressed while it cools and after), the item's default instrument,
  a horn whose `instrument` is removed (the use fails, the off hand throws), an inline instrument of
  2.5 s, a horn whose `use_cooldown` names a group (the group cools down, for 7 s), and on 26.3 an
  inline 0 s instrument (no cooldown);
- releases (`ItemStack.releaseUsing`: the stack's `use_cooldown` when the item's `releaseUsing`
  answers true on the client): a bow drawn 1 – 4 ticks with arrows in the hotbar (3 is the first
  that counts), a bow without arrows in survival and in creative, a spyglass (always), a crossbow
  released uncharged and charged by a server slot update mid-draw (before and after its 25-tick
  charge), a trident without riptide (never: its throw is the server's);
- Quick Charge I – III crossbows (`CrossbowItem.getChargeDuration`: 20, 15, 10 ticks), each
  charged by a server slot update mid-draw and released one tick before, at and one tick after
  its charge;
- block items whose block would overlap an entity (`BlockItem.canPlace` → `Level.isUnobstructed`:
  `FAIL`, the packet without a swing): stone on the floor under the player's feet (looking
  straight down) and on a cell the zombie stands in (`HeldDig` aims `FLOOR`, `B_E`), each then
  placed on a free cell;
- right clicks on the zombie (`HeldDig` aims `MOB`) with a named name tag on cooldown (appended
  last, 3 cases): the server's `name_tag` cooldown held through
  its end, stone in the main hand with the tag on cooldown in the off hand (the server removes it
  mid-hold), a tag whose `use_cooldown` names a group (the item's own group changes nothing, the
  group does). 26.4's `MultiPlayerGameMode.interact` answers `PASS` after the interact packet for a
  hand whose stack is on cooldown (no `Player.interactOn`; the item use in the air follows); up to
  26.3 the tag still answers `SUCCESS`.

Replayed through the engine by `crates/ghast-client/src/engine/tests/combat_legacy.rs`
(1.12.2 / 1.16.5) and `modern_dig.rs` (`cooldowns_match_the_oracle`, which also compares the
cooldowns and hands each tick).

## `fishing_pull.jsonl.gz` (1.12.2, 1.16.5, 26.x): a bobber's pull on our player

Entity status 31 of a fishing bobber hooked to our player (the server reeled it in): the client
adds a tenth of the way from the bobber to its owner to our velocity (`pullHookedEntity` /
`FishingHook.pullEntity`). 1.12.2 / 1.16.5: `Combat.pullGolden` (`fishing-pull`, part of
`golden`) in the attack format; 26.x: `FishingPull` (`fishing-pull`, part of `golden`, last) in
the `held_dig.jsonl.gz` format with `forward` / `sneak` keys. Four cases each: player 100 six
blocks ahead casts bobber 101 at tick 2 (spawn and its hooked-entity data in one tick), the
status at tick 6 and 14 standing, at tick 8 walking toward the angler and sneaking, and a bobber
hooked to the angler itself (no pull). Replayed by `combat_legacy.rs` (bobbers' drawn positions
not compared: their client copies follow what they hooked) and `modern_dig.rs`
(`fishing_pull_matches_the_oracle`).

## `place_dig.jsonl.gz` (1.12.2): a block placed and dug right after

`PlaceDig` (`place-dig [--out FILE]`, part of `golden`), in the format of `attacks.jsonl.gz` and through
its machinery (`Combat`: the real key dispatch, crosshair and interaction manager). The player stands on
a stone floor with dirt in the hand, clicks the floor, and the attack button goes down on the new block.
47 cases: `place_dig_{still,turn,walk}_gap{0,1,2}[_late,_unanswered]` (ticks between place and dig; the
server's block and slot updates before the next tick, three ticks after the place, or never),
`place_dig_still_at{18..22}_gap{0,1,2}` (the place tick against the standing client's position packet in
tick 21), `place_dig_still_confirm` (a window confirmation to answer in between), `_use_held` (the use
button stays down), `_creative`, `_again` and `_again_held` (dug through, placed and dug again, the
attack button released or down all the time). Without a movement packet of its own the 1.12 client
writes nothing but the swing between the two (Grim compatibility case 15 in the `ghast-client` README).
Replayed by `combat_legacy.rs` (`a_dig_right_after_a_place_matches_the_oracle_1_12_2`,
`a_standing_client_is_silent_between_place_and_dig_1_12_2`).

## `entity_click_table.jsonl.gz` / `entity_clicks.jsonl.gz` (26.x): right clicks on entities

`EntityClicks` (`entity-clicks [--per-type N] [--table FILE] [--out FILE]`, part of `golden`;
`entity-clicks-probe` checks the dim list). What the real client answers to a right click on an
entity — `MultiPlayerGameMode.interact` (the interact packet, then `PASS` for a spectator, else
`Player.interactOn`: the entity's `interact`, then the stack's `interactLivingEntity`) — and the
packets `Minecraft.startUseItem` sends for it.

**The table.** For every registered entity type whose fresh client copy (`EntityType.create`, a
`RemotePlayer` for players) is pickable — skipped types are listed in the header with the reason —
the answer for every item (registry order without air, default components, count 1), a name tag
with a custom name and the empty hand, in every combination of the type's relevant *dims*. A dim is
a piece of state the answer may read, set on the copy before the click: the hand (main / off), the
sneak key (`Input.shift`), a golden dandelion in the other hand, entity data entries through their
accessors (baby, age locked, tame and owner — the player, another uuid —, horse tame flag, chest,
sheep sheared / wool colour against the held dye, collar colour against the held dye, health full /
half / 0, sleeping, item frame item, armor stand marker, interaction response, allay dancing /
duplication, ocelot trusting, bogged / snow golem shearable, piglin dancing / charging, panda on
its back / sitting, mooshroom variant, armadillo state, sulfur cube fuse), equipment (saddle, body,
main hand, off hand: an item the slot takes), riders (0 – 2 markers), the leash holder (none, the
player, a knot, another player) and weakness on a zombie villager. A dim is relevant when changing
it alone changes an answer: first from random states, then (closure) from every combination of the
dims found, with every item whose answers differ in the table as a probe; then random states and
items are checked against the table (3000 per type) and a failing state joins the samples and the
table is built again. An answer is `<result>|<stack>`: `pass`, `fail`, `consume` (a success without
a client swing) or `swing` (`SwingSource` `CLIENT` on 26.1 / 26.2, `PREDICTED` on 26.3); `none`,
`take` (one item less), `into:<item>` (the stack became that item). Lines: a header (`outcomes`,
`item_ids`, `item_names`, `dyes`: items with a `dye` component and its colour, `name_tag`,
`skipped`), then per type `name`, `id`, `max_health`, `dims` (kind, entity data index, mask,
the fresh copy's value), `states` (state → row, mixed radix, the first dim fastest) and `rows`
(`default` outcome, `empty`: the empty hand's, `except`: `[item index, outcome]`). Rendered into
`crates/ghast-client/src/interact/modern/v26_*.rs` (`GHAST_BLESS=1 cargo test -p ghast-client
--lib interact::modern`; the test fails while they differ).

**The cases.** Per table type 16 cases (8 for types that never consume a click), seed fixed: a
fresh `Harness.Run` on a stone floor (game mode survival 84 %, creative, adventure, spectator), the
player at (0.5, 64, 0.5); the entity spawned 1.6 blocks or more ahead with real packets
(`player_info_update` of the player itself and of a clicked or leash-holding player,
`add_entity`, `set_entity_data` / `set_equipment` with the state of random dims set on a template
copy, riders' `add_entity` + `set_passengers`, `set_entity_link`, `update_mob_effect`) and the hands
as `container_set_slot` (items from the type's interesting ones, random ones and none; random counts
and damage). One tick with the sneak key as drawn, the look at a random point in the box, then the
real `pick(1.0F)` and `startUseItem` (cases whose pick misses the entity, and items whose use opens a
screen the harness lacks, are dropped). Record: `k`, `entity`, `mode`, `sneak`, `look` (the click's
look, set after the tick), `tick_look` (the tick's look: the head yaw the pick of an attack-range
item reads, `getHeadLookAngle`), `dims`, `held` / `after` (`[item, count, damage, named]` per
hand), `packets` (clientbound, in order) and `sent` (the click's serverbound packets, `[official
name, body hex]`). Replayed through the engine by
`crates/ghast-client/src/engine/tests/modern_clicks.rs` (`entity_clicks_match_the_oracle`, per
version), which tells differences of the entity's answer, of the crosshair pick (spears
included) and of the item's own use in the air that follows a click the entity passed; all
must be none.

## `attacks.jsonl.gz` (26.x): left clicks on entities

`Attacks` (`attacks`, part of `golden`, after `cooldowns`), in the `held_dig.jsonl.gz` format (its
world, key handling and `wire` record) with targets spawned in front of the player and held items
that change an attack. 30 hand-written cases and 160 random ones (seed 1, 40 ticks each):

- sprint attacks with the bare hand on another player (`player_info_update` + `add_entity`), a
  zombie, a boat, a minecart, an end crystal and an armor stand (whether the client counts the hit
  as landed: the 0.6 motion scale and the sprint stop show in the movement packets); weak hits
  (below 0.9 strength), full ones with a sword, an axe, a stick; creative; spectator (the
  `spectate_entity` / `spectator_action` packet, also at the sky);
- the held attack key on an entity, then onto a block (a dig) and the sky (its abort);
- misses at the sky (the 10-tick miss delay, queued clicks held back; creative: none);
- held item changes: hotbar keys to the same item and to others, a server count change;
- attacks while eating (dropped); an entity in front of a block and a block in front of an entity;
- spears (`iron_spear`, `wooden_spear`, `netherite_spear`, `stone_spear`, `golden_spear`): clicks
  before the attack charge is full (nothing), the stab (`player_action` `STAB`, 26.1 / 26.2 with
  the swing), the held key (no dig), the crosshair along the attack range (2 – 4.5 blocks, the
  margin, creative reach, the velocity along the look), a held use, a switch to a sword.
- after the random cases: `player_spectator_through` (a spectator sprint-flying into and through
  the target player for 24 ticks).

The random cases draw the target (player, zombie, pig, boat, minecart, end crystal, armor stand)
1.6 – 6.1 blocks ahead, items for three hotbar slots (hand, swords, an axe, a stick, dirt, spears,
a trident, a mace), walking / sprinting, the held key, clicks, looks, hotbar keys and creative.
Held-item changes come with the server's `update_attributes` (the attack speed with the item's
main-hand modifier); game mode changes with our tab-list entry's mode (`player_info_update`, as a
server sends it: `isCreative` reads it). Each run's player gets its spawn yaw as the head yaw
(`LivingEntity`'s constructor draws a random one, which the teleport keeps until the first
`aiStep`; an attack-range pick in the first tick would read it).

Each tick record adds `atk`: `[attackStrengthTicker, missTime]` after the tick, and `hit`: the
crosshair of the tick's key handling (`"e<id>"`, `"block"`, `"miss"`). Replayed through the
engine by `modern_dig.rs` (`attacks_match_the_oracle`): every packet, the ticker and miss delay,
and the crosshair on the ticks the engine picks (a button down).

## `item_attacks.jsonl.gz` (26.x): attack attributes and components of held stacks

`ItemAttackDump` (`item-attacks`, part of `golden`). First line `{"type":"base",
"attack_damage","attack_speed"}`: the real player's base values. Then per item of the registry
(its default stack) `{"type":"item","id","name","modifiers":[{"attribute","op","amount","id"}…],
"attack_damage","attack_speed","delay","attack_range","minimum_attack_charge","piercing"}`: the
modifiers `ItemStack.forEachModifier(MAINHAND)` hands out (in its order), the player's attribute
values with them added as transient modifiers (removed again after), the client's
`getCurrentItemAttackStrengthDelay` with them, and the stack's `attack_range` (six floats: min /
max reach, min / max creative reach, hitbox margin, mob factor; `null` without one),
`minimum_attack_charge` (0 without one) and whether it has a `piercing_weapon`. Then
`{"type":"stack","name","wire", …}` lines with the same fields for stacks with a component patch
(`wire`: `ItemStack.OPTIONAL_STREAM_CODEC`): custom `attribute_modifiers` in several slot groups,
an empty list, a removed component, a multiplying modifier, two additive ones on one attribute,
and spears (and a sword) with patched attack components. The item lines are generated into
`ghast-data` (`generated/v26_*/attack.rs`, `item_attack`; `ghast-codegen-data` checks base +
modifier against the values) and replayed by `crates/ghast-data/tests/oracle_attack.rs`; every
line by `crates/ghast-inventory/tests/oracle_attack_26.rs` (`Stack::attack`, the delay,
`modern::attack_range` / `minimum_attack_charge` / `piercing_weapon`).

Faked or fixed: the level (stone), the server (nothing answers), the renderers. Client state no
packet carries keeps its fresh value: a boat's time out of control (0), a furnace minecart's fuel
(0), brain memories (a piglin admires nothing yet), the player's permission level (0: no command
block minecart screen), a mooshroom's stew effects, the weather (a panda is never scared),
`ageLockParticleTimer`, the ocelot's distance (under 3 blocks), a wolf's body armor damage (none).

## `place.jsonl.gz` (26.1, 26.2): right clicks on blocks and the server's answer

`PlaceDump` (`place [--seed --count]`, part of `golden`: 6000 random cases, seed 1, then every
full-cube state clicked once on its top and once on a side with a stone item, then every block
item whose block has only an `axis` property placed on each face of stone). The real client's
`MultiPlayerGameMode.useItemOn` (main hand) on a flat stone pad with the player at
`(0.5, 64, 0.5)`. Per case: `clicked` / `face` / `hit`, `clicked_state` and `target_state` (the
block next to the clicked face; air, water, lava or any non-air state), `held` item and `count`
(none, a single-state full-cube block item, any block item, any other item), `sneaking`, `mode`
(game mode), `player`; the outcome `result` (`InteractionResult` class), `sequence` (the
`use_item_on` packet's sequence relative to before), `count_after`, and `changed`: every position
the prediction changed, from the level's `BlockStatePredictionHandler` records, as
`[pos, state now, server state remembered]`. Then the server's answer: `answer` `ack` (only
`handleBlockChangedAck`), `update` (`setServerVerifiedBlockState` of the target with `update`, then
the ack) or `accept` (the client's own state, then the ack), with the player moved down by `moved`
first; `clicked_after`, `target_after` and `player_after` (`ClientLevel.syncBlockState` may move
the player back). The oracle level has no block entities (a chunk section write), so blocks whose
right click reads their block entity answer as if it were missing. Replayed by
`crates/ghast-client/src/engine/tests/predict.rs` (`place_golden`): every placement the client
predicts must be vanilla's, and the states and position after the answer must match.

## `block_use.jsonl.gz` (26.x): what the clicked block itself answers

`BlockUseDump` (`block-use`, part of `golden`). The real client's `MultiPlayerGameMode.useItemOn` on
a block in the air (its block entity is there, as the client makes it), with every item cooling
down, so that only the block's `useItemOn` / `useWithoutItem` answers and the item's own `useOn` does
not run. Answers are letters: `S` success with the client's swing, `s` success the server swings
for, `C` consumed without a swing, `E` consumed and the item's use started, `P` passed, `F` failed,
`X` the client threw (in no line so far). Every block whose class overrides one of the two methods:

- `block`: `states` (up to 24 of the block's), `hits` per state (`[face, u, v]`, the point
  `((u + 0.5) / 16, (v + 0.5) / 16)` on the face), then per situation a list with one string per
  held item (nothing, stone, stick, bone meal, ink sac, honeycomb, oak hanging sign, iron axe, flint
  and steel, lava bucket, glowstone, white candle, book, dandelion), one letter per state. The
  situations: `main` hand, `off` hand, `hungry` (food 10, else 20), `adventure`,
  `fuel_in_off_hand` (glowstone there), `under_water` (a water source above);
- `items`: one letter per item id from 1 for a `state` (one block per class, its default state and
  the one with the highest age, level, charge, ... ), the north face clicked in the middle;
- `replaceable`: `1` per block whose default state a clicked stone takes the place of;
- `food`: without the cooldown, the block items that can be eaten and the two that go on water, one
  letter per block (its default state clicked on `face`), `hungry`, not hungry (`main`) and `planted`
  (hungry, farmland below the clicked block, stone above it);
- `toggle`: an empty hand on every state of an oak, copper and iron door (with its other half) and
  trapdoor and of a fence gate, the player at six yaws: the states of the clicked block, the one above
  and the one below `before` and `after` the click, as the client predicts them.

Not in it: block entities with data (a waxed sign, click commands), the server's campfire recipes,
stacks with components of their own (a water bottle on a cauldron), a wire with neighbours. Replayed by
`crates/ghast-client/src/engine/tests/block_use.rs`.

## `item_use.jsonl.gz` (26.x): what the held item does to the block

`ItemUseDump` (`item-use`, part of `golden`). The same call as above without the cooldown, so the
item's own `useOn` runs after the block passed, on a block in the air. Letters as above (`C` stands
for the brush's use too), the changes are the client's own, read before the server's answer:

- `facts`: one digit per state id: `sturdy_up` (`isFaceSturdy(UP)`), `light_down`
  (`propagatesSkylightDown`); one per block id: `burns` (`FireBlock.canBurn`, not waterlogged);
- `states`: up to six states of every block, the columns of the `blocks` lines;
- `blocks`: an iron hoe, shovel and axe, honeycomb, flint and steel, a fire charge, bone meal, shears,
  a brush, an eye of ender: one letter per state and `changes` (`[column, dx, dy, dz, state]`).
  `situation`: the face clicked (`up`, `down`, `east`), or `up` with stone above (`covered`), in the
  off hand (`off`), with a shield there (`shield`, `shield_sneaking`), in `adventure` mode;
- `items`: one letter per item id from 1 for a `state`, and that of a water bottle with the block
  after it;
- `scene`: 5000 random surroundings by a seed each: plants and their ground, growing columns, things
  that burn, portal frames (whole or not), copper doors, chests and soils, water. `blocks` and
  `changes` are `[cell, state, ...]` of the 9 x 9 x 9 cells around the clicked block (x fastest, then
  z, then y), `used` the items the client took from the stack of 16.

Not in it: entities in the way, glow lichen's spreading is there but not ported. Replayed by
`crates/ghast-client/src/engine/tests/item_on.rs`, which leaves out the changes of blocks that only
follow their neighbours (a sampled stair or fence that takes the shape it has alone).

## `place.jsonl.gz` (1.8.9): right clicks on blocks through the real use key

`PlaceDump` (`oracle/run.sh place [--seed N] [--count N]`, in `golden` with 4000 cases; a
cached run of 30000 at `cache/1.8.9/place/`). First one facts line per block item: `{"type":
"item","id","block","class","meta":[getMeta(0..15)]}`, then one per item: `{"type":"use","id",
"class","own"}` (`own`: its class has its own use on a block). Per case the area x -4..4, y 63..69,
z -2..6 is rewritten (nothing a case placed survives into the next): a stone floor at y 63, the clicked block at
(0, 64 or 65, 2) from a palette (full cubes, slabs, stairs, fences, snow layers, plants, torches,
activated blocks such as chests, furnaces, doors, levers, fluids), the block next to the clicked
face (air, a fluid, a replaceable plant or snow layer, a solid block) and random blocks around
it; the player near it (a quarter of the cases close to the spot the block would go to), looking
at a random point of a random face, sneaking or not (`input.sneaking`), in a random game mode,
with a random stack in a random hotbar slot (block items of every kind with valid variants,
items that place or use blocks, other items, nothing). Real: the crosshair
(`GameRenderer.updateTargetedEntity`), `MinecraftClient.doUse` (`onRightClick`: the block's
`onUse`, `BlockItem.canPlaceItemBlock`, the `block_place` packet, the item's `use` on the client
world; the swing; the emptied slot; the fallback `interactItem`), after the slot sync. Faked:
the game renderer and its held item renderer are allocated (the use key only resets their equip
progress), particles are silent. Lines: `{"case","mode","sneaking","pos","yaw","pitch",
"selected","held","blocks":[[x,y,z,raw]…],"target":{"type","pos","face","hit"}|null,
"packets":[…],"changed":[[x,y,z,before,after]…],"held_after","slot_after"}`; packets `p` + the
`block_place` body, `o:` + any other packet's class. Replayed through the engine by
`crates/ghast-data/tests/oracle_place.rs` (the rules of `ghast_data::v1_8::place` for the
client's own crosshair target).

Before each click the 1.8.9 and 1.12.2 dumps make the world query the client's last tick made
(`Entity.move`: `doesBoxCollide` for the player's box stretched by the on-ground gravity step,
whose collision code leaves 1.8's shared block bounds as a tick does), then the real crosshair
update, then the use key. 1.12.2's output is the same with or without it (its boxes no longer
live in the block); 1.16.5's collision shapes are pure, so its dump has no such step. Known
1.8.9 deviations that stay: the shared bounds of a block type also carry what earlier queries
anywhere (other cases, other entities) left, so the box `canBlockBePlaced` tests for stairs,
fences, walls, panes, bars, ladders, anvils and chests near the player is not decided by the
blocks around the click (the rules answer `None` there); mushrooms need the light level.

### 1.12.2: `place.jsonl.gz`

The same `PlaceDump` over the 1.12.2 client (`MC=1.12.2 oracle/run.sh place`, 4000 golden
cases, a cached 30000 at `cache/1.12.2/place/`): `doUse` per hand (main, then off hand: the off
hand holds a random item in 15 % of the cases, `"offhand"` / `"offhand_after"`), the palettes
add 1.9 - 1.12 blocks and items (end rods, purpur, observers, shulker boxes, concrete, shields,
boats...). The `use` facts read the 1.12 `Item.use(player, world, pos, hand, face, x, y, z)`.
In 1.12 `HandSwingC2SPacket` is the arm swing and `SwingHandC2SPacket` the use of an item in
the air. Both versions clear the area's block entities per case.

Focused cases (1.12.2 and 1.16.5): after the `count` random cases come `count / 4` more (golden
4000 + 1000; the earlier lines stay byte-identical), each with a random food level (`"food"`,
0..20) and, in 60 % of the cases each, the clicked block and the held item from a focus palette:
1.12.2 cake (0, 3, 6 bites) and cauldrons (levels 0-3) with buckets, bottles, potions, banners,
leather armor and food; 1.16.5 cake, cauldrons, bells (every attachment), sweet berry bushes,
flower pots (empty and potted), redstone ore, beehives and bee nests, lecterns, respawn anchors
and composters at several levels, held with the items they read and the place-rule gap items
(doors, beds, rails, trapdoors, gates, torches, signs, skulls, levers, buttons, ladders, tripwire
hooks). The 1.12.2 dump clears the armor slots per case (focused cases equip armor).
`crates/ghast-data/tests/oracle_place_1_12.rs` / `_1_16.rs` read the food level as the hands do
(an invulnerable player: 1.12.2 never eats, 1.16.5 always may).

### 1.16.5: `place.jsonl.gz`

`MC=1.16.5 oracle/run.sh place` (4000 golden cases, a cached 30000 at `cache/1.16.5/place/`):
the same scenario with 1.16.5 blocks and items, states as 1.16.5 state ids. Real: the crosshair,
`MinecraftClient.doItemUse` (per hand `interactBlock`: the block's `onUse`, the stack's
`useOnBlock`; then `interactItem`). A sneaking player gets the crouching pose (its eyes and box,
as a tick of sneaking gives). Faked: the area is written straight into the chunk sections (no
light, no neighbour updates), clicked blocks with a block entity get a fresh one, the game
renderer is allocated, the particle manager is silent. Items that open a screen on use (the
writable book) are left out. The `use` facts tell whether an item's class overrides
`useOnBlock`. Every packet is recorded with its body.

## Dig vectors (1.8.9, 1.12.2, 1.16.5)

`DigDump` in each harness (`dig-facts`, `dig [--seed --count]`, both in `golden`), the 26.1 dump's
counterpart through `ClientPlayerInteractionManager.attackBlock` (start; an instant break happens
here, without a stop packet) and `updateBlockBreakingProgress` (in the start tick and once per
later tick; `STOP_DESTROY_BLOCK` when the progress reaches 1, then a 5-call cooldown).

`dig_facts.jsonl.gz`: `block` lines (`id`, `name`, `strength` (1.8 / 1.12) or `hardness` (1.16.5),
`no_tool_needed` (1.8 / 1.12: the material's Legacy Yarn `doesBlockMovement`, MCP
`isToolNotRequired`) or `requires_tool` (1.16.5 `isToolRequired`), `differing_states` (1.12 / 1.16.5:
states where they differ from the default state; none)); `item` lines (`id`, `name`,
`speed_blocks` = blocks where the real stack's mining speed multiplier is not 1, `effective_blocks`
= blocks it harvests (`isEffectiveOn` / `method_11396` / `isSuitableFor`), `differing_states`).

`dig.jsonl.gz` (3000 cases each): block (1.8 / 1.12 `raw` = id << 4 | meta, 1.16.5 `state`),
`held` / `held_id`, `efficiency` level (enchanted stack), `haste`, `mining_fatigue` (1.16.5 also
`conduit_power`) amplifiers, `eye_in_water` (water blocks at the eyes; the game's own test),
`aqua_affinity` (enchanted helmet), `on_ground`, `creative`; `mining_speed`, `effective_tool`,
`progress` and `first` as in the 26.1 dump. Replayed by `crates/ghast-data/tests/oracle_dig.rs`.

## `hashed_stacks.jsonl.gz` (26.1): item stack wire bytes and the client's `HashedStack`

`HashDump` (`hashed-stacks`, in `golden`). Since 1.21.5 the container-click packet carries
`HashedStack`s instead of stacks: item holder, count, and a `HashedPatchMap` of the stack's
component patch: per added component a 32-bit hash (`ClientPacketListener`'s generator: the
component's codec encoded with CRC32C `HashOps` in the synced registry context), and the set of
removed component types. Lines:

- `registry`: `name`, `entries` (every registry the client holds, names in id order: the holder ids
  in the bytes resolve through these; enchantments, banner patterns, trim materials, variants, ...).
- `stack` (4000): `k`, `item`, `item_id`, `count` (1–5000), `wire` (hex of
  `ItemStack.OPTIONAL_STREAM_CODEC` as the server writes it), `added` (sorted by component name:
  `component`, `id` (data component type id), `hash` (signed int, as the packet carries it),
  `json` (the value through its codec with registry ops, for debugging)), `removed` (component type
  names), `hashed_wire` (hex of `HashedStack.STREAM_CODEC`, what the click packet would carry). The
  stack is decoded from `wire` first and hashed as the client would see it.
- `component_type` (every type): `id`, `name`, `transient` (no codec, never in a patch:
  creative_slot_lock, additional_trade_cost, map_post_processing), `values` (pool size) by source
  (`from_defaults` = some item's default value, `from_generic` = a generic JSON value or a registry
  entry name the codec accepts, `from_curated`), `cases_added`, `cases_removed`.

Coverage: the registry has 110 data component types; the 3 transient ones never appear in a
patch; each of the other 107 is added in at least 57 cases. 45 of them also appear as removed:
removals only exist for types some item has by default, because a patch that removes a type the
prototype lacks is normalised away when the stack is built (as on a real server), so the other 62
cannot be removed. Values are validated by a network round trip and a hash before use; patches the
codecs reject are skipped.

Holder-keyed enchantment maps: vanilla keeps `enchantments` / `stored_enchantments` in an
`Object2IntOpenHashMap` keyed by holders (identity hash), so the order a real server writes their
entries in depends on the JVM run — **a client must accept any entry order**. The `HashOps` hash is
order-independent (checked for every stack: the stack as built and as decoded, in different map
orders, hash the same). `wire` is written in vanilla's layout with those maps sorted by
enchantment registry id; for every stack without a multi-entry enchantment map it is
byte-identical to vanilla's own encoding (checked), and the bytes decode to an equal stack. The
vectors hold 1–5-entry enchantment maps and 1–4-entry stored enchantments. `hashed_wire` is
written with the added map / removed set in component type id order (vanilla's order is
arbitrary: IdentityHashMap / HashSet; the server compares contents); `json` has sorted keys. Two
separate JVM runs produce identical files. (Debug-stick maps: the curated several-entry values came
out of parsing + network round trip with one entry; the cause is not investigated, so only
single-entry debug-stick maps are in the vectors.)

## `entity_tracking.jsonl.gz` (26.1): entity packets through the real client

`EntityTrackDump`: per case a fresh login (client player id 1 on a 7×7 stone floor at y 60, chunks
loaded as in an `AIR` scenario), then for every tick random clientbound packets: `add_entity`
(zombies, pigs, villagers, armor stands, slimes, magma cubes, camels, goats, foxes, cows, chickens,
endermen, players, end crystals, floating items; ids 100–117, so ids get replaced), the three
`move_entity_*`, `entity_position_sync` (near and > 64 blocks), `teleport_entity` (random relative
sets and delta movement), `rotate_head`, `set_entity_motion`, `set_entity_data` (random values of the
entity's own entries, size entries more often; complex serializers resend the current value),
`update_attributes` (scale, movement speed, max health with ≤ 1 modifier per operation),
`remove_entities`, `take_item_entity`, `set_passengers`, `set_entity_link`, `player_info_update` /
`player_info_remove` (4 profiles), `forget_level_chunk` and chunk reloads. Each packet body is written
as wire bytes, decoded with the packet's own stream codec (no bytes may be left) and handled by the
real `ClientPacketListener`; then `Harness.Run.step` ticks the level (`ClientLevel.tickEntities`).

- `case` line: `case`, `seed`, `player_id`, `scale_attribute` (registry id of `minecraft:scale`), `stepped` (26.3 cases 24–39 only: stepped paths, see "26.3"),
  `loaded` (rectangles of loaded chunk columns, `[x0, z0, x1, z1]`).
- `tick` line: `packets` = `[name, body hex]` in handling order (`name` = the packet type's path;
  `level_chunk_with_light` carries only the chunk x and z as two big-endian ints, the column itself is
  an empty one), then `entities` = every entity but the client player, by id, as the client holds it
  **after the packets and before the tick** (when `Minecraft.tick` picks): `pos` (3 × f64 hex), `rot`
  (yRot, xRot f32 hex), `head` and `body` (living only: yHeadRot, yBodyRot), `ground`, `box` (6 × f64 hex), `pickable`, `spectator`,
  `ticking` (`isTickingEntity`), `rode` (was named as a passenger since its spawn: its position then
  comes from the vehicle and is not a tracker fact), `vehicle` (-1 = none), `passengers`, `count`
  (item entities), and `tab` = `[profile k, name, game mode id (-1 none), latency, has display name]`.
- Items get no-gravity metadata at spawn and never a velocity, so the client's own item physics leaves
  them where the packets put them. No collidable entities (boats, minecarts, shulkers) are spawned,
  except in the vehicle cases below.
- Timed cases (added for ghast 0.6.2; the last 8 cases, `"game_time": true` in the `case` line): the
  level's game time runs. The first tick sends `set_time` (body: the game time as a big-endian long and
  an empty clock map) and spawns 3 camels / camel husks plus 5 pool entities with one to three
  passengers per camel; later ticks mix pose changes (`set_entity_data` with the pose and
  `Camel.LAST_POSE_CHANGE_TICK`, mostly a few ticks before the current game time, sometimes the baby
  flag), new camel passengers, camel scale attributes, further `set_time` packets and the usual random
  actions. After each tick the level's time goes one up (`ClientLevel.tickTime`, private, run by
  reflection; `Harness` does not tick the level otherwise). Faked: `set_time` goes to
  `ClientLevel.setTimeFromServer` directly (its telemetry and world clock parts are not set up
  headless), as in `MountsCamel`. In the older cases the game time stays 0.
- Vehicle cases (added for ghast 0.6.2; the 8 cases after the timed ones, game time 0): boats, rafts
  and minecarts with passengers (`AbstractBoat.getPassengerAttachmentPoint` / `positionRider` ->
  `clampRotation`, `AbstractMinecart.getPassengerAttachmentPoint` for villagers and wandering
  traders). The first tick spawns 4 vehicles (oak and spruce boats, an oak chest boat, bamboo raft
  and chest raft, minecart) and 7 riders (cows, pigs, chickens, zombies, villagers, wandering
  traders, players, armor stands) and seats one or two riders (rarely none or three) per vehicle;
  later ticks mix new passenger lists, moves with a new yaw of a vehicle, vehicle / rider spawns and
  the usual random actions. These vehicles collide with entities: a moved interpolation target that
  would overlap one is refused by the real client (`Level.noCollision`), which the replay's world
  stub does not model (a few rider-ticks after dismounts, counted in the replays' ratchets).

## `entity_boxes.jsonl.gz` (26.1, 26.2, 26.3): the types with their own box

`EntityBoxDump` (`entity-boxes [--seed N] [--cases N] [--ticks N]`, last in `golden`): the
`entity_tracking` machinery and schema (24 cases × 60 ticks) for the types whose client box is not
the centred dimensions box: item frames and glow item frames, paintings, leash knots, shulkers,
interaction entities, wind charges and breeze wind charges. Differences from `entity_tracking`:

- Spawns put hanging entities on whole block coordinates 80 % of the time (as a server sends them);
  frame spawn data is a 3-D direction (sometimes out of range), painting data a horizontal one.
- `set_entity_data` sends the entries that move the box: the hanging direction (paintings
  horizontal only: a vertical one throws in `HangingEntity.setDirection`), the framed item (empty,
  a plain item, a map without and with a `map_id` component), the frame rotation, the painting
  variant (a registry id, 12 % an inline variant of 1–16 × 1–16 blocks), the shulker attach face,
  peek byte (0, 30, 100, random, sometimes negative), colour and sleeping position, the interaction
  width / height (1, 0, small, large, sometimes negative) and response, plus the shared flags and
  the pose. `update_attributes` reaches the shulkers' scale.
- No passengers, links, pickups or player infos. Wind charges leave (`remove_entities`) at the start
  of the tick after their spawn: their flight is projectile physics (`nonliving_tracking`).
- Every entity also carries `pick_radius` (`getPickRadius`, f32 hex); the Rust replay requires a box
  for every entity and an equal tick order.

## `entity_boxes.jsonl.gz` (1.8.9, 1.12.2, 1.16.5): the legacy types with their own box

`EntityBoxDump` of the version (`entity-boxes [--seed N] [--cases N] [--ticks N]`, last in
`golden`): the `nonliving_tracking` machinery (16 cases × 60 ticks, the player a spectator high
above a stone floor) for item frames, paintings, leash knots and shulkers. The header's
`tracking` object has `case`, `seed`, `player_id` and `"boxes": true`.

- Spawns: item frames and leash knots by `spawn_entity` (frame data a `Direction` id, 10 % out of
  range or negative), paintings by `spawn_entity_painting` (every motive, a horizontal facing),
  shulkers by `spawn_entity_living`; 70 % on whole block coordinates. 70 % of the spawns get
  entity data at once (1.12.2 shulkers: 60 % carry face, attached block and peek in the spawn
  packet itself). 1.12.2 frames use horizontal facings (`Direction.fromHorizontal`), a painting
  spawn names its motive by title, the framed map's id is its damage value. 1.8.9: no shulkers,
  positions in 1/32 fixed point, entity data by index (item 8, rotation 9), and no blocks at all
  (a 1.8 position packet pushes an entity up out of the blocks its box meets, which the tracker
  does not model).
- Then random `rel_entity_move` / `entity_look` / `entity_move_look` / bare `entity`,
  `entity_teleport`, `entity_metadata` and `entity_destroy`. Entity data: the shared flags, no
  gravity, the framed item (empty, stone, a filled map without and with a `map` tag) and rotation,
  the shulker's attached face, attached block (empty, its own block, a block nearby), peek byte (0,
  30, 100, random, sometimes negative) and colour.
- Tick line: `tick`, `packets` (`[name, body hex]`), `entities` sorted by id, each `id`, `type`,
  `pos` (f64 hex ×3), `rot` (yaw, pitch: f32 hex), `box` (the client's bounding box, f64 hex ×6),
  `margin` (`getTargetingMargin`, f32 hex) and for hanging entities `facing` (the `Direction` id),
  all after the tick's packets and before its client tick.
- The Rust replay (`crates/ghast-client/src/engine/tests/boxes_legacy.rs`) checks the drawn
  position, drawn rotation, drawn box and targeting margin of every entity, with entity data
  tracked and without.

Clicks on these types: the `aim_attack_*` / `aim_use_*` cases at the end of each legacy
`attacks.jsonl.gz` (`Combat.aimCases`, same scenario format as the other attack cases). A target
on block (0, 64, 2): item frames (empty, with an item, with a map; facing the player, side on, and
on 1.16.5 lying on the floor), paintings (1 × 1, 2 × 1, 4 × 3, 4 × 4: the corners of the last out
of reach), a leash knot and (1.12.2, 1.16.5) shulkers closed and fully open (attached below, the
peek in their entity data; the aims start after the lid's 20-tick opening). The player stands at
(0.5, 64, 0.5) with apples (food full) and presses attack every 12 ticks (a miss's delay is 10) or
use every 5, each press after a one-tick turn to a random point in the box's plane up to 1.5 half
extents from its centre (30 % within 2 % of an edge): hits, edge hits, the 1.8 margin of 0.1 and
misses onto the floor or the sky. Two more use cases (`aim_use_frame*_bare`) right-click an empty
frame and one with an item with an empty hand. Replayed by `combat_legacy.rs` like every attack
case. After them, 1.12.2 and 1.16.5 append `digstop_*` (`Combat.digStopCases`): the attack button
stops a dig on the floor (released, or held and turned to the sky), then a sprint hit on a player
3 or 7 ticks later; `cancelBlockBreaking` resets the attack strength ticker, so the early hit is
weak (no sprint knockback, no slow-down). 1.16.5 then appends `ride_minecart_turn_click`: the
player rides a minecart (`Combat.Ride`, recorded as the set-passengers packet) and turns and
clicks in the same tick, away from a player in front (the click still hits) and back (it
misses): a passenger's crosshair looks along its head yaw, which its last tick set.

## `biome_climate.jsonl.gz` (26.1): biome precipitation, temperature and zoom

`BiomeClimateDump` (`biome-climate`), from the client's synced `minecraft:worldgen/biome` registry:

- `biome` line (one per registry entry): `index`, `name`, `has_precipitation`, `temperature` (base,
  f32 bits hex), `modifier` (`none` / `frozen`), `samples` = 40 × `[x, y, z, sea_level,
  temperature hex, precipitation]` with `Biome.getHeightAdjustedTemperature(pos, sea_level)` and
  `Biome.getPrecipitationAt(pos, sea_level)` (`none` / `rain` / `snow`); x, z far (±3·10⁷), mid
  (±5000) and near (±300), sea level 63 or random.
- `zoom` line (16 seeds, the first 0): `seed` (decimal string), `samples` = 200 × `[x, y, z, qx, qy,
  qz]`: the noise cell (quart position) a real `BiomeManager(source, seed).getBiome(pos)` asks its
  source for.

Not covered: the client's own biome lookup on a loaded column (quart y clamped to the dimension,
section index, cell index `y << 4 | z << 2 | x` within the section), `Level.isRainingAt`'s sky and
height-map checks.

## The player after a respawn (1.8.9, 1.12.2, 1.16.5)

Cases appended to `attacks.jsonl.gz` (`Combat.respawnCases`, `respawnStateCases`): the server's
respawn packet into the player's own world, then its position packet, through the real
`onPlayerRespawn` (1.8.9 / 1.12.2 `MinecraftClient.setDimensionAndSpawn`). The client copies the old
player's entity data onto the new one, then runs `PlayerEntity.afterSpawn`: the standing size or
pose, no motion, and the maximum health. `respawn_*_low_health`, `respawn_*_low_air*` and the pose
cases (1.12.2 / 1.16.5 `*_sneak_ceiling`, 1.16.5 `*_crawl`, `*_swimming*`, `*_spin`) record in
`combat` a `self` object per tick: `health`, `max_health` and `absorption` (f32) and `air` (which
the client counts by itself each tick).

## `item_attacks.jsonl.gz` (1.8.9, 1.12.2, 1.16.5): held item attack attributes

`ItemAttackDump` (`oracle/run.sh item-attacks`, in `golden`). First line `{"type":"base",
"attack_damage","attack_speed"}` (1.8.9: no attack speed attribute): the base values of the real
player's attribute instances. Then one line per item of the registry: `{"type":"item","id","name",
"modifiers":[{"attribute","op","amount","uuid"}…],"attack_damage","attack_speed"}` — the
modifiers of a stack of the item without NBT held in the main hand (`ItemStack.getAttributes()` /
`getAttributes(MAINHAND)` / `getAttributeModifiers(MAINHAND)`, sorted by attribute and UUID: the
multimap's own order is a hash order), and the player's attribute values after the modifiers are
applied as a server applies a newly held stack (`replaceAll` / `addTemporaryModifiers`; removed
again before the next item). Real: the item classes, the stack's modifier lookup, the player's
attribute container and its value computation. Faked: nothing beyond the movement harness's
player (the client player's attribute container is the class a server player uses). Generated
into `ghast-data` (`generated/<v>/attack.rs`, `item_attack`) by `ghast-codegen-data`, which
checks base + modifier against the recorded values; replayed by
`crates/ghast-data/tests/oracle_attack.rs`. Not covered: stacks with an `AttributeModifiers`
tag (they replace the item's modifiers; `Stack::attack` returns `None` for them).

## `hud.jsonl.gz` (every version): titles, action bar, boss bars, tab list header / footer

`HudDump` (`oracle/run.sh hud`, in `golden`; one class per harness, the modern one shared by 26.x).
Six cases: `hud_titles` (subtitle before a title, title, times while it shows, clear, reset, empty
and formatted texts, negative times), `hud_bars` (both action bar sources, header / footer, boss
bars from 1.12.2 on) and four seeded random ones (`hud_random_<i>`, seed 1000 + i, 300 ticks: on
about one tick in six one to three random HUD packets; boss bar updates and removals only for bars
the server added, as vanilla throws on an unknown one). Lines: `{"type":"case","name","desc"}`,
then per tick `{"type":"tick","t","packets":[{"p","hex"}…],"hud":{…}}`. `packets` are this tick's
packets in order: `p` the packet (1.8.9 – 1.16.5: `title`, `chat` (position 2),
`playerlist_header`, `boss_bar`; 26.x: `set_title_text`, `set_title_subtitle`, `set_title_time`,
`clear_titles`, `action_bar`, `system_chat` (overlay), `playerlist_header`, `boss_bar`) and `hex`
its body as the server writes it (no packet id). `hud` is the state after the tick's packets and
one HUD tick: `title`, `subtitle` (the texts the HUD keeps, shown or not; plain text: legacy
formatting codes stripped, components by `getString`; `""` for none), `title_ticks` (the title
countdown), `times` (fade in, stay, fade out), `bar` / `bar_ticks` (the action bar text and its
countdown; the client keeps the last text after the countdown), `header` / `footer` (`null` for
none) and, from 1.12.2 on, `bosses` in their order: `id`, `name`, `progress` (the target value,
`[f32, hex]`), `color`, `style` (ordinals), `flags` (1 darken sky, 2 boss music, 4 fog).

Real: every packet's read (1.8.9 – 1.16.5: from the bytes the dump wrote; 26.x: the stream codec's
encode and decode of the packet object), the client packet listener's handler, the HUD's title /
overlay / tab list / boss bar code and its tick (`InGameHud.tick()`; 26.1 `Gui.tick(false)`, 26.2+
`Hud.tick(false)`), one tick per client tick after the packets as `MinecraftClient.tick` runs it.
Faked:
- the HUD object (`InGameHud`; 26.1 `Gui`, 26.2+ `Hud`) is allocated without its constructor and
  swapped in for the case with the fields the handlers and the tick reach: the client, the empty
  texts the constructor sets, a real tab list (`PlayerListHud` / `PlayerTabOverlay`) and boss bar
  hud (`BossBarHud` / `BossHealthOverlay`), the default title times. No renderer, no chat hud: no
  chat line other than the action bar is sent. 1.12.2 / 1.16.5: the chat listener map holds only
  the real game-info listener. 26.x: the chat component is allocated with an empty deletion queue
  (its tick), the overlay path uses a real `ChatListener` and an allocated narrator (the options'
  narrator is off). 1.8.9: the client's twitch stream is the no-op `NullTwitchStream` (the HUD tick
  asks it whether it is live).
- 1.12.2 boss bars: the client boss bar's constructor and `setHealth` stamp the time with LWJGL's
  native timer (`MinecraftClient.getTime`, for the drawn bar's 100 ms easing), which a headless
  oracle cannot load. The dump does `BossBarHud.method_12170`'s steps itself: an add builds the bar
  as the constructor does without the stamp, a progress update sets the target value; the map, the
  order and the name / style / flag updates (`class_2840.method_12175`) are the real code.
- Texts are literal components only: a `translate` key would test the client's language file,
  which ghast does not carry (it renders the key and its arguments).

Yarn's 1.8.9 and 1.12.2 names of the two title fields are swapped: the field `subtitle` holds the
big title (`setTitles`' first argument, drawn at scale 4); the record names them by what they show.
Replayed by `crates/ghast-client/src/engine/tests/hud.rs` (`hud_matches_the_oracle_<v>`): each
tick's bytes through the version's wire layer and the HUD packet filter, one engine tick, the HUD
as the behaviour sees it.

## Crosshair pick (1.8.9, 1.12.2): `picks.jsonl.gz`

`PickDump` in both old harnesses (`picks [--seed --worlds --rays]`, in `golden`: 16 worlds × 200
picks). A `pick_world` line: `region`, `blocks` (`[x, y, z, raw]`, raw = id << 4 | meta, every
valid state, a share of them from a list of partial / neighbour-dependent blocks), `entities` (the
world's `getEntitiesIn` order: `id`, `class`, `bb`, `margin` (targeting margin), `pickable` =
`collides()` and not a spectator; entities of earlier worlds stay listed: `ClientWorld.removeEntity`
leaves them in the chunk lists, removed — end crystals still collide). A `pick` line: `feet`,
`yaw`, `pitch`, `head_yaw`, `sneaking`, `eye_height`, `creative`, `reach` (random, incl. 0 and 64),
`bb`, `eyes`, `look`, `raw` = `Entity.rayTrace(reach, 1.0F)`, `target` = `client.result` after the
real `GameRenderer.updateTargetedEntity(1.0F)` (game-mode reach 4.5 / 5.0, entities to 3 / 6;
`miss` with `side: null` = an entity hit beyond 3 blocks outside creative), `targeted_entity`.
About 45 % of the picks aim at an entity (15 % of those from inside it). Four riding worlds follow
the random ones (`RIDING_WORLDS`): the player rides a boat or a pig of the world (1.12.2: a boat
sometimes also carries a zombie); their entities carry `same_root` (1.8.9: the entity is the
player's vehicle; 1.12.2: `getRootVehicle()` equal to the player's), and 70 % of their picks start
from the seat, half of those aimed at the vehicle or its other passenger.

Replayed by `crates/ghast-physics/tests/pick_legacy.rs` (also the older `raytrace.jsonl.gz` of both
versions and every 1.12.2 `selection_boxes.jsonl.gz` entry); cached seeds 2–4 (100 worlds × 400
picks each, `cache/<v>/picks`) with `--features oracle-cache`. Findings: the block walk and box test
are the same code in 1.8.9 and 1.12.2; 1.8 looks with the head yaw, 1.12 with the body yaw;
`Vec3d.distanceTo` rounds to `float` (entity distances); 1.8 torches set their own ray bounds from
the facing (the table bounds are stale); the moving piston is never hit; 1.12 flowers move their
box by the model offset, vines take one face box (top when the block above has a solid bottom),
fence gates beside a wall are 0.8125 high, redstone wire bounds follow its actual connections.

## Render facts: `render_facts.jsonl.gz` (every version)

What a renderer needs of every block state besides its model (`RenderDump`, common half
`RenderFacts`), read from the real client with see-through leaves. Not part of `golden` / `verify`:

```sh
MC=26.4 oracle/run.sh render           # write render_facts.jsonl.gz (and block_keys.jsonl.gz) of the version
MC=26.4.1 oracle/run.sh render --check # compare with the committed files
```

`codegen/data` turns the files into `ghast-data`'s `render` tables;
`crates/ghast-data/tests/oracle_render.rs` compares every state. Lines, in this order:

- `render_facts`: version, number of blocks, states and distinct facts, the face order.
- `side`: a side shape as 16 rows of 16 bits (`rows`, 4 hex digits per row, row 0 first; rows are z on
  the down and up faces and y on the others, bit u is x, or z on the west and east faces). Numbers 0
  to 2 have no line: 0 no side, 1 covers any face, 2 the face is never drawn. Vanilla compares side
  shapes with its empty and full constants by identity first; that is what 0 and 1 say.
- `facts`: one combination of `emission`, `dampening`, `shade` (ambient occlusion), `flags`, `layer`
  (before 26.1), `own` / `cover` (six side numbers) and `groups` (per face, left out when all 0).
- `block`: name, first state id, and per state the number of its facts (-1: unused metadata).
- `faces_check`: `states` has one state per distinct facts. For each of them with a model against each
  of them, one byte with bit `face` set when the client draws a face culled on that side; `fnv1a` is
  the 64-bit FNV-1a hash of these bytes, `pairs` and `drawn` count them.
- `outline` (1.8.9, 1.12.2): the outline box where it is not the ray's bounds.

The tables follow one rule for "is this face drawn" (`RenderFacts.hidden`, documented at
`ghast_data::render::RenderFacts`). The dump compares it with the client's own method for all pairs of
`faces_check`, for every state with a rule of its own (glass, ice, panes, bars, slabs, ...) against
every state, and for 3 million random pairs, and fails when one answer differs. Not compared
(`Version.asked`):

- Faces the client never asks about because no model has one culled there: nether portals (1.8.9,
  1.12.2), chorus flowers and redstone wire (1.12.2), the sides that a door's (1.12.2: or a pane's)
  bounds do not reach.
- The bottom of a chorus plant on end stone (1.12.2): the client leaves it out, the tables draw it; it
  lies on the stone's top, where nobody sees it.
- 1.16.5 blocks that are moved by their position: bamboo whose leaves reach over the block's edge draws
  its end faces against an opaque block, the tables (unmoved shape) hide them.

In 1.8.9 and 1.12.2 a door half without its other half takes its bounds from whatever block is there,
so the faces of such a door can differ from the tables.

Side shapes of the legacy versions are no real shapes: 1.8.9 and 1.12.2 only ask whether the bounds
reach the edge and whether the neighbour is an opaque cube. The dumps say this with full sides, and the
snow layers of 1.12.2, which hide only snow that is not higher, with sides one row lower than the block.
1.16.5 also has a (possibly empty) own side for states that are not opaque.

## Block keys: `block_keys.jsonl.gz` (1.8.9, 1.12.2)

The blockstates file and variant the client draws every `id << 4 | meta` with (`BlockKeys`). Lines:

- `key`: number, `file`, `variant` (written before its first use).
- `block`: id, name, `keys` of the 16 metadata values with nothing around the block (-1: no model or
  unused), `asks`: the block looks at its surroundings before it is drawn.
- `single`: for a state of such a block, one position (`at`, x y z) and every neighbour there
  (`neighbours`, inclusive ranges of raw states) that alone changes the key, with that key. A neighbour
  that is not listed changes nothing.
- `sample`: random surroundings: `around` has the 27 raw states at index `x+1 + 3(z+1) + 9(y+1)` (13 is
  the block itself), then the `key` and the faces the client would draw (`drawn`, bit per face).
- `flower_pot`: the key of a pot whose block entity holds `item` with `data` (others: the empty pot).

## Notes for implementers

What a Rust implementation (`ghast-physics`) has to get right to match these vectors. Questions or
cases to run: use `replay` (above), or ask the oracle maintainer.

### Initialising and stepping

- **Initialise from the tick 0 record, not from the `scenario` header.** Tick 0 holds the state after
  setup, including derived values: `bb`, `movement_speed_attr`, `flying_speed`, timers, `sent`. The header
  only records how the oracle built that state.
- Then for every tick: apply `input.events` in order (inbound packets) → set the held keys → set
  `yaw`/`pitch` → run one client tick → compare with `state` and `packets`.
- The world is `fills` applied in order inside `loaded_chunks`; everything else in those chunks is air,
  everything outside them is an unloaded column (see quirks).

### State carried from one tick to the next (all in `state`)

| field | why it matters |
|---|---|
| `bb` | the real position state; after a move, pos = ((minX+maxX)/2, minY, (minZ+maxZ)/2) |
| `vel`, `on_ground` | `on_ground` from the previous tick gates jumping and the sprint double-tap |
| `horizontal_collision` | the previous tick's value stops sprinting before this tick's move |
| `in_web` | set by cobweb contact after a move, consumed (×0.25 / ×0.05 / ×0.25) at the start of the next move |
| `fall_distance`, `jump_cooldown` | |
| `flying_speed` | air acceleration for the **next** tick (set after travel: 0.02, ×1.3 sprinting) |
| `movement_speed_attr` | ground speed, read live (sprint modifier ×1.3 applies immediately) |
| `sprint_toggle_timer`, `fly_toggle_timer`, `sprinting_ticks_left` | double-tap windows (7 ticks) and the 600-tick sprint countdown |
| `input` | the previous tick's input; sprint and flight double-taps compare against it |
| `sent` | drives the movement packet choice |
| `outside_world_border` | changes how the collision query treats border positions |

### Packet rules (`packets`)

- Order in a tick: sprint change `entity_action`, sneak change `entity_action`, then **exactly one**
  movement packet.
- Position is included when the squared distance to `sent.pos` (x, bb.minY, z) is > 9.0E-4 or
  `ticks_since_pos` ≥ 20. Look is included when yaw or pitch differ from `sent`. Neither → `flying`.
- `abilities` is sent when the double-tap toggles flight and when landing ends creative flight.
- A `teleport` event also produces the client's `position_look` reply (`on_ground` false).

### Quirks (all observed in the vectors)

- **Unloaded chunks.** The client treats every chunk column as existing. An unloaded column is an
  empty chunk: no blocks, no collision boxes at all. Gravity is replaced when the column at
  `((int) x, (int) z)` (truncation, not floor) is not loaded: `velocityY = -0.1` while y > 0 (then ×0.98),
  instead of `-0.08`.
- **Late air speed.** Ground acceleration reads the speed attribute directly, so a sprint change takes
  effect immediately. Air acceleration uses `flying_speed`, which is set after travel, so a sprint change
  reaches it one tick late.
- **Double-taps** (sprint, creative flight) compare with the previous tick's `input`.
- **Collision.** `Entity.move` clips Y, then X, then Z (`Box.method_589` / `method_583` / `method_594`).
  Step-up (0.6) retries the move raised by the step height when x or z was clipped and the entity was on
  ground before the move or is landing in this move (dy was clipped and requested dy < 0).
  `on_ground = vertical_collision && requested dy < 0`.
- **Sneak edge.** While on ground and sneaking, x/z are reduced in 0.05 steps until the box moved
  down by 1 would still collide.
- **Climbing.** `climbing` checks the block at the feet (ladder or vine). While climbing: x/z clamped to
  ±0.15, fall distance reset, descent clamped to -0.15, no descent while sneaking. Horizontal collision
  while climbing sets `velocityY = 0.2` after the move.
- **Friction.** The block at (floor(x), floor(bb.minY) - 1, floor(z)): slipperiness × 0.91; ground
  acceleration factor 0.16277136 / f³.
- **pushOutOfBlocks** (client player) is tested at the four corners ±0.35 × width at minY + 0.5 and uses
  `World.method_8565` ("has a collision box whose average edge length is ≥ 1").
- **Coordinate clamp.** `PlayerEntity.tick` clamps x and z to ±29,999,999 (`world_border` scenario: the
  player stops at 29,999,999.0 with no collision flag and keeps its velocity).
- **World border.** Collision positions outside the world border are treated as stone while the entity
  is inside it (default border here: centre 0,0, size 6e7). Border packets are not modelled yet.
- **Block shapes** are floats widened to double (0.1F = 0.10000000149011612), added to the integer block
  position in double. An unused meta decodes to air (network path), not to a default state.
- **Anvils and chests:** use the `settled` shapes (see "History-dependent shapes").

### Yarn names that mislead

`LivingEntity.flyingSpeed` is the air acceleration; `initializeAttribute` is a plain getter;
`World.doesBoxCollide` returns the *list* of collision boxes; `ticksSinceSprintingChanged` counts down;
`abilityResyncCountdown` is the flight double-tap window; `field_1763` is the sprint double-tap window;
`Block.isFullCube` = opaque && normal render && not a power source, `isNormalBlock` = blocks movement &&
normal render. Full list: YARN_COVERAGE.md, "Names to read carefully".

## Window clicks (`clicks`, every version; 1.12.2 specifics in its section)

`ClickDump` reuses the movement harness' player (`Harness.Run`) and calls the real client click path:
`ClientPlayerInteractionManager.clickSlot` → `ScreenHandler.getNextActionId` + `onSlotClick` → the
captured `window_click` packet. Screen handlers are built the way the client's screens build them
(1.8.9: `ChestScreenHandler` on a `SimpleInventory`, `Generic3x3ScreenHandler`, `HopperScreenHandler`,
`CraftingScreenHandler` on the client world, `FurnaceScreenHandler` on a `ClientNetworkSyncedInventory`;
1.16.5: the `ScreenHandlerType` constructors for generic 9×1…9×6, 3×3, hopper, shulker box, crafting,
furnace) or the player's own `PlayerScreenHandler`. Per case (seed × index → SplitMix64): window type,
sync id, selected slot, random contents (items chosen for stack sizes, subtypes, armor, damage,
remainders, NBT; over-stacked and, on 1.8, zero-count stacks), cursor, armor/offhand, and 1–10
clicks of modes 0/1/2/4/6 (buttons as the GUI sends them, slot -999 for modes 0/4). Each line holds
the state before (window 0 slots, screen slots, cursor, player inventory, every stack as its wire
bytes) and per click the packet body (`write(PacketByteBuf)`) and the state after.

`--craft true` (golden `clicks_craft_seed1.jsonl.gz`): only window 0 and crafting tables, grids
filled from a random vanilla recipe (1.8.9 also the special recipes' ingredients), 40 % of the
clicks on the result slot and 30 % on the grid. The 1.8.9 client computes crafting results from its
own recipes (the vectors contain them). On 1.16.5 the vanilla data pack is loaded the way an
integrated server loads it (`ServerResourceManager.reload` with the `DefaultResourcePack`), its
recipes are sent to the client as a real `SynchronizeRecipesS2CPacket` (sorted by type and id:
`RecipeManager.values()` order depends on identity hash codes) whose bytes are the file's first line
`{"declare_recipes": hex}`, and after every click that changed the grid the server's result
(`getFirstMatch(CRAFTING)` → `craft`) is put into the result slot and recorded as `"server"`.
Plain 1.16.5 cases sync the recipes too (a real client always has them). 1.16.5 needs `remap.fixPackageAccess=true` (cross-package
protected calls such as `Slot.onTake` after remapping the single official package).

`recipes.jsonl.gz` lines: `{"i", "type":"shaped", "w", "h", "in":[[id,data]|null…], "out":hex,
"copy_nbt"}`, `{"i", "type":"shapeless", "in":[[id,data]…], "out":hex}`, `{"i", "type":"special",
"class", "size"}` (data 32767 = any).

Line schema: `{"case", "kind", "rows"` (1.8.9) / `"menu"` (1.16.5 menu type id, -1 = window 0)`, "sync",
"selected", "w0": [slot hex…], "screen": [slot hex…] | null, "cursor": hex, "inv": [40 (1.8.9) / 41
(1.16.5) slot hex], "clicks": [{"slot", "button", "mode", "packet": hex, "w0", "screen", "cursor",
"inv", "sent"}]}` — slot hex = `writeItemStack` bytes, packet hex = the body after the packet id,
`sent` = every packet the client sent for the click in order, by class name (`"click"` for the
click itself: 1.16.5 throws and drops outside swing first, `HandSwingC2SPacket`). Real: the
click path, screen handlers, inventories, item stacks and NBT. Faked: nothing beyond the movement
harness (the client screens are not opened; the handler is put into `openScreenHandler` /
`currentScreenHandler` directly). `selftest` also reruns 500 click cases in reverse order on the
same player (no state leaks between cases).

Anvil menus (1.8.9, 1.12.2, 1.16.5): the anvil's facts line adds what `updateResult` reads (every
enchantment's max level, weight / rarity, the ids it does not combine with, the item id × damage
bits it accepts; every damageable item's repair materials). Each case sets a random level and
creative flag, and the client's `AnvilScreen` listener is faked without rendering: on a first-input
update it sets the name field to the item's name (1.8.9 / 1.12.2: cut to the field's 30 / 35 characters),
makes it editable and sends the rename (`MC|ItemName` / `rename_item`, "" when the text is the
item's own name) through the handler; some steps type into the field (`{"rename"}` steps). Each
state carries `"renames"` (the packets sent in that step), `"level"` and `"cost"`.

### Creative mode, 1.8.9: `clicks_creative_seed1.jsonl.gz`

`CreativeDump` (`oracle/run.sh creative-clicks [--seed N] [--count N] [--out FILE]`, in `golden`
with 2000 cases; big runs go to `cache/1.8.9/clicks/`). Three case kinds:

- `screen`: window 0 opened in creative mode. The opening is the inventory key's real path: the
  `OPEN_INVENTORY_ACHIEVEMENT` client status packet, a `SurvivalInventoryScreen` whose
  `removed()` runs (`setScreen` replaces it at once: `PlayerScreenHandler.close` drops the cursor
  and the crafting grid), then the `CreativeInventoryScreen` (its constructor makes the
  `CreativeScreenHandler` the open handler), the tab restored (`setSelectedTab`: the inventory
  tab's slot wrappers and delete slot, an item tab's real item list and `scrollItems`) and the
  `CreativeInventoryListener` added to window 0 (one `sendContentUpdates` against its tracked
  stacks). Events: `onMouseClick` with the slot, button and action a `HandledScreen` passes
  (inventory tab: window 0's visible slots 5..44 and the delete slot 45; item tabs: the menu
  0..44, whose clicked stack is recorded as `"menu"`, and the hotbar row 45..53; `-999`
  outside; modes 0 1 2 3 4 6, no drags), tab switches, server `set_slot` packets through
  `ClientPlayNetworkHandler.onScreenHandlerSlotUpdate`, and `reopen` (escape, then the key
  again). The tracked stacks start empty, equal to the slots or half known (earlier
  broadcasts), never for the crafting grid (cleared by every opening).
- `pick`: the pick block key with no screen open: the tail of `MinecraftClient.doPick`
  (`PlayerInventory.addPickBlock` with a random item / damage / has-subtypes triple, then the
  selected slot's creative packet).
- `window`: a chest opened in creative mode: `clickSlot` clicks including the middle-click clone.

Faked: the creative screen's widgets and the LWJGL calls of `init` / `removed` / `setScreen` (the
search field, buttons, key repeat, mouse grab: nothing the click code reads; the search tab is
therefore never selected), the screens are put into `MinecraftClient.currentScreen` directly, and
for `pick` the triple `doPick` would resolve from the targeted block or entity. Lines:
`{"case","kind","selected","tab"` (11 = inventory, -1 none)`,"last"`(45 tracked stack hex or
null)`,"sync"`(window cases) + state `,"open":[packets],"events":[{"click":[slot,button,mode],
"menu"} | {"tab"} | {"server_slot":[window,slot],"item"} | {"pick":[item,data,has_data],
"selected"} | {"reopen":true}` + `"packets"` + state`]}`; state: `"w0"` (45 window 0 slots),
`"screen"` (the chest's 27 slots or null), `"cursor"`, `"sel"`. Packets: `c` + the
`creative_inventory_action` body, `w` + the `window_click` body, `o:` + the class name of any
other packet. Replayed by `crates/ghast-inventory/tests/oracle_creative_legacy.rs`.

### Creative mode, 1.12.2: `clicks_creative_seed1.jsonl.gz`

The same `CreativeDump` over the 1.12.2 client (`MC=1.12.2 oracle/run.sh creative-clicks`, 2000
golden cases) with its differences: no achievement packet when opening, the survival screen's
`removed()` (its recipe book's LWJGL key repeat switch skipped, then `HandledScreen.removed()`)
keeps the crafting grid on the client, 46 window 0 slots (the offhand, 45, is on the inventory
tab; the delete slot is 46), clicks go through `method_1131` with an `ItemAction`, and the saved
toolbars exist: the real `class_3251` over a scratch directory, filled at random per case (the
hotbar tab, index 4, lists them with its locked placeholder stacks). `pick` cases also load a
saved toolbar with its key (`CreativeInventoryScreen.method_14550`: `{"load_hotbar":[9 stack
hex]}`), and their pick is `doPick`'s 1.12 tail (`PlayerInventory.method_13250` with a pick
stack, `{"pick":hex}`). Faked as on 1.8.9; besides, the pick stack is chosen at random instead
of `Block.getItemStack` of a target.

### Creative mode, 1.16.5: `clicks_creative_seed1.jsonl.gz`

`MC=1.16.5 oracle/run.sh creative-clicks` (2000 golden cases), as on 1.12.2 with the 1.16.5
client's differences: the survival `InventoryScreen`'s real `removed()` (its `init` never opened
the recipe book), `onMouseClick` with a `SlotActionType`, `lastClickOutsideBounds` set as
`mouseClicked` sets it (true for -999), the real `HotbarStorage` (scratch directory) for the
toolbar load key, `doPick`'s 1.16.5 tail (`PlayerInventory.addPickBlock`). The client's
`PlayerEntity.dropItem` swings the arm for every non-empty drop, so the recorded packets include
`HandSwingC2SPacket`s (also before window clicks that throw or drop outside). Faked, besides the
1.12.2 list: the screen's search box is a `TextFieldWidget` without a text renderer (the click
code only moves its cursor), the keyboard repeat calls are skipped, and the hotbar tab is not
used (its placeholder stacks name key bindings the harness's options do not have). Creative stacks
and window clicks are compared by content in the replay (`NbtCompound.copy` reorders keys).
A fourth case kind, `open_window` (survival or creative), opens a server window over window 0's
screen while a stack is carried, in `HandledScreens.open`'s order (the new handler made current,
then the old screen's `removed()`: the survival `InventoryScreen`'s for real, the creative
screen's as on escape without the packet; the new screen is not built): the dropped stack's
`HandSwingC2SPacket` is recorded. The survival click goldens (`ClickDump`) record the
`click_slot` packet only until their `sent` field was added (which is why they never showed the
1.16.5 drop swings); the 26.x click dump records every packet a click sends.

## Window clicks (26.1): `clicks_seed1.jsonl.gz`

`ClickDump` (`MC=26.1 oracle/run.sh clicks [--seed N] [--count N] [--out FILE] [--best true]`, in
`golden` with 3000 cases; big runs go to `cache/26.1/clicks/`). The real click path of the 26.1
client: `MultiPlayerGameMode.handleContainerInput` → the menu's `clicked` (`doClick` with every
`ContainerInput`: `PICKUP`, `QUICK_MOVE`, `SWAP`, `CLONE`, `THROW`, `QUICK_CRAFT`, `PICKUP_ALL`)
→ the slots whose stack changed and the carried stack hashed into the
`ServerboundContainerClickPacket` it sends. Every packet the click makes the client send is
recorded (a drop also sends `swing`).

Real, per case: the menu, built as `MenuScreens.create` builds it (`MenuType.create(id,
inventory)` for all 25 `minecraft:menu` types, 26 on 26.4 with `jukebox`, or window 0's `InventoryMenu`), or in 6 % a mount
screen as `handleMountScreenOpen` builds it (a client entity of a random mount type added to the
level — horse, donkey, mule, llama, trader llama, camel, skeleton / zombie horse, nautilus,
zombie nautilus; baby or not, tamed or not, a chest and llama strength at random — and its
`HorseInventoryMenu` / `NautilusInventoryMenu` over a `SimpleContainer` of its columns); contents, carried
stack and state id through a real `container_set_content` (window 0 and the menu); game mode
changes as a server sends them (game event, player info, abilities: creative cases enable
`CLONE` and clone drags, and lift the binding curse lock); the experience level
(`set_experience`: the anvil's cost check), the held slot, container data (crafter slot locks,
anvil cost, stonecutter / loom selection), a villager's offers through a real
`ClientboundMerchantOffersPacket`. Screen actions besides clicks, as the screens perform them: a
trade picked (`MerchantScreen.postButtonClick`: hint, `tryMoveItems`, `select_trade`), a loom
pattern button (`clickMenuButton` + `container_button_click`), an anvil rename (`AnvilScreen`'s
name field: `setItemName` + `rename_item`). Once per file the vanilla data pack's recipes are
loaded the way a server loads them and synced through a real `ClientboundUpdateRecipesPacket`
(its bytes are the first line: the furnace, smithing and stonecutter item sets come from it);
the item sets and stonecutter entries are written sorted (item id, recipe id) because the
server's own order depends on identity hash codes. Faked: `Minecraft.screen` is an allocated
`InventoryScreen` / `ContainerScreen` (never initialised): the click code only asks whether a
container screen is open. Rebuilt: the slot listener `AnvilScreen` adds to its menu
(`slotChanged(0)` puts the item's name into the name field, whose responder is `onNameChanged`), so
a click that changes the first slot sends its `rename_item` before the click's packet, and the name
typed for one item is not the next one's. Window 0 in creative mode is the creative inventory screen in a real
client (`set_creative_mode_slot` instead of `container_click`); those cases always open a menu.

Stacks: random items chosen for their rules (stack sizes, armor and offhand, remainders,
bundles with contents, shulker boxes, fuels, brewing ingredients, beacon payments, banners,
dyes and patterns, maps, smithing templates), damage, over-stacked counts, one random component
change in 15 % (custom name, `max_stack_size`, enchantments incl. the binding curse, repair cost,
unbreakable, `equippable` incl. `allowed_entities`, custom data, damage, a removed default).
Menus get contents that fit their slots most of the time. Gestures: a single click of each mode
(buttons as the GUI sends them, slot -999 for outside), or a drag: start (-999), 1–6 slots, end
(-999), of type split / one each / clone, sometimes broken (no start or end, a type change, an
unrelated click in the middle).

Lines: `{"type":"update_recipes","packet":hex}`; `{"type":"registry_data","registry","packet":hex}` (the
enchantment and banner pattern registries as a server sends them, with data);
`{"type":"update_tags","packet":hex}` (the server's tags, sorted); `{"type":"registry","name","entries"}` (every
registry the client holds, ids in order); `{"type":"item","id","name","fuel",
"brewing_ingredient","brewing_fuel","beacon_payment","loom_dye_tag","loom_pattern_tag","banner",
"fits_container","has_dye","has_patterns","remainder"}` (26.3 adds `"brewing_potion_input"`; the facts the slot rules read, after
the configuration phase; `remainder` = `defaultCraftingReminder` of the item alone, stack hex);
`{"type":"case","case","menu"` (`minecraft:menu` registry id, -1 = window 0, 1000 = mount screen; 26.4 shifted
every id from 8 up by one)`,"window"` (container id)`,
"creative","xp","selected","data"`(crafter: 10 values, anvil / loom / stonecutter: 1)`,"offers"`
(merchant: the packet hex)`,"mount"`(`{"type","type_id","columns","saddle","body"}`: entity type,
chest columns, `canUseSlot(SADDLE / BODY)`)`` + state `,"clicks":[{"slot","button","mode"`
(modes 100 select trade, 101 loom button, 102 rename with `"name"` sent)`,"packets":[hex…]` +
state `}]}`; a state also carries `"slots_data"` (the menu's data slots after the click). State: `"w0"` (46 window 0
slots), `"screen"` (the menu's slots or null), `"carried"`, `"inv"` (41 player inventory slots),
`"state_id"`, `"drag"` (`quickcraftStatus`). Stack hex: `ItemStack.OPTIONAL_STREAM_CODEC`'s
layout with the patch in component type id order and enchantment maps by registry id (the
in-memory order depends on how the stack was built). Packet hex: a tag byte (0
`container_click`, 1 `set_creative_mode_slot`, 2 any other packet followed by its type name, 3
`select_trade`, 4 `container_button_click`, 5 `rename_item`),
then the body: `container_click` exactly as `STREAM_CODEC` writes it (the changed-slot map in
its own `Int2ObjectOpenHashMap` order) except that each `HashedStack`'s added components and
removed types are in type id order (vanilla's `IdentityHashMap` / `HashSet` order is
arbitrary; the server compares contents) — every hand-written packet is checked to decode to
the client's own. `selftest` reruns 500 cases in reverse order on the same player; two JVM runs
write identical files.

Replayed by `crates/ghast-inventory/tests/oracle_clicks_26_1.rs`.

### The creative inventory screen: `clicks_creative_seed1.jsonl.gz`

`creative-clicks` (in `golden` with 1000 cases): window 0 in creative mode is the
`CreativeModeInventoryScreen`, which sends `set_creative_mode_slot` instead of
`container_click`. Real: the screen's `slotClicked` (the inventory tab: its `SlotWrapper`s
around window 0's slots 5–45, its own Q / drop handling, otherwise `inventoryMenu.clicked` +
`broadcastChanges`), its `CreativeInventoryListener` on the player's `InventoryMenu` (added when
the screen opens: one broadcast), `ClientPacketListener.handleContainerSetSlot` for server slots
while it is open (the client echoes them). Faked: the screen is allocated, with the fields its
click code reads set (minecraft, its `ItemPickerMenu`, the inventory tab, the destroy slot, an
empty mouse-action list). Per case the menu's `lastSlots` start empty or half known (earlier
broadcasts) and the player's drop spam throttle starts at 0 (cases never tick the player).
Lines: `{"type":"creative","case","selected","last":[46 stack hex]` + state `,"open":[packet
hex…],"events":[{"slot","button","mode","packets"` + state `} | {"server_slot","item",
"packets"` + state `}]}`; `set_creative_mode_slot` packets are tag 1 + short slot + the stack in
`OPTIONAL_UNTRUSTED_STREAM_CODEC`'s layout (each component value length-prefixed, components in
type id order), checked to decode to the client's packet.

### Map items: `map_data.jsonl.gz` (every version)

`map-data` (in `golden`): what the client keeps and draws for a map item. `{"type":"color",
"packed","argb"}` per colour byte 0 – 255: the ARGB value of a pixel of that byte as the client's
map texture gets it (1.8.9 / 1.12.2 `MapRenderer`'s texture update with
`MaterialColor.COLORS[b / 4].getRenderColor(b & 3)`, a checker pattern for base colour 0 with
`argb_odd` for odd pixel indices, `null` where the base colour is not registered; 1.16.5 the same
through `MapColor` with 0 for base colour 0, swapped back from the native image's ABGR; 26.x
`MapColor.getColorFromPackedId`). `{"type":"decoration","id","name"}`: the icon types (1.12.2 and
1.16.5 the icon type enum, 26.x the built-in `map_decoration_type` registry; 1.8.9 icons are bare
numbers). `{"type":"packet","body","map","scale",…,"icons","colors_fnv"}`: scripted map packets
built and written by the real packet (26.x its `STREAM_CODEC`), read back and handled like the
client's network handler (a map state per id, created on first use; 26.x with the first packet's
scale and lock), then the state of that map: scale, `tracking` (1.12.2, 1.16.5), `locked`
(1.16.5, 26.x), the icons (type, x, z, rotation, `name` on 1.16.5 / 26.x) and the FNV-1a 64 hash
of the 16384 colour bytes. 1.12.2 adds one hand-written body whose icon type nibble is past the
enum (the read clamps it). Replayed by `crates/ghast-data/tests/oracle_map_colors.rs` (colours,
decoration names), `crates/ghast-client/src/engine/tests/maps.rs` (every packet through the
wire layer and the engine) and `crates/ghast-client/tests/maps.rs` (through the whole client).
