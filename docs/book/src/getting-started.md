# Getting started

## Requirements

Rust stable, MSRV 1.89 (edition 2024). A normal build needs no network, Java or Node: generated
code and golden vectors are committed.

```toml
[dependencies]
ghast = "0.6"
tokio = { version = "1", features = ["rt", "macros"] }
```

For a server to try things on, any offline-mode server of a supported version works; the
repository's `lab/` scripts start local Paper servers with the Grim anticheat (see
`lab/README.md`).

## A first bot

A behaviour is a type with a `tick`. The client calls it once per game tick (every 50 ms) after
the player has its first position and its chunk column is loaded:

```rust,no_run
use ghast::{Account, Behavior, Client, GameVersion, Interests, TickContext};

struct Afk;

impl Behavior for Afk {
    fn interests(&self) -> Interests { Interests::CHAT }
    fn tick(&mut self, ctx: &mut TickContext<'_>) {
        for m in &ctx.events().chat { println!("{}", m.plain()); }
        if ctx.is_dead() { ctx.respawn(); }
        if ctx.tick() % 200 == 0 {
            let p = ctx.pose().pos;
            println!("at {:.1} {:.1} {:.1}", p.x, p.y, p.z);
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::new("localhost:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?);
    let end = client.run(&mut Afk).await?; // Kicked / ServerClosed / Quit / Shutdown
    println!("{end:?}");
    Ok(())
}
```

(The same code is a checked doctest in the repository's `README.md`.)

- `interests` names the optional packet groups this behaviour reads; everything else is dropped
  before it is decoded (see [Interests and lazy decoding](interests.md)).
- `ctx.events()` holds what arrived since the last tick (chat, deaths, teleports, block updates,
  …); `ctx.pose()` is the client's pose now, `ctx.sent()` the pose the server has.
- Actions (`chat`, `dig`, `place`, `attack`, clicks, `respawn`, …) are written at once;
  `set_aim` and `set_controls` record intent for this tick's movement step. Why that difference
  matters is the subject of [the tick model](tick-model.md).

Name the exact game version you connect with: `GameVersion::V1_8_9`, or parse it
(`"26.1.2".parse()`; sub-versions such as 1.12.1 and 1.16.3 run their row's code with their own
protocol number).

## Running the examples

The facade has examples for most of the API; from a checkout:

```sh
cargo run -p ghast --release --example afk -- \
    --host localhost --port 25565 --username AfkBot --version 1.8.9
# options: --proxy socks5h://user:pass@host:1080  --policy except-local|require|prefer|direct
#          --minutes N  --reconnect  -v
cargo run -p ghast --example chat -- --host localhost --port 25565 --username ChatBot --version 26.4
```

Others in `crates/ghast/examples/`: `dig_place`, `use_item`, `attack`, `inventory_probe`,
`movement_course`, `soak`, `swarm`, `goto` (`--features ext,pathfinder`), `ride` and `hud`
(`--features ext`), `plugin_template` (`--features plugins`) and `auto_eat`
(`--features plugins,pathfinder,viewer`).

Without a server: `cargo run -p ghast-physics --example walk_and_jump` steps a player through an
in-memory world, `cargo run -p ghast-pathfinder --example grid_path` plans and walks a route
through an ASCII maze, `cargo run -p ghast-data --example lookup` prints block, item and entity
facts per version.

## Proxies

`ghast-auth`'s `Connector` routes the connection through SOCKS5 (user / password, remote DNS with
`socks5h://`) and enforces a policy, e.g. `ProxyPolicy::RequireProxyExceptLocal` (local addresses
direct, everything else must use the proxy):

```rust,no_run
use ghast::connect::{Connector, ProxyPolicy};
# use ghast::{Account, Client, GameVersion};
# fn main() -> Result<(), Box<dyn std::error::Error>> {

let connector = Connector::new()
    .with_proxy("socks5h://user:pass@proxy:1080".parse()?)
    .with_policy(ProxyPolicy::RequireProxyExceptLocal);
let client = Client::new("mc.example.net:25565".parse()?, GameVersion::V1_8_9, Account::offline("Bot")?)
    .connector(connector);
# drop(client);
# Ok(()) }
```

## Sequential helpers: `ghast-ext`

Writing everything as a per-tick state machine is exact but verbose. `ghast-ext` (facade feature
`ext`) runs an `async` function on the same tick model: each helper (`goto`, `dig`, `place`,
`equip`, container and chat helpers) issues its actions on the right ticks and awaits their
outcome. See the `ghast-ext` README for its example and the full list of helpers. Two rules of
the model carry over: the aim turns at most 14° a tick, so look (`look`, `look_at`) before
driving in a new direction; and a task must never block (it runs inside the tick: a blocked
task freezes the whole session), so blocking work goes to another thread.

## Many bots

One bot: a `current_thread` tokio runtime, as above (a multi-thread runtime gains nothing for a
single bot and costs CPU in thread wake-ups). Many bots in one process: `ghast::Swarm` runs them
on worker threads (default one), each with its own current-thread runtime; a bot that panics or
fails ends only itself. Bots that stand in the same area can share identical chunk sections
through one `world::SharedChunks` store (`Client::shared_chunks`, 26.x). Running each bot in its
own process needs nothing from the library. The root README has the `Swarm` example and the
recommended release profile.
