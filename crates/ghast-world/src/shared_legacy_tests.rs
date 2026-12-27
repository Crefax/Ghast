//! [`SharedChunks`] under the 1.8.9, 1.12.2 and 1.16.5 worlds: worlds that share sections read
//! exactly what an unshared twin fed the same packets reads, whatever the other worlds do, equal
//! sections are one allocation again after equal packets, and the store empties with the worlds.

use std::collections::HashSet;

use bytes::Bytes;
use ghast_protocol::BlockPos;
use ghast_protocol::nbt::RawNbt;

use crate::paletted::{Section, VOLUME};
use crate::{
    Applied, BlockEntity, Column, ColumnMap, ColumnSnapshot, SharedChunks, SnapshotBiomes,
    WorldConfig, WorldError,
};

/// xorshift64*.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 33) % n
    }
}

/// The blocks of a section.
type Blocks = Vec<u16>;

/// One version's world and the way its server writes packets.
trait Version: Send {
    /// Raw state number `k` (1.. are blocks, two neighbours the same block with another state).
    fn state(k: u64) -> u16;
    fn new(config: WorldConfig) -> Self;
    fn share(&mut self, cache: Option<SharedChunks>);
    fn columns(&self) -> &ColumnMap;
    fn snapshot(&self, at: (i32, i32)) -> Option<ColumnSnapshot>;
    /// Appends one section's blocks; `extra` random bits choose among encodings.
    fn put_blocks(out: &mut Vec<u8>, blocks: &[u16], extra: u64);
    /// The chunk data of `sections` (ascending), light and biomes filled with `fill`.
    fn chunk_data(sections: &[(usize, Blocks)], full: bool, fill: u8, extra: u64) -> Vec<u8>;
    fn chunk(
        &mut self,
        at: (i32, i32),
        full: bool,
        mask: u16,
        data: &[u8],
    ) -> Result<Applied, WorldError>;
    fn block(&mut self, at: (i32, i32, i32), state: i32) -> Applied;
    /// `(x, y, z, state)` in one column; 1.16.5: the section of the first one only.
    fn blocks(&mut self, column: (i32, i32), recs: &[(i32, i32, i32, i32)]) -> Applied;
    fn explosion(&mut self, at: (f32, f32, f32), offsets: &[(i8, i8, i8)]) -> Applied;
    fn unload(&mut self, at: (i32, i32)) -> Applied;
    /// Into another dimension and back.
    fn respawn(&mut self);
    fn block_entity(&mut self, at: (i32, i32, i32)) -> Applied;
    fn predict(&mut self, at: (i32, i32, i32), state: u16) -> bool;
    fn clear(&mut self);
}

#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
fn varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// A 1.9 – 1.17 block container: the smallest palette that fits or a wider one.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
fn container(out: &mut Vec<u8>, blocks: &[u16], extra: u64, global_bits: u32, spanning: bool) {
    let mut palette = blocks.to_vec();
    if extra & 1 != 0 {
        palette.push(0);
    }
    palette.sort_unstable();
    palette.dedup();
    let fit = (usize::BITS - (palette.len() - 1).leading_zeros()).max(4);
    let bits = fit + (extra >> 1 & 1) as u32;
    let (sent, bits) = if bits > 8 {
        (global_bits, global_bits)
    } else {
        (
            if bits == 4 {
                (extra >> 2) as u32 & 3
            } else {
                bits
            },
            bits,
        )
    };
    out.push(sent as u8);
    let values: Vec<u32> = if bits <= 8 {
        varint(out, palette.len() as u32);
        for &s in &palette {
            varint(out, u32::from(s));
        }
        let index = |s: &u16| palette.binary_search(s).unwrap() as u32;
        blocks.iter().map(index).collect()
    } else {
        if spanning {
            varint(out, 0);
        }
        blocks.iter().map(|&s| u32::from(s)).collect()
    };
    let words = if spanning {
        crate::packed::pack_spanning(bits, &values)
    } else {
        crate::packed::pack(bits, &values)
    };
    varint(out, words.len() as u32);
    for w in words {
        out.extend_from_slice(&w.to_be_bytes());
    }
}

fn nbt() -> RawNbt {
    RawNbt::from_bytes(Bytes::from_static(&[10, 0, 0, 0])).unwrap()
}

/// What the versions' packets have in common.
macro_rules! common_ops {
    ($p:ident) => {
        fn new(config: WorldConfig) -> Self {
            Self::new(config)
        }
        fn share(&mut self, cache: Option<SharedChunks>) {
            self.set_shared_chunks(cache);
        }
        fn columns(&self) -> &ColumnMap {
            self.columns()
        }
        fn snapshot(&self, (x, z): (i32, i32)) -> Option<ColumnSnapshot> {
            self.column_snapshot(x, z)
        }
        fn block(&mut self, (x, y, z): (i32, i32, i32), state: i32) -> Applied {
            self.apply_block_change(&$p::BlockChange {
                location: BlockPos { x, y, z },
                r#type: state,
            })
        }
        fn explosion(&mut self, (x, y, z): (f32, f32, f32), offsets: &[(i8, i8, i8)]) -> Applied {
            self.apply_explosion(&$p::Explosion {
                x,
                y,
                z,
                radius: 3.0,
                affected_block_offsets: offsets
                    .iter()
                    .map(|&(x, y, z)| $p::ExplosionAffectedBlockOffsets { x, y, z })
                    .collect(),
                player_motion_x: 0.0,
                player_motion_y: 0.0,
                player_motion_z: 0.0,
            })
        }
        fn block_entity(&mut self, (x, y, z): (i32, i32, i32)) -> Applied {
            self.apply_tile_entity_data(&$p::TileEntityData {
                location: BlockPos { x, y, z },
                action: 4,
                nbt_data: Some(nbt()),
            })
        }
        fn clear(&mut self) {
            self.clear();
        }
    };
}

/// 1.8 and 1.12: records of a whole column, numbered dimensions.
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
macro_rules! numbered_ops {
    ($p:ident) => {
        fn state(k: u64) -> u16 {
            // Stone, granite; dirt, coarse dirt; ... (some are no states: air).
            ((1 + k / 2 % 250) << 4 | k % 2 + k / 500) as u16
        }
        fn blocks(&mut self, (cx, cz): (i32, i32), recs: &[(i32, i32, i32, i32)]) -> Applied {
            self.apply_multi_block_change(&$p::MultiBlockChange {
                chunk_x: cx,
                chunk_z: cz,
                records: recs
                    .iter()
                    .map(|&(x, y, z, s)| $p::MultiBlockChangeRecords {
                        horizontal_pos: (x << 4 | z) as u8,
                        y: y as u8,
                        block_id: s,
                    })
                    .collect(),
            })
        }
        fn respawn(&mut self) {
            for dimension in [-1, 0] {
                self.apply_respawn(&$p::Respawn {
                    dimension,
                    difficulty: 0,
                    gamemode: 0,
                    level_type: "default".into(),
                });
            }
        }
    };
}

#[cfg(feature = "v1_8")]
impl Version for crate::v1_8::World {
    common_ops!(p8);
    numbered_ops!(p8);
    fn put_blocks(out: &mut Vec<u8>, blocks: &[u16], _: u64) {
        out.extend(blocks.iter().flat_map(|s| s.to_le_bytes()));
    }
    fn chunk_data(sections: &[(usize, Blocks)], full: bool, fill: u8, extra: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for (_, blocks) in sections {
            Self::put_blocks(&mut out, blocks, extra);
        }
        let light = sections.len() * 4096 + if full { 256 } else { 0 };
        out.extend(std::iter::repeat_n(fill, light));
        out
    }
    fn chunk(
        &mut self,
        (x, z): (i32, i32),
        full: bool,
        mask: u16,
        data: &[u8],
    ) -> Result<Applied, WorldError> {
        if full && x == 1 {
            // The other packet with whole columns.
            return self.apply_map_chunk_bulk(&p8::MapChunkBulk {
                sky_light_sent: true,
                meta: vec![p8::MapChunkBulkMeta {
                    x,
                    z,
                    bit_map: mask,
                }],
                data: Bytes::copy_from_slice(data),
            });
        }
        self.apply_chunk_data(x, z, full, mask, data)
    }
    fn unload(&mut self, (x, z): (i32, i32)) -> Applied {
        self.apply_chunk_data(x, z, true, 0, &[]).unwrap()
    }
    fn predict(&mut self, (x, y, z): (i32, i32, i32), state: u16) -> bool {
        self.set_block_state(
            x,
            y,
            z,
            ghast_data::v1_8::BlockState::from_raw_vanilla(state),
        )
    }
}

#[cfg(feature = "v1_12")]
impl Version for crate::v1_12::World {
    common_ops!(p12);
    numbered_ops!(p12);
    fn put_blocks(out: &mut Vec<u8>, blocks: &[u16], extra: u64) {
        container(out, blocks, extra, crate::v1_12::GLOBAL_BITS, true);
    }
    fn chunk_data(sections: &[(usize, Blocks)], full: bool, fill: u8, extra: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for (_, blocks) in sections {
            Self::put_blocks(&mut out, blocks, extra);
            out.extend([fill; 4096]);
        }
        if full {
            out.extend([fill; 256]);
        }
        out
    }
    fn chunk(
        &mut self,
        (x, z): (i32, i32),
        full: bool,
        mask: u16,
        data: &[u8],
    ) -> Result<Applied, WorldError> {
        self.apply_chunk_data(x, z, full, i32::from(mask), data)
    }
    fn unload(&mut self, (x, z): (i32, i32)) -> Applied {
        self.apply_unload_chunk(&p12::UnloadChunk {
            chunk_x: x,
            chunk_z: z,
        })
    }
    fn predict(&mut self, (x, y, z): (i32, i32, i32), state: u16) -> bool {
        self.set_block_state(
            x,
            y,
            z,
            ghast_data::v1_12::BlockState::from_raw_vanilla(state),
        )
    }
}

#[cfg(feature = "v1_16_5")]
impl Version for crate::v1_16_5::World {
    common_ops!(p16);
    fn state(k: u64) -> u16 {
        // Every block near the start of the list, cave air (no air to the count) now and then.
        if k == 5 {
            ghast_data::v1_16_5::Block::CAVE_AIR.default_state().id()
        } else {
            1 + k as u16
        }
    }
    fn put_blocks(out: &mut Vec<u8>, blocks: &[u16], extra: u64) {
        container(out, blocks, extra, crate::v1_16_5::GLOBAL_BITS, false);
    }
    fn chunk_data(sections: &[(usize, Blocks)], _: bool, fill: u8, extra: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for (_, blocks) in sections {
            out.extend([fill; 2]); // the block count, which says nothing
            Self::put_blocks(&mut out, blocks, extra);
        }
        out
    }
    fn chunk(
        &mut self,
        (x, z): (i32, i32),
        full: bool,
        mask: u16,
        data: &[u8],
    ) -> Result<Applied, WorldError> {
        self.apply_chunk_data(x, z, full, i32::from(mask), None, data)
    }
    fn blocks(&mut self, (cx, cz): (i32, i32), recs: &[(i32, i32, i32, i32)]) -> Applied {
        let sy = recs[0].1 >> 4;
        self.apply_multi_block_change(&p16::MultiBlockChange {
            chunk_coordinates: p16::MultiBlockChangeChunkCoordinates {
                x: cx,
                z: cz,
                y: sy as u32 & 0xF_FFFF,
            },
            not_trust_edges: false,
            records: recs
                .iter()
                .map(|&(x, y, z, s)| i64::from(s) << 12 | i64::from(x << 8 | z << 4 | (y & 15)))
                .collect(),
        })
    }
    fn unload(&mut self, (x, z): (i32, i32)) -> Applied {
        self.apply_unload_chunk(&p16::UnloadChunk {
            chunk_x: x,
            chunk_z: z,
        })
    }
    fn respawn(&mut self) {
        for name in ["minecraft:the_nether", "minecraft:overworld"] {
            self.apply_respawn(&p16::Respawn {
                dimension: RawNbt::END,
                world_name: name.into(),
                hashed_seed: 0,
                gamemode: 0,
                previous_gamemode: 0,
                is_debug: false,
                is_flat: false,
                copy_metadata: false,
            });
        }
    }
    fn predict(&mut self, (x, y, z): (i32, i32, i32), state: u16) -> bool {
        let s = ghast_data::v1_16_5::BlockState::from_id(state).unwrap();
        self.set_block_state(x, y, z, s)
    }
}

#[cfg(feature = "v1_8")]
use ghast_protocol::v1_8::play::clientbound as p8;
#[cfg(feature = "v1_12")]
use ghast_protocol::v1_12_2::play::clientbound as p12;
#[cfg(feature = "v1_16_5")]
use ghast_protocol::v1_16_5::play::clientbound as p16;

/// One random thing a server (or the bot) does to a world.
#[derive(Clone)]
enum Op {
    Chunk((i32, i32), bool, u16, Bytes),
    Unload((i32, i32)),
    Block((i32, i32, i32), i32),
    Blocks((i32, i32), Vec<(i32, i32, i32, i32)>),
    Explosion((f32, f32, f32), Vec<(i8, i8, i8)>),
    Predict((i32, i32, i32), u16),
    BlockEntity((i32, i32, i32)),
    Respawn,
    Clear,
}

/// Mostly few states, so that worlds meet again; sometimes enough for every palette width.
fn random_state<V: Version>(r: &mut Rng) -> u16 {
    match r.below(10) {
        0..=3 => 0,
        4..=7 => V::state(r.below(3)),
        _ => V::state(r.below(40)),
    }
}

fn random_blocks<V: Version>(r: &mut Rng) -> Blocks {
    let kinds = [1, 1, 2, 4, 6, 16, 17, 60, 480][r.below(9) as usize];
    let air = r.below(3) == 0;
    let s = V::state(r.below(3));
    if kinds == 1 {
        return vec![if air { 0 } else { s }; VOLUME];
    }
    (0..VOLUME)
        .map(|_| match r.below(kinds) {
            0 if air => 0,
            k => V::state(k),
        })
        .collect()
}

/// Blocks are changed in few places: two columns, three sections, a corner of each.
fn random_place(r: &mut Rng) -> (i32, i32, i32) {
    let y = match r.below(30) {
        0 => -1,
        1 => 256,
        _ => 14 + r.below(20) as i32,
    };
    (
        r.below(2) as i32 * 16 + r.below(3) as i32,
        y,
        r.below(3) as i32,
    )
}

impl Op {
    fn random<V: Version>(r: &mut Rng) -> Op {
        let column = (r.below(2) as i32, 0);
        match r.below(40) {
            0..=4 => {
                let mask = (1 + r.below(15)) as u16;
                let sections: Vec<(usize, Blocks)> = (0..4)
                    .filter(|j| mask & (1 << j) != 0)
                    .map(|j| (j, random_blocks::<V>(r)))
                    .collect();
                let full = r.below(3) != 0;
                let mut data = V::chunk_data(&sections, full, r.next() as u8, r.next());
                match r.below(8) {
                    0 => data.truncate(r.below(data.len() as u64) as usize),
                    1 => {
                        // Often in the header of the first section.
                        let most = [1, 16, 64, 5000, data.len()][r.below(5) as usize];
                        for _ in 0..1 + r.below(3) {
                            let i = r.below(most.min(data.len()) as u64) as usize;
                            data[i] = r.next() as u8;
                        }
                    }
                    _ => {}
                }
                Op::Chunk(column, full, mask, data.into())
            }
            5 => Op::Unload(column),
            6 if r.below(4) == 0 => Op::Respawn,
            7 if r.below(6) == 0 => Op::Clear,
            6..=9 => Op::BlockEntity(random_place(r)),
            10..=17 => {
                let most = if r.below(6) == 0 { 300 } else { 8 };
                let n = 1 + r.below(most);
                let side = if r.below(3) == 0 { 2 } else { 16 };
                let recs = (0..n)
                    .map(|_| {
                        let y = 14 + r.below(20) as i32;
                        let (x, z) = (r.below(side) as i32, r.below(side) as i32);
                        let state = i32::from(random_state::<V>(r));
                        (x, y, z, if r.below(30) == 0 { 60_000 } else { state })
                    })
                    .collect();
                Op::Blocks(column, recs)
            }
            18..=20 => {
                let near = |r: &mut Rng| r.below(5) as i8 - 2;
                let offsets = (0..r.below(60)).map(|_| (near(r), near(r), near(r)));
                let offsets = offsets.collect();
                let (x, y, z) = random_place(r);
                Op::Explosion((x as f32 + 0.3, y as f32 + 0.3, z as f32 + 0.3), offsets)
            }
            21..=26 => Op::Predict(random_place(r), random_state::<V>(r)),
            _ => Op::Block(random_place(r), i32::from(random_state::<V>(r))),
        }
    }

    fn apply<V: Version>(&self, w: &mut V) -> Result<String, String> {
        match self {
            Op::Chunk(at, full, mask, data) => w.chunk(*at, *full, *mask, data),
            Op::Unload(at) => Ok(w.unload(*at)),
            Op::Block(at, s) => Ok(w.block(*at, *s)),
            Op::Blocks(column, recs) => Ok(w.blocks(*column, recs)),
            Op::Explosion(at, offsets) => Ok(w.explosion(*at, offsets)),
            Op::BlockEntity(at) => Ok(w.block_entity(*at)),
            Op::Predict(at, s) => return Ok(w.predict(*at, *s).to_string()),
            Op::Respawn => {
                w.respawn();
                Ok(Applied::Changed)
            }
            Op::Clear => {
                w.clear();
                Ok(Applied::Changed)
            }
        }
        .map(|a| format!("{a:?}"))
        .map_err(|e| e.to_string())
    }
}

/// Where a shared section's storage is.
fn address(s: &Section) -> Option<usize> {
    Some(match s {
        Section::Shared1(p) => std::ptr::from_ref(&**p) as usize,
        Section::Shared2(p) => std::ptr::from_ref(&**p) as usize,
        Section::Shared4(p) => std::ptr::from_ref(&**p) as usize,
        Section::Shared8(p) => std::ptr::from_ref(&**p) as usize,
        Section::SharedDirect(p) => std::ptr::from_ref(&**p) as usize,
        _ => return None,
    })
}

fn sections(w: &impl Version) -> impl Iterator<Item = &Section> {
    let columns = w.columns().iter();
    columns.flat_map(|(_, c)| (0..16).filter_map(|j| c.section(j)))
}

fn same_column(a: &Column, b: &Column, what: &str) {
    for j in 0..16 {
        assert_eq!(a.non_air(j), b.non_air(j), "{what}: count of section {j}");
        match (a.section(j), b.section(j)) {
            (None, None) => {}
            (Some(a), Some(b)) => a.for_each(|i, s| {
                assert_eq!(b.get(i), s, "{what}: section {j} block {i}");
            }),
            (a, b) => panic!("{what}: section {j}: {a:?} and {b:?}"),
        }
    }
    assert!(a.block_entities().eq(b.block_entities()), "{what}");
    let biomes = |c: &Column| format!("{:?}", c.biomes());
    assert_eq!(biomes(a), biomes(b), "{what}");
    for y in 0..64 {
        assert_eq!(a.block_light(1, y, 1), b.block_light(1, y, 1), "{what}");
        assert_eq!(a.sky_light(1, y, 1), b.sky_light(1, y, 1), "{what}");
    }
}

/// `w` holds what `plain` holds.
fn assert_same<V: Version>(plain: &V, w: &V, what: &str) {
    assert_eq!(plain.columns().len(), w.columns().len(), "{what}");
    for (p, c) in plain.columns().iter() {
        let d = w.columns().get(p.x, p.z).expect("the same columns");
        same_column(c, d, &format!("{what}: {p:?}"));
    }
}

/// Non-uniform sections of `a` are the same allocations in `b`; their number.
fn assert_one_copy<V: Version>(a: &V, b: &V) -> usize {
    let mut shared = 0;
    for (p, c) in a.columns().iter() {
        let d = b.columns().get(p.x, p.z).unwrap();
        for j in 0..16 {
            let at = |c: &Column| c.section(j).and_then(address);
            assert_eq!(at(c), at(d), "{p:?} section {j}");
            let uniform = matches!(c.section(j), None | Some(Section::Uniform(_)));
            assert!(at(c).is_some() || uniform, "{p:?} section {j} is owned");
            shared += usize::from(!uniform);
        }
    }
    shared
}

fn config() -> WorldConfig {
    WorldConfig::default()
        .with_biomes(true)
        .with_light(true)
        .with_block_entities(true)
}

fn bot<V: Version>(cache: Option<&SharedChunks>) -> V {
    let mut w = V::new(config());
    w.share(cache.cloned());
    w
}

/// Whole columns of random blocks, each world with its own light and block count.
fn refill<V: Version>(r: &mut Rng, worlds: &mut [V]) {
    for cx in 0..2 {
        let blocks: Vec<_> = (0..4).map(|j| (j, random_blocks::<V>(r))).collect();
        let extra = r.next();
        for (k, w) in worlds.iter_mut().enumerate() {
            let data = V::chunk_data(&blocks, true, k as u8, extra);
            w.chunk((cx, 0), true, 15, &data).unwrap();
        }
    }
}

fn random_packets<V: Version>(seed: u64) {
    let (cache, other) = (SharedChunks::new(), SharedChunks::new());
    let mut r = Rng(seed);
    let mut shared: Vec<V> = (0..3).map(|_| bot(Some(&cache))).collect();
    let mut plain: Vec<V> = (0..3).map(|_| bot(None)).collect();
    let mut chunks: Vec<Op> = Vec::new();
    let (mut met, mut errors) = (0, 0);
    for step in 0..2500 {
        let mut op = Op::random::<V>(&mut r);
        if let Op::Chunk(..) = op {
            // Chunks come again: to another world, later, after changes.
            if r.below(2) == 0 && chunks.len() > 8 {
                op = chunks[r.below(chunks.len() as u64) as usize].clone();
            } else {
                chunks.push(op.clone());
            }
        }
        // Mostly every world (the same server), sometimes only some of them.
        let mask = if r.below(4) == 0 { r.below(8) } else { 7 };
        for k in (0..3).filter(|k| mask & (1 << k) != 0) {
            let want = op.apply(&mut plain[k]);
            assert_eq!(op.apply(&mut shared[k]), want, "step {step} world {k}");
            errors += usize::from(want.is_err());
        }
        if r.below(150) == 0 {
            let to = [None, Some(&cache), Some(&other)][r.below(3) as usize];
            shared[r.below(3) as usize].share(to.cloned());
        }
        for k in 0..3 {
            assert_same(&plain[k], &shared[k], &format!("step {step} world {k}"));
        }
        // Every entry is a section some world holds, every shared section has one entry.
        let held: Vec<usize> = shared
            .iter()
            .flat_map(sections)
            .filter_map(address)
            .collect();
        let distinct: HashSet<usize> = held.iter().copied().collect();
        assert_eq!(
            cache.entries() + other.entries(),
            distinct.len(),
            "step {step}"
        );
        met += held.len() - distinct.len();
        if step % 500 == 499 {
            // The same whole chunks and the same changes: one copy of everything again.
            for w in &mut shared {
                w.share(Some(cache.clone()));
            }
            refill(&mut r, &mut shared);
            assert_one_copy(&shared[0], &shared[1]);
            for _ in 0..60 {
                let op = Op::random::<V>(&mut r);
                if !matches!(op, Op::Chunk(..) | Op::Unload(_) | Op::Respawn | Op::Clear) {
                    for w in &mut shared {
                        op.apply(w).unwrap();
                    }
                    assert_one_copy(&shared[0], &shared[1]);
                    assert_one_copy(&shared[0], &shared[2]);
                }
            }
            for w in shared.iter_mut().chain(&mut plain) {
                w.clear();
            }
            assert_eq!((cache.entries(), other.entries()), (0, 0));
        }
    }
    assert!(met > 2000 && errors > 20, "{met} {errors}");
    refill(&mut r, &mut shared);
    assert!(cache.sections() > 0 && cache.entries() == cache.sections());
    drop(shared);
    assert_eq!((cache.entries(), cache.columns()), (0, 0));
}

fn threads<V: Version>() {
    let cache = SharedChunks::new();
    let worlds: Vec<V> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let cache = &cache;
                s.spawn(move || {
                    let mut r = Rng(77);
                    let (mut w, mut plain) = (bot::<V>(Some(cache)), bot::<V>(None));
                    for step in 0..1200 {
                        let op = Op::random::<V>(&mut r);
                        assert_eq!(op.apply(&mut w), op.apply(&mut plain));
                        if step % 40 == 0 {
                            assert_same(&plain, &w, &format!("step {step}"));
                        }
                    }
                    refill(&mut r, std::slice::from_mut(&mut w));
                    for _ in 0..40 {
                        let at = random_place(&mut r);
                        w.block(at, i32::from(random_state::<V>(&mut r)));
                    }
                    w
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    for w in &worlds[1..] {
        assert!(assert_one_copy(&worlds[0], w) > 0);
    }
    std::thread::scope(|s| {
        for w in worlds {
            s.spawn(move || drop(w));
        }
    });
    assert_eq!(cache.entries(), 0);
}

/// What a column holds, value by value: blocks by y, z, x, biomes, block entities.
type Dense = (Blocks, Vec<u16>, Vec<([i32; 3], BlockEntity)>);

fn dense(c: &Column, (cx, cz): (i32, i32)) -> Dense {
    let blocks = (0..65536).map(|i| c.raw(i & 15, i >> 8, i >> 4 & 15));
    let biomes = match c.biomes() {
        crate::Biomes::None => Vec::new(),
        crate::Biomes::Legacy(b) => b.iter().map(|&b| u16::from(b)).collect(),
        crate::Biomes::Cells(b) => b.to_vec(),
    };
    let world = |[x, y, z]: [u8; 3]| [cx * 16 + i32::from(x), i32::from(y), cz * 16 + i32::from(z)];
    let block_entities = c.block_entities().map(|(p, b)| (world(p), b.clone()));
    (blocks.collect(), biomes, block_entities.collect())
}

fn dense_snapshot(s: &ColumnSnapshot) -> Dense {
    assert_eq!((s.min_y(), s.height(), s.sections().len()), (0, 256, 16));
    assert_eq!((s.raw(3, -1, 3), s.raw(3, 256, 3)), (None, None));
    let blocks = (0..65536).map(|i| s.raw(i & 15, i >> 8, i >> 4 & 15).unwrap());
    let biomes = match s.biomes() {
        SnapshotBiomes::None => Vec::new(),
        SnapshotBiomes::Flat(b) => b.iter().map(|&b| u16::from(b)).collect(),
        SnapshotBiomes::Cells(b) => b.to_vec(),
        SnapshotBiomes::Blocks(_) => panic!("26.4 only"),
    };
    let block_entities = s.block_entities().map(|(p, b)| (p, b.clone()));
    (blocks.collect(), biomes, block_entities.collect())
}

/// A snapshot holds what its column held, whatever happens to the world afterwards, and the
/// world goes on as one that nobody takes snapshots of.
fn snapshots<V: Version>(cache: Option<&SharedChunks>) {
    let mut r = Rng(0x1234_5678_9abc_def1);
    let (mut w, mut plain) = (bot::<V>(cache), bot::<V>(None));
    refill(&mut r, std::slice::from_mut(&mut w));
    assert!(w.snapshot((9, 9)).is_none(), "not loaded");
    w.clear();
    let mut held: Vec<(ColumnSnapshot, Dense)> = Vec::new();
    let mut taken = 0;
    for step in 0..1500 {
        let op = Op::random::<V>(&mut r);
        assert_eq!(op.apply(&mut w), op.apply(&mut plain), "step {step}");
        if step % 10 == 0 {
            for (p, c) in w.columns().iter() {
                let at = (p.x, p.z);
                let s = w.snapshot(at).unwrap();
                assert_eq!(s.pos(), p);
                let want = dense(c, at);
                assert!(dense_snapshot(&s) == want, "step {step} {p:?}");
                taken += 1;
                if r.below(4) == 0 {
                    held.push((s, want));
                }
            }
            assert_same(&plain, &w, &format!("step {step}"));
        }
        if held.len() > 12 {
            let (s, want) = held.swap_remove(r.below(12) as usize);
            assert!(dense_snapshot(&s) == want, "step {step}: {:?}", s.pos());
        }
    }
    assert!(taken > 100, "{taken}");
    drop(w);
    for (s, want) in held {
        assert!(dense_snapshot(&s) == want, "{:?}", s.pos());
    }
    assert_eq!(cache.map_or(0, SharedChunks::entries), 0);
}

/// Only the block data names a section, and a uniform or all-air one is never stored.
fn keys_and_uniform_sections<V: Version>() {
    let cache = SharedChunks::new();
    let mut worlds: Vec<V> = (0..2).map(|_| bot(Some(&cache))).collect();
    let mut plain: Vec<V> = (0..2).map(|_| bot(None)).collect();
    let mixed: Blocks = (0..VOLUME as u64).map(|i| V::state(i % 7)).collect();
    let blocks = [
        (0, vec![0; VOLUME]),
        (1, vec![V::state(0); VOLUME]),
        (2, mixed.clone()),
        (3, mixed),
    ];
    for (k, w) in worlds.iter_mut().enumerate() {
        let data = V::chunk_data(&blocks, true, 0x11 * k as u8, 0);
        w.chunk((0, 0), true, 15, &data).unwrap();
        let c = w.columns().get(0, 0).unwrap();
        assert!(c.section(0).is_none() && matches!(c.section(1), Some(Section::Uniform(_))));
        let plain: &mut V = &mut plain[k];
        plain.chunk((0, 0), true, 15, &data).unwrap();
        assert_same(plain, w, "one chunk");
    }
    // Different light (or block count), the same section twice in each column: one copy.
    assert_eq!(cache.entries(), 1);
    assert_eq!(assert_one_copy(&worlds[0], &worlds[1]), 2);
    // The first block of an all-air section is shared, the last one leaves nothing.
    for w in &mut worlds {
        w.block((3, 5, 3), i32::from(V::state(1)));
    }
    assert_eq!(
        (cache.entries(), assert_one_copy(&worlds[0], &worlds[1])),
        (2, 3)
    );
    for w in &mut worlds {
        w.block((3, 5, 3), 0);
        assert!(w.columns().get(0, 0).unwrap().section(0).is_none());
    }
    assert_eq!(cache.entries(), 1);
    // Two worlds hold the first storage: a change copies it. The only holder of the copy then
    // changes it where it is.
    let at = |w: &V| w.columns().get(0, 0).and_then(|c| address(c.section(2)?));
    let first = at(&worlds[0]);
    let mut own = Vec::new();
    for s in [V::state(2), V::state(1)] {
        worlds[0].block((3, 40, 3), i32::from(s));
        own.push(at(&worlds[0]));
    }
    assert!(own[0] == own[1] && own[0] != first && at(&worlds[1]) == first);
    worlds[0]
        .chunk((0, 0), true, 15, &V::chunk_data(&blocks, true, 0, 0))
        .unwrap();
    assert_eq!((at(&worlds[0]), cache.entries()), (first, 1));
    // A column taken out of the world is changed by itself.
    let mut copy = worlds[0].columns().get(0, 0).unwrap().clone();
    for i in 0..300 {
        copy.set_raw(i & 15, 32 + (i >> 8), i >> 4 & 15, V::state(i as u64));
    }
    assert!(!copy.section(2).unwrap().is_shared());
    assert_eq!(copy.raw(9, 32, 3), V::state(57));
    for (w, plain) in worlds.iter().zip(&plain) {
        assert_same(plain, w, "after the copy changed");
    }
    drop(copy);
    worlds.iter_mut().for_each(V::clear);
    assert_eq!(cache.entries(), 0);
}

macro_rules! version_tests {
    ($($feature:literal $module:ident),*) => {$(
        #[cfg(feature = $feature)]
        mod $module {
            use crate::$module::World;

            #[test]
            fn random_packets_read_like_unshared_worlds() {
                super::random_packets::<World>(0x9e37_79b9_7f4a_7c15);
            }

            #[test]
            fn random_packets_on_threads() {
                super::threads::<World>();
            }

            #[test]
            fn keys_and_uniform_sections() {
                super::keys_and_uniform_sections::<World>();
            }

            #[test]
            fn snapshots() {
                super::snapshots::<World>(None);
                super::snapshots::<World>(Some(&super::SharedChunks::new()));
            }
        }
    )*};
}
version_tests!("v1_8" v1_8, "v1_12" v1_12, "v1_16_5" v1_16_5);

/// The same bytes (1.12.2 and 1.16.5 write a 4-bit container alike) and the same raw states
/// (1.8.9 and 1.12.2) mean different blocks: worlds of different protocols share nothing.
#[cfg(all(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
#[test]
fn protocols_never_mix() {
    let cache = SharedChunks::new();
    let mut w8: crate::v1_8::World = bot(Some(&cache));
    let mut w12: crate::v1_12::World = bot(Some(&cache));
    let mut w16: crate::v1_16_5::World = bot(Some(&cache));
    let blocks: Blocks = (0..VOLUME).map(|i| 16 * (i as u16 % 2)).collect();
    let mut wire = [Vec::new(), Vec::new()];
    crate::v1_12::World::put_blocks(&mut wire[0], &blocks, 0);
    crate::v1_16_5::World::put_blocks(&mut wire[1], &blocks, 0);
    assert_eq!(wire[0], wire[1]);
    let column = [(0, blocks)];
    let data = crate::v1_12::World::chunk_data(&column, true, 0, 0);
    w12.chunk((0, 0), true, 1, &data).unwrap();
    let data = crate::v1_16_5::World::chunk_data(&column, true, 0, 0);
    w16.chunk((0, 0), true, 1, &data).unwrap();
    assert_eq!(cache.entries(), 2);
    // The same changes to all-air sections: named by their content.
    let data = crate::v1_8::World::chunk_data(&[], true, 0, 0);
    w8.chunk((0, 0), true, 1, &data).unwrap();
    w8.block((1, 20, 1), 16);
    w12.block((1, 20, 1), 16);
    w16.block((1, 20, 1), 16);
    assert_eq!(cache.entries(), 5);
    let all = sections(&w8).chain(sections(&w12)).chain(sections(&w16));
    let distinct: HashSet<usize> = all.filter_map(address).collect();
    assert_eq!(distinct.len(), 5);
}
