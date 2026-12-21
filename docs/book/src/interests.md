# Interests and lazy decoding

On a busy server most of a client's inbound traffic is of no use to a given bot: the tab list
(player info, the most expensive packet on busy servers), teams, scoreboards, particles,
sounds, entity moves, inventory NBT. A bot that decodes all of it spends its CPU there. ghast
decides **per packet id, before decoding**, whether a packet is wanted.

## The packet filter

The play-state filter is built per version from two parts:

- **the core's set**: what the client itself needs to stay connected and move correctly —
  keep-alive, login / respawn, health, position, held slot, game state changes, window
  open / close and confirms, abilities, disconnect, the world (chunks, block changes,
  explosions, the world border), knockback, and a few more listed in the `ghast-client`
  README ("Packet filter");
- **the behaviour's `Interests`**, re-read every tick.

Everything else is dropped by the frame decoder before it is decoded — for a compressed frame
after inflating only as much as the packet id needs. A change of interests rebuilds the filter.

```rust,no_run
# use ghast::{Behavior, Interests, TickContext};
# struct MyBot;
impl Behavior for MyBot {
    fn interests(&self) -> Interests {
        Interests::CHAT | Interests::ENTITIES
    }
    // ...
#   fn tick(&mut self, _ctx: &mut TickContext<'_>) {}
}
```

## The groups

| `Interests::…` | adds |
|---|---|
| `CHAT` | chat messages (`TickEvents::chat`) |
| `ENTITIES` | entity tracking: positions, boxes, metadata, equipment, effects; the entity crosshair, attack and interact; entity pushes and collisions |
| `ENTITY_TRACKING` | lean tracking: what `ENTITIES` gives without the generic metadata store (about 450 bytes less per entity) |
| `PLAYER_LIST` | the tab list on top of entity tracking |
| `PLAYER_SKINS` | skin / cape textures of tab-list entries |
| `ENTITY_EVENTS` | entity change events (spawns, removals, hurts, velocity, riding, pickups) |
| `ENTITY_PHYSICS` | the client-side physics of projectiles, items, orbs, TNT and falling blocks between server updates |
| `BLOCK_UPDATES` | a copy of the block changes the world applied (`TickEvents::block_updates`); no extra packets |
| `TEAMS` | scoreboard teams |
| `HUD` | boss bars, title / subtitle / action bar with the vanilla countdown, tab list header and footer |
| `DIALOGS` | server dialogs (26.1+) |
| `MAPS` | map items: per map id the colours, icons, scale and lock (see "Reading maps" below) |
| `RECIPES` | 1.16.5: the server's recipes and item tags, which some inventory predictions need (set it from the start: the server sends them once at join) |

Without a group, its packets cost nothing. Entity pushes, for example, happen only with entity
tracking on: without it the client knows no entities, so nothing pushes the bot (a vanilla client
always applies these pushes; turning tracking off is a CPU choice that also turns them off).

A prediction that needs data the bot did not ask for is **refused, never guessed**: without
`RECIPES` on 1.16.5, the clicks whose result depends on recipes or tags return
`ClickError::Unpredictable`.

## The raw tap

`Behavior::raw_packets(version)` names extra clientbound play packet ids. Each such frame is
copied undecoded into `TickEvents::raw` (id, body, arrival time), also when the core consumes it
itself. Use it for a packet ghast has no API for, decoding only what you need from the body.

## Plugin channels

Servers and proxies run handshakes over `custom_payload` channels. Vanilla reads none of them
(only the server brand), so ghast skips them too unless the `Client` lists the channels it
wants: then only payloads on those channels are copied (the channel is compared on the raw
body), and they arrive in `TickEvents::plugin_messages()`. Answering a server's handshake:

```rust,no_run
# use ghast::{Account, Behavior, Client, GameVersion, TickContext};
struct Handshake;
impl Behavior for Handshake {
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let asks = ctx.events().plugin_messages().iter().filter(|m| m.channel == "example:hello").count();
        for _ in 0..asks {
            ctx.send_plugin_message("example:hello", b"ghast".to_vec()).unwrap();
        }
    }
}
# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let client = Client::new("localhost:25565".parse()?, GameVersion::V26_1, Account::offline("Steve")?)
    .plugin_channels(["example:hello"])
    .register_plugin_channels(true) // announce it with `minecraft:register`, like modded clients
    .on_login_plugin_request(|channel, data| (channel == "example:login").then(|| data.to_vec()));
client.run(&mut Handshake).await?;
# Ok(()) }
```

On 26.x, `Client::on_configuration_payload` answers listed payloads in the configuration state
(before the first tick); `Client::on_login_plugin_request` answers login plugin requests
(1.16.5, 26.x) instead of vanilla's "not understood". 1.8 – 1.12.2 channel names are plain
strings of at most 20 characters (`BungeeCord`), 1.13+ names are namespaced ids.

## Reading maps

Servers that show a picture to the player (a captcha, a logo, a QR code) draw it on a map item
in the hand or in an item frame. With `Interests::MAPS` the client keeps every map the server
sends, as the vanilla client does: the scale, the lock, the 128 × 128 colour bytes (the server
sends the whole map once, then the rectangles that changed) and the icons.
`ctx.events().maps()` names the maps that changed since the last tick; `ctx.maps()` holds them.

```rust,no_run
# use ghast::{Behavior, Interests, TickContext};
struct Captcha;
impl Behavior for Captcha {
    fn interests(&self) -> Interests {
        Interests::MAPS
    }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        let inv = ctx.inventory();
        // The map in the main hand (1.8 / 1.12 damage, 1.16.5 tag, 26.x component).
        let held = inv.held().and_then(|s| s.map_id(inv.version()));
        if let (Some(id), Some(maps)) = (held, ctx.maps()) {
            if let Some(map) = maps.get(id) {
                let rgba = map.rgba(); // 128 * 128 * 4 bytes, row by row, as the client draws it
                let _ = rgba;
            }
        }
    }
}
```

`MapState::rgba` (or `write_rgba` into your own buffer) uses the version's colour table and
shades, checked against each client jar; `colors()` gives the raw bytes. The `map_dump` example
writes every map as a PPM file. At most 64 maps are kept (16 KB each); the one updated longest
ago makes room for a new one.

A map on a wall is an item frame entity: with `Interests::ENTITIES` as well,
`Entity::framed_map()` gives the map id a frame shows (every version), `frame_rotation()` how it
is turned (the client draws a map turned by `rotation % 4` quarter turns) and `frame_facing()` which
way the frame faces. ghast-ext's `Bot::framed_maps()` lists the frames showing a map and
`Bot::wait_for_framed_map(entity_id, ticks)` waits for a frame's pixels.

## Lazy decoding below the filter

What passes the filter is still decoded no more than needed: byte arrays and strings are
zero-copy slices of the frame, item NBT is kept raw and parsed lazily (`ghast-protocol`'s
`nbt::RawNbt`, `ghast-inventory`'s lazy-NBT stacks), and the entity tracker reads its packets
by hand straight from the bodies.
