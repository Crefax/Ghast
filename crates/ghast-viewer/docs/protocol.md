# Bot screen wire protocol

The page and the server talk over one WebSocket per page (`/ws`). Every message is binary and
little endian. There are two revisions:

- **Revision 2** draws a session with its own version's blocks: native state ids, the world's own
  heights. Its messages have ids from 32 up; some of revision 1's are shared.
- **Revision 1** draws everything with 1.8.9's blocks in a 256 rows high world. It is what
  recordings made before revision 2 hold, so the page keeps reading it.

What an id has never changes; it may get more (see "Later additions"). A server speaks revision 2 to a
page that connects with `/ws?proto=2` and revision 1 to any other; `HELLO` says which.

| | server | page | known bytes |
|---|---|---|---|
| shared, revision 1 | `src/protocol.rs` | `web/src/shared/protocol.ts` | `tests/known_frames.rs` |
| revision 2 | `src/protocol2/` | `web/src/shared/protocol2.ts` | `tests/frames2.rs`, `web/test/protocol2.test.ts` |

## Frames and messages

A WebSocket message (a *frame*) is a run of messages, each
`[u8 type][u32 length][payload]`. The server sends:

- one frame per client tick (the bot's pose, entity moves, block changes and other changes of
  that tick), only when something changed;
- one frame per chunk column.

Unknown types are skipped by their length, so new message types can be added without a new
revision. Type `0xff` is reserved for "skip me" (a replay blanks the recorded `HELLO` this way).

### Later additions

Server, page and recordings may be of different releases. So messages change only in these ways:

- A binary message may get longer at its end: new fields come after the last one it has, and stay in the
  order they were added. Nothing is put between what is there, and the entries of a list keep their size:
  more about them is a list of its own after it.
- A reader reads what it knows and ignores the rest of the payload. One that knows more than was sent takes
  the fields that are not there as absent, not as 0: an older recording ends before them (`more` in
  `protocol2.ts`; in Rust the `Reader` ends with the message).
- The bodies of `COLUMN` and `BIOMES` get longer in the same way, inside what is deflated.
- Json gets new fields, also in `META` and `EQUIP2`, whose json is the rest of the payload. Fields a reader
  does not know are ignored, missing ones have their default.

A seek may drop what the server that makes it does not know of a list; messages it does not take apart
(`STATUS`, `SPAWN2`, …) it sends on whole.

Types used below:

- `str` is a `u16` byte length followed by UTF-8.
- `json` is a whole payload of UTF-8 JSON.
- Angles are radians. Yaw 0 looks to −z (north), and +yaw turns left (π/2 looks to −x). Pitch
  > 0 looks up. Conversion from vanilla degrees: `yaw = π − yaw°·π/180`, `pitch = −pitch°·π/180`.
- Times (`serverMs`) are the server's clock in ms: the Unix time when it was first asked, then on
  evenly, also when the computer's clock is set (from 0.9.8 on; before, that clock). The page estimates
  the offset with `PING`/`PONG` and interpolates poses with it.
- `SELF` (`0xffffffff`) stands for the bot itself, wherever an entity id stands. The bot's own entity is
  never spawned on the page.

## Messages of both revisions

| type | name | payload |
|---|---|---|
| 1 | HELLO | json, see each revision |
| 2 | STATE | json, see each revision |
| 4 | UNLOAD | `i32 cx, i32 cz` |
| 6 | POSE | `f64 serverMs, u32 tick, f64 x, y, z, f32 yaw, pitch, u8 flags, f32 vx, vy, vz`. Flags: 1 ground, 2 flying, 4 sneak, 8 sprint, 16 swung since the last pose, 32 using the held item, 64 riding, 128 the swing was the off hand's (revision 2) |
| 8 | MOVES | `u16 n × (u32 id, f64 x, y, z, f32 yaw, pitch, headYaw)` |
| 9 | REMOVE | `u16 n × u32 id` |
| 13 | TIME | `f64 serverMs, f64 worldAge, f64 timeOfDay`: ticks, in revision 2 with the days (the moon goes by them) and by the clock of the dimension the bot is in; negative: the daylight cycle is off. A dimension without a day: −6000 |
| 14 | PONG | `f64 clientMs, f64 serverMs` |
| 15 | RESET | empty: drop every column and entity (a new session; a replay seeking back) |
| 17 | WEATHER | `f32 rain, f32 thunder` (0..1) |
| 18 | EVENTS | `u16 n × (u32 id, u8 event)`. Event: 0 arm swing, 1 hurt, 2 death; revision 2 also 3 a swing of the off hand, 4 a critical hit, 5 one of an enchanted weapon, and from 128 on the game's own entity events (`entity_event`), less 128 |
| 19 | ESTATE | `u16 n × (u32 id, u8 flags, u32 vehicle id + 1)`. Flags: 1 fire, 2 sneak, 4 sleeping, 8 sprint, 16 using an item, 32 invisible; revision 2 also 64 glowing, 128 flying with an elytra. Vehicle 0 = none |
| 20 | COLLECT | `u32 collected id, u32 collector id`: an item or orb flies to its collector (a `REMOVE` follows) |
| 22 | SKIN | `u32 id, u8 flags, str skin, str cape`. Flag 1 = slim arms. Paths are relative to the page (`skins/<sha>.png`); '' = the default skin / no cape. Sent after the entity's spawn, and again when a download finished or the profile changed |
| 25 | EXPLOSION | `f64 x, y, z, f32 radius, u16 n × (i8 dx, dy, dz)`. Revision 1 only, see `BLAST` |
| 26 | LIGHTNING | `f64 x, y, z` |
| 27 | REPLAY | `f64 cursor ms, f64 duration ms, f32 speed, f64 start`: a recording's playback state, about 4 per second |

A `y` in these is the world's in revision 2 and the page's (see `worldMinY`) in revision 1.

## Revision 2

`HELLO` is `{protocol: 2, game, assets, account, mode, viewDistance, now, build?, replay?}` and `STATE`
`{inGame, message, status, account, game, assets}`. `game` is the session's version (`"1.8.9"`,
`"1.16.3"`, `"26.4.1"`, …), `assets` `{id, manifest}` the files to draw it with (the manifest and the
files it names: `web/src/shared/data.ts`). Both are missing before the bot has joined for the first
time: then the first `STATE` that has them counts. `replay` = `{name, start, duration}` on a
recording's socket. `build` (from 0.9.4 on) names the script and worker the server serves; the page it
serves has the same in `window.__VIEWER.build`. A page that connects again and finds another one was
open while the bot was updated: it is to be loaded again.

Block states are the session version's own ids (1.8.9 and 1.12.2: `id << 4 | meta`) and every `y` is
the world's. A `pos` is `i32 x, i16 y, i32 z`.

### The world

| type | name | payload | sent |
|---|---|---|---|
| 32 | WORLD | json, below | in the snapshot and after every `RESET` into a world, before anything that has a position |
| 33 | COLUMN | `i32 cx, i32 cz, u8 deflated`, a column body (raw deflate when `deflated` is 1) | nearest first; again when the server sent the column again. Replaces the column, its tiles too |
| 34 | BLOCKS2 | `u16 n × (i32 cx, i8 sy, i32 cz, u16 k × (u16 at, u16 state))`: the changed blocks of one 16×16×16 section, `at` = `x + 16·(z + 16·y)` in it, each position once | on change |
| 35 | TILES | `u16 n × (pos, u32 length, json)`: block entities that changed. Length 0: gone | on change |
| 37 | BIOMES | `i32 cx, i32 cz, u8 deflated`, then `u8 sections` and a biome part (below) | on change |
| 38 | CRACKS2 | `u16 n × (pos, u8 stage 0..9)`: every block being broken now. Replaces the previous list | on change |
| 54 | BLOCKEVENT | `u16 n × (pos, u8 a, u8 b)`: vanilla's block events for the block that stands there: a piston (a: 0 extends, 1 retracts, 2 drops the block; b: its side), a bell (a 1; b the side), a note, a spawner, an end gateway. A one-off: not in a snapshot, dropped by a seek | when it happens |
| 55 | LIDS | `u16 n × (pos, u8 viewers)`: a chest, ender chest or shulker box is open while `viewers > 0` | the open ones in the snapshot, then on change |
| 56 | COLUMNS_DONE | `u16 columns`: every column the bot has in view was sent since the last `RESET` | once per `RESET` |
| 61 | BORDER | json, below: the world border (from 0.9.8 on) | in the snapshot and on change, not while it moves as it was told |

In one frame they come in the order `BLOCKEVENT`, `BLOCKS2`, `TILES`, `BIOMES`: a block event is about the
block before the frame's changes. A block whose state changes loses its tile. For every entry of
`BLOCKS2` whose new block can have a tile, the `TILES` of the frame says what it is now or that there is
none, also when the state is the one the page has (a sign broken and set again). Changes in a column
the page does not have are to be ignored: the column has them when it comes. Lids are not part of a
column: they stay when it is sent again. `UNLOAD` drops the lids in it, `RESET` everything.

There is no light on the wire: the page computes it from the blocks, as the client does.

Data from the server's registries (`typeData`, a biome's `data`) is its NBT as JSON: booleans are 0
and 1 there.

`WORLD`:

| field | |
|---|---|
| `dimension` | the world's name as the server gives it (`minecraft:overworld`, a server's own; 1.8.9 and 1.12.2: `0`, `-1`, `1`) |
| `type` | the dimension type (`minecraft:overworld`, `minecraft:the_nether`, `minecraft:the_end`, a server's own): the look belongs to it, not to the name |
| `typeData` | the type's registry entry when the server sent one; without it the client's own entry counts |
| `minY`, `height` | the build height; columns have `height / 16` sections |
| `hasSkyLight`, `hasCeiling`, `ambientLight` | as in the dimension type |
| `seaLevel` | sent by 26.x servers, 63 before |
| `zoomSeed` | the seed of the noise that blurs biome borders, for biomes in 4×4×4 cells: a 64-bit number as a string |
| `biomes` | `[{name, data?} or null, …]`: a biome id is an index into it, on every version (`null`: no biome has that id). `data` where the server sent the registry entry |

`BORDER` replaces the last one, and a `RESET` takes it away. `null`: there is none anybody could get to (all its
sides are more than 29 million blocks out, as those of every world without a border of its own); a world that never
had another one has no message. A page from before 0.9.8 skips it and shows no border, a recording from before has
none.

| field | |
|---|---|
| `x`, `z`, `size` | its centre and how wide it is: the sides are at `x ± size / 2` and `z ± size / 2` |
| `max` | no side is farther from 0 than this: one that would be is there, each by itself, so that the area need not be a square (the server's `max-world-size`, from 0.9.9 on). Missing: 29999984 |
| `to`, `at`, `left` | only of one that moves: it was `size` wide in client tick `at` (that of `POSE`) and goes on evenly to `to` within `left` ms, 50 a tick. The page moves it by itself; that it has arrived is not said |
| `warnBlocks`, `warnTime` | the distance and the time it warns at, as the server sent them: the time in seconds, in 26.x in ticks |

A column body:

```text
i8  bottom section (world y / 16), u8 sections: all of the dimension's, air too
per section, bottom up:  cells(4096)              block states, x + 16·(z + 16·y)
biome part:
    u8 layout
    0  nothing known
    1  cells(256)                                 x + 16·z            (1.8.9, 1.12.2)
    2  per section cells(64)                      x + 4·(z + 4·y), one per 4×4×4 blocks (1.16.5 to 26.3)
    3  per section cells(4096)                    one per block       (from 26.4 on)
u16 tiles × (u8 x | z << 4, i16 y, u32 length, json)

cells(n):
    u8  bits per value (0, 1, 2, 4, 8 or 16)
    u16 palette size, palette size × u16
    n · bits / 8 bytes:  0 bits  → none, all are palette[0]
                         16 bits → n × u16, the values themselves (the palette is empty)
                         else    → palette indices, LSB first; one past the palette means palette[0]
```

This is how the bot keeps its world, so a column costs a copy and the deflate.

A tile's json is what its block state does not say, reduced to what is drawn. Blocks without
anything to add (chests; from 1.13 on beds and shulker boxes) have none.

| `kind` | fields |
|---|---|
| `sign` | `front`, `back?`: `{lines: [4 × text], color? (default black), glow?}`. Every version's signs have this shape; `back` from 1.20 on |
| `banner` | `patterns: [[pattern, dye], …]` from the bottom layer up (`stripe_bottom`, …, by the names of 1.20.5 on, for old versions too; a server's own as `ns:name`); `base?` its dye in 1.8.9 and 1.12.2 |
| `head` | `skin?`: a player head's served skin path. It comes with another `TILES` once the download is done. `type?`, `rot?` (0..15) in 1.8.9 and 1.12.2 |
| `bed` | `color` (1.12.2) |
| `pot` | `contents`: the blockstates value (1.8.9, 1.12.2) |
| `sherds` | `sherds`: the four item ids of a decorated pot (back, left, right, front) |
| `items` | `items: [item or null, …]` on a campfire (4) or a shelf (3; `bottom?`: aligned to the bottom) |
| `brushed` | `item`, `side`: suspicious sand or gravel being brushed |
| `spawner` | `entity`: the entity type in a spawner or trial spawner |
| `vault` | `item`: what a vault shows |
| `beacon` | `levels`: the beam is on while it is above 0 |
| `moving` | `state`, `dir`, `extending`, `progress`, `source?`: a block a piston moves |

A `text` is the server's component as JSON (a string, perhaps with `§` codes, an object or a list):
the page resolves translations and fonts. A `dye` is a name (`light_gray`). Sides are 0 down, 1 up,
2 north, 3 south, 4 west, 5 east.

An `item` is `{id, count?, damage?, max?, rarity?, glint?, dye?, trim?, model?, cmd?, brew?, potion?,
effects?, skin?, banner?, bundle?, charged?, map?, fireworks?, flight?, name?, title?, lore?, ench?,
unbreakable?, quiet?}`:
what is drawn or named, defaults left out. The type `Item` in `protocol2.ts` says what each field is.
An item in a block's tile has only what is drawn.

### Entities

| type | name | payload | sent |
|---|---|---|---|
| 39 | SPAWN2 | `u32 id, u8 kind, str type, 16 bytes uuid, f64 x, y, z, f32 yaw, pitch, headYaw, f32 width, height, i32 data`. Kind as in revision 1's `SPAWN`; type `minecraft:zombie`, in 1.8.9 the entity list name (`PigZombie`); data: a falling block's state, the side a painting or item frame looks to, an orb's value, else the spawn packet's. Under an id the page has: a new entity | when it appears. Not for lightning, which is a `LIGHTNING` on every version |
| 40 | META | `u32 id`, json: the metadata that changed, by name. `null`: back to the default | after the `SPAWN2` when something is not the default, then on change |
| 41 | EQUIP2 | `u32 id`, json `{main?, off?, feet?, legs?, chest?, head?, body?, saddle?}`: items. Everything it wears; replaces the last one | when not empty, then on change |

The names in `META` are the same for every version: those of 26.x's entity fields (`baby`, `health`,
`custom_name`, `custom_name_visible`, `pose`, `size`, `wool`, `variant`, …), plus `name`, a player's
profile name. Values are numbers, booleans, strings, texts, items, or lists of numbers (positions,
rotations); registry values go by name (`minecraft:ashen`), blocks as state ids. The page ignores
names it does not know. The flags every entity has and what it rides are in `ESTATE`. Not metadata,
but here too:

| field | |
|---|---|
| `name` | a player's profile name |
| `baby` | it is a baby, however its version says so |
| `leash_holder` | the entity (or `SELF`) that holds its leash |
| `seat` | its place on what it rides, 1 for the second rider; the first has none |
| `sleeping_pos` | the bed it lies in |
| `skin`, `slim` | of a mannequin: its served skin path, and whether its arms are slim |
| `effect_particles` | 26.x, the swirls of the effects it is under: `[{name, …}]`, a particle's name with the fields of `PARTICLES2`'s json. Before: `effect_color`, all of them mixed (0: none) |
| `particle` | what an area effect cloud is of, in the same form (`{name, …}`). In 1.16.5 the name alone, its colour is `effect_color`; in 1.12.2 the version's number |
| `attached_to_target` | the entity (or `SELF`) a rocket pulls along |
| `attack_target` | the entity (or `SELF`) a guardian aims at |

`META`, `EQUIP2` and `ESTATE` under `SELF` are the bot: `pose` (wings, bed, swimming), what it holds and
wears, its flags and vehicle. They come after every `RESET` into a world, the `META` with `clear`, and
`EQUIP2` also when the bot has nothing on.

### Effects

| type | name | payload |
|---|---|---|
| 57 | PARTICLES2 | `u16 n × (str name, f64 x, y, z, 3 × f32 spread, 3 × f32 speed, u16 count, u8 even, u16 length, json)`: what the server spreads. The name is that of 1.13 and later on every version (`flame`). `even` 0: place and speed of each go by the bell curve; 1: the place evenly between 0 and `spread`, the speed as it is; 2: the speed evenly too. Count 0: a single one, that flies `spread · speed`. The json (length 0: none) has what the kind needs: `block`, `item`, `color`, `alpha`, `to`, `scale`, `power`, `roll`, `delay`, `target`, `entity`, `ticks` (`SprayData` in `protocol2.ts`) |
| 58 | WORLDEVENT | `u16 n × (pos, i32 event, i32 data)`: the game's level events by the version's numbers. The state of 2001 (a block breaks) is a native one on every version |
| 59 | BLAST | `f64 x, y, z, f32 radius, u16 blocks, str particle, u16 n × (i8 dx, dy, dz)`: an explosion, how many blocks it broke, the particle it begins with ('' none) and the broken blocks where the server says them (to 1.16.5) |

One-offs within 64 blocks of the bot, at most 64 of each kind in a tick: not in a snapshot, dropped by a
seek and by a page that is too slow.

### The bot and its panels

| type | name | payload |
|---|---|---|
| 44 | STATUS | `f32 health, maxHealth, absorption, u8 food, f32 saturation, i32 xpLevel, f32 xpProgress, u8 armour points, i16 air, i16 maxAir, u16 frozen, u8 gameMode, u8 hardcore, f32 vehicleHealth, vehicleMaxHealth, f32 jump`. Air in ticks, negative while drowning; `frozen` ticks in powder snow (140: frozen); vehicle 0 without a living one; `jump` 0..1, negative without a jump bar |
| 42 | INVENTORY2 | patch `{held, slots: {number: item}, cursor?}`: the bot's own inventory (window 0) |
| 43 | WINDOW | patch `{id, kind, title?, size, slots, props, offers?}`: the open window, its slots and then the inventory's; `kind` by the names of 1.14 and later on every version; `offers`: a villager's trades `[{buy, buy2?, sell, out?}]`; `null`: closed |
| 45 | EFFECTS | patch `{effects: {id: {amp?, until?, ambient?, hidden?}}}` |
| 46 | TABLIST | patch `{players: {uuid: {name, display?, bars?, mode?, order?, skin?, hatless?}}, header?, footer?}`: the players the list shows, once a second at most unless somebody comes or leaves. `bars` is the ping as its 0..5 bars: it changes far less often than the ping |
| 47 | TEAMS | patch `{teams: {name: {prefix?, suffix?, color?, nametag?, seeInvisible?}}, members: {player or uuid: team}}`: of the players in the list and the entities around |
| 48 | SCORES | patch `{sidebar?: {title, lines: [{text, score?}]}, list?, listHearts?, below?, belowTitle?}`; a line is written as its team does (prefix, name, suffix); a score is missing when the server hides it; `list` and `below` are tables by player name, of the same players as `TEAMS`, a number or a text |
| 49 | BOSSBARS | patch `{bars: {uuid: {title, progress, color?, notches?, darken?, fog?, at}}}` |
| 53 | COOLDOWNS | patch `{items: {item or group: {from, until}}}` |
| 50 | TITLE | json `{title?, subtitle?, at, fadeIn, stay, fadeOut}` or `null`; replaces the last one |
| 51 | ACTIONBAR | json `{text, at}` or `null`; replaces the last one |
| 52 | CHAT | json `{clear?, lines: [{text, at}]}`: new lines. The page keeps the last 100 |

Points in time (`at`, `from`, `until`) are client ticks, the `tick` of `POSE`: a duration that runs
down changes nothing and costs nothing. `STATUS` goes out when one of its numbers changed.

A *patch* is a json object with what changed since the last message of its type:

- a field replaces the one before, `null` removes it;
- in a table (`slots`, `props`, `effects`, `players`, `teams`, `members`, `list`, `below`, `bars`,
  `items`) each entry replaces its own as a whole, `null` removes it;
- `clear: true` forgets everything first. Every connection and every new session begins with it;
- the payload `null` makes the whole state `null`.

`RESET` does not touch these messages: they are about the bot, not its world. (`DRAW` below is the
exception.)

1.8.9 has no boss bars of its own: `BOSSBARS` has the wither or dragon in view under the key `boss`.

What the panels show of others (`TEAMS`, `SCORES`, `BOSSBARS`, `TITLE`, `ACTIONBAR`, the header and footer in
`TABLIST`) and `CHAT` depend on the viewer's options `panels` and `chat`: a server says most of it once, at
the join, and a bot that did not listen then has nothing to tell.

### What the bot's program draws

| type | name | payload |
|---|---|---|
| 60 | DRAW | patch `{layers: {name: {label?, color?, line?, done?, boxes?, marks?}}}` (from 0.9.4 on): lines, boxes and marks the program shows in the world (`Viewer::draw`), such as the path the bot is going to walk |

| field | |
|---|---|
| `label` | what the layer is, for people; else its name |
| `color` | `0xRRGGBB`; without one the page picks it |
| `line` | `[x, y, z, x, y, z, …]`: one line through these points of the world |
| `done` | so many of its points are behind the bot |
| `boxes` | `[x0, y0, z0, x1, y1, z1, …]`: two opposite corners each |
| `marks` | `[{at: [x, y, z], text?}, …]` |

`layers` is a table: a layer replaces the one of its name as a whole. The layers belong to the world:
other than the panels, `RESET` drops them. They come with the tick after they changed (one of more than 256
points, boxes and marks at most every 10 ticks), all of them in the snapshot, and not at all when the
program draws nothing. They are in every page's stream (no channel) and in recordings.

### Channels

A page that hides its panels can do without their messages: `WANT` says which channels it wants.
Until the first `WANT` it gets all of them.

| bit | channel | messages |
|---|---|---|
| 1 | HUD | `STATUS`, `INVENTORY2`, `WINDOW`, `EFFECTS`, `COOLDOWNS` |
| 2 | SOCIAL | `TABLIST`, `TEAMS`, `SCORES`, `BOSSBARS`, `TITLE`, `ACTIONBAR`, `CHAT` |
| 4 | FX | `PARTICLES2`, `WORLDEVENT`, `BLAST` |

The world, the entities and the pose always come, what the bot holds and wears too (`EQUIP2` of
`SELF`). A channel no page or recording wants costs the bot nothing. One that is wanted again begins
with everything there is (`clear`). Recordings have all of them.

### Limits

A server can send texts of megabytes. The bot cuts what no screen shows before it reaches a page:

| what | at most |
|---|---|
| a text | 512 characters; a chat line, the player list's header and footer and a text display 2048. 256 parts, 32 levels, and 16 bytes of other fields (colours, fonts, …) for each character it may have. What a click or the mouse over it does is left out |
| a name (player, team, item id) | 128 characters |
| an item | 40 lines of lore with 4096 characters together, 64 enchantments, 16 banner layers, 16 firework bursts with 32 colours each way; one that is still over 16 KB loses its lore |
| the player list | the first 100 players in the game's order (it shows 80) |
| teams, scores by name | 400 names |
| a table of a panel (`players`, `teams`, `list`, `below`) | 512 KB: rows over it are left out |
| a window | 128 slots, 32 properties, 64 trades |
| boss bars, effects, cooldowns | 32, 128, 128 |
| chat | the last 100 lines |
| an explosion | 4096 broken blocks |
| the json of a particle | 64 KB: one over it is left out |
| drawn layers | 16 and the viewer's own three for the bot's walk (`ghast:…`), each with 4096 points, 512 boxes and 256 marks; 128 characters of a name or label, 80 of a mark's text |
| registry data in `WORLD` | 4096 biomes; a biome's `data` 16 KB, all of them 512 KB; `typeData` 64 KB. What is over it is left out |

## Revision 1

`HELLO` is `{protocol: 1, version, account, mode, viewDistance, now, replay?}` and `STATE`
`{inGame, message, status, account}`. For a 1.12.2, 1.16.5 or 26.x session both add `game` (the
session's version name), `drawnWith: "1.8.9"` and `worldMinY` (0 for 1.12.2 / 1.16.5): page `y` =
world `y − worldMinY`, and blocks and items are drawn with 1.8 stand-ins where 1.8 has none (see
`ITEMS` / `ENTITY` for the real names). A recording started before the join has these fields only in
`STATE`, its replay's `HELLO` takes them from the first such `STATE`, and adds `assets`: 1.8.9's data
set. A block state is the 1.8 `id << 4 | meta`.

| type | name | payload |
|---|---|---|
| 3 | CHUNK | `i32 cx, i32 cz, u8 deflated`, then a column body (below), deflate-raw when `deflated = 1` |
| 5 | BLOCKS | `u16 n × (i32 x, u8 y, i32 z, u16 state)` |
| 7 | SPAWN | `u32 id, u8 kind, str name, str label, f64 x, y, z, f32 yaw, pitch, headYaw, f32 width, height, u16 item, u16 meta, u16 variant`. Kind: 0 other, 1 player, 2 item, 3 mob, 4 object, 5 experience orb (its value in `meta`). The variant is mob-specific (slime size, sheep colour, horse type …) |
| 10 | EQUIP | `u32 id, u16 item, u16 meta`: an entity's held item, or a dropped item's stack |
| 11 | INVENTORY | `u8 held, 9 × (u16 id, u16 meta, u8 count)`: the hotbar, id 0 = empty |
| 12 | VITALS | `f32 health, u8 food, f32 saturation, u8 xpLevel, f32 xpProgress` |
| 16 | CRACKS | `u16 n × (i32 x, u8 y, i32 z, u16 state, u8 stage 0..9)`: every block being broken now (by the bot or others). Replaces the previous set |
| 21 | CHESTS | `u16 n × (i32 x, u8 y, i32 z, u8 viewers)`: a chest lid is open while `viewers > 0` |
| 23 | LOOKS | `u32 id, u8 flags, u8 n × (u8 slot 1..4 boots..helmet, u16 item, u16 meta, u32 leather rgb or 0xffffffff)`, then with flag 2 `18 × f32` degrees (armour stand head, body, arms, legs: x, y, z each). Flag 1 = baby / small. Sent after the `SPAWN` when not plain, and on every change |
| 24 | PARTICLES | `u16 n × (u8 id, f64 x, y, z, f32 ox, oy, oz, f32 speed, u16 count, u16 data)`. `id` is the 1.8 particle id, or `100 + (effect − 2000)` for world-event effects |
| 28 | ITEMS | 1.12.2, 1.16.5 and 26.x only. json `{hotbar: [9 × item or null], armour: [4 × item or null]}` (armour: head, chest, legs, feet), item = `{id, name, count, damage?, maxDamage?, enchantments?: [{id?, registry?, legacy?, level}], customName?, standIn, drawn: [id, meta]}`: the real item of the session's version (1.12.2: `legacy` is the numeric enchantment id) (`id` is `minecraft:…`, `name` its English name); `drawn` is the 1.8 icon `INVENTORY` / `LOOKS` use, `standIn` true when 1.8 has no such item. An enchantment's `registry` is its index in the server's `minecraft:enchantment` registry, `id` its name there (`minecraft:sharpness`) when the client knows the registry. Sent with the snapshot and on change |
| 29 | ENTITY | 1.12.2, 1.16.5 and 26.x only. json `{id, type, name, standIn, item?}` after the entity's `SPAWN` (and when a dropped item's stack changes): the real entity type and English name; `standIn` true when the model drawn is another mob's or a box; `item` = `{id, name, count, standIn}` of a dropped item |

A column body:

```text
u16 section mask (bit y: section y is present; all-air sections are left out)
u8  has sky
per present section, bottom up:
    u8  bits per block (0, 1, 2, 4, 8 or 16)
    u16 palette size, palette size × u16 state
    indices: 0 bits → none (one state); 16 bits → 4096 × u16;
             otherwise packed LSB first, 8 / bits per byte, in x + 16·(z + 16·y) order
    u8  light flags: 1 sky all 15, 2 sky all 0, 4 block light all 0
    2048 bytes sky light unless flag 1 or 2; 2048 bytes block light unless flag 4
    (nibbles in 1.8 order: low nibble = even index)
256 bytes biome ids (x + 16·z)
u16 signs   × (u8 x, u8 y, u8 z, 4 × str line)                  chunk-local x/z, plain text
u16 tiles   × (u8 x, u8 y, u8 z, u8 kind, …)
    kind 1 skull:  u8 type (0 skeleton … 4 creeper), u8 rotation 0..15, str skin path ('' = Steve)
    kind 2 banner: u8 base dye, u8 n × (str pattern, u8 dye)
    kind 3 pot:    str contents (the blockstates "contents" value)
```

The page lights missing sections as open sky.

## A connection

A page connects and gets `HELLO`, `STATE` and a snapshot: the world, the inventory, vitals, time,
weather, every known entity with its skin and equipment, and the pose. The columns follow nearest
first. After that it gets tick frames. `HELLO` is the first message of every connection: a page that
connects again drops the world it holds there, as at a `RESET`.

## Page → server

The page cannot reach the game connection. Any other message, any text message, or a message
over 64 bytes closes the socket.

| type | name | payload |
|---|---|---|
| 1 | PING | `f64 clientMs`, answered with `PONG`, unless more than 256 KiB wait in the socket |
| 2 | ACK | `f64` bytes received so far |
| 3 | REPLAY | `f64 speed` (0 = paused), `f64 seek ms` (−1 = none). Recordings only |
| 4 | WANT | `u32 channels` (revision 2, see Channels); a recording's socket ignores it |

## Flow control

The page ACKs the bytes it has received. At most a *window* of column bytes (384 KiB by default)
is in flight unacknowledged: a column that would go over it waits on the server, so a slow link never
builds a queue that delays the pose. At most 32 columns are being encoded for one page at once.

The tick frame has two parts:

- The reliable part (blocks, spawns, removes, inventory …) is always sent.
- The volatile part (`POSE`, `MOVES`) is dropped while more than 256 KiB wait in the socket.
  Once the page catches up, it gets every entity's position again.

A page of revision 2 with more than 1 MiB waiting (besides a snapshot it was just sent) gets nothing more
until less than 256 KiB wait, and then a `RESET` with a new snapshot and the columns, instead of all
that happened meanwhile.

A page with more than 8 MiB waiting is disconnected, and one that is behind like that for 150 s. So is
one nothing was heard of for 150 s:
the page pings every second (a browser slows that to about once a minute in a background tab),
and after 50 s of silence the server sends WebSocket pings, which any client answers by itself.

How a page goes decides how long the server waits before its idle stop: after a WebSocket `Close` with
the code 1000 or 1001, or without one, for `ViewerConfig::idle`; after any other code, a broken
connection or silence for at least 30 minutes, for the page will want to connect again.

## Recordings

Recordings are made in revision 2, those of releases to 0.9.2 are in revision 1; the page plays both.

A recording (`<name>.rec`) is a gzip stream of records `u32 ms, u32 length, frame`. `ms` counts
from the bot's first in-game frame; frames before it are stamped 0. The frames are exactly what a
page would have received, so playback rewrites only the clock fields of `POSE` and `TIME` onto
the playback clock (`clock` in the meta file is the `serverMs` at `ms` 0; without it, `start`), and
blanks the recorded `HELLO`. The replay's own `HELLO` has the recorded
one's revision and game. Seeking compacts the frames up to the
target (the last state per column, block and entity, nothing of the worlds before the last
`RESET`, no one-off effects) and sends them at once. Seeking
backwards sends `RESET` first. While more than 256 KiB wait in the page's socket the recording
stands still, and a seek is made once they are gone (only the last one asked for).
