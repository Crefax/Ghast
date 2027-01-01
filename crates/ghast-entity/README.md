# ghast-entity

Entity tracking for the ghast Minecraft Java Edition client library, 1.8.9 (protocol 47),
1.12.2 (protocol 340), 1.16.5 (protocol 754), 26.1 – 26.1.2 (protocol 775), 26.2 (protocol 776), 26.3 (protocol 777) and 26.4 (protocol 778, feature `v26_4`). It keeps what the vanilla client knows about every entity the server
announced, parsed by hand straight from the packet bodies.

```rust
use ghast_entity::{Applied, Config, v1_8::Tracker};

let mut entities = Tracker::new(Config::default());
// for every clientbound play packet (RawPacket): skip it before decoding if not wanted
// if entities.wants(raw.id) { entities.apply(&raw)?; }
for e in entities.within([0.5, 64.0, 0.5], 6.0) {
    let [x, y, z] = e.position();
    // e.entity_type(), e.yaw(), e.velocity(), e.vehicle(), v1_8::health(e), ...
}
```

## API

- `v1_8::Tracker`, `v1_12::Tracker`, `v1_16_5::Tracker`, `v26_1::Tracker`, `v26_2::Tracker`,
  `v26_3::Tracker`, `v26_4::Tracker` (`v26_2` / `v26_3` / `v26_4` are the `v26_1` source
  compiled over the 26.2 / 26.3 / 26.4 protocol and data modules: same API):
  - setup and packets: `new(Config)`, `apply(&RawPacket)` / `apply_body(id, &Bytes)` returning
    `Result<Applied, DecodeError>`;
  - packet filter: `wants(id)`, `packet_ids()`;
  - store access: `store_mut()` (for `drain_events`).

  All deref to `Entities`:
  - lookups: `get(id)`, `iter()` (skips the bot), `within(pos, r)`, `len()`;
  - the bot: `me()`, `self_id()`;
  - tab list: `player_info(&uuid)`, `players()`, `player_name(id)`;
  - other: `drain_events()`, `config()`, `clear()`.
- `Entity` accessors:
  - identity: `id()`, `uuid()`, `entity_type()`, `is_player()`;
  - position: `position()` (server position), `fixed_position()` (1.8: 1/32 ints);
  - motion: `yaw()`, `pitch()`, `head_yaw()` (degrees), `velocity()`, `on_ground()`, `data()`;
  - links: `vehicle()`, `passengers()`, `leash_holder()`;
  - state: `metadata()`, `equipment(slot)`, `effects()` / `effect(id)`.
- `EntityType`: `Player`, `LegacyMob(u8)`, `LegacyObject(u8)`, `ExperienceOrb`, `Painting` (1.8
  and 1.12: mobs by entity registry id, objects by spawn-object type), `Registry(u16)` (1.16).
  Static info (name, size) via `v1_8::info` / `v1_12::info` / `v1_16_5::info` from ghast-data.
- Version-free helpers on `Entity`: `class()` (`EntityClass::{Player, Item, ExperienceOrb, Mob,
  Object, Painting}`), `item()` (stack of an item entity), `dimensions()` / `size()` / `bounding_box()` (vanilla, see below),
  `is_baby()`, `custom_name_text()` (plain text on every version), `framed_map()` (the map id
  an item frame shows: 1.8.9 / 1.12.2 damage, 1.16.5 `map` tag, 26.x `map_id` component, which
  the 26.x tracker keeps without the metadata store too), `frame_rotation()`, `frame_facing()`;
  `Entities::near` is an alias of `within`.
- Per-version helpers: `health`, `item`, `flags`, `custom_name`, `is_baby`, `frame_item` (an
  item frame's item), `meta::*` indices (incl. `FRAME_ITEM` / `FRAME_ROTATION`); 26.x also
  `custom_name_text`.
- `Config` (`#[non_exhaustive]`; build it with `Config::default().with_metadata(..)` etc.):
  `metadata`, `equipment`, `effects`, `player_list`, `events`, `skins`, `player_names`.
  Everything is on by default except `events`, `skins` and `player_names`. `player_names`
  (with `player_list` off) keeps only each tab-list entry's name and game mode (~62 bytes per
  entry), enough for `player_name`, `tab_name` / `tab_game_mode` and the 26.x
  `scoreboard_name` / `game_mode` / `is_spectator`; the tab-list packets (`PLAYER_LIST_IDS`)
  must reach the tracker whenever `Config::reads_tab_list()`. `PlayerInfo` is `#[non_exhaustive]` too (read-only). With `skins`, `PlayerInfo::textures` keeps the base64
  `"textures"` profile property (skin / cape URLs) of tab-list entries. `Event` covers spawned / removed / moved / velocity / status / metadata /
  equipment / effects / mounted / collected / player list / hurt / arm swing (`Event::Swing { id,
  off_hand }`: the `animation` / `animate` packet, read only with `events` on).
  `Event::PickedUp(Pickup)` follows each `Event::Collected` with what was taken: the collected
  entity's type and class, the collector resolved like the client (`by_self`: our id or an id
  the client does not know), the packet's count (`None` on 1.8), the item stack the client held
  (raw item id, count) and whether the packet removed the entity.
- Packet id lists per version: `CORE_IDS`, `METADATA_IDS`, `EQUIPMENT_IDS`, `EFFECT_IDS`,
  `PLAYER_LIST_IDS`, `EVENT_IDS` (wanted only with `Config::events`).

The bot's own entity (id from `login`) has an entry with metadata, effects, equipment and riding
state, but **no position**: the client owns the bot's position, and movement packets for its id
are ignored.

## Vanilla behaviour reproduced

Checked with javap against the local 1.8.9 client (`ClientPlayNetworkHandler`, `EntitySpawnS2CPacket`),
the official 1.16.5 client jar (`ClientPlayNetworkHandler`, `EntityS2CPacket`), and the 1.12.2
client read with Legacy Yarn names in the oracle's git-ignored cache. Only these conclusions are
in this repository; no Mojang-derived files are.

| | 1.8.9 | 1.12.2 | 1.16.5 |
|---|---|---|---|
| server position | `int` 1/32 (`serverPos`); `pos = serverPos / 32.0` | spawn / teleport doubles, after a move `tracked / 4096.0` | packet coordinates (`f64`) |
| spawn / teleport | sets `serverPos` | sets the exact doubles and `tracked = floor(x*4096)` | sets the exact doubles |
| relative move | `serverPos += byte delta` | `tracked += short delta`, **every** axis becomes `tracked / 4096` | per axis: delta 0 keeps the double, else `(floor(x*4096) + d) / 4096` |
| bare `entity` packet | `on_ground = false` | `on_ground = false`, position snaps to `tracked / 4096` | `on_ground = false` |
| angles | `(float)(b * 360) / 256.0F` | same | same |
| velocity packet | `v / 8000.0` (double) | same | same |
| mob spawn velocity | `(double)((float) v / 8000.0F)` | same | same |
| object spawn velocity | read only when data **> 0** | always sent, applied when the (partly reset) data is > 0; llama spit always | always present |
| pickup (`collect`) | removes the entity | removes the entity (the count only feeds the animation) | item: stack shrinks, removed when empty; others removed |
| riding | `attach_entity`; one rider; an unknown vehicle id dismounts | `set_passengers`, `attach_entity` = leash of a mob (unknown holder = none) | `set_passengers` (eject all, then mount), `attach_entity` = leash (0 = none) |
| login | clears everything | clears everything | clears everything |
| respawn | clears on a dimension change; bot: effects, metadata, equipment reset | clears on a dimension change; bot: effects, equipment reset, metadata kept | clears on a world-name change; bot: effects reset, metadata kept |

In both versions a spawn with an existing id replaces it, and unknown types spawn nothing (1.8: also
the abstract mob ids 48/49 and object ids vanilla does not create). Moves for unknown ids are
ignored, and removing an entity detaches its vehicle, passenger and leash links. 1.8 and 1.12
lightning is a weather effect, not tracked by id. 1.12 fishing bobbers spawn only when the
owner (object data) is a known player, and effects are kept for living entities only.

The 1.12 / 1.16 rule "a vehicle the local player controls ignores position packets"
(`canPassengerSteer` / `isControlledByLocalInstance`) is modelled for boats (the bot is the
first passenger); in 1.12 the tracked 1/4096 value keeps following the packets meanwhile.
On 1.16 it also holds for the horse family (not llamas) and for a pig / strider while the bot
holds its stick (`Tracker::set_steering_items`). On 1.12 it holds for the horse family (not
llamas) and for a pig while the bot holds a carrot on a stick (`v1_12::Tracker::set_steer_carrot`).

The pickup rules (the table's row, and on 26.x: an item's stack shrinks by the amount and it goes
once empty, an orb is never removed by the packet, anything else is; an unknown collector means
our own player) are proven on all six versions by the pickup cases of the oracle's non-living
tracking dump (`nonliving_tracking.jsonl.gz`: whole and partial stacks, orbs, arrows, tridents
and other entities, by us, by another player and by an unknown collector, followed by the
server's remove and entity data packets), with the client's item counts compared each tick.

The rendered (interpolated) position is not computed: vanilla moves towards the server position
over 3 ticks, and the 1.8 teleport keeps the rendered position when it is within 1/32. A bot
wants the server position.

Entity sizes (`Entity::dimensions`, `size`, `bounding_box`) use ghast-data's vanilla size
tables, which are checked bit for bit against the oracle. The bounding box is the bit-exact
vanilla centred box at the server position. On top of the type's spawn size, the client-side
variants come from metadata:
- 1.8: slime / magma cube size, wither skeleton, elder guardian, baby ageable mobs, baby zombies
  (the 1.8 client keeps the adult box), small / marker armor stands;
- 1.12: slime / magma cube size (VarInt at 12), baby flag (boolean at 12: ageable mobs and
  zombies), armor stand flags (byte at 11), sneaking players (0.6 × 1.65);
- 1.16: slime / magma cube size, baby flag (piglin index 16, else 15), armor stand flags, and
  the player pose table.

Variants vanilla applies on the next client tick are applied immediately (except the 1.8 baby
ageable mobs with the client view on: their scale follows the age in the next `tick_client`, as
vanilla's world tick does), and the old-min-corner quirk after a resize is not modelled. Hanging entities (paintings, item frames, leash knots) have
no dimensions: their box comes from the block they hang on, the facing and the motive (below).
Variants do not need `Config::metadata`: without it the trackers keep the values the boxes and
`Entity::item` read, for the types that have them and only where they differ from the default (an
adult cow or a plain armor stand keeps nothing).

**Types with their own box (legacy).** Paintings, item frames and leash knots hang where the
client puts them and `Entity::bounding_box` / `drawn_bounding_box` build their box as the client
does; 1.12.2 / 1.16.5 shulkers get theirs from the client view (position packets ignored,
attached-block entity data puts them on the block, their tick keeps them there with the box
stretched away from the attached face by the lid's opening, which the client animates 0.05 per
tick towards the peek amount; 1.12.2 also turns them to yaw 180 every tick). Proven against the
real client (`entity_boxes.jsonl.gz`: drawn position, rotation, box and targeting margin) on
1.8.9, 1.12.2 and 1.16.5. A position packet moves a hanging entity by its tracked position
(`hanging::tracked_move`): a frame onto that position's block, a knot into its centre (keeping
its spawn box: only its constructor builds one), a painting by the floored distance from its
position to the tracked one, which starts at the origin (the painting spawn never sets it). On
1.12.2 every relative move, look and bare `entity` packet re-hangs it from the tracked position;
a teleport within 1/32 of its position leaves it. 1.8.9 puts the entity at the tracked position
itself and keeps its box; only a new block re-hangs a frame or painting (a painting first moves
onto its block's corner), a knot never re-hangs. Not modelled on 1.8.9: such a packet also pushes
the entity up out of the blocks its box (grown 1/32 on x and z) meets, which needs the world (a
1.8 server sends hanging entities hardly any position packets). Paintings never turn after the
spawn. With the
client view on, the 1.12.2 tracker reads shulker entity data even without `Config::metadata`, and
the 1.16.5 tracker keeps an item frame's item (`v1_16_5::item`; a right click with an empty hand
reads it). A knot's spawn block lives in the entity's
rarely-set links block, allocated only when a packet moves the knot to another block.

## 26.1: positions as the client holds them, proven against the real client

The 26.1 client has no separate server position: an entity is where `Entity.position()` says,
and position packets either set an interpolation target (living entities, boats, minecarts,
experience orbs, fishing bobbers: 3 steps) or move the entity at once (everything else; the
type facts come from the jar via ghast-data). `v26_1::Tracker::tick()` runs the client's entity
tick: interpolation (`InterpolationHandler`, doubles, the target follows position changes made
between steps unless the moved box collides: `tick_with(no_collision)` takes vanilla's
`Level.noCollision`), head-rotation lerps, the mob `BodyRotationControl` (body and head yaw),
sleeping (xRot 0), deferred scale-attribute resizes, players leaving the ground as spectators or
passengers, empty item entities being discarded. Entities in unloaded chunk columns do not tick
(the tracker reads the chunk coordinates of `map_chunk` / `unload_chunk`); players always do.

Passengers tick as vanilla's `ClientLevel.tickPassenger` runs them: never on their own, but right
after their vehicle, depth first, and only while they are players or in the tick list themselves;
each such tick takes its interpolation step, then puts the passenger on its seat
(`positionRider`). So a passenger's `position()` is its seat after every tick (until then, and
while it or its root vehicle does not tick, it stays where it was last placed; the server sends
riders no positions). The seat comes from the attachment points the oracle measured in the jar
(`EntityTypeData::seat_points`, per variant and pose, times the slime size and the scale
attribute): the vehicle's passenger point at the passenger's index, turned by the vehicle's yaw,
minus the passenger's vehicle point turned by its own yaw. Cube mobs (slimes, magma cubes,
sulfur cubes) seat at `height - 0.015625 * size * scale`. Camels and camel husks seat at their
body anchor (`Camel.getPassengerAttachmentPoint`), which follows the sit-down / stand-up
animation by `gameTime - |LAST_POSE_CHANGE_TICK|`: the tracker reads the game time from
`set_time` (0 in a new level, one up after each tick) and keeps the camels' pose-change tick
with metadata tracking off too. A chicken or horse-family vehicle turns
a living passenger's body with its own (`positionRider`); every passenger a `set_passengers`
mounts stands up (`setPose(STANDING)`), and a horse-family vehicle turns it to its view
(`AbstractHorse.addPassenger`: the vehicle's head yaw and pitch at the start of its last tick,
`yHeadRotO` / `xRotO`, kept per entity). Not modelled: a rearing horse's, the llama's and the
strider's own offsets, boats and minecarts. Tick list membership follows the passenger's own position, updated at
each move in vanilla's order. `client_moved` seats the other passengers of the vehicle the bot
steers, `tick_early` ticks and seats them with the vehicle. A dismounted entity stays where it
was last seated.

The client's own tick of non-living entities (projectiles, items, orbs, TNT, falling blocks)
is not run here; a caller that runs it (ghast-client with `Interests::ENTITY_PHYSICS`) writes
each tick's result back with `Tracker::client_simulated` (after `tick()`), hands 26.3's
`recordMovement` moves to an interpolation in progress with `client_predicted_move`, and
removes what the client's tick discarded with `client_discarded`.

1.16.5: `v1_16_5::Tracker::client_simulated` writes the client copy (after each tick, and after
each packet a vanilla handler applies differently from the packet coordinates) and
`client_discarded` removes what its tick discarded. From the first write on, `Entity::position`
is the client copy's position and the tracked position (`getTrackedPosition`, which relative
moves add to) is kept apart (`Entity::traced` holds its `f64` bits); a move or teleport still
puts the entity at the new tracked position, as `updateTrackedPositionAndAngles` does.
1.12.2 and 1.8.9: `v1_12::Tracker` / `v1_8::Tracker::client_simulated` / `client_discarded`
the same way (the tracked position is `Entity::traced` there anyway).

Call order per client tick (vanilla's `Minecraft.tick`): apply the tick's packets, pick with
`Entity::position()` / `bounding_box()` (+ `v26_1::pick_radius`, `Tracker::pickable`), then
`tick()`. Packet coordinates (`VecDeltaCodec` base, `Math.round(x * 4096)` + delta) are
`v26_1::server_position`.

Also modelled: spawn rotations (`absSnapTo` for living entities), syncs over 64 blocks and of
non-ticking entities snapping, teleports relative to the interpolation target, `Math.round`
half-up, the duplicate-UUID refusal of the entity lookup (and the id it leaves in the tick list),
players needing a tab list entry to spawn, `putIfAbsent` tab entries and the tab entry a player
entity keeps after removal, sleeping positions moving the entity onto the bed, the fox's own
sleeping flag, slime resizes turning the body, item pickups shrinking the stack. Sizes: baby,
slime / magma cube size, armor stand small / marker, every pose (sleeping, player poses, camel
sitting, digging warden, ...) and the `minecraft:scale` attribute (modifiers in packet order;
vanilla sums several per operation in hash order), with fixed dimensions not scaled.

**Proof:** the oracle's `EntityTrackDump` sends random entity packets as wire bytes through the
real `ClientPacketListener` and records every entity at pick time (position, rotation, head and
body yaw, box, on-ground, pickable, ticking, riding links, item counts, tab list).
`tests/oracle_26_1.rs` replays `tests/golden/26.1/entity_tracking.jsonl.gz` (24 cases x 72
ticks) with metadata tracking on and off at 0 diffs; a 500 x 100-tick run
(`ORACLE_TRACKING=oracle/cache/26.1/tracking/...`): 0 diffs over 8.66 M compared fields.
`tests/v26_1.rs` runs the vanilla 26.1.2 capture (39 spawns) through the tracker.

26.3 (2026-11-27): `tests/oracle_26_3.rs` replays `tests/golden/26.3/entity_tracking.jsonl.gz`
(incl. stepped move paths; 2,880 ticks, 11,954 packets) at 0 diffs. What 26.3 changed: relative
moves and position syncs carry stepped position paths, and living entities interpolate in steps.
`tests/v26_3.rs` holds the known-answer tests for the 26.3 deltas and runs the vanilla 26.3
capture through the tracker.

26.4 (2026-12-09): `tests/oracle_26_4.rs` replays `tests/golden/26.4/entity_tracking.jsonl.gz`
and `entity_boxes.jsonl.gz` at 0 diffs. What 26.4 changed: the stepped interpolation spreads
each tick over the queued steps by weight (a step weighs its tick count, a linear one the
type's update interval; players interpolate over 3 steps), stepped paths carry
`startImmediately` (it drops the queued steps), the position sync carries the head rotation,
`add_entity_motion` adds to an entity's motion, `Mth.sin` / `Mth.cos` round their table index
(shulker boxes, seats), armor stands snap head and body to yRot at spawn, item frames keep the
spawn packet's position as their codec base, and shulkers open with `Mth.approach`. Two shared
fixes came with it: an empty item entity riding a vehicle is discarded in its ride tick, and a
cube mob's (never set) baby flag refreshes its dimensions like vanilla's `AgeableMob`.
`tests/v26_4.rs` holds the known-answer tests and runs the vanilla 26.4 capture.

Not modelled on 26.1: client-side physics of non-interpolated entities between packets (items,
projectiles and experience orbs move on their own), the seats listed above (rearing horses, ...),
controlled vehicles other than boats, body / head turning of creakings,
happy ghasts, phantoms, shulkers, armadillos (own body controls) and players' body yaw,
velocity decay (`velocity()` is the last value sent), phantom size, pufferfish puff state,
display interpolation durations, a riding shulker's attach face (vanilla turns it down at
`startRiding`), the client's own reset of a moved shulker's peek entry in the metadata store
(the box follows it), and the tick order of entities in one chunk section when a column loads
(vanilla keeps the order they entered the section in; the 26.1 entity tracking replay still
shows 12 tick-order misses from one case, 26.2 and 26.3 none).

**Types with their own box (26.x).** Item frames, glow item frames, paintings, leash knots,
shulkers, interaction entities and wind charges have no centred dimensions box; the tracker
places them and `Entity::bounding_box` builds their box as the client does: hanging entities
from the block they hang on (`floor` of the spawn / move position), the facing (spawn data, then
the direction entry; it also turns the entity), a framed map (`map_id` component: 1 × 1 instead
of 0.75 × 0.75) and the painting variant's size (the vanilla registry by id, or an inline
variant; even sizes shift the box half a block left and up), with the position at the box centre
(an item frame's packet base too); knots 0.375 above their block's bottom; shulkers snapped onto
their block (unless riding), the box opened from the attach face by the peek amount the client
animates 0.05 per tick and the scale (capped at 3, `Shulker.sanitizeScale`) of the last box
rebuild; interactions from the width / height entries; wind charges lowered by 0.15. Pick radii
come from the type facts (wind charges 1.0). Only these types run any of it (one flag test at a
spawn, a move of a non-interpolated entity, a metadata packet and a tick). **Proof:**
`tests/golden/26.{1,2,3}/entity_boxes.jsonl.gz` (oracle `EntityBoxDump`, 1440 ticks each),
replayed by the `entity_boxes_match_the_real_client` tests with metadata on and off: positions,
rotations, boxes, pick radii and tick order at 0 diffs. Equipment items carry id and count only (no components);
item entity stacks keep their components (`v26_1::item_stack`).

Not tracked yet by this crate (1.8 – 1.16): `update_attributes` (`ghast-client` reads the
player's own attributes from it on every version, and on 1.12 / 1.16 a ridable mount's speed and
jump strength), `entity_status` state (only an event), and the 1.16 `entity_sound_effect` /
`camera`.

**Found in passing:** minecraft-data (and so the generated `ghast_protocol::v1_8` `spawn_entity`)
reads the object velocity when `objectData != 0`, while vanilla reads it only when `> 0`. This
crate parses that packet itself and follows vanilla.

## Performance

- Hand parsing from the body with the protocol's bounds-checked `Reader`. Movement, look,
  teleport, velocity, head rotation, status and destroy packets allocate nothing. Metadata is
  parsed into a reused scratch buffer and committed only when the whole packet is valid. Scalar
  updates overwrite in place; only strings, items and NBT allocate, as private copies, so
  nothing pins a packet buffer.
- Lookups: one `HashMap<i32, Entity>` probe with a one-multiply hasher.
- `wants(id)` is a 256-bit mask check, so the client can drop unwanted packets before decoding.
  With metadata, equipment, effects and the tab list off, only the movement core is parsed, and
  entity data for the types whose box or item stack reads it.
- `player_info` skips profile properties (skins) without allocating; with `Config::skins` only
  the `"textures"` value is copied (one allocation per added player).

Bench (`cargo bench -p ghast-entity`, x86-64 WSL): a busy stream of 10,000 packets over 300
entities (35 % rel move, 20 % move+look, 15 % look, 10 % head rotation, 7 % velocity, 6 % teleport,
5 % metadata, 2 % status):

| | per packet |
|---|---|
| 1.8 tracker, everything on | 25 ns (40 M packets/s) |
| 1.8 generated full decode alone (no tracking), for comparison | 29 ns |
| 1.16.5 tracker, everything on | 26-29 ns (shared machine) |
| 26.1 tracker, everything on (same mix, 26.1 formats; syncs instead of teleports) | 40 ns |
| 1.16.5 / 26.1 relative move alone | 22 ns / 39 ns |
| 26.1 `tick()`, 300 interpolating zombies / 300 settled | 40 ns / 7 ns per entity |
| `wants()` filter check | 0.8 ns |

Where 26.1 spends the extra time per move (measured by removing parts): about 13 ns is the
client's interpolation bookkeeping on every position packet (compare with the running target,
store target, rotation and the previous position / rotation, as `InterpolationHandler.interpolateTo`
does), about 7 ns the second cache line of the boxed 26.1 state. Syncs read 64 bytes instead of
1.16's 34-byte teleport and look up the chunk. LpVec3 velocities cost what 1.16's shorts do.

Memory: `size_of::<Entity>()` is 168 bytes with every version compiled in and 160 without
the 26.x versions (232 / 224 up to 0.4.3); the hash map slot adds the key (176 bytes). The
metadata is one exact-size heap block (112 bytes per entry), passengers, leash and effects one
more block that only entities with any of them allocate. A 26.x entity adds one 120-byte heap
block (interpolation target and previous step, head / body turn, cached dimensions, size keys;
the `VecDeltaCodec` base lives inline in the entity's version slot). A 26.1 player with the two
metadata entries a server sends at spawn takes 520 bytes in all (`bytes_per_tracked_entity`
pins it). Maps give memory back once they hold under a quarter of their capacity.

## Tests

```sh
cargo test -p ghast-entity
cargo bench -p ghast-entity
```

- `tests/v1_8.rs`, `tests/v1_12.rs`, `tests/v1_16_5.rs`: known answers for every packet type,
  from hand-built bodies:
  - fixed-point positions and float-vs-double velocity cases;
  - the data > 0 velocity rule;
  - all 14 1.12 and 19 1.16 metadata serializers;
  - riding, leash and pickup rules;
  - the controlled boat;
  - login / respawn rules;
  - the tab list (properties skipped);
  - configuration filters.
- `tests/robustness.rs`, every version:
  - every wanted packet id × 300 seeds of the protocol's `testgen` values (encoded by the
    generated codecs, which are checked against node-minecraft-protocol) is accepted;
  - metadata is equal to the generated codec's decoding for 500 seeds;
  - proptest: random bodies, mutated / truncated generated packets, and random
    spawn / destroy / move / mount / pickup sequences never panic and keep vehicle / passenger
    links consistent.
- Live (`tools/live_check.py`, needs the local labs, see `lab/README.md`):
  - setup: `examples/live_probe.rs` connects as `GhastBot3`. The script summons armor stands,
    a bat, an item, an XP orb, a minecart, a boat and an armor stand riding a boat. It moves two
    armor stands with 30 small random teleports each, lets the bat fly and then freezes it.
  - check: it compares the tracked server positions with the server's own (`entitydata` /
    `data get entity`).
  - result 2026-11-04: **1.8: 10/10 exact** (`floor(x*32)/32`), **1.16.5: 9/9 exact**
    (`floor(x*4096)/4096` or the exact double); riding links correct; the 1.16 item was
    picked up by the bot and is gone on both sides.
  - lab note: `spawn-animals=false` removes summoned animals and golems at once, so the live
    check uses non-animal entities.
