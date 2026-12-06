# The oracle: verifying a change

"Vanilla-exact" is a claim, and the oracle is how ghast proves it. The oracle is a small Java
harness that runs the **real** vanilla client code headless on a fake world, feeds it inputs and
server packets, and writes down what the client did — every state field and every packet it
sent — as *golden vectors*. The Rust crates must reproduce those vectors bit for bit.

## Nothing from Mojang in the repository

On first use the oracle downloads the vanilla client jar (from Mojang's launcher manifest,
SHA-1 checked), its libraries and, for the versions that need it, Legacy Yarn / Yarn mappings
(CC0) into the git-ignored `oracle/cache/`, and remaps the jar to Yarn names there (26.x ships
unobfuscated: nothing to remap). The harness is our own code that *calls* vanilla. The golden
vectors are plain numbers and are committed, so plain `cargo test` checks them without Java.

## What is real and what is faked

Real: the client world with its chunk provider (columns loaded the way chunk data packets
load them), the client player created the way the game creates it, the keyboard input fed
through the key bindings the keyboard loop sets, and the tick itself (`World.tickEntities()` on
1.8.9, which runs the player's tick: sprint and fly toggles, jumping, travel with friction,
water, lava, ladders, the move with collisions, step-up, sneak edge clipping, block effects,
then the movement packets).

Faked, without changing movement: the game client object (only the fields the tick touches are
set), the network handler (the real class, with packet sending captured), a silent sound
manager. Server packets for setup and events are applied the way their client handlers apply
them. `oracle/README.md` lists, per version, exactly what is real and what is faked, and the
order inside one recorded tick.

## The golden format

JSON lines: each case is a `scenario` line (world fills, loaded chunks, the setup) followed by
`tick` lines with the tick's `input` (held keys, yaw, pitch, server events), the player `state`
after the tick and the `packets` sent during it. Every float is written as
`[decimal, "hex bits"]`; the hex bits are authoritative, so comparisons are exact. A mismatch in
the Rust replay prints the case, the first differing tick, the field path, the expected and the
actual value.

## Verifying a change

A change to physics, collision, raytrace, block breaking or click behaviour should come with
oracle evidence: new or regenerated vectors, or a fuzz run (seeds and tick counts in the pull
request).

**Without Java** — what CI runs on every push:

```sh
cargo test -p ghast-physics      # replays tests/golden/<version>/ for every enabled version
cargo test -p ghast-inventory    # window clicks against the oracle's click vectors
cargo test -p ghast-data         # collision shapes, entity sizes, dig facts against the dumps
```

**With the oracle** (a JDK 21 for 1.8.9 – 1.16.5; 26.x compiles and runs with a Java 25
toolchain that Gradle detects or downloads; network on the first run):

```sh
export JAVA_HOME=/path/to/jdk-21
oracle/run.sh verify                  # 1.8.9: regenerate into a temp dir, compare with tests/golden/1.8.9/
MC=1.12.2 oracle/run.sh verify        # the same for another version
MC=26.1 oracle/run.sh verify
oracle/run.sh selftest                # determinism: two runs, reverse order, read-back replay
oracle/run.sh help                    # fuzz, replay, clicks, boxes, ...
```

`verify` must report the same content for every golden file; a changed harness must leave the
existing cases byte-identical unless the change is explained.

**Large fuzz.** `oracle/run.sh fuzz --seed S --count N --ticks T` writes random cases into
the git-ignored cache (the edge generator, `--palette edges`, makes landings and step-ups at
small height differences frequent; `--use-item true` and `--extras true` add item use and server
attribute changes). The `oracle-cache` feature of `ghast-physics` replays them:

```sh
cargo test --profile replay -p ghast-physics --features oracle-cache --test fuzz_cache -- --nocapture
```

The `replay` profile (thin LTO, parallel codegen) gives the same results as `release` and
rebuilds much faster; `CONTRIBUTING.md` has the details and the per-crate cache tests.

**Your own cases.** `oracle/run.sh replay --in F` reads cases in the golden format with only
their inputs and returns the full records from vanilla: write a scenario line and tick lines
with `input`, and the vanilla client tells you what it does. The same path replays a
`Client::record` recording of a live session — that is how the cases in
[Grim and vanilla](grim-vs-vanilla.md) were shown to be the vanilla client's packets.

## What the oracle does not cover

Each crate README lists what is modelled but not oracle-proven, and what is not modelled. The
oracle proves the client side; whether a server or an anticheat accepts the packets is checked
separately, in the lab (local Paper servers with Grim, `lab/README.md`).
