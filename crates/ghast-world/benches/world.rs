//! Chunk decode, block lookup and memory benchmarks.
//!
//! `cargo bench -p ghast-world` — memory figures are printed before the timings.

use criterion::{Criterion, criterion_group, criterion_main};
use ghast_world::{SharedChunks, WorldConfig};
use std::hint::black_box;

#[path = "../tests/common/mod.rs"]
mod common;
use common::{
    LegacySection, Palette16, Rng, encode_1_8, encode_section_1_16, put_varint, put_words,
};
use ghast_world::packed::pack_spanning;

/// Synthetic overworld terrain as `[y][z][x]` raw ids of a few roles, for both versions.
#[derive(Clone, Copy)]
enum Role {
    Air,
    Bedrock,
    Stone,
    Ore(u8),
    Dirt,
    Grass,
    Water,
    Log,
    Leaves,
}

fn terrain(rng: &mut Rng) -> Vec<Role> {
    let mut v = vec![Role::Air; 65536];
    for z in 0..16 {
        for x in 0..16 {
            let h = 62 + (rng.below(5) as usize);
            for y in 0..=h {
                let r = if y == 0 || (y < 4 && rng.below(2) == 0) {
                    Role::Bedrock
                } else if y + 4 < h {
                    match rng.below(100) {
                        0..=2 => Role::Ore(rng.below(6) as u8),
                        3..=5 => Role::Air, // caves
                        6..=7 => Role::Water,
                        _ => Role::Stone,
                    }
                } else if y < h {
                    Role::Dirt
                } else {
                    Role::Grass
                };
                v[y << 8 | z << 4 | x] = r;
            }
            if rng.below(40) == 0 {
                for y in h + 1..h + 6 {
                    v[y << 8 | z << 4 | x] = Role::Log;
                }
                v[(h + 6) << 8 | z << 4 | x] = Role::Leaves;
            }
        }
    }
    v
}

fn id_1_8(r: Role) -> u16 {
    match r {
        Role::Air => 0,
        Role::Bedrock => 7 << 4,
        Role::Stone => 1 << 4,
        Role::Ore(k) => [14u16, 15, 16, 21, 56, 73][usize::from(k)] << 4,
        Role::Dirt => 3 << 4,
        Role::Grass => 2 << 4,
        Role::Water => 9 << 4,
        Role::Log => 17 << 4,
        Role::Leaves => 18 << 4,
    }
}

fn id_1_16(r: Role) -> u16 {
    use ghast_data::v1_16_5::Block;
    let b = match r {
        Role::Air => Block::AIR,
        Role::Bedrock => Block::BEDROCK,
        Role::Stone => Block::STONE,
        Role::Ore(k) => [
            Block::GOLD_ORE,
            Block::IRON_ORE,
            Block::COAL_ORE,
            Block::LAPIS_ORE,
            Block::DIAMOND_ORE,
            Block::REDSTONE_ORE,
        ][usize::from(k)],
        Role::Dirt => Block::DIRT,
        Role::Grass => Block::GRASS_BLOCK,
        Role::Water => Block::WATER,
        Role::Log => Block::OAK_LOG,
        Role::Leaves => Block::OAK_LEAVES,
    };
    b.default_state().id()
}

fn raw_1_8(t: &[Role]) -> Vec<u16> {
    t.iter().map(|&r| id_1_8(r)).collect()
}

fn raw_1_16(t: &[Role]) -> Vec<u16> {
    t.iter().map(|&r| id_1_16(r)).collect()
}

fn chunk_1_8(ids: &[u16]) -> (u16, Vec<u8>) {
    let secs: [Option<LegacySection>; 16] = std::array::from_fn(|j| {
        let blocks = ids[j * 4096..(j + 1) * 4096].to_vec();
        blocks.iter().any(|&b| b != 0).then(|| LegacySection {
            blocks,
            block_light: vec![0; 2048],
            sky_light: vec![0xFF; 2048],
        })
    });
    encode_1_8(&secs, true, Some(&[1; 256]))
}

/// A 1.12.2 column (values may span two longs) from the 65536 raw states of `ids`.
fn chunk_1_12(ids: &[u16]) -> (i32, Vec<u8>) {
    let mut data = Vec::new();
    let mut mask = 0;
    for (j, ids) in ids.as_chunks::<4096>().0.iter().enumerate() {
        if ids.iter().all(|&b| b == 0) {
            continue;
        }
        mask |= 1 << j;
        let mut palette = ids.to_vec();
        palette.sort_unstable();
        palette.dedup();
        let bits = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4);
        data.push(bits as u8);
        put_varint(&mut data, palette.len() as i32);
        for &s in &palette {
            put_varint(&mut data, i32::from(s));
        }
        let idx: Vec<u32> = ids
            .iter()
            .map(|s| palette.binary_search(s).unwrap() as u32)
            .collect();
        let words = pack_spanning(bits, &idx);
        put_varint(&mut data, words.len() as i32);
        for w in words {
            data.extend_from_slice(&w.to_be_bytes());
        }
        data.extend_from_slice(&[0; 2048]);
        data.extend_from_slice(&[0xFF; 2048]);
    }
    data.extend_from_slice(&[1; 256]);
    (mask, data)
}

fn chunk_1_16(ids: &[u16]) -> (i32, Vec<u8>) {
    let mut data = Vec::new();
    let mut mask = 0;
    for j in 0..16 {
        let ids: Vec<u16> = ids[j * 4096..(j + 1) * 4096].to_vec();
        if ids.iter().all(|&b| b == 0) {
            continue;
        }
        mask |= 1 << j;
        let mut distinct = ids.clone();
        distinct.sort_unstable();
        distinct.dedup();
        let bits = (usize::BITS - distinct.len().saturating_sub(1).leading_zeros()).max(4);
        encode_section_1_16(&mut data, &ids, Palette16::Indirect(bits as u8), &[]);
    }
    (mask, data)
}

/// 16 sections of 10 states without air, whose palettes start with air all the same (as a server
/// sends the underground: its containers begin as air).
fn underground_1_16(rng: &mut Rng) -> (i32, Vec<u8>) {
    let mut data = Vec::new();
    for _ in 0..16 {
        data.extend_from_slice(&4096i16.to_be_bytes());
        data.push(4);
        put_varint(&mut data, 11);
        for s in 0..11 {
            put_varint(&mut data, s);
        }
        let idx: Vec<u32> = (0..4096).map(|_| 1 + rng.below(10) as u32).collect();
        put_words(&mut data, 4, &idx);
    }
    (0xFFFF, data)
}

fn benches(c: &mut Criterion) {
    let mut rng = Rng(0x5EED);
    let t = terrain(&mut rng);
    let (m8, d8) = chunk_1_8(&raw_1_8(&t));
    let (m16, d16) = chunk_1_16(&raw_1_16(&t));

    // A full 16-section 1.8 column (worst case: every section present, varied).
    let full8: Vec<Role> = (0..65536)
        .map(|i| match rng.below(10) {
            0 => Role::Ore((i % 6) as u8),
            1 => Role::Dirt,
            2 => Role::Air,
            _ => Role::Stone,
        })
        .collect();
    let (fm8, fd8) = chunk_1_8(&raw_1_8(&full8));
    let (fm16, fd16) = chunk_1_16(&raw_1_16(&full8));

    let (m12, d12) = chunk_1_12(&raw_1_8(&t));
    let (fm12, fd12) = chunk_1_12(&raw_1_8(&full8));
    // 16 sections of 24 states each: above the 16 states of a 4-bit palette.
    let mixed: Vec<u16> = (0..65536).map(|_| 1 + rng.below(24) as u16).collect();
    let mixed8: Vec<u16> = mixed.iter().map(|s| s << 4).collect();
    let (xm8, xd8) = chunk_1_8(&mixed8);
    let (xm12, xd12) = chunk_1_12(&mixed8);
    let (xm16, xd16) = chunk_1_16(&mixed);

    let (um16, ud16) = underground_1_16(&mut rng);

    // Memory per loaded column (21 x 21 view, the default view distance 10).
    {
        let mut w = ghast_world::v1_8::World::new(WorldConfig::default());
        let mut w16 = ghast_world::v1_16_5::World::new(WorldConfig::default());
        let mut wl = ghast_world::v1_8::World::new(
            WorldConfig::default()
                .with_biomes(true)
                .with_light(true)
                .with_block_entities(false),
        );
        for cx in -10..=10 {
            for cz in -10..=10 {
                let t = terrain(&mut rng);
                let (m, d) = chunk_1_8(&raw_1_8(&t));
                w.apply_chunk_data(cx, cz, true, m, &d).unwrap();
                wl.apply_chunk_data(cx, cz, true, m, &d).unwrap();
                let (m, d) = chunk_1_16(&raw_1_16(&t));
                w16.apply_chunk_data(cx, cz, true, m, Some(&[1; 1024]), &d)
                    .unwrap();
            }
        }
        let n = w.columns().len();
        eprintln!(
            "terrain column: {} sections, wire bytes 1.8 {} / 1.16.5 {}",
            w.column(0, 0).unwrap().section_count(),
            d8.len(),
            d16.len()
        );
        eprintln!(
            "memory, 441 columns: 1.8 {} KiB ({} B/column), 1.8+light {} KiB, 1.16.5 {} KiB ({} B/column)",
            w.heap_bytes() / 1024,
            w.heap_bytes() / n,
            wl.heap_bytes() / 1024,
            w16.heap_bytes() / 1024,
            w16.heap_bytes() / n
        );
    }

    let mut g = c.benchmark_group("decode");
    let mut w8 = ghast_world::v1_8::World::new(WorldConfig::default());
    g.bench_function("1.8 terrain column", |b| {
        b.iter(|| w8.apply_chunk_data(0, 0, true, m8, black_box(&d8)).unwrap())
    });
    g.bench_function("1.8 full 16-section column", |b| {
        b.iter(|| {
            w8.apply_chunk_data(0, 0, true, fm8, black_box(&fd8))
                .unwrap()
        })
    });
    g.bench_function("1.8 full column, 24 states per section", |b| {
        b.iter(|| {
            w8.apply_chunk_data(0, 0, true, xm8, black_box(&xd8))
                .unwrap()
        })
    });
    let mut w12 = ghast_world::v1_12::World::new(WorldConfig::default());
    for (name, mask, data) in [
        ("1.12.2 terrain column", m12, &d12),
        ("1.12.2 full 16-section column", fm12, &fd12),
        ("1.12.2 full column, 24 states per section", xm12, &xd12),
    ] {
        g.bench_function(name, |b| {
            b.iter(|| {
                w12.apply_chunk_data(0, 0, true, mask, black_box(data))
                    .unwrap()
            })
        });
    }
    let mut w16 = ghast_world::v1_16_5::World::new(WorldConfig::default());
    let biomes = vec![1i32; 1024];
    g.bench_function("1.16.5 terrain column", |b| {
        b.iter(|| {
            w16.apply_chunk_data(0, 0, true, m16, Some(&biomes), black_box(&d16))
                .unwrap()
        })
    });
    g.bench_function("1.16.5 full 16-section column", |b| {
        b.iter(|| {
            w16.apply_chunk_data(0, 0, true, fm16, Some(&biomes), black_box(&fd16))
                .unwrap()
        })
    });
    g.bench_function("1.16.5 full column, air in the palette only", |b| {
        b.iter(|| {
            w16.apply_chunk_data(0, 0, true, um16, Some(&biomes), black_box(&ud16))
                .unwrap()
        })
    });
    g.bench_function("1.16.5 full column, 24 states per section", |b| {
        b.iter(|| {
            w16.apply_chunk_data(0, 0, true, xm16, Some(&biomes), black_box(&xd16))
                .unwrap()
        })
    });
    // With a store: nothing in it (hash, decode, store), or another world holds every section
    // (hash, take).
    macro_rules! shared_decode {
        ($version:ident, $($label:literal $chunk:expr),*) => {$(
            let cache = SharedChunks::new();
            let mut w = ghast_world::$version::World::new(WorldConfig::default());
            w.set_shared_chunks(Some(cache.clone()));
            let mut keeper = ghast_world::$version::World::new(WorldConfig::default());
            keeper.set_shared_chunks(Some(cache));
            g.bench_function(concat!($label, ", shared (cold store)"), |b| {
                b.iter(|| {
                    w.clear();
                    $chunk(&mut w)
                })
            });
            $chunk(&mut keeper);
            g.bench_function(concat!($label, ", shared (warm store)"), |b| {
                b.iter(|| {
                    w.clear();
                    $chunk(&mut w)
                })
            });
        )*};
    }
    type World12 = ghast_world::v1_12::World;
    type World16 = ghast_world::v1_16_5::World;
    let load8 = |w: &mut ghast_world::v1_8::World, mask, data: &[u8]| {
        w.apply_chunk_data(0, 0, true, mask, black_box(data))
            .unwrap();
    };
    let load12 = |w: &mut World12, mask, data: &[u8]| {
        w.apply_chunk_data(0, 0, true, mask, black_box(data))
            .unwrap();
    };
    let load16 = |w: &mut World16, mask, data: &[u8]| {
        w.apply_chunk_data(0, 0, true, mask, Some(&biomes), black_box(data))
            .unwrap();
    };
    shared_decode!(v1_8,
        "1.8 terrain column" |w: &mut _| load8(w, m8, &d8),
        "1.8 full column, 24 states per section" |w: &mut _| load8(w, xm8, &xd8));
    shared_decode!(v1_12,
        "1.12.2 terrain column" |w: &mut _| load12(w, m12, &d12),
        "1.12.2 full column, 24 states per section" |w: &mut _| load12(w, xm12, &xd12));
    shared_decode!(v1_16_5,
        "1.16.5 terrain column" |w: &mut _| load16(w, m16, &d16),
        "1.16.5 full column, 24 states per section" |w: &mut _| load16(w, xm16, &xd16));
    g.finish();

    // Block changes near the surface of one column: two states in turn at 35 places.
    macro_rules! change {
        ($w:expr, $s:expr) => {{
            let states = $s;
            let mut k = 0usize;
            move |w: &mut [_]| {
                let (x, z) = ((k % 7) as i32, ((k / 7) % 5) as i32);
                let s = states[(k / 35) % 2];
                k += 1;
                for w in w {
                    black_box($w(w, x, z, s));
                }
            }
        }};
    }
    let mut change8 = change!(
        |w: &mut ghast_world::v1_8::World, x, z, s| w.set_block_state(x, 60, z, s),
        [16, 32].map(ghast_data::v1_8::BlockState::from_raw_vanilla)
    );
    let mut change16 = change!(
        |w: &mut ghast_world::v1_16_5::World, x, z, s| w.set_block_state(x, 60, z, s),
        [1, 10].map(|id| ghast_data::v1_16_5::BlockState::from_id(id).unwrap())
    );
    w8.apply_chunk_data(0, 0, true, m8, &d8).unwrap();
    w16.apply_chunk_data(0, 0, true, m16, None, &d16).unwrap();
    let mut g = c.benchmark_group("change");
    g.bench_function("1.8 set_block_state", |b| {
        b.iter(|| change8(std::slice::from_mut(&mut w8)))
    });
    g.bench_function("1.16.5 set_block_state", |b| {
        b.iter(|| change16(std::slice::from_mut(&mut w16)))
    });
    macro_rules! shared_changes {
        ($version:ident, $label:literal, $change:ident, $chunk:expr) => {
            for (n, worlds) in [(1, "one world"), (4, "four worlds")] {
                let cache = SharedChunks::new();
                let mut ws: Vec<_> = (0..n)
                    .map(|_| {
                        let mut w = ghast_world::$version::World::new(WorldConfig::default());
                        w.set_shared_chunks(Some(cache.clone()));
                        $chunk(&mut w);
                        w
                    })
                    .collect();
                g.bench_function(
                    format!("{} set_block_state, shared ({worlds})", $label),
                    |b| b.iter(|| $change(&mut ws)),
                );
            }
        };
    }
    let chunk8 = |w: &mut ghast_world::v1_8::World| {
        w.apply_chunk_data(0, 0, true, m8, &d8).unwrap();
    };
    let chunk16 = |w: &mut ghast_world::v1_16_5::World| {
        w.apply_chunk_data(0, 0, true, m16, None, &d16).unwrap();
    };
    shared_changes!(v1_8, "1.8", change8, chunk8);
    shared_changes!(v1_16_5, "1.16.5", change16, chunk16);
    g.finish();

    let mut g = c.benchmark_group("snapshot");
    g.bench_function("1.8 terrain column", |b| {
        b.iter(|| w8.column_snapshot(0, 0))
    });
    g.bench_function("1.16.5 terrain column", |b| {
        b.iter(|| w16.column_snapshot(0, 0))
    });
    g.finish();

    // Lookups: 441 loaded terrain columns, random positions around the surface.
    let mut w = ghast_world::v1_8::World::new(WorldConfig::default());
    for cx in -10..=10 {
        for cz in -10..=10 {
            w.apply_chunk_data(cx, cz, true, m8, &d8).unwrap();
        }
    }
    let pts: Vec<(i32, i32, i32)> = (0..4096)
        .map(|_| {
            (
                rng.below(336) as i32 - 168,
                50 + rng.below(30) as i32,
                rng.below(336) as i32 - 168,
            )
        })
        .collect();
    let mut g = c.benchmark_group("lookup");
    g.throughput(criterion::Throughput::Elements(pts.len() as u64));
    g.bench_function("1.8 block_state random", |b| {
        b.iter(|| {
            let mut acc = 0u32;
            for &(x, y, z) in &pts {
                acc += u32::from(w.block_state(x, y, z).map_or(0, |s| s.raw()));
            }
            acc
        })
    });
    // Physics-like access: a 3x4x3 box around a point, 36 lookups.
    g.bench_function("1.8 block_state box 3x4x3", |b| {
        b.iter(|| {
            let mut acc = 0u32;
            for &(px, py, pz) in &pts[..114] {
                for x in px - 1..=px + 1 {
                    for z in pz - 1..=pz + 1 {
                        for y in py - 1..=py + 2 {
                            acc += u32::from(w.block_state(x, y, z).map_or(0, |s| s.raw()));
                        }
                    }
                }
            }
            acc
        })
    });
    // The same boxes as the client reads them: through a view of the place.
    g.bench_function("1.8 view box 3x4x3", |b| {
        b.iter(|| {
            let mut acc = 0u32;
            for &(px, py, pz) in &pts[..114] {
                let v = w.view(px, pz);
                for x in px - 1..=px + 1 {
                    for z in pz - 1..=pz + 1 {
                        for y in py - 1..=py + 2 {
                            acc += u32::from(v.block_state(x, y, z).map_or(0, |s| s.raw()));
                        }
                    }
                }
            }
            acc
        })
    });
    let mut shared = ghast_world::v1_8::World::new(WorldConfig::default());
    shared.set_shared_chunks(Some(SharedChunks::new()));
    for cx in -10..=10 {
        for cz in -10..=10 {
            shared.apply_chunk_data(cx, cz, true, m8, &d8).unwrap();
        }
    }
    g.bench_function("1.8 block_state random, shared", |b| {
        b.iter(|| {
            let mut acc = 0u32;
            for &(x, y, z) in &pts {
                acc += u32::from(shared.block_state(x, y, z).map_or(0, |s| s.raw()));
            }
            acc
        })
    });
    for (name, w) in [
        ("1.8 Column::raw (no hash)", &w),
        ("1.8 Column::raw, shared", &shared),
    ] {
        let col = w.column(0, 0).unwrap();
        g.bench_function(name, |b| {
            b.iter(|| {
                let mut acc = 0u32;
                for &(x, y, z) in &pts {
                    acc += u32::from(col.raw(x, y, z));
                }
                acc
            })
        });
    }
    g.finish();
}

criterion_group!(world, benches);
criterion_main!(world);
