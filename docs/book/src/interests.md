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

## Lazy decoding below the filter

What passes the filter is still decoded no more than needed: byte arrays and strings are
zero-copy slices of the frame, item NBT is kept raw and parsed lazily (`ghast-protocol`'s
`nbt::RawNbt`, `ghast-inventory`'s lazy-NBT stacks), and the entity tracker reads its packets
by hand straight from the bodies.
