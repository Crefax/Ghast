//! `World::column_snapshot` on the captured sessions of every 26.x version: a snapshot reads what
//! the world reads (blocks, biomes, block entities), with and without a shared store, and still
//! reads that after the world went on, while the world reads what a world reads that nobody took
//! a snapshot of. (The older worlds: `src/shared_legacy_tests.rs`, on random packets.)
#![cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use std::io::Read;

use bytes::Bytes;
use ghast_protocol::codec::Reader;
use ghast_protocol::nbt::AnonNbt;
use ghast_protocol::{BlockPos, PacketSet, RawPacket};
use ghast_world::paletted::{Section, Storage};
use ghast_world::{
    Applied, BlockEntity, ChunkPos, ColumnSnapshot, SharedChunks, SnapshotBiomes, WorldConfig,
    climate,
};

/// `(state, direction, packet)` of a capture.
fn records(z: &[u8]) -> Vec<(u8, u8, RawPacket)> {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(z)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    let mut r = Reader::new(&data);
    let mut out = Vec::new();
    while r.remaining() > 0 {
        let (state, dir) = (r.read_u8().unwrap(), r.read_u8().unwrap());
        let id = r.read_varint().unwrap();
        let len = r.read_varint().unwrap() as usize;
        let body = r.read_bytes(len).unwrap();
        out.push((state, dir, RawPacket::new(id, body)));
    }
    out
}

/// What a column held when a snapshot of it was taken, copied value by value.
struct Dense {
    blocks: Vec<u16>,
    biomes: Vec<u16>,
    block_entities: Vec<([i32; 3], BlockEntity)>,
}

impl Dense {
    /// Reads a snapshot: every block through `raw`, `for_each` and the packed storage.
    fn of(s: &ColumnSnapshot) -> Dense {
        let (min_y, height) = (s.min_y(), s.height());
        assert_eq!(s.sections().len() as i32 * 16, height);
        assert_eq!(s.raw(0, min_y - 1, 0), None);
        assert_eq!(s.raw(0, min_y + height, 0), None);
        let mut blocks = Vec::new();
        for y in min_y..min_y + height {
            for i in 0..256 {
                blocks.push(s.raw(i & 15, y, i >> 4).unwrap());
            }
        }
        for (section, want) in s.sections().iter().zip(blocks.chunks(4096)) {
            check_storage(section, want);
        }
        let mut biomes = Vec::new();
        match s.biomes() {
            SnapshotBiomes::Cells(c) => {
                assert_eq!(c.len(), s.sections().len() * 64);
                biomes.extend_from_slice(c);
            }
            SnapshotBiomes::Blocks(b) => {
                assert_eq!(b.len(), s.sections().len());
                for section in b {
                    let at = biomes.len();
                    section.for_each(|_, b| biomes.push(b));
                    check_storage(section, &biomes[at..]);
                }
            }
            other => panic!("the captures are kept with biomes: {other:?}"),
        }
        Dense {
            blocks,
            biomes,
            block_entities: s.block_entities().map(|(p, b)| (p, b.clone())).collect(),
        }
    }

    fn assert_is(&self, s: &ColumnSnapshot, what: &str) {
        let now = Dense::of(s);
        assert!(now.blocks == self.blocks, "{what}: blocks");
        assert!(now.biomes == self.biomes, "{what}: biomes");
        assert!(now.block_entities == self.block_entities, "{what}");
    }
}

/// The storage of a section, read as its documentation says, gives `want`.
fn check_storage(s: &Section, want: &[u16]) {
    match s.storage() {
        Storage::Uniform(v) => assert!(want.iter().all(|&w| w == v)),
        Storage::Packed {
            bits,
            palette,
            words,
        } => {
            assert_eq!((bits, words.len()), (s.bits(), 64 * bits as usize));
            let per = 64 / bits as usize;
            for (i, &w) in want.iter().enumerate() {
                let k = words[i / per] >> ((i % per) as u32 * bits) & ((1 << bits) - 1);
                assert_eq!(palette[k as usize], w, "index {i}");
            }
        }
        Storage::Direct(d) => assert_eq!(d[..], *want),
        other => panic!("{other:?}"),
    }
}

macro_rules! replay {
    ($version:ident, $capture:expr) => {{
        use ghast_protocol::$version::configuration::clientbound::ClientboundConfigurationPacket as C;
        use ghast_world::$version::{BLOCK_BIOMES, World};

        /// A snapshot of every loaded column, each equal to what the world reads now.
        fn take(w: &World) -> Vec<(ColumnSnapshot, Dense)> {
            let at: Vec<ChunkPos> = w.columns().iter().map(|(p, _)| p).collect();
            at.iter().map(|&p| {
                let s = w.column_snapshot(p.x, p.z).unwrap();
                assert_eq!((s.pos(), s.min_y()), (p, w.min_y().unwrap()));
                assert_eq!(s.height(), w.height().unwrap());
                let d = Dense::of(&s);
                for (k, &raw) in d.blocks.iter().enumerate() {
                    let (x, y, z) = (k as i32 & 15, k as i32 >> 8, k as i32 >> 4 & 15);
                    let (x, y, z) = (p.x * 16 + x, s.min_y() + y, p.z * 16 + z);
                    assert_eq!(w.block_state(x, y, z).unwrap().id(), raw);
                    if BLOCK_BIOMES {
                        assert_eq!(w.biome_at(x, y, z), Some(d.biomes[k]));
                    }
                }
                for (at, be) in &d.block_entities {
                    assert_eq!(w.block_entity(at[0], at[1], at[2]), Some(be));
                }
                let kept = w.column(p.x, p.z).unwrap().block_entities().count();
                assert_eq!(kept, d.block_entities.len());
                (s, d)
            }).collect()
        }

        /// Before 26.4: the biome of a block is the snapshot's cell that the zoom picks.
        fn check_zoom(w: &World, taken: &[(ColumnSnapshot, Dense)]) -> usize {
            let mut n = 0;
            for (s, _) in taken {
                for k in 0..2000 {
                    let (x, z) = (s.pos().x * 16 + k % 16, s.pos().z * 16 + k * 7 % 16);
                    let y = s.min_y() + k * 13 % s.height();
                    let [qx, qy, qz] = climate::zoom_cell(w.biome_zoom_seed(), x, y, z);
                    if (qx >> 2, qz >> 2) != (s.pos().x, s.pos().z) {
                        continue;
                    }
                    let SnapshotBiomes::Cells(cells) = s.biomes() else {
                        panic!("cells");
                    };
                    let rows = s.height() >> 2;
                    let row = (qy - (s.min_y() >> 2)).clamp(0, rows - 1);
                    let cell = cells[(row << 4 | (qz & 3) << 2 | qx & 3) as usize];
                    assert_eq!(w.biome_at(x, y, z), Some(cell));
                    n += 1;
                }
            }
            n
        }

        let capture = records(include_bytes!($capture));
        let config = WorldConfig::default().with_block_entities(true);
        let store = SharedChunks::new();
        // 0: nobody takes a snapshot of it.
        let mut worlds = [World::new(config), World::new(config), World::new(config)];
        worlds[2].set_shared_chunks(Some(store.clone()));
        let play = capture.iter().filter(|(state, dir, _)| (*state, *dir) == (4, 0)).count();
        let (mut held, mut zoomed, mut n) = (Vec::new(), 0, 0);
        for (state, dir, raw) in &capture {
            if *dir != 0 {
                continue;
            }
            if *state == 3 && let Ok(C::RegistryData(p)) = C::decode_raw(raw) {
                for w in &mut worlds {
                    w.apply_registry_data(&p);
                }
            }
            if *state != 4 {
                continue;
            }
            let [a, b, c] = worlds.each_mut().map(|w| w.handle_raw(raw).unwrap());
            assert!(a == b && a == c);
            n += 1;
            if n % play.div_ceil(6) == 0 {
                for w in &worlds[1..] {
                    let taken = take(w);
                    if !BLOCK_BIOMES {
                        zoomed += check_zoom(w, &taken);
                    }
                    held.extend(taken);
                }
            }
        }
        // The captures have hardly any block entity: some at the lowest and the highest rows.
        let columns: Vec<_> = worlds[0].columns().iter().map(|(p, _)| p).collect();
        let (min_y, height) = (worlds[0].min_y().unwrap(), worlds[0].height().unwrap());
        for (k, p) in columns.iter().enumerate() {
            for y in [min_y, min_y + height - 16, min_y + height - 1] {
                let sent = ghast_protocol::$version::play::clientbound::TileEntityData {
                    location: BlockPos::new(p.x * 16 + (y & 7), y, p.z * 16 + 5),
                    action: k as i32 % 40,
                    nbt_data: Some(AnonNbt::from_bytes(Bytes::from_static(&[10, 0])).unwrap()),
                };
                for w in &mut worlds {
                    assert_eq!(w.apply_tile_entity_data(&sent), Applied::Changed);
                }
            }
        }
        for w in &mut worlds[1..] {
            let taken = take(w);
            assert!(taken.iter().all(|(_, d)| d.block_entities.len() >= 3));
            held.extend(taken);
        }
        assert!(held.len() > 30, "{}", held.len());
        assert!(BLOCK_BIOMES || zoomed > 1000, "{zoomed}");
        // A change in every section of every column, with the snapshots held.
        for p in &columns {
            for y in (min_y..min_y + height).step_by(16) {
                let (x, z) = (p.x * 16 + (y & 7), p.z * 16 + 5);
                let other = worlds[0].block_state(x ^ 3, y + 9, z).unwrap();
                for w in &mut worlds {
                    assert!(w.set_block_state(x, y, z, other));
                }
            }
        }
        for (p, plain) in worlds[0].columns().iter() {
            for w in &worlds[1..] {
                let c = w.column(p.x, p.z).unwrap();
                for (a, b) in plain.sections().iter().zip(c.sections()) {
                    a.for_each(|i, s| assert_eq!(b.get(i), s));
                }
                assert_eq!(plain.biomes(), c.biomes());
                assert!(plain.block_entities().eq(c.block_entities()));
            }
        }
        for (k, (s, d)) in held.iter().enumerate() {
            d.assert_is(s, &format!("snapshot {k} of {:?}", s.pos()));
        }
        // The world goes first; the last snapshot frees what it shared.
        drop(worlds);
        assert!(store.sections() > 0);
        let (s, d) = held.pop().unwrap();
        std::thread::spawn(move || d.assert_is(&s, "on another thread")).join().unwrap();
        drop(held);
        assert_eq!((store.sections(), store.columns()), (0, 0));
    }};
}

#[test]
fn v26_1() {
    replay!(v26_1, "fixtures/world_26_1_2.bin.zz");
}

#[test]
fn v26_2() {
    replay!(
        v26_2,
        "../../ghast-protocol/tests/fixtures/capture_26_2.bin.zz"
    );
}

#[test]
fn v26_3() {
    replay!(v26_3, "fixtures/world_26_3.bin.zz");
    replay!(v26_3, "fixtures/world_26_3_dims.bin.zz");
}

#[test]
fn v26_4() {
    replay!(v26_4, "fixtures/world_26_4.bin.zz");
}
