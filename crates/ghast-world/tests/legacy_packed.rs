//! The packed sections of the 1.8.9, 1.12.2 and 1.16.5 worlds against the simplest possible
//! reading of the same wire data: one value at a time, one bit at a time, for every wire width,
//! with random palettes (repeated, unregistered and unused entries, indices past the end) and
//! truncated data.
#![cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]

mod common;

use common::Rng;
use ghast_world::{Column, Section};

/// The fewest bits per block that hold `distinct` states.
fn width(distinct: usize) -> u32 {
    match distinct {
        1 => 0,
        2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        17..=256 => 8,
        _ => 16,
    }
}

/// Section `j` of `col` holds exactly `want`, at the smallest width.
fn check(col: &Column, j: usize, want: &[u16], what: &str) {
    let non_air = want.iter().filter(|&&s| s != 0).count();
    assert_eq!(
        usize::from(col.non_air(j)),
        non_air,
        "{what}: non-air count"
    );
    let Some(section) = col.section(j) else {
        assert_eq!(non_air, 0, "{what}: a section with blocks is not stored");
        return;
    };
    assert_ne!(non_air, 0, "{what}: an all-air section is stored");
    for (i, &s) in want.iter().enumerate() {
        let (x, y, z) = (i & 15, j << 4 | i >> 8, (i >> 4) & 15);
        assert_eq!(section.get(i), s, "{what}: index {i}");
        assert_eq!(
            col.raw(x as i32, y as i32, z as i32),
            s,
            "{what}: index {i}"
        );
    }
    let mut next = 0;
    section.for_each(|i, s| {
        assert_eq!((i, s), (next, want[i]), "{what}: for_each");
        next += 1;
    });
    assert_eq!(next, 4096, "{what}: for_each");
    let mut distinct = want.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(section.bits(), width(distinct.len()), "{what}: width");
    assert!(!section.is_shared() && !matches!(section, Section::Uniform(0)));
    for &s in &distinct {
        assert!(section.any_state(|q| q == s), "{what}: any_state {s}");
    }
    // Unused palette entries of the wire are dropped.
    assert!(!section.any_state(|q| distinct.binary_search(&q).is_err()));
}

/// 4096 wire values below `1 << bits`, of at most `kinds` different ones.
fn values(rng: &mut Rng, bits: u32, kinds: usize) -> Vec<u32> {
    let pool: Vec<u32> = (0..kinds).map(|_| rng.below(1 << bits) as u32).collect();
    (0..4096)
        .map(|_| pool[rng.below(kinds as u64) as usize])
        .collect()
}

const KINDS: [usize; 9] = [1, 2, 3, 4, 6, 16, 17, 120, 4000];

#[cfg(feature = "v1_8")]
#[test]
fn v1_8_sections() {
    use ghast_data::v1_8::BlockState;
    use ghast_world::{WorldConfig, v1_8::World};
    let read = |b: &[u8]| BlockState::from_raw_vanilla(u16::from_le_bytes([b[0], b[1]])).raw();
    let mut rng = Rng(0x0108);
    for round in 0..180 {
        let kinds = KINDS[round % KINDS.len()];
        // Every second round only states in the id range: random `u16`s are mostly unknown.
        let bits = if round % 2 == 0 { 12 } else { 16 };
        let mask = rng.next() as u16 | 1;
        let n = mask.count_ones() as usize;
        let mut data = Vec::new();
        for _ in 0..n {
            for v in values(&mut rng, bits, kinds) {
                data.extend_from_slice(&(v as u16).to_le_bytes());
            }
        }
        let blocks = data.len();
        data.extend(std::iter::repeat_n(0x11, n * 4096 + 256));
        let mut w = World::new(WorldConfig::default());
        w.apply_chunk_data(3, -2, true, mask, &data).unwrap();
        // The same chunk cut inside its block data: what arrived is there, the rest is air.
        let cut = rng.below(blocks as u64) as usize;
        let mut short = World::new(WorldConfig::default());
        assert!(
            short
                .apply_chunk_data(3, -2, true, mask, &data[..cut])
                .is_err()
        );
        let mut k = 0;
        for j in 0..16 {
            let mut want = vec![0u16; 4096];
            let mut want_short = want.clone();
            if mask & (1 << j) != 0 {
                for i in 0..4096 {
                    let at = k * 8192 + i * 2;
                    want[i] = read(&data[at..]);
                    if at + 2 <= cut {
                        want_short[i] = want[i];
                    }
                }
                k += 1;
            }
            check(
                w.column(3, -2).unwrap(),
                j,
                &want,
                &format!("round {round} section {j}"),
            );
            let what = format!("round {round} section {j} cut at {cut}");
            check(short.column(3, -2).unwrap(), j, &want_short, &what);
        }
    }
}

/// One paletted section of the wire: header, palette and the long array (`spanning`: 1.12.2).
/// Returns the 4096 values as the array holds them.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
fn put_section(
    out: &mut Vec<u8>,
    rng: &mut Rng,
    header: u8,
    bits: u32,
    palette: Option<&[u32]>,
    kinds: usize,
    spanning: bool,
) -> Vec<u32> {
    out.push(header);
    if let Some(p) = palette {
        common::put_varint(out, p.len() as i32);
        for &s in p {
            common::put_varint(out, s as i32);
        }
    } else if spanning {
        common::put_varint(out, 0); // 1.12.2 sends the length of its empty global palette
    }
    let vals = values(rng, bits, kinds);
    // Bit by bit, lowest first; without spanning, the bits left over in a long are junk.
    let bits = bits as usize;
    let per = 64 / bits;
    let len = if spanning {
        (4096 * bits).div_ceil(64)
    } else {
        4096usize.div_ceil(per)
    };
    let mut words: Vec<u64> = (0..len)
        .map(|_| if spanning { 0 } else { rng.next() })
        .collect();
    for (i, &v) in vals.iter().enumerate() {
        for b in 0..bits {
            let (word, at) = if spanning {
                ((i * bits + b) / 64, (i * bits + b) % 64)
            } else {
                (i / per, i % per * bits + b)
            };
            let bit = u64::from(v >> b & 1);
            words[word] = words[word] & !(1 << at) | bit << at;
        }
    }
    common::put_varint(out, len as i32);
    for w in words {
        out.extend_from_slice(&w.to_be_bytes());
    }
    vals
}

/// A random palette for `bits` wide values: some entries repeated, some no block state, and as
/// often shorter than the values can reach as not.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
fn random_palette(rng: &mut Rng, bits: u32, state: impl Fn(&mut Rng) -> u32) -> Vec<u32> {
    let full = 1u64 << bits;
    let len = if rng.below(2) == 0 {
        full
    } else {
        1 + rng.below(full)
    };
    let mut p: Vec<u32> = Vec::new();
    for _ in 0..len {
        let s = match rng.below(12) {
            0 if !p.is_empty() => p[rng.below(p.len() as u64) as usize],
            1 => 60_000,
            2 => 0,
            _ => state(rng),
        };
        p.push(s);
    }
    p
}

#[cfg(feature = "v1_12")]
#[test]
fn v1_12_sections() {
    use ghast_data::v1_12::BlockState;
    use ghast_world::{WorldConfig, v1_12::World};
    let read = |v: u32| u16::try_from(v).map_or(0, |r| BlockState::from_raw_vanilla(r).raw());
    let mut rng = Rng(0x0112);
    for round in 0..40 {
        for header in 0..=14u8 {
            let bits = match header {
                0..=4 => 4,
                5..=8 => u32::from(header),
                _ => 13,
            };
            let kinds = KINDS[rng.below(KINDS.len() as u64) as usize];
            let palette = (bits <= 8).then(|| {
                random_palette(&mut rng, bits, |r| (r.below(250) << 4 | r.below(4)) as u32)
            });
            let mut data = Vec::new();
            let p = palette.as_deref();
            let vals = put_section(&mut data, &mut rng, header, bits, p, kinds, true);
            let blocks = data.len();
            data.extend_from_slice(&[0x11; 4096 + 256]); // light, sky light, biomes
            let want: Vec<u16> = vals
                .iter()
                .map(|&v| match p {
                    Some(p) => p.get(v as usize).map_or(0, |&s| read(s)),
                    None => read(v),
                })
                .collect();
            let j = rng.below(16) as usize;
            let mut w = World::new(WorldConfig::default());
            w.apply_chunk_data(-4, 7, true, 1 << j, &data).unwrap();
            let what = format!("round {round} header {header} palette {palette:?}");
            check(w.column(-4, 7).unwrap(), j, &want, &what);
            let cut = rng.below(blocks as u64) as usize;
            assert!(
                w.apply_chunk_data(-4, 7, true, 1 << j, &data[..cut])
                    .is_err()
            );
        }
    }
}

#[cfg(feature = "v1_16_5")]
#[test]
fn v1_16_5_sections() {
    use ghast_data::v1_16_5::BlockState;
    use ghast_world::{WorldConfig, v1_16_5::World};
    let read = |v: u32| {
        let id = u16::try_from(v)
            .ok()
            .filter(|&id| BlockState::from_id(id).is_some());
        id.unwrap_or(0)
    };
    let mut rng = Rng(0x0116);
    for round in 0..40 {
        for header in 0..=16u8 {
            let bits = match header {
                0..=4 => 4,
                5..=8 => u32::from(header),
                _ => 15,
            };
            let kinds = KINDS[rng.below(KINDS.len() as u64) as usize];
            let palette =
                (bits <= 8).then(|| random_palette(&mut rng, bits, |r| r.below(17_000) as u32));
            let mut data = vec![0x7F, 0xFF]; // a wrong block count: recounted
            let p = palette.as_deref();
            let vals = put_section(&mut data, &mut rng, header, bits, p, kinds, false);
            let want: Vec<u16> = vals
                .iter()
                .map(|&v| match p {
                    Some(p) => p.get(v as usize).map_or(0, |&s| read(s)),
                    None => read(v),
                })
                .collect();
            let j = rng.below(16) as usize;
            let mut w = World::new(WorldConfig::default());
            w.apply_chunk_data(-4, 7, true, 1 << j, None, &data)
                .unwrap();
            let what = format!("round {round} header {header} palette {palette:?}");
            check(w.column(-4, 7).unwrap(), j, &want, &what);
            let cut = 1 + rng.below(data.len() as u64 - 1) as usize;
            assert!(
                w.apply_chunk_data(-4, 7, true, 1 << j, None, &data[..cut])
                    .is_err()
            );
            assert!(
                !w.is_column_loaded(-4, 7),
                "a malformed section unloads the column"
            );
        }
    }
}

/// Every read of a `View` is the world's, near and far, loaded and not, in any order.
#[cfg(feature = "physics")]
macro_rules! view_test {
    ($name:ident, $feature:literal, $module:ident, $state:expr) => {
        #[cfg(feature = $feature)]
        #[test]
        fn $name() {
            use ghast_physics::BlockView;
            use ghast_world::{WorldConfig, $module::World};
            let mut rng = Rng(0x71E5);
            let mut w = World::new(WorldConfig::default());
            let state = $state;
            // Every second column around (0, 0), and the ones at the ends of the map.
            let edge = i32::MAX >> 4;
            let far = [(edge, edge), (-edge - 1, 0), (-edge - 1, -edge - 1)];
            let near = (-3..3).flat_map(|x| (-3..3).map(move |z| (x, z)));
            for (x, z) in near.filter(|(x, z)| (x * 5 + z * 3) % 2 == 0).chain(far) {
                load(&mut w, x, z);
                assert!(w.is_column_loaded(x, z));
            }
            for x in -48..48 {
                for z in -48..48 {
                    w.set_block_state(x, 60 + ((x ^ z) & 7), z, state(&mut rng));
                }
            }
            for _ in 0..3000 {
                let ends = [i32::MIN, i32::MIN + 9, i32::MAX - 9, i32::MAX];
                let (x, z) = if rng.below(10) == 0 {
                    (ends[rng.below(4) as usize], ends[rng.below(4) as usize])
                } else {
                    (rng.below(96) as i32 - 48, rng.below(96) as i32 - 48)
                };
                let v = w.view(x, z);
                for _ in 0..40 {
                    let d = if rng.below(8) == 0 { 60 } else { 10 };
                    let (x, z) = (
                        x.wrapping_add(rng.below(2 * d) as i32 - d as i32),
                        z.wrapping_add(rng.below(2 * d) as i32 - d as i32),
                    );
                    let y = match rng.below(12) {
                        0 => rng.next() as i32,
                        1 => 255 + rng.below(3) as i32,
                        2 => rng.below(3) as i32 - 2,
                        _ => 50 + rng.below(20) as i32,
                    };
                    let what = (x, y, z);
                    if rng.below(2) == 0 {
                        assert_eq!(v.block_state(x, y, z), w.block_state(x, y, z), "{what:?}");
                    }
                    assert_eq!(v.block(x, y, z), w.block(x, y, z), "{what:?}");
                    let (cx, cz) = (x >> 4, z >> 4);
                    assert_eq!(v.is_column_loaded(cx, cz), w.is_column_loaded(cx, cz));
                    assert_eq!(v.is_chunk_loaded(cx, cz), w.is_chunk_loaded(cx, cz));
                }
                assert_eq!(v.world_border(), w.world_border());
                assert!(std::ptr::eq(v.world(), &w));
            }
        }
    };
}

#[cfg(all(feature = "physics", feature = "v1_8"))]
mod view_1_8 {
    use super::*;
    fn load(w: &mut ghast_world::v1_8::World, x: i32, z: i32) {
        w.apply_chunk_data(x, z, true, 1, &[0; 8192 + 4096 + 256])
            .unwrap();
    }
    view_test!(reads, "v1_8", v1_8, |r: &mut Rng| {
        ghast_data::v1_8::BlockState::from_raw_vanilla((r.below(30) << 4) as u16)
    });
}

#[cfg(all(feature = "physics", feature = "v1_12"))]
mod view_1_12 {
    use super::*;
    fn load(w: &mut ghast_world::v1_12::World, x: i32, z: i32) {
        w.apply_chunk_data(x, z, true, 0, &[0; 256]).unwrap();
    }
    view_test!(reads, "v1_12", v1_12, |r: &mut Rng| {
        ghast_data::v1_12::BlockState::from_raw_vanilla((r.below(30) << 4) as u16)
    });
}

#[cfg(all(feature = "physics", feature = "v1_16_5"))]
mod view_1_16_5 {
    use super::*;
    fn load(w: &mut ghast_world::v1_16_5::World, x: i32, z: i32) {
        w.apply_chunk_data(x, z, true, 0, None, &[]).unwrap();
    }
    view_test!(reads, "v1_16_5", v1_16_5, |r: &mut Rng| {
        ghast_data::v1_16_5::BlockState::from_id(r.below(3000) as u16).unwrap()
    });
}
