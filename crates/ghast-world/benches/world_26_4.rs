//! 26.4 world benchmarks: what a biome per block costs — chunk decode with and without biomes
//! (real server chunks), biome reads, memory.
//!
//! `cargo bench -p ghast-world --bench world_26_4` — memory figures are printed first.

use std::hint::black_box;
use std::io::Read;
use std::time::{Duration, Instant};

use bytes::Bytes;
use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use ghast_data::v26_4::BlockState;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::Reader;
use ghast_protocol::v26_4::configuration::clientbound::RegistryData;
use ghast_protocol::v26_4::play::clientbound as cb;
use ghast_world::v26_4::World;
use ghast_world::{ChunkPos, WorldConfig};

const FIXTURE: &[u8] = include_bytes!("../tests/fixtures/world_26_4.bin.zz");

/// The capture's biome and dimension registries and its chunk packets.
struct Fixture {
    registries: Vec<RegistryData>,
    chunks: Vec<RawPacket>,
}

fn fixture() -> Fixture {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(FIXTURE)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = Reader::new(&data);
    let mut f = Fixture {
        registries: Vec::new(),
        chunks: Vec::new(),
    };
    while r.remaining() > 0 {
        let state = r.read_u8().unwrap();
        let dir = r.read_u8().unwrap();
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        let raw = RawPacket::new(id, r.read_bytes(len).unwrap());
        match (state, dir) {
            (3, 0) => f.registries.extend(raw.decode_as::<RegistryData>()),
            (4, 0) if id == cb::id::MAP_CHUNK => f.chunks.push(raw),
            _ => {}
        }
    }
    f
}

/// A world in the overworld with every chunk of the capture.
fn load(f: &Fixture, config: WorldConfig) -> World {
    let mut w = World::new(config);
    for p in &f.registries {
        w.apply_registry_data(p);
    }
    fill(&mut w, &f.chunks);
    w
}

/// Enters the overworld again (everything is unloaded) and applies the chunks.
fn fill(w: &mut World, chunks: &[RawPacket]) {
    w.enter_dimension("minecraft:overworld", 0, 32);
    for ch in chunks {
        w.handle_raw(black_box(ch)).unwrap();
    }
}

fn bench(c: &mut Criterion) {
    let f = fixture();
    let plain = WorldConfig::default().with_biomes(false);
    let mut with = load(&f, plain.with_biomes(true));
    let mut without = load(&f, plain);
    let n = with.columns().len();
    assert!(n >= 25, "{n}");
    println!(
        "{n} columns, {} B/column with biomes, {} B/column without",
        with.heap_bytes() / n,
        without.heap_bytes() / n
    );

    let mut g = c.benchmark_group("26.4 chunk decode");
    g.throughput(Throughput::Elements(f.chunks.len() as u64));
    g.bench_function("with biomes", |b| b.iter(|| fill(&mut with, &f.chunks)));
    g.bench_function("without biomes", |b| {
        b.iter(|| fill(&mut without, &f.chunks))
    });
    g.finish();

    // Blocks spread over the loaded columns, half of them in sections with several biomes.
    let mut at = Vec::new();
    for (p, col) in with.columns().iter() {
        for (j, s) in col.biomes().unwrap().iter().enumerate() {
            let mixed = (1..4096).any(|i| s.get(i) != s.get(0));
            for k in 0..if mixed { 24 } else { 8 } {
                let i = (k * 2_654_435 + j * 977) as i32;
                at.push((
                    p.x * 16 + (i & 15),
                    -64 + j as i32 * 16 + ((i >> 4) & 15),
                    p.z * 16 + ((i >> 8) & 15),
                ));
            }
        }
    }
    // A fixed order that jumps between columns.
    let len = at.len();
    let at: Vec<_> = (0..2048).map(|i| at[i * 7919 % len]).collect();
    let mut g = c.benchmark_group("26.4 biome reads");
    g.throughput(Throughput::Elements(at.len() as u64));
    g.bench_function("World::biome_at", |b| {
        b.iter(|| {
            let mut h = 0u32;
            for &(x, y, z) in &at {
                h = h.wrapping_add(u32::from(with.biome_at(x, y, z).unwrap()));
            }
            black_box(h)
        })
    });
    g.finish();

    // Snapshots of every column (biomes are copied, blocks are not), and what a block change in
    // a column costs while nobody holds one and as the first since one was taken.
    let columns: Vec<ChunkPos> = with.columns().iter().map(|(p, _)| p).collect();
    let mut g = c.benchmark_group("26.4 column snapshots");
    g.throughput(Throughput::Elements(columns.len() as u64));
    for (name, w) in [("with biomes", &with), ("without biomes", &without)] {
        g.bench_function(name, |b| {
            b.iter(|| {
                for p in &columns {
                    black_box(w.column_snapshot(p.x, p.z).unwrap());
                }
            })
        });
    }
    let states = ["stone", "dirt"].map(|s| BlockState::parse(s).unwrap());
    let mut k = 0;
    let mut change = |w: &mut World| {
        k += 1;
        for p in &columns {
            black_box(w.set_block_state(p.x * 16 + 3, 20, p.z * 16 + 5, states[k % 2]));
        }
    };
    g.bench_function("block change, not held", |b| {
        b.iter(|| change(&mut without))
    });
    g.bench_function("block change, held", |b| {
        b.iter_custom(|rounds| {
            let mut time = Duration::ZERO;
            for _ in 0..rounds {
                let taken = columns.iter().map(|p| without.column_snapshot(p.x, p.z));
                let taken: Vec<_> = taken.collect();
                let start = Instant::now();
                change(&mut without);
                time += start.elapsed();
                drop(taken);
            }
            time
        })
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
