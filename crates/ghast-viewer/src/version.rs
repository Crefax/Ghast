//! What the feed needs to know of a session's version to send its world as it is (wire revision 2):
//! the names of its blocks and the packets that change what the page has of the world.

use bytes::Bytes;
use ghast_client::GameVersion;
use ghast_data::EntityInfo;
use ghast_entity::{Entity, EntityType};
use ghast_protocol::types::PositionLayout;
use ghast_protocol::{BlockPos, Reader};

use crate::moments::{self, Moment};

/// Block name and properties → state id.
type StateOf = fn(&str, &[(&str, &str)]) -> Option<u32>;

/// One session version (chosen once per session).
pub(crate) struct Version {
    /// The name of a state's block, without `minecraft:`.
    pub(crate) block: fn(u32) -> &'static str,
    /// The state of a block, its properties by name; those not named have their default.
    pub(crate) state: StateOf,
    /// Block entities have a named NBT root (before 1.20.2).
    pub(crate) named_nbt: bool,
    /// 1.8.9, 1.12.2: `id << 4 | meta`, dyes counted from black in NBT.
    pub(crate) legacy: bool,
    /// The version in ghast-inventory, whose readers know its items.
    pub(crate) items: ghast_inventory::Version,
    /// What an entity type is.
    pub(crate) entity: fn(EntityType) -> Option<&'static EntityInfo>,
    /// The first byte of an entity's metadata.
    pub(crate) flags: fn(&Entity) -> u8,
    /// Where the metadata of the living says what their hands do (`None`: in the flags).
    pub(crate) hands: Option<u8>,
    packets: Packets,
    /// What a packet (id, body) says happens for a moment.
    pub(crate) moment: fn(i32, &Bytes) -> Option<Moment>,
    /// Clientbound ids copied raw while a page watches: these and the ones of moments.
    pub(crate) raw: &'static [i32],
    /// And with those of particles.
    pub(crate) raw_fx: &'static [i32],
}

/// The ids of the packets [`Version::changes`] reads (`NONE`: the version has no such packet).
struct Packets {
    chunk: i32,
    /// 1.8: many columns in one packet.
    chunks: i32,
    /// 1.8: the text of a sign (later in its block entity).
    sign: i32,
    block_entity: i32,
    biomes: i32,
    block_event: i32,
    crack: i32,
}

const NONE: i32 = i32::MIN;

/// What a packet changes for the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// The server sent a column (again), or took it away.
    Column(i32, i32),
    /// The block entity there.
    Tile(BlockPos),
    /// Only the biomes of a column.
    Biomes(i32, i32),
    /// A block event with its two numbers.
    Event(BlockPos, u8, u8),
    /// A player broke a block up to this stage (not 0 to 9: stopped).
    Crack(i32, BlockPos, i8),
}

impl Version {
    /// Calls `found` with what a raw packet changes; `false`: it is not one of these packets. A
    /// packet that cannot be read changes nothing.
    pub(crate) fn changes(&self, id: i32, body: &Bytes, mut found: impl FnMut(Change)) -> bool {
        let p = &self.packets;
        let layout = if self.legacy {
            PositionLayout::Xyz
        } else {
            PositionLayout::Xzy
        };
        let mut r = Reader::new(body);
        let pos = |r: &mut Reader<'_>| BlockPos::read(r, layout).ok();
        // (`None`: cut short)
        let mut read = || -> Option<()> {
            if id == p.chunk {
                let (cx, cz) = crate::chunk_column(body)?;
                found(Change::Column(cx, cz));
            } else if id == p.chunks {
                // sky light, count, count × (x, z, mask), the data
                r.read_u8().ok()?;
                for _ in 0..r.read_varint().ok()? {
                    let (cx, cz) = crate::chunk_column(r.take(10).ok()?)?;
                    found(Change::Column(cx, cz));
                }
            } else if id == p.block_entity || id == p.sign {
                found(Change::Tile(pos(&mut r)?));
            } else if id == p.biomes {
                // count × (z, x, length, the data)
                for _ in 0..r.read_varint().ok()? {
                    let (cz, cx) = crate::chunk_column(r.take(8).ok()?)?;
                    found(Change::Biomes(cx, cz));
                    let n = usize::try_from(r.read_varint().ok()?).ok()?;
                    r.take(n).ok()?;
                }
            } else if id == p.block_event {
                let at = pos(&mut r)?;
                found(Change::Event(at, r.read_u8().ok()?, r.read_u8().ok()?));
            } else if id == p.crack {
                let miner = r.read_varint().ok()?;
                let at = pos(&mut r)?;
                found(Change::Crack(miner, at, r.read_u8().ok()? as i8));
            }
            Some(())
        };
        read();
        [
            p.chunk,
            p.chunks,
            p.sign,
            p.block_entity,
            p.biomes,
            p.block_event,
            p.crack,
        ]
        .contains(&id)
    }
}

/// The [`Version`] of a 1.8.9 or 1.12.2 session, from its modules in ghast-data and
/// ghast-protocol.
macro_rules! legacy {
    (
        $name:ident, $data:ident, $items:ident, $protocol:ident, $chunks:expr, $sign:expr,
        [$($raw:ident),*], $moment:expr
    ) => {
        static $name: Version = {
            use ghast_data::$data::{Block, BlockState};
            use ghast_protocol::$protocol::play::clientbound::id;
            Version {
                block: |st| BlockState::from_raw_vanilla(st as u16).block().name(),
                // (properties are the meta there: the first one the block has)
                state: |name, _| {
                    let block = Block::from_name(name)?;
                    let first = u16::from(block.id()) << 4;
                    (first..first + 16)
                        .find(|&st| BlockState::from_raw_vanilla(st).block() == block)
                        .map(u32::from)
                },
                named_nbt: true,
                legacy: true,
                items: ghast_inventory::Version::$items,
                entity: ghast_entity::$data::info,
                flags: ghast_entity::$data::flags,
                hands: match ghast_inventory::Version::$items {
                    ghast_inventory::Version::V1_8 => None,
                    _ => Some(ghast_entity::v1_12::meta::HAND_STATES),
                },
                packets: Packets {
                    chunk: id::MAP_CHUNK,
                    chunks: $chunks,
                    sign: $sign,
                    block_entity: id::TILE_ENTITY_DATA,
                    biomes: NONE,
                    block_event: id::BLOCK_ACTION,
                    crack: id::BLOCK_BREAK_ANIMATION,
                },
                moment: $moment,
                raw: &[$(id::$raw),*],
                raw_fx: &[$(id::$raw,)* id::WORLD_PARTICLES],
            }
        };
    };
}

/// The [`Version`] of a session with palette ids.
macro_rules! modern {
    (@ids $id:ident [$($entity:ident),*] [$($fx:ident),*]) => {
        &[
            $id::MAP_CHUNK,
            $id::TILE_ENTITY_DATA,
            $id::BLOCK_ACTION,
            $id::BLOCK_BREAK_ANIMATION,
            $id::ENTITY_STATUS,
            $id::ANIMATION,
            $id::COLLECT,
            $id::WORLD_EVENT,
            $id::EXPLOSION,
            $($id::$entity,)*
            $($id::$fx,)*
        ]
    };
    (
        $name:ident, $v:ident, $items:ident, $named_nbt:expr, $biomes:expr, [$($entity:ident),*],
        $moment:expr
    ) => {
        static $name: Version = {
            use ghast_data::$v::{Block, BlockState, Property};
            use ghast_protocol::$v::play::clientbound::id;
            #[allow(dead_code)]
            const NO_BIOMES: i32 = NONE;
            Version {
                block: |st| {
                    (u16::try_from(st).ok().and_then(BlockState::from_id))
                        .map_or("air", |s| s.block().name())
                },
                state: |name, props| {
                    let props: Vec<(Property, &str)> = (props.iter())
                        .filter_map(|&(k, v)| Some((Property::from_name(k)?, v)))
                        .collect();
                    let state = Block::from_name(name)?.state_with(&props)?;
                    Some(u32::from(state.id()))
                },
                named_nbt: $named_nbt,
                legacy: false,
                items: ghast_inventory::Version::$items,
                entity: ghast_entity::$v::info,
                flags: ghast_entity::$v::flags,
                hands: Some(match ghast_inventory::Version::$items {
                    ghast_inventory::Version::V1_16_5 => ghast_entity::v1_16_5::meta::HAND_STATES,
                    // `living_entity_flags`
                    _ => 8,
                }),
                packets: Packets {
                    chunk: id::MAP_CHUNK,
                    chunks: NONE,
                    sign: NONE,
                    block_entity: id::TILE_ENTITY_DATA,
                    biomes: $biomes,
                    block_event: id::BLOCK_ACTION,
                    crack: id::BLOCK_BREAK_ANIMATION,
                },
                moment: $moment,
                raw: modern!(@ids id [$($entity),*] []),
                raw_fx: modern!(@ids id [$($entity),*] [WORLD_PARTICLES]),
            }
        };
    };
}

legacy!(
    V1_8,
    v1_8,
    V1_8,
    v1_8,
    id::MAP_CHUNK_BULK,
    id::UPDATE_SIGN,
    [
        MAP_CHUNK,
        MAP_CHUNK_BULK,
        UPDATE_SIGN,
        TILE_ENTITY_DATA,
        BLOCK_BREAK_ANIMATION,
        ANIMATION,
        ENTITY_STATUS,
        BLOCK_ACTION,
        COLLECT,
        WORLD_EVENT,
        EXPLOSION,
        SPAWN_ENTITY_WEATHER,
        UPDATE_TIME,
        GAME_STATE_CHANGE,
        BED,
        EXPERIENCE
    ],
    |p, body| match p {
        id::ANIMATION => moments::animation(body),
        id::ENTITY_STATUS => moments::status(body, &[2]),
        id::BED => moments::bed(body),
        id::COLLECT => moments::collect(body),
        id::WORLD_EVENT => moments::world_event(body, true),
        id::EXPLOSION => moments::old_explosion(body),
        id::SPAWN_ENTITY_WEATHER => moments::weather_entity(body, true),
        id::WORLD_PARTICLES => moments::old_particles(body),
        _ => None,
    }
);
legacy!(
    V1_12,
    v1_12,
    V1_12,
    v1_12_2,
    NONE,
    NONE,
    [
        MAP_CHUNK,
        TILE_ENTITY_DATA,
        BLOCK_ACTION,
        BLOCK_BREAK_ANIMATION,
        ANIMATION,
        ENTITY_STATUS,
        BED,
        COLLECT,
        WORLD_EVENT,
        EXPLOSION,
        SPAWN_ENTITY_WEATHER
    ],
    |p, body| match p {
        id::ANIMATION => moments::animation(body),
        id::ENTITY_STATUS => moments::status(body, crate::v1_12::HURTS),
        id::BED => moments::bed(body),
        id::COLLECT => moments::collect(body),
        id::WORLD_EVENT => moments::world_event(body, true),
        id::EXPLOSION => moments::old_explosion(body),
        id::SPAWN_ENTITY_WEATHER => moments::weather_entity(body, false),
        id::WORLD_PARTICLES => moments::old_particles(body),
        _ => None,
    }
);
modern!(V1_16, v1_16_5, V1_16_5, true, NONE, [], |p, body| match p {
    id::ANIMATION => moments::animation(body),
    id::ENTITY_STATUS => moments::status(body, crate::v1_16_5::HURTS),
    id::COLLECT => moments::collect(body),
    id::WORLD_EVENT => moments::world_event(body, false),
    id::EXPLOSION => moments::old_explosion(body),
    id::WORLD_PARTICLES => moments::particles_1_16(body),
    _ => None,
});
/// The moments of a 26.x version; `$swing`: the packet that has the blows from 26.3 on.
#[allow(unused_macros)] // (a build without 26.x)
macro_rules! moments_26 {
    ($v:ident $(, $swing:ident)?) => {
        |p, body| match p {
            ghast_protocol::$v::play::clientbound::id::ANIMATION => moments::animation(body),
            ghast_protocol::$v::play::clientbound::id::DAMAGE_EVENT => moments::hurt(body),
            $(ghast_protocol::$v::play::clientbound::id::$swing => moments::swing(body),)?
            ghast_protocol::$v::play::clientbound::id::ENTITY_STATUS => {
                moments::status(body, &[])
            }
            ghast_protocol::$v::play::clientbound::id::COLLECT => moments::collect(body),
            ghast_protocol::$v::play::clientbound::id::WORLD_EVENT => {
                moments::world_event(body, false)
            }
            ghast_protocol::$v::play::clientbound::id::EXPLOSION => moments::$v::explosion(body),
            ghast_protocol::$v::play::clientbound::id::WORLD_PARTICLES => {
                moments::$v::particles(body)
            }
            _ => None,
        }
    };
}
#[cfg(feature = "v26_1")]
modern!(
    V26_1,
    v26_1,
    V26_1,
    false,
    id::CHUNK_BIOMES,
    [CHUNK_BIOMES, DAMAGE_EVENT, HURT_ANIMATION],
    moments_26!(v26_1)
);
#[cfg(feature = "v26_2")]
modern!(
    V26_2,
    v26_2,
    V26_2,
    false,
    id::CHUNK_BIOMES,
    [CHUNK_BIOMES, DAMAGE_EVENT, HURT_ANIMATION],
    moments_26!(v26_2)
);
#[cfg(feature = "v26_3")]
modern!(
    V26_3,
    v26_3,
    V26_3,
    false,
    id::CHUNK_BIOMES,
    [CHUNK_BIOMES, DAMAGE_EVENT, HURT_ANIMATION, SWING_ANIMATION],
    moments_26!(v26_3, SWING_ANIMATION)
);
#[cfg(feature = "v26_4")]
modern!(
    V26_4,
    v26_4,
    V26_4,
    false,
    id::CHUNK_BIOMES,
    [CHUNK_BIOMES, DAMAGE_EVENT, HURT_ANIMATION, SWING_ANIMATION],
    moments_26!(v26_4, SWING_ANIMATION)
);

/// The version of a session (`None`: a 26.x version whose feature is off).
pub(crate) fn of(v: GameVersion) -> Option<&'static Version> {
    match v {
        GameVersion::V1_8_9 => Some(&V1_8),
        GameVersion::V1_12_1 | GameVersion::V1_12_2 => Some(&V1_12),
        GameVersion::V1_16_2 | GameVersion::V1_16_3 | GameVersion::V1_16_5 => Some(&V1_16),
        #[cfg(feature = "v26_1")]
        GameVersion::V26_1 => Some(&V26_1),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => Some(&V26_2),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => Some(&V26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 | GameVersion::V26_4_1 => Some(&V26_4),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(GameVersion, &'static Version)> {
        [
            GameVersion::V1_8_9,
            GameVersion::V1_12_2,
            GameVersion::V1_16_5,
            GameVersion::V26_1,
            GameVersion::V26_2,
            GameVersion::V26_3,
            GameVersion::V26_4,
            GameVersion::V26_4_1,
        ]
        .into_iter()
        .filter_map(|v| Some((v, of(v)?)))
        .collect()
    }

    fn read(v: &Version, id: i32, body: &[u8]) -> Vec<Change> {
        let mut out = Vec::new();
        assert!(v.changes(id, &Bytes::copy_from_slice(body), |c| out.push(c)));
        out
    }

    #[test]
    fn packets_say_what_they_change() {
        let at = BlockPos::new(-3, 70, 20);
        for (game, v) in all() {
            let p = &v.packets;
            let layout = if v.legacy {
                PositionLayout::Xyz
            } else {
                PositionLayout::Xzy
            };
            let pos = at.pack(layout).unwrap().to_be_bytes();
            // a packet nobody asked the client for never comes
            for id in [p.chunk, p.block_entity, p.block_event, p.crack] {
                assert!(v.raw.contains(&id), "{game:?} {id}");
            }
            for id in [p.chunks, p.sign, p.biomes] {
                assert!(id == NONE || v.raw.contains(&id), "{game:?} {id}");
            }
            let chunk = [0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff, 1, 2, 3];
            assert_eq!(read(v, p.chunk, &chunk), [Change::Column(1, -1)]);
            assert_eq!(read(v, p.chunk, &chunk[..7]), [], "cut short");
            let tile = [&pos[..], &[9, 0]].concat();
            assert_eq!(read(v, p.block_entity, &tile), [Change::Tile(at)]);
            let event = [&pos[..], &[1, 2, 54]].concat();
            assert_eq!(read(v, p.block_event, &event), [Change::Event(at, 1, 2)]);
            let crack = [&[0x85, 1][..], &pos, &[0xff]].concat();
            assert_eq!(read(v, p.crack, &crack), [Change::Crack(133, at, -1)]);
            assert!(!v.changes(-7, &Bytes::new(), |_| panic!()));
            assert!(v.raw.iter().all(|&id| id != NONE));
        }
    }

    #[test]
    fn chunks_in_bulk_and_biomes_alone() {
        let v = of(GameVersion::V1_8_9).unwrap();
        let mut bulk = vec![1, 2];
        for (x, z) in [(5i32, -6i32), (7, 8)] {
            bulk.extend(x.to_be_bytes());
            bulk.extend(z.to_be_bytes());
            bulk.extend([0, 0]);
        }
        let found = read(v, v.packets.chunks, &bulk);
        assert_eq!(found, [Change::Column(5, -6), Change::Column(7, 8)]);
        for (game, v) in all() {
            if v.packets.biomes == NONE {
                continue;
            }
            let mut b = vec![2];
            for (x, z) in [(5i32, -6i32), (7, 8)] {
                b.extend(z.to_be_bytes());
                b.extend(x.to_be_bytes());
                b.extend([3, 0, 0, 0]);
            }
            let found = read(v, v.packets.biomes, &b);
            let want = [Change::Biomes(5, -6), Change::Biomes(7, 8)];
            assert_eq!(found, want, "{game:?}");
        }
    }

    #[test]
    fn blocks_have_their_names() {
        for (game, v) in all() {
            let stone = (v.state)("stone", &[]).unwrap();
            assert_eq!((v.block)(stone), "stone", "{game:?}");
            assert_eq!((v.block)(0), "air", "{game:?}");
            if !v.legacy {
                let log = (v.state)("oak_log", &[("axis", "x")]).unwrap();
                assert_ne!(Some(log), (v.state)("oak_log", &[("axis", "y")]));
                assert_eq!((v.block)(log), "oak_log");
            }
        }
    }
}
