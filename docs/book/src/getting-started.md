# Getting started

## Requirements

Rust stable, MSRV 1.89 (edition 2024). A normal build needs no network, Java or Node: generated
code and golden vectors are committed.

```toml
[dependencies]
ghast = "0.9"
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

The connector covers the game connection only. With a Microsoft account (cargo feature
`microsoft`) the client also talks to the account services: sign-in, the session-server `join` of
every online-mode login, the chat keys. `MicrosoftAuth::new` sends those requests directly, from
your own address, whatever the connector's policy says; give the same proxy to
`MicrosoftAuth::with_proxy`:

```rust,ignore
use ghast::auth::microsoft::{MicrosoftAuth, MicrosoftConfig};
use ghast::connect::{Connector, Socks5Proxy};

let proxy: Socks5Proxy = "socks5h://user:pass@proxy:1080".parse()?;
let auth = MicrosoftAuth::with_proxy(MicrosoftConfig::azure_ad("your-client-id"), &proxy)?;
let connector = Connector::new().with_proxy(proxy);
```

## SRV records (joining by the name players type)

Many servers are reachable only through a `_minecraft._tcp` SRV record: players type
`mc.example.net`, DNS says "port 25577 on node3.example.net". Like the real client, the session,
transfers and the status ping look that record up when the port is 25565 (typed or the default)
and connect where it points; the handshake then carries the host and port that version's client
sends (a table is in the `ghast_auth::connect` docs, "SRV records"). A failed or slow lookup
(3 s by default) never fails the join: the typed address is used.

- **Direct connections** ask the system's name servers with a small built-in DNS client
  (`/etc/resolv.conf` on Unix; on Windows there is no built-in list: pass the servers with
  `DnsSrvResolver::with_nameservers` or plug in your own `ResolveSrv`).
- **Proxied connections** never ask local DNS, so the target's name stays between you and the
  proxy. By default they skip SRV; opt in with a resolver that does not leak, for example
  DNS-over-HTTPS through the same proxy (cargo feature `dns-over-https`, endpoint of your
  choice):

```rust,ignore
use std::sync::Arc;
use ghast::connect::{Connector, DohSrvResolver};

let proxy = "socks5h://user:pass@proxy:1080".parse()?;
let doh = DohSrvResolver::new("https://doh.example/dns-query", Some(&proxy))?;
let connector = Connector::new()
    .with_proxy(proxy)
    .with_proxied_srv_resolver(Some(Arc::new(doh)));
```

`Connector::without_srv()` turns lookups off everywhere; `with_srv_resolver` replaces the
direct-route resolver.

## Servers that require a resource pack

Some servers kick a player that declines their resource pack, or that answers too fast to have
loaded it. By default the client takes the packs a 26.x server marks required (and every 1.8 –
1.16 pack, which cannot say) and declines the others; it answers "accepted", "downloaded" and
"loaded" in the same instant and downloads nothing. `Client::resource_packs` picks the policy
(`DeclineAll`, `AcceptRequired`, `AcceptAll`, or a closure per offer), and
`Client::resource_pack_timing` spaces the answers like a real client: the ranges are client
ticks, drawn per pack, and the connection keeps answering keep-alives meanwhile (also in the
26.x configuration state):

```rust,no_run
use ghast::packs::{PackTiming, ResourcePackPolicy};
# use ghast::{Account, Client, GameVersion};
# fn main() -> Result<(), Box<dyn std::error::Error>> {

let client = Client::new("mc.example.net:25565".parse()?, GameVersion::V26_1, Account::offline("Bot")?)
    .resource_packs(ResourcePackPolicy::AcceptAll)
    // About a second to "download", two to three to "load".
    .resource_pack_timing(PackTiming::new().download(16..=24).load(40..=60));
# drop(client);
# Ok(()) }
```

A server that checks its pack was really fetched (or serves it once per player) needs the
download: facade feature `resource-pack-download`, then
`.download_resource_packs(Some(PackDownload::new()))`. The request goes through the connector's
SOCKS5 proxy whenever its policy routes the pack's host there (remote DNS; a host the policy
wants proxied fails the download when no proxy is set, it never goes direct), with the vanilla
client's headers (`X-Minecraft-Username`, `-UUID`, `-Version`, ... and its `User-Agent`), its
size cap and SHA-1 check; "downloaded" is sent when the body really arrived. The body is
discarded unless `PackDownload::save_to` names a directory. A pack on a local host (`localhost`,
a loopback or private address) fails the download unless `PackDownload::allow_local(true)`: a
server cannot make the bot send requests into its own network.

Every offer, removal, answer and download reaches the behaviour in
`ctx.events().resource_packs()` (and `ghast-ext`'s `Event::ResourcePack`).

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
fails ends only itself. The bots of a swarm hold identical chunk sections once, which is most of
the memory of bots that stand in the same area (`SwarmBuilder::shared_chunks` changes it;
outside a swarm: `Client::shared_chunks`). Running each bot in its
own process needs nothing from the library. The root README has the `Swarm` example and the
recommended release profile.
