# Contributing

**Bug reports and feature requests are very welcome**: please [open an issue](https://github.com/Crefax/Ghast/issues/new/choose),
for a bug with the Minecraft version and the steps to reproduce it.

**Pull requests are limited to collaborators.** Every change has to be checked against the real vanilla client and on live
servers, and that takes longer than most changes themselves. If you want to work on something, say so in an issue first.

The rest of this file is for working on the code, in a fork of your own too. Please read [ARCHITECTURE.md](ARCHITECTURE.md) first.

## Build and test

Rust stable, MSRV 1.89 (edition 2024). No network, Java or Node is needed for a normal build:
generated code and golden vectors are committed.

```sh
cargo build --workspace
cargo test --workspace
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

Optional:
- Protocol differential tests against node-minecraft-protocol need Node.js
  (`cd crates/ghast-protocol/tests/node && npm ci`; see its README). They skip without Node.
- Benches: `cargo bench -p <crate>`.
- Regenerating code from minecraft-data (pinned 3.119.0, downloaded into the git-ignored
  `.cache/`): `cargo run -p ghast-codegen-protocol` and `cargo run -p ghast-codegen-data`.
  Commit the regenerated output.
- The guide: `mdbook build docs/book` (or `mdbook serve docs/book`) with
  [mdBook](https://rust-lang.github.io/mdBook/); the output goes to the git-ignored
  `docs/book/book/`. Keep it in step with the READMEs it summarises. Checked with mdBook 0.5.4
  (builds without warnings, `mdbook test docs/book` passes); its Rust blocks are `ignore`
  fragments whose names are checked by hand against the crates (the root README's example is
  the checked doctest).

The Rust code blocks of the crate READMEs are doctests (`cargo test --doc -p <crate>`): mark a
block `ignore` only when it is a deliberate fragment.

## The oracle

The oracle runs the real vanilla client code and produces the golden vectors in
`tests/golden/<version>/`. It needs a JDK 21 (17 works too) and, on the first run, network
access to Mojang's and Fabric's servers (~25 MB, cached in the git-ignored `oracle/cache/`).

```sh
export JAVA_HOME=/path/to/jdk-21
oracle/run.sh verify                  # 1.8.9: regenerate and compare with tests/golden/1.8.9/
MC=1.12.2 oracle/run.sh verify        # the same for 1.12.2
MC=1.16.5 oracle/run.sh verify        # the same for 1.16.5
oracle/run.sh help                    # fuzz, replay, clicks, boxes, ...
```

Large replays of the git-ignored `oracle/cache/` (the `oracle-cache` feature of
`ghast-physics`, the ignored engine cache tests of `ghast-client`, `ORACLE_TRACKING=<file>` for
`ghast-entity`) are best built with the `replay` profile: the `release` profile is fat LTO with
one codegen unit, which makes every rebuild slow, while `replay` uses thin LTO and parallel
codegen and gives the same results:

```sh
cargo test --profile replay -p ghast-physics --features oracle-cache --test fuzz_cache -- --nocapture
GHAST_FUZZ=$PWD/oracle/cache/1.8.9/fuzz cargo test --profile replay -p ghast-physics --features oracle-cache --test fuzz_cache
# at most 2 files at once (default: one worker per available core)
GHAST_FUZZ_THREADS=2 cargo test --profile replay -p ghast-physics --features oracle-cache --test fuzz_cache
cargo test --profile replay -p ghast-client --lib -- --ignored riptide_cache_1_16_5
```

Measured once (x86-64, 4 build jobs, a shared busy machine, so rough): rebuilding the
`ghast-client` lib tests after a `ghast-physics` change took 138 s under `release` and 60 s under
`replay`; the `ghast-physics` fuzz test 29 s and 20 s. The single-threaded 1.16.5 riptide cache
replay ran in 43 – 47 s under both; the cached 1.8.9 (2.16 M ticks) and 26.1 (1.8 M ticks) fuzz
replays matched with 0 diffs under both profiles. Release builds keep `release`, and benchmarks
keep `cargo bench` (the `bench` profile, which is `release`): their numbers are only comparable
there.

A change to physics, collision, raytrace or click behaviour should come with oracle evidence:
new or regenerated vectors, or a fuzz run (seeds and tick counts in the PR description).
See [oracle/README.md](oracle/README.md).

Physics code that no replay executes is not proven, however many replays pass.
`scripts/coverage.sh` (needs `cargo-llvm-cov`) measures the line coverage of `ghast-physics`
under every golden test and every cached fuzz file and prints a table per file (`GAPS=1` also
lists the uncovered lines); `FUZZ=0` skips the large fuzz caches (minutes instead of hours). Run
it after adding a mechanic or a version, or when you write new oracle cases: a new mechanic's
lines should be covered by its own oracle cases, and lines nothing reaches need either a new
case or a reason (unreachable by construction, or proven by the `ghast-client` engine replays
instead).

## Adding a modern version (26.x)

The modern client is written once and compiled per version: each modern version is a small
*row module* that mounts the shared bodies with its own crates. A new 26.x version that shares
the 26.1 core needs, in `ghast-client`:

- `src/version/v26_x.rs` — mounts `modern.rs` (the wire layer) as `imp` and supplies `proto`
  (its `ghast_protocol` module), `Marker` (its protocol marker type), `inv` (its
  `ghast_inventory` module), `world`, `GAME`, `INVENTORY`, `INVENTORY_PACKET_IDS`, `Sim`,
  `GOLDEN_DIR` (tests), the inventory entry points (`inv_*`) and the true protocol deltas as
  functions (e.g. `login_online_mode`). It re-exports `imp::Wire` as `Wire26_x`.
- `src/sim/v26_x.rs` — mounts `sim/modern/mod.rs` (with its topic files) and supplies `data`, `entity`, `inv`, `pick`,
  `proto`, `world`, the physics `Rules`, `collides` / `push_kind`, `GAME`, `TEAM_LAYOUT`, the
  entity data indices (`meta`) and effect ids (`effects`) read from that version's classes, and
  `exact_dig` / `inv_trident_strength`.
- `src/engine/tests/v26_x.rs` — mounts `engine/tests/modern.rs` (the engine replays of the
  oracle goldens) with the version's modules and `tests/golden/<version>/`.
- A capability row in `src/version/caps.rs`, the `GameVersion` variant (name, `FromStr`
  spellings, `ALL`, `caps`, `enabled`), the arms in `client.rs`, `hands.rs` (`ExactDig`) and
  `sim/mod.rs` (`held_item_facts`), the feature in `Cargo.toml` and in `build.rs` (`ghast_modern`).

Entity type, attribute, item and command-parser ids are never written as numbers in the bodies:
they are resolved by name from the version's data set or the protocol's id → name tables, so a
renumbering costs nothing. What a row must re-check by hand against the decompiled client: the
entity data indices, the effect ids, the team parameter layout and anything the protocol delta
lists.

Outside `ghast-client`: a `modern_physics!` and a `modern_classes!` line plus the `Version` match
arms in `ghast-pathfinder`, a `v26_x.rs` mount of `modern_map.rs` and a `modern_map` arm in
`ghast-viewer`, the item / block arms in `ghast-ext`, and the feature forwarding in the facade.
The gates are the same as for any change: the version's oracle goldens replay at 0 diffs through
the engine, older versions' engine packet digests unchanged, `engine_bench` not slower, and the
lab scripts at 0 Grim flags.

Order of work that 26.3 and 26.4 followed (each step gated before the next):
1. oracle: the version's shim (`Compat`), then its golden vectors;
2. protocol: the delta over the previous version (`codegen/protocol/delta/<protocol>.json`),
   checked against the server's packet report and a real-bytes capture of a vanilla server;
3. data from oracle dumps and the server's reports; then the world;
4. physics: the version's rule row (0 diffs on the goldens and the cached fuzz);
5. entity, inventory, then the client capabilities and row modules above;
6. ext, pathfinder and viewer; last, the lab against Paper + Grim (while no stable Grim build
   supports a new version, against the vanilla server: `lab/start.sh 26.4` shows how).

## Rules (these keep the project publishable)

1. **No Mojang code or files.** No client or server jars, no decompiled source, no assets. The
   oracle downloads what it needs at run time into git-ignored caches.
2. **Our own implementation.** Read vanilla to understand the behaviour, then write it in our
   own structure. Constants and algorithms are facts; a line-by-line transliteration of
   decompiled Java is not welcome.
3. **Yarn names.** Use Yarn / Legacy Yarn (CC0) names for vanilla classes and members in code,
   comments and docs (unnamed members keep their intermediary name, e.g. `method_1234`). Do
   not use MCP names: their licence forbids redistribution. 1.14.4+ may also be read with
   Mojang's official mappings locally, but they are not redistributed.
4. **No private data.** Traces and fixtures must come from your own local lab server with
   throwaway accounts: no real-server traces, account names, coordinates, server addresses,
   proxies, tokens or passwords.
5. Keep golden vectors small enough for the repository; large fuzz runs stay in
   `oracle/cache/`.

## Versioning

All crates share one version number and are released together. Before 1.0: 0.y.Z = additive
(new crates, new API, fixes; existing code keeps compiling), 0.Y.0 = breaking changes, listed in
CHANGELOG.md with a migration note. 1.0 is not a date but a checklist:
- every supported version (at least 1.8.9, 1.12.2, 1.16.5 and a current release) verified against
  the vanilla oracle with zero physics diffs, plus a live lab run with 0 anticheat flags;
- no breaking API change for at least two months of releases, checked with cargo-semver-checks;
- real bots running on it in production for at least a month;
- a guide (mdBook) and examples for every public crate.

## Licence

By contributing you agree that your contribution is dual licensed under MIT OR Apache-2.0,
as described in the [README](README.md#license).
