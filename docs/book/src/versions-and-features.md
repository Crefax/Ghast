# Versions and features

## Supported versions

| game versions | protocol | status |
|---|---|---|
| 1.8.9 | 47 | oracle-verified, lab-tested |
| 1.8.2 – 1.8.8 | 47 | oracle-verified (the 1.8.9 row: the same records on each jar) |
| 1.8, 1.8.1 | 47 | protocol only (served by the 1.8.9 code; movement not checked against those jars) |
| 1.12.1 | 338 | oracle-verified (the 1.12.2 row), lab-tested |
| 1.12.2 | 340 | oracle-verified, lab-tested |
| 1.16.2, 1.16.3 | 751, 753 | oracle-verified (the 1.16.5 row, own handshake number), lab-tested |
| 1.16.4 – 1.16.5 | 754 | oracle-verified, lab-tested |
| 26.1 – 26.1.2 | 775 | oracle-verified, lab-tested |
| 26.2 | 776 | oracle-verified, lab-tested |
| 26.3 | 777 | oracle-verified, lab-tested |
| 26.4 | 778 | oracle-verified, lab-tested on the vanilla server (no anticheat run yet) |
| 26.4.1 | 779 | oracle-verified (the 26.4 row, own handshake number), lab-tested on the vanilla server (no anticheat run yet) |

*Oracle-verified*: the behaviour is replayed against the real client code of that version.
*Lab-tested*: sessions on a local Paper server with the Grim anticheat, 0 flags. Grim's support
for 26.4 and 26.4.1 is still alpha (December 2026), so these were lab-tested on Mojang's own
server, whose movement check complained 0 times. The root README's "Features per version" table says, mechanic by mechanic,
which of the two applies.

## A version is a row

A `GameVersion` names the exact version you connect with. Inside, it maps to a **row**: a
protocol module, a data set and a physics rule set. What a version can do is its capability row
(`GameVersion::caps()`), which the client core reads instead of comparing version numbers.
Sub-versions whose oracle records equal their row's (1.8.2 – 1.8.8, 1.12.1, 1.16.2 – 1.16.4,
26.1.1, 26.1.2) run the row's code with their own protocol number. So does 26.4.1, on 26.4's row:
the release changed nothing the client does with movement, blocks, items or entities. One packet
differs, the operator's `set_game_rule`; its 26.4.1 layout is
`ghast::protocol::v26_4_1::SetGameRule`.

Rows are grouped by layer, not globally:

- **Protocol**: by protocol number. Packet definitions are generated once and shared by every
  version whose layout is identical.
- **Physics**: the three legacy rule sets (`v1_8`, `v1_12`, `v1_16_5`) are separate modules;
  the modern versions share one core generic over a rules type (`modern::V26_1`, `V26_2`,
  `V26_3`, `V26_4`), monomorphised, with no run-time version branch.
- **Client**: the modern client is written once and compiled per version (a small row module
  per version mounts the shared bodies; `CONTRIBUTING.md`, "Adding a modern version").

Claiming that a new sub-version belongs to a row is a claim that needs proof: fetch that
version's jar, generate oracle records, replay the row's rules; zero differences make it a table
row, differences make it a flag or a new row.

## Which version does a server speak?

`ghast::status` is the server list ping: handshake, status request, ping / pong, through the same
`Connector` (proxy, remote DNS, time-outs) as a session, without logging in. It works against
servers of any version from 1.7 on, also ones the library cannot join, and with no version
feature enabled. `GameVersion::from_protocol` maps the answered protocol number to a row:

```rust,no_run
use ghast::GameVersion;
use ghast::connect::{Connector, TargetAddr};
use ghast::status::{StatusOptions, status_with};
# async fn run() -> Result<(), Box<dyn std::error::Error>> {

let address: TargetAddr = "mc.example.net:25565".parse()?;
let options = StatusOptions::default().with_version(GameVersion::V1_8_9);
let s = status_with(&address, &Connector::new(), &options).await?;
println!("{} — {:?} players, {:?}", s.description, s.players.as_ref().map(|p| p.online), s.latency);
match s.game_version() {
    Some(v) if v.enabled() => println!("join with {v}"),
    _ => println!("protocol {:?} is not a version this build speaks", s.protocol),
}
# Ok(()) }
```

A vanilla server answers with its own protocol number. A proxy or a ViaVersion server supports
a range and answers with the number the ping carried if it accepts it (`echoes_request()`), else
with one of its own: ping with the version you want to use and join with it when it is echoed.
The range itself is not in the status, and only a login proves that a version is accepted.
`examples/status.rs` prints all of this for a server.

## Cargo features

`ghast` and `ghast-client` compile every version by default. Each version is a feature and each
one builds alone, so a bot that only joins one server version can drop the rest (less compile
time, a smaller binary):

| feature | |
|---|---|
| `v1_8`, `v1_12_2`, `v1_16_5`, `v26_1`, `v26_2`, `v26_3`, `v26_4` | the game versions (default: all) |
| `libdeflate` | packet compression with libdeflate (C, faster; default); without it pure Rust |
| `display-names` | English display names in `ghast::data` (default); registry names are always there |
| `microsoft` | online-mode servers (Microsoft accounts) |
| `resource-pack-download` | really fetch the server's resource packs (through the bot's proxy); off: packs are answered, never fetched |
| `dns-over-https` | SRV lookups for proxied connections through the proxy (`DohSrvResolver`) |
| `ext`, `pathfinder`, `viewer` | the optional crates |
| `plugins` | experimental (may change before 1.0; implies `ext`): [plugins](plugins.md) and control leases |

```toml
ghast = { version = "0.9", default-features = false, features = ["v1_8", "libdeflate"] }
```

A `GameVersion` whose feature is off still exists; running it returns
`ClientError::VersionNotEnabled`. The lower crates have the same features (in `ghast-data`,
`ghast-physics`, `ghast-world`, `ghast-entity` and `ghast-inventory` 1.12 is spelled `v1_12`).

The library cannot set your build profile. For small, fast bots use fat LTO, one codegen unit
and `strip`; for many bots with one process each, a non-PIE build keeps the generated data
tables shared between the processes. The root README's "Recommended release profile" has the
settings and the measurements behind them.

## Versioning of the library

All crates share one version number and are released together. Before 1.0, a patch release
(0.y.Z) adds features and fixes without breaking the public API; a minor release (0.Y.0) may
break it and says how to migrate (`CHANGELOG.md`). 1.0 is a checklist, not a date
(`CONTRIBUTING.md`, "Versioning").
