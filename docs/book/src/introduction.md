# Introduction

ghast is a headless Minecraft: Java Edition client and bot library in Rust. It connects to a
server like the vanilla client does, runs the vanilla client's 50 ms tick, and gives your code a
version-agnostic bot API on top. It has no window and draws nothing (the optional
`ghast-viewer` shows a bot's view in a browser page, read-only).

What sets it apart:

- **Old and popular versions first, current ones too.** 1.8.9, 1.12.2, 1.16.5, 26.1 – 26.1.2,
  26.2, 26.3, 26.4 and 26.4.1 (plus the sub-versions that share their code), in one workspace. A bot written
  once runs on all of them.
- **Vanilla-exact behaviour, proven.** Player movement, collisions, the crosshair, block
  breaking and window clicks are compared bit for bit with the real vanilla client code, run
  headless as an *oracle*. Where a result is not proven that way, the crate READMEs say so.
- **Light.** Packets a bot did not ask for are dropped before they are decoded; one bot is one
  thread and a few MB of memory.

This guide explains the ideas the API is built on. The reference is the rustdoc of each crate
(`cargo doc --open`) and the crate READMEs, which also record every measurement with its date
and method.

## The crates

| crate | what |
|---|---|
| `ghast` | facade: re-exports the bot API and the lower layers (`cargo add ghast`) |
| `ghast-client` | connection, fixed 50 ms tick loop, `Behavior` / `TickContext` bot API |
| `ghast-protocol` | generated per-version packets, framing, compression, encryption, VarInt, NBT, chat |
| `ghast-auth` | offline identities, SOCKS5 (auth, remote DNS), login encryption, Microsoft accounts |
| `ghast-data` | blocks, block states, collision shapes, items, entities |
| `ghast-world` | chunk storage, block lookup, explicit loaded / unloaded columns |
| `ghast-physics` | pure, deterministic player movement (no I/O, no clock) |
| `ghast-inventory` | windows, vanilla click prediction, the window confirm protocol, lazy-NBT stacks |
| `ghast-entity` | entity tracking (opt-in), vanilla server positions, metadata |
| `ghast-ext` | sequential async helpers on the tick model: look, dig, place, equip, containers, chat, `goto` |
| `ghast-plugins` | ready-made plugins (experimental): auto-eat; see [Plugins](plugins.md) |
| `ghast-pathfinder` | A* path planning with physics-measured costs; every move checked in the physics |
| `ghast-viewer` | a live 3D view of the bot's world in the browser, recordings, replays |

Dependencies point one way: the protocol crate knows nothing about the layers above it, so it
can be used on its own, and so can the data, world and physics crates. Every crate has runnable
examples (`cargo run -p <crate> --example …`, listed in its README); `walk_and_jump`
(`ghast-physics`), `lookup` (`ghast-data`) and `grid_path` (`ghast-pathfinder`) need no server.

## Design rules in one paragraph each

**Physics is a pure function.** `ghast-physics` has no I/O, no async and no clock:
`(player state, tick input, world view) -> new state + the tick's movement packets`. The live
client, the oracle replays, the path finder's look-ahead and your own planning call the same
code; the player state is `Copy`, so "where will I land" is a copy and a few ticks.

**Async I/O, sync game logic.** The network side runs on tokio. Each bot has its own
deterministic tick loop in fixed 50 ms steps, and the engine (state, behaviour, tick) does no
I/O, so tests drive it directly.

**Two-layer versioning.** Version-specific packet types are generated per protocol version; a
version-agnostic layer of inbound events and outbound actions sits on top, and the bot API sees
only that layer. The version is chosen once per session and the session is monomorphised for
it: no version branches on the hot path.

**Never treat unloaded chunks as air.** Behaviour-facing lookups answer `None` for a column that
is not loaded. Only the physics' world view maps unloaded columns the way the vanilla client
does (no collision there).

**The process model is yours.** Many bots in one process (`Swarm`, or your own multi-threaded
runtime) or one bot per process on a `current_thread` runtime, where bots can never crash
together. A panicking behaviour stops only itself.
