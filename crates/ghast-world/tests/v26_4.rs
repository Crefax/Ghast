//! 26.4 world against real server bytes, two captures of a local vanilla 26.4 server (offline
//! throwaway players):
//!
//! - `../../ghast-protocol/tests/fixtures/capture_26_4.bin.zz`, the protocol crate's capture
//!   (flat world);
//! - `fixtures/world_26_4.bin.zz`, a world capture (default terrain, seed 264, ticks frozen) in
//!   which the console placed every block 26.4 added (ice and snow bricks, the calcite set,
//!   brittle ice, icicles, ice crystals, chiseled soulshale) and a few non-default states
//!   (also the jukebox's new `playlist_mode`), and one section with 272 distinct states, which
//!   the server sends with the global palette (`tests/fixtures/world_26_4_console.sh`). The
//!   capture keeps the login, configuration and the play packets the world reads (plus
//!   `update_light`, `add_transient_block` and `post_effects`); the other play packets and the
//!   chunks of the far-away teleport were dropped to keep the file small.
//!
//! 26.4 changed the chunk format: a section's biome container holds one biome per block
//! (16×16×16, `Strategy.createForBiomes`) instead of one per 4×4×4 cell, and the spawn info
//! lost the hashed seed (the server resolves the biome zoom).
//!
//! Checks:
//! - every chunk loads; raw-body and generated-packet paths agree; every block and every
//!   biome of every chunk equals `ghast_protocol::types::chunk::v778`'s independent decoder;
//! - `data/probes_26_4.tsv.gz`: `record dimension x y z state` lines of the world capture, each
//!   confirmed by the same server afterwards (`execute if block <x y z> <state>` printed
//!   "Test passed" for every one; ticks frozen and random ticks off from the start of the
//!   capture, the area force-loaded);
//! - `data/biomes_26_4.tsv.gz`: `x y z biome` lines of the final world, each confirmed by the
//!   same server (`execute if biome <x y z> <biome>`), many of them in sections that carry
//!   more than one biome;
//! - every biome of the 26.4 registry has a vanilla climate;
//! - state ids against Mojang's 26.4 `blocks.json` report when it is cached.
#![cfg(feature = "v26_4")]

use std::collections::HashMap;
use std::io::Read;

use bytes::Bytes;
use ghast_data::v26_4::{BlockState, STATE_COUNT};
use ghast_protocol::codec::Reader;
use ghast_protocol::types::chunk::v778::Sections;
use ghast_protocol::v26_4::configuration::clientbound::ClientboundConfigurationPacket;
use ghast_protocol::v26_4::play::clientbound::{self as cb, ClientboundPlayPacket};
use ghast_protocol::{PacketSet, RawPacket};
use ghast_world::v26_4::{BiomeSection, World};
use ghast_world::{Applied, WorldConfig};

const PROTO_FIXTURE: &[u8] =
    include_bytes!("../../ghast-protocol/tests/fixtures/capture_26_4.bin.zz");
const WORLD_FIXTURE: &[u8] = include_bytes!("fixtures/world_26_4.bin.zz");
const PROBES: &[u8] = include_bytes!("data/probes_26_4.tsv.gz");
const BIOME_PROBES: &[u8] = include_bytes!("data/biomes_26_4.tsv.gz");

struct Record {
    state: u8,
    dir: u8,
    raw: RawPacket,
}

fn records(z: &[u8]) -> Vec<Record> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(z)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = Reader::new(&data);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let state = r.read_u8().unwrap();
        let dir = r.read_u8().unwrap();
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        let body = r.read_bytes(len).unwrap();
        out.push(Record {
            state,
            dir,
            raw: RawPacket::new(id, body),
        });
    }
    out
}

fn gunzip(z: &[u8]) -> String {
    let mut s = String::new();
    flate2::read::GzDecoder::new(z)
        .read_to_string(&mut s)
        .unwrap();
    s
}

struct Probe {
    dim: String,
    pos: [i32; 3],
    state: BlockState,
}

fn probes() -> HashMap<usize, Vec<Probe>> {
    let mut m: HashMap<usize, Vec<Probe>> = HashMap::new();
    for l in gunzip(PROBES).lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let state = BlockState::parse(f[5]).unwrap_or_else(|| panic!("state {}", f[5]));
        assert_eq!(state.to_string(), f[5], "display round trip");
        m.entry(f[0].parse().unwrap()).or_default().push(Probe {
            dim: f[1].to_string(),
            pos: [
                f[2].parse().unwrap(),
                f[3].parse().unwrap(),
                f[4].parse().unwrap(),
            ],
            state,
        });
    }
    m
}

/// The `minecraft:worldgen/biome` registry of a capture's configuration, in id order.
fn biome_names(fixture: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    for rec in records(fixture) {
        if rec.dir != 0 || rec.state != 3 {
            continue;
        }
        if let Ok(ClientboundConfigurationPacket::RegistryData(p)) =
            ClientboundConfigurationPacket::decode_raw(&rec.raw)
            && p.id == "minecraft:worldgen/biome"
        {
            names = p.entries.iter().map(|e| e.key.to_string()).collect();
        }
    }
    names
}

/// Compares a freshly loaded column with the protocol crate's 26.4 decoder (blocks and the
/// per-block biomes).
fn check_against_protocol_decoder(w: &World, p: &cb::MapChunk) {
    let min_y = w.min_y().unwrap();
    let col = w.column(p.x, p.z).expect("column loaded");
    let mut n = 0;
    for (j, s) in Sections::new(&p.chunk_data).enumerate() {
        let s = s.unwrap();
        if j >= col.sections().len() {
            break; // trailing data
        }
        n += 1;
        let biomes = &col.biomes().unwrap()[j];
        for i in 0..4096 {
            let (x, y, z) = (
                p.x * 16 + (i & 15) as i32,
                min_y + j as i32 * 16 + (i >> 8) as i32,
                p.z * 16 + ((i >> 4) & 15) as i32,
            );
            let got = w.block_state(x, y, z).unwrap();
            assert_eq!(
                i32::from(got.id()),
                s.blocks.get(i).unwrap(),
                "chunk {} {} section {j} index {i}",
                p.x,
                p.z
            );
            let want = s.biomes.get(i).unwrap();
            assert_eq!(i32::from(biomes.get(i)), want, "biome {i}");
            assert_eq!(w.biome_at(x, y, z).map(i32::from), Some(want));
        }
    }
    assert_eq!(n, col.sections().len());
}

fn same_world(a: &World, b: &World) {
    assert_eq!(a.columns().len(), b.columns().len());
    assert_eq!(a.dimension(), b.dimension());
    for (p, ca) in a.columns().iter() {
        let cb = b.column(p.x, p.z).expect("same columns");
        assert_eq!(ca.sections().len(), cb.sections().len());
        for (sa, sb) in ca.sections().iter().zip(cb.sections()) {
            for i in 0..4096 {
                assert_eq!(sa.get(i), sb.get(i));
            }
        }
        assert_eq!(ca.biomes(), cb.biomes());
        assert!(ca.block_entities().eq(cb.block_entities()));
    }
}

struct Replay {
    raw: World,
    typed: World,
    chunks: usize,
    probes_checked: usize,
    sections_by_bits: [usize; 6],
}

fn replay(fixture: &[u8], probes: &HashMap<usize, Vec<Probe>>) -> Replay {
    let config = WorldConfig::default().with_block_entities(true);
    let mut rp = Replay {
        raw: World::new(config),
        typed: World::new(config),
        chunks: 0,
        probes_checked: 0,
        sections_by_bits: [0; 6],
    };
    let recs = records(fixture);
    for (k, rec) in recs.iter().enumerate() {
        if let Some(ps) = probes.get(&(k + 1)) {
            for p in ps {
                assert_eq!(rp.raw.dimension().unwrap().name, p.dim);
                let [x, y, z] = p.pos;
                assert_eq!(
                    rp.raw.block_state(x, y, z),
                    Some(p.state),
                    "probe {} {x} {y} {z} before record {}",
                    p.dim,
                    k + 1
                );
                assert_eq!(rp.raw.view(x, z).block_state(x, y, z), Some(p.state));
                rp.probes_checked += 1;
            }
        }
        if rec.dir != 0 {
            continue;
        }
        if rec.state == 3 {
            if let Ok(ClientboundConfigurationPacket::RegistryData(p)) =
                ClientboundConfigurationPacket::decode_raw(&rec.raw)
            {
                rp.raw.apply_registry_data(&p);
                rp.typed.apply_registry_data(&p);
            }
            continue;
        }
        if rec.state != 4 {
            continue;
        }
        let a = rp.raw.handle_raw(&rec.raw).expect("raw path");
        let Ok(p) = ClientboundPlayPacket::decode_raw(&rec.raw) else {
            continue;
        };
        let b = rp.typed.handle(&p).expect("typed path");
        assert_eq!(a, b, "{}", p.name());
        if let ClientboundPlayPacket::MapChunk(c) = &p {
            assert_eq!(a, Applied::Changed, "chunk {} {} not loaded", c.x, c.z);
            rp.chunks += 1;
            check_against_protocol_decoder(&rp.raw, c);
            let col = rp.raw.column(c.x, c.z).unwrap();
            assert_eq!(
                col.biomes().map(<[_]>::len),
                Some(col.sections().len()),
                "biomes of every section"
            );
            for s in col.sections() {
                let k = match s.bits() {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    4 => 3,
                    8 => 4,
                    _ => 5,
                };
                rp.sections_by_bits[k] += 1;
            }
        }
    }
    if let Some(ps) = probes.get(&(recs.len() + 1)) {
        for p in ps {
            let [x, y, z] = p.pos;
            assert_eq!(
                rp.raw.block_state(x, y, z),
                Some(p.state),
                "final probe {x} {y} {z}"
            );
            rp.probes_checked += 1;
        }
    }
    same_world(&rp.raw, &rp.typed);
    rp
}

#[test]
fn protocol_capture_loads() {
    let rp = replay(PROTO_FIXTURE, &HashMap::new());
    assert!(rp.chunks >= 25, "{}", rp.chunks);
    // A flat world: one biome everywhere.
    let names = biome_names(PROTO_FIXTURE);
    let w = &rp.raw;
    let plains = w.biome_at(0, 0, 0).unwrap();
    assert_eq!(names[usize::from(plains)], "minecraft:plains");
    assert_eq!(w.biome_zoom_seed(), 0, "26.4 sends no hashed seed");
    // The client said it knows the vanilla pack: names without data.
    let r = w.registries();
    assert!(r.biome_names.iter().map(|n| &**n).eq(&names));
    assert_eq!(r.biome_data, vec![None; 68]);
    assert_eq!(w.dimension().unwrap().kind.nbt, None);
}

/// Every biome of the 26.4 registry has a vanilla climate (26.4 added `ice_caves`).
#[test]
fn every_biome_has_a_vanilla_climate() {
    let names = biome_names(PROTO_FIXTURE);
    for n in &names {
        assert!(ghast_world::climate::Climate::vanilla(n).is_some(), "{n}");
    }
    assert!(names.iter().any(|n| n == "minecraft:ice_caves"));
    assert_eq!(names.len(), 68);
}

#[test]
fn world_capture_loads_and_matches_the_server_probes() {
    let probes = probes();
    let rp = replay(WORLD_FIXTURE, &probes);
    assert!(rp.chunks >= 25, "{}", rp.chunks);
    assert_eq!(
        rp.probes_checked,
        probes.values().map(Vec::len).sum::<usize>()
    );
    assert!(rp.probes_checked > PROBES_MIN, "{}", rp.probes_checked);
    // Every block 26.4 added is in the world (placed by the console, see the module docs).
    let w = &rp.raw;
    let mut seen = std::collections::BTreeSet::new();
    for x in GRID.0..GRID.1 {
        for z in GRID.0..GRID.1 {
            let st = w.block_state(x, GRID_Y, z).unwrap();
            seen.insert(st.block().name());
        }
    }
    for name in NEW_BLOCKS {
        assert!(seen.contains(name), "{name} not in the world");
    }
    // The section with 272 distinct states came with the global palette: 16 bits per entry.
    assert_eq!(ghast_world::v26_4::GLOBAL_BITS, 16);
    let s = &w.column(1, 1).unwrap().sections()[(112 + 64) / 16];
    assert_eq!(s.bits(), 16, "{s:?}");
    let mut distinct = std::collections::BTreeSet::new();
    for i in 0..4096 {
        distinct.insert(s.get(i));
    }
    assert!(distinct.len() > 256, "{}", distinct.len());
    assert!(rp.sections_by_bits[5] > 0);
}

/// Biomes per block (26.4): every server-confirmed `execute if biome` probe of the final
/// world, many of them in sections with more than one biome.
#[test]
fn biomes_per_block_match_the_server_probes() {
    const { assert!(ghast_world::v26_4::BLOCK_BIOMES) };
    const { assert!(ghast_world::v26_4::BIOME_CELLS == 4096) };
    let rp = replay(WORLD_FIXTURE, &HashMap::new());
    let w = &rp.raw;
    let names = biome_names(WORLD_FIXTURE);
    let (mut n, mut mixed) = (0, 0);
    for l in gunzip(BIOME_PROBES).lines() {
        let f: Vec<&str> = l.split('\t').collect();
        let [x, y, z] = [0, 1, 2].map(|i| f[i].parse::<i32>().unwrap());
        let id = w.biome_at(x, y, z).unwrap_or_else(|| panic!("{x} {y} {z}"));
        assert_eq!(names[usize::from(id)], f[3], "biome at {x} {y} {z}");
        let min_y = w.min_y().unwrap();
        let section =
            &w.column(x >> 4, z >> 4).unwrap().biomes().unwrap()[((y - min_y) >> 4) as usize];
        if matches!(section, BiomeSection::Packed(_)) {
            mixed += 1;
        }
        n += 1;
    }
    assert!(n >= BIOME_PROBES_MIN, "{n}");
    assert!(mixed >= MIXED_MIN, "{mixed}");
    // Distinct biomes in the capture and sections whose biomes change below the 4×4×4 grid.
    let mut distinct = std::collections::BTreeSet::new();
    let mut fine = 0;
    for (_, c) in w.columns().iter() {
        for s in c.biomes().unwrap() {
            match s {
                BiomeSection::Single(b) => {
                    distinct.insert(*b);
                }
                BiomeSection::Packed(cells) => {
                    distinct.extend((0..4096).map(|i| cells.get(i)));
                    // A biome border that is not on a 4-block boundary: impossible before 26.4.
                    let i = |x: usize, y: usize, z: usize| cells.get((y << 8) | (z << 4) | x);
                    let off_grid = (0..4096).any(|k| {
                        let (x, y, z) = (k & 15, k >> 8, (k >> 4) & 15);
                        i(x, y, z) != i(x & !3, y & !3, z & !3)
                    });
                    if off_grid {
                        fine += 1;
                    }
                }
                other => panic!("one biome per block is never {other:?}"),
            }
        }
    }
    assert!(distinct.len() >= 2, "{distinct:?}");
    eprintln!(
        "biome probes: {n} identical ({mixed} in mixed sections); {} biomes, {fine} sections with borders off the 4-block grid",
        distinct.len()
    );
}

/// Grid of the world capture's placed blocks: x and z range, block row.
const GRID: (i32, i32) = (-20, 24);
const GRID_Y: i32 = 101;
const PROBES_MIN: usize = 9000;
const BIOME_PROBES_MIN: usize = 2000;
const MIXED_MIN: usize = 100;

/// The blocks 26.4 added (Mojang's 26.4 `blocks.json` minus 26.3's).
const NEW_BLOCKS: &[&str] = &[
    "brittle_ice",
    "calcite_pillar",
    "calcite_slab",
    "calcite_stairs",
    "calcite_wall",
    "chiseled_packed_ice",
    "chiseled_soulshale",
    "ice_crystal",
    "icicle",
    "packed_ice_brick_slab",
    "packed_ice_brick_stairs",
    "packed_ice_brick_wall",
    "packed_ice_bricks",
    "polished_calcite",
    "polished_calcite_brick_slab",
    "polished_calcite_brick_stairs",
    "polished_calcite_brick_wall",
    "polished_calcite_bricks",
    "polished_calcite_slab",
    "polished_calcite_stairs",
    "polished_calcite_wall",
    "snow_brick_slab",
    "snow_brick_stairs",
    "snow_brick_wall",
    "snow_bricks",
];

/// Writes probe candidates of the world capture's final world for the server check that made
/// `data/probes_26_4.tsv.gz` (`GHAST_PROBE_OUT`: `record dimension x y z state`) and
/// `data/biomes_26_4.tsv.gz` (`GHAST_BIOME_PROBE_OUT`: `x y z biome`):
/// `cargo test -p ghast-world --features v26_4 --test v26_4 -- --ignored`. Blocks: every
/// column, 24 positions at the surface and 24 spread over the height; the grid of placed
/// blocks and the rows above and below it; the global-palette section. Biomes: every column,
/// 24 positions spread over the height, and 8 in every section with more than one biome.
#[test]
#[ignore = "tooling: regenerates probe candidates"]
fn dump_probe_candidates() {
    let (Some(out), Some(bout)) = (
        std::env::var_os("GHAST_PROBE_OUT"),
        std::env::var_os("GHAST_BIOME_PROBE_OUT"),
    ) else {
        return;
    };
    let rp = replay(WORLD_FIXTURE, &HashMap::new());
    let w = &rp.raw;
    let names = biome_names(WORLD_FIXTURE);
    let end = records(WORLD_FIXTURE).len() + 1;
    let mut s = String::new();
    let mut b = String::new();
    let dim = w.dimension().unwrap().name.clone();
    let min_y = w.min_y().unwrap();
    let air = |x, y, z| {
        w.block_state(x, y, z)
            .is_some_and(|b| b.block().name() == "air")
    };
    let mut biome = |x: i32, y: i32, z: i32| {
        let id = w.biome_at(x, y, z).unwrap();
        b.push_str(&format!("{x}\t{y}\t{z}\t{}\n", names[usize::from(id)]));
    };
    let mut cols: Vec<_> = w.columns().iter().map(|(p, _)| p).collect();
    cols.sort_by_key(|p| (p.x, p.z));
    for p in cols {
        for i in 0..24 {
            let (x, z) = (p.x * 16 + (i * 7) % 16, p.z * 16 + (i * 11) % 16);
            // Highest non-air block and the one under it.
            let top = (-64..320).rev().find(|&y| !air(x, y, z)).unwrap_or(-64);
            let y = top - (i % 2);
            let st = w.block_state(x, y, z).unwrap();
            s.push_str(&format!("{end}\t{dim}\t{x}\t{y}\t{z}\t{st}\n"));
            let y = -64 + (i * 37 + p.x * 5 + p.z * 3).rem_euclid(384);
            let st = w.block_state(x, y, z).unwrap();
            s.push_str(&format!("{end}\t{dim}\t{x}\t{y}\t{z}\t{st}\n"));
            biome(x, y, z);
        }
        let col = w.column(p.x, p.z).unwrap();
        for (j, sec) in col.biomes().unwrap().iter().enumerate() {
            if let BiomeSection::Packed(_) = sec {
                for i in 0..8i32 {
                    let (x, z) = (p.x * 16 + (i * 5 + 3) % 16, p.z * 16 + (i * 9 + 1) % 16);
                    biome(x, min_y + j as i32 * 16 + (i * 7) % 16, z);
                }
            }
        }
    }
    for x in GRID.0..GRID.1 {
        for z in GRID.0..GRID.1 {
            for y in GRID_Y - 1..=GRID_Y + 1 {
                let st = w.block_state(x, y, z).unwrap();
                s.push_str(&format!("{end}\t{dim}\t{x}\t{y}\t{z}\t{st}\n"));
            }
        }
    }
    // The global-palette section.
    for x in 16..32 {
        for z in 16..32 {
            for y in 112..118 {
                let st = w.block_state(x, y, z).unwrap();
                s.push_str(&format!("{end}\t{dim}\t{x}\t{y}\t{z}\t{st}\n"));
            }
        }
    }
    std::fs::write(out, s).unwrap();
    std::fs::write(bout, b).unwrap();
}

#[test]
fn unloaded_is_not_air() {
    let rp = replay(WORLD_FIXTURE, &HashMap::new());
    let w = &rp.raw;
    assert_eq!(w.block_state(100_000, 64, 100_000), None);
    assert_eq!(w.biome_at(100_000, 64, 100_000), None);
    for (p, _) in w.columns().iter() {
        for i in 0..200 {
            let (x, z) = (p.x * 16 + (i * 7) % 16, p.z * 16 + (i * 11) % 16);
            let y = -64 + (i * 37) % 384;
            assert_eq!(w.view(x, z).block_state(x, y, z), w.block_state(x, y, z));
        }
    }
}

/// `ChunkAccess.getBiome` clamps `y` to the build height: below the bottom reads the lowest
/// row, above the top the highest.
#[test]
fn biome_y_is_clamped_to_the_build_height() {
    let rp = replay(WORLD_FIXTURE, &HashMap::new());
    let w = &rp.raw;
    let (min_y, height) = (w.min_y().unwrap(), w.height().unwrap());
    for (p, _) in w.columns().iter() {
        let (x, z) = (p.x * 16 + 5, p.z * 16 + 9);
        assert_eq!(w.biome_at(x, min_y - 100, z), w.biome_at(x, min_y, z));
        assert_eq!(
            w.biome_at(x, min_y + height + 100, z),
            w.biome_at(x, min_y + height - 1, z)
        );
    }
}

/// The 26.4 block state ids of `ghast-data` against Mojang's report (`--reports`
/// `blocks.json`, in the git-ignored `.cache/reports-26.4/`): same id space, and every id names
/// the same block and property values. Skipped when the report is not cached.
#[test]
fn state_ids_match_the_mojang_report() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../.cache/reports-26.4/generated/reports/blocks.json"
    );
    let Ok(text) = std::fs::read_to_string(path) else {
        eprintln!("skipped: {path} not present");
        return;
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut n = 0;
    for (name, b) in v.as_object().unwrap() {
        for s in b["states"].as_array().unwrap() {
            let id = s["id"].as_u64().unwrap() as u16;
            let st = BlockState::from_id(id).unwrap_or_else(|| panic!("{name} {id} out of range"));
            assert_eq!(format!("minecraft:{}", st.block().name()), *name, "id {id}");
            if let Some(props) = s["properties"].as_object() {
                for (k, val) in props {
                    let p = ghast_data::v26_4::Property::from_name(k).unwrap();
                    assert_eq!(st.get(p), val.as_str(), "{name} id {id} {k}");
                }
            }
            n += 1;
        }
    }
    assert_eq!(n, STATE_COUNT);
}

/// The swarm path (`SharedChunks`) on the world capture: two sharing worlds return what a
/// plain world returns for every packet and hold the same blocks and biomes.
#[test]
fn shared_worlds_replay_the_world_capture() {
    use ghast_world::SharedChunks;
    fn apply(w: &mut World, rec: &Record) -> Option<Applied> {
        if rec.dir != 0 {
            return None;
        }
        match rec.state {
            3 => {
                if let Ok(ClientboundConfigurationPacket::RegistryData(p)) =
                    ClientboundConfigurationPacket::decode_raw(&rec.raw)
                {
                    w.apply_registry_data(&p);
                }
                None
            }
            4 => Some(w.handle_raw(&rec.raw).expect("raw path")),
            _ => None,
        }
    }
    let cache = SharedChunks::new();
    let config = WorldConfig::default().with_block_entities(true);
    let mut plain = World::new(config);
    let mut a = World::new(config);
    let mut b = World::new(config);
    a.set_shared_chunks(Some(cache.clone()));
    b.set_shared_chunks(Some(cache.clone()));
    for rec in records(WORLD_FIXTURE) {
        let r = apply(&mut plain, &rec);
        assert_eq!(apply(&mut a, &rec), r);
        assert_eq!(apply(&mut b, &rec), r);
    }
    same_world(&plain, &a);
    same_world(&plain, &b);
    assert!(a.heap_bytes() < plain.heap_bytes());
    drop(a);
    drop(b);
    assert_eq!((cache.sections(), cache.columns()), (0, 0));
}

/// `add_transient_block` and `post_effects` stay render-only and `update_light` stays
/// unread in 26.4 (the packets' handlers did not change).
#[test]
fn render_packets_are_not_world_state() {
    let mut w = World::new(WorldConfig::default());
    let mut light = 0;
    for rec in records(WORLD_FIXTURE) {
        if rec.dir != 0 || rec.state != 4 {
            continue;
        }
        let a = w.handle_raw(&rec.raw).unwrap();
        match rec.raw.id {
            cb::id::ADD_TRANSIENT_BLOCK | cb::id::POST_EFFECTS => {}
            cb::id::UPDATE_LIGHT => light += 1,
            _ => continue,
        }
        assert_eq!(a, Applied::NotWorldPacket, "packet {:#x}", rec.raw.id);
    }
    assert!(light > 0, "{light}");
}
