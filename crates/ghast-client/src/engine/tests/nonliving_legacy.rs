//! The client-side physics of the non-living entities (`Interests::ENTITY_PHYSICS`) on the
//! legacy versions against the real client: `tests/golden/<version>/nonliving_tracking.jsonl.gz`
//! (oracle `NonLivingTrackDump` of that version). Projectiles, items, orbs, primed TNT and
//! falling blocks are spawned (each followed by the server's velocity packet), moved, looked,
//! teleported, given motion and entity data and destroyed by random packets over a floor with
//! walls, water and slippery patches; every tick the tracker's position, motion, rotation and
//! ground flag of every entity (after the tick's packets, before its entity tick) must equal
//! the real client's, bit for bit, and the set of entities too (the client discards TNT whose
//! fuse ran out, a falling block of air).

use super::tests::opts;
use super::*;
use ghast_protocol::RawPacket;
use serde_json::Value;
use std::io::BufRead;

pub(super) fn hex64(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v.as_str().unwrap(), 16).unwrap())
}

pub(super) fn hex32(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v.as_str().unwrap(), 16).unwrap())
}

pub(super) fn unhex(s: &str) -> bytes::Bytes {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
        .collect::<Vec<u8>>()
        .into()
}

/// A version's sim, world and packet ids.
pub(super) trait Fixture {
    type S: Sim;
    const GAME: GameVersion;
    const GOLDEN: &'static str;
    fn sim() -> Self::S;
    fn chunk(x: i32, z: i32) -> RawPacket;
    /// Sets one block of a golden `fills` entry.
    fn set_block(s: &mut Self::S, x: i32, y: i32, z: i32, fill: &Value);
    fn packet_id(name: &str) -> i32;
    /// Kinds the golden must hold at least.
    const KINDS: usize;
    /// The spawn packet of a motionless snowball with entity id 50 at (4.5, 66, 4.5).
    fn snowball() -> RawPacket;
    /// The living spawn packet of a motionless pig with entity id 50 at (10.5, 70, 10.5).
    fn pig() -> RawPacket;
    /// The legacy join packet with our entity id `me` (the tracker learns it); `None`: the sim
    /// is told directly.
    fn login(me: i32) -> Option<RawPacket> {
        let _ = me;
        None
    }
    /// The block state id of the client world at a position (golden `cells`; only versions
    /// whose dump has them).
    fn block_id(s: &Self::S, x: i32, y: i32, z: i32) -> u64 {
        let _ = (s, x, y, z);
        unimplemented!("no `cells` in this version's dump")
    }
    /// A golden `fills` entry of sand (for [`Fixture::set_block`]).
    fn sand_fill() -> Value;
    /// The spawn packet of a falling sand with entity id 51 at (3.5, 64, 3.5), moving up by
    /// 1.2 blocks per tick.
    fn falling_sand_up() -> RawPacket;
}

/// The cells of a golden's `cells` lines, by version and case name (oracle
/// `NonLivingTrackDump`): 1.8.9 / 1.12.2 add a red sand cell (same block as sand, other meta).
fn listed_cells(golden: &str, name: &str) -> &'static [[i32; 3]] {
    const OWN_BLOCK: [[i32; 3]; 8] = [
        [3, 64, 3],
        [3, 65, 3],
        [3, 66, 3],
        [-3, 63, -3],
        [0, 70, 5],
        [5, 64, -2],
        [-5, 64, 4],
        [-4, 64, -5],
    ];
    match (golden, name) {
        ("1.16.5", "nonliving_falling_own_block") => &OWN_BLOCK[..7],
        (_, "nonliving_falling_own_block") => &OWN_BLOCK,
        _ => &[],
    }
}

/// A 1.8 / 1.12 object spawn of a motionless snowball (object type 61) with entity id 50 at
/// (4.5, 66, 4.5): `uuid` for 1.12 (absent on 1.8), positions as `f64` (1.12) or fixed-point
/// `i32` (1.8), object data 0 (no motion follows).
fn legacy_snowball(id: i32, uuid: bool, fixed: bool) -> RawPacket {
    let mut b = Body::default().varint(50);
    if uuid {
        b = b.bytes(&[9; 16]);
    }
    b = b.bytes(&[61]);
    for v in [4.5f64, 66.0, 4.5] {
        b = if fixed {
            b.bytes(&((v * 32.0) as i32).to_be_bytes())
        } else {
            b.bytes(&v.to_be_bytes())
        };
    }
    b = b.bytes(&[0, 0]).bytes(&0i32.to_be_bytes());
    if uuid {
        b = b.bytes(&[0; 6]);
    }
    b.raw(id)
}

pub(super) struct V18;

impl Fixture for V18 {
    type S = crate::sim::Sim18;
    const GAME: GameVersion = GameVersion::V1_8_9;
    const GOLDEN: &'static str = "1.8.9";
    const KINDS: usize = 12;
    fn sim() -> Self::S {
        crate::sim::Sim18::new()
    }
    fn chunk(x: i32, z: i32) -> RawPacket {
        crate::sim::test_chunks::v1_8(x, z)
    }
    fn set_block(s: &mut Self::S, x: i32, y: i32, z: i32, fill: &Value) {
        let id = fill[6].as_u64().unwrap() as u16;
        let meta = fill[7].as_u64().unwrap() as u16;
        s.test_set_block(
            x,
            y,
            z,
            ghast_data::v1_8::BlockState::from_raw_vanilla(id << 4 | (meta & 15)),
        );
    }
    fn block_id(s: &Self::S, x: i32, y: i32, z: i32) -> u64 {
        u64::from(s.test_block_id(x, y, z))
    }
    fn sand_fill() -> Value {
        serde_json::json!([0, 0, 0, 0, 0, 0, 12, 0])
    }
    fn falling_sand_up() -> RawPacket {
        // id, object type 70, fixed-point x y z, pitch yaw, data (block id 12 | meta << 12),
        // then the motion (data is not 0).
        let mut b = Body::default().varint(51).bytes(&[70]);
        for v in [3.5f64, 64.0, 3.5] {
            b = b.bytes(&((v * 32.0) as i32).to_be_bytes());
        }
        b.bytes(&[0, 0])
            .bytes(&12i32.to_be_bytes())
            .bytes(&[0, 0])
            .bytes(&9600i16.to_be_bytes())
            .bytes(&[0, 0])
            .raw(ghast_protocol::v1_8::play::clientbound::id::SPAWN_ENTITY)
    }
    fn packet_id(name: &str) -> i32 {
        use ghast_protocol::v1_8::play::clientbound::id;
        legacy_id(
            name,
            [
                id::SPAWN_ENTITY,
                id::SPAWN_ENTITY_EXPERIENCE_ORB,
                id::ENTITY_VELOCITY,
                id::REL_ENTITY_MOVE,
                id::ENTITY_LOOK,
                id::ENTITY_MOVE_LOOK,
                id::ENTITY,
                id::ENTITY_TELEPORT,
                id::ENTITY_METADATA,
                id::ENTITY_DESTROY,
                id::PLAYER_INFO,
                id::NAMED_ENTITY_SPAWN,
                id::COLLECT,
            ],
        )
    }
    fn snowball() -> RawPacket {
        legacy_snowball(
            ghast_protocol::v1_8::play::clientbound::id::SPAWN_ENTITY,
            false,
            true,
        )
    }
    fn pig() -> RawPacket {
        // id, type 90, fixed-point x y z, yaw pitch head, zero motion, metadata end 0x7f
        let mut b = Body::default().varint(50).bytes(&[90]);
        for v in [10.5f64, 70.0, 10.5] {
            b = b.bytes(&((v * 32.0) as i32).to_be_bytes());
        }
        b.bytes(&[0; 3 + 6])
            .bytes(&[0x7f])
            .raw(ghast_protocol::v1_8::play::clientbound::id::SPAWN_ENTITY_LIVING)
    }
    fn login(me: i32) -> Option<RawPacket> {
        // entity id, game mode, dimension, difficulty, max players, level type, reduced debug
        let mut b = me.to_be_bytes().to_vec();
        b.extend_from_slice(&[0, 0, 1, 20, 4]);
        b.extend_from_slice(b"flat");
        b.push(0);
        Some(RawPacket {
            id: ghast_protocol::v1_8::play::clientbound::id::LOGIN,
            body: bytes::Bytes::from(b),
        })
    }
}

pub(super) struct V112;

impl Fixture for V112 {
    type S = crate::sim::Sim12;
    const GAME: GameVersion = GameVersion::V1_12_2;
    const GOLDEN: &'static str = "1.12.2";
    const KINDS: usize = 13;
    fn sim() -> Self::S {
        crate::sim::Sim12::new()
    }
    fn chunk(x: i32, z: i32) -> RawPacket {
        crate::sim::test_chunks::v1_12_2(x, z)
    }
    fn set_block(s: &mut Self::S, x: i32, y: i32, z: i32, fill: &Value) {
        let id = fill[6].as_u64().unwrap() as u16;
        let meta = fill[7].as_u64().unwrap() as u16;
        s.test_set_block(
            x,
            y,
            z,
            ghast_data::v1_12::BlockState::from_raw_vanilla(id << 4 | (meta & 15)),
        );
    }
    fn block_id(s: &Self::S, x: i32, y: i32, z: i32) -> u64 {
        u64::from(s.test_block_id(x, y, z))
    }
    fn sand_fill() -> Value {
        serde_json::json!([0, 0, 0, 0, 0, 0, 12, 0])
    }
    fn falling_sand_up() -> RawPacket {
        // id, uuid, object type 70, x y z, pitch yaw, data (block id 12 | meta << 12), motion.
        let mut b = Body::default().varint(51).bytes(&[5; 16]).bytes(&[70]);
        for v in [3.5f64, 64.0, 3.5] {
            b = b.bytes(&v.to_be_bytes());
        }
        b.bytes(&[0, 0])
            .bytes(&12i32.to_be_bytes())
            .bytes(&[0, 0])
            .bytes(&9600i16.to_be_bytes())
            .bytes(&[0, 0])
            .raw(ghast_protocol::v1_12_2::play::clientbound::id::SPAWN_ENTITY)
    }
    fn packet_id(name: &str) -> i32 {
        use ghast_protocol::v1_12_2::play::clientbound::id;
        legacy_id(
            name,
            [
                id::SPAWN_ENTITY,
                id::SPAWN_ENTITY_EXPERIENCE_ORB,
                id::ENTITY_VELOCITY,
                id::REL_ENTITY_MOVE,
                id::ENTITY_LOOK,
                id::ENTITY_MOVE_LOOK,
                id::ENTITY,
                id::ENTITY_TELEPORT,
                id::ENTITY_METADATA,
                id::ENTITY_DESTROY,
                id::PLAYER_INFO,
                id::NAMED_ENTITY_SPAWN,
                id::COLLECT,
            ],
        )
    }
    fn snowball() -> RawPacket {
        legacy_snowball(
            ghast_protocol::v1_12_2::play::clientbound::id::SPAWN_ENTITY,
            true,
            false,
        )
    }
    fn pig() -> RawPacket {
        // id, uuid, type 90, x y z, yaw pitch head, zero motion, metadata end 0xff
        let mut b = Body::default().varint(50).bytes(&[7; 16]).varint(90);
        for v in [10.5f64, 70.0, 10.5] {
            b = b.bytes(&v.to_be_bytes());
        }
        b.bytes(&[0; 3 + 6])
            .bytes(&[0xff])
            .raw(ghast_protocol::v1_12_2::play::clientbound::id::SPAWN_ENTITY_LIVING)
    }
    fn login(me: i32) -> Option<RawPacket> {
        // entity id, game mode, dimension (int), difficulty, max players, level type, reduced
        // debug
        let mut b = me.to_be_bytes().to_vec();
        b.push(0);
        b.extend_from_slice(&0i32.to_be_bytes());
        b.extend_from_slice(&[1, 20, 4]);
        b.extend_from_slice(b"flat");
        b.push(0);
        Some(RawPacket {
            id: ghast_protocol::v1_12_2::play::clientbound::id::LOGIN,
            body: bytes::Bytes::from(b),
        })
    }
}

/// A packet body under construction (big-endian wire types).
#[derive(Default)]
struct Body(Vec<u8>);

impl Body {
    fn varint(mut self, v: i32) -> Self {
        let mut u = v as u32;
        loop {
            let b = (u & 0x7f) as u8;
            u >>= 7;
            if u == 0 {
                self.0.push(b);
                return self;
            }
            self.0.push(b | 0x80);
        }
    }
    fn bytes(mut self, b: &[u8]) -> Self {
        self.0.extend_from_slice(b);
        self
    }
    fn raw(self, id: i32) -> RawPacket {
        RawPacket {
            id,
            body: self.0.into(),
        }
    }
}

/// Without `Interests::ENTITY_PHYSICS` nothing is simulated: a snowball keeps the position of
/// its spawn packet; with it, the same packets make it fall.
fn only_with_the_interest<F: Fixture>() {
    let run = |physics: bool| {
        let mut e = Engine::new(opts(F::GAME), F::sim());
        e.sim.set_entities(crate::client::entity_config(
            crate::Interests::ENTITY_TRACKING,
            F::GAME.caps(),
        ));
        e.sim.set_entity_physics(physics);
        e.sim.world_packet(&F::chunk(0, 0)).unwrap();
        e.sim.world_packet(&F::snowball()).unwrap();
        let mut pose = e.core.pose;
        for _ in 0..5 {
            e.sim.tick_entities(&mut pose);
        }
        e.sim.entities().unwrap().get(50).unwrap().position()
    };
    assert_eq!(run(false), [4.5, 66.0, 4.5]);
    let p = run(true);
    assert!(p[1] < 66.0 && p[0] == 4.5 && p[2] == 4.5, "{p:?}");
}

/// A simulated entity whose id comes back as another kind before the next client tick (a
/// living spawn: a proxy's server switch, a reused id) leaves no simulation state behind: the
/// pig stays where its spawn put it instead of flying on as the snowball.
fn reused_id_drops_the_old_state<F: Fixture>() {
    let mut e = Engine::new(opts(F::GAME), F::sim());
    e.sim.set_entities(crate::client::entity_config(
        crate::Interests::ENTITY_TRACKING | crate::Interests::ENTITY_PHYSICS,
        F::GAME.caps(),
    ));
    e.sim.set_entity_physics(true);
    e.sim.world_packet(&F::chunk(0, 0)).unwrap();
    e.sim.world_packet(&F::snowball()).unwrap();
    let mut pose = e.core.pose;
    for _ in 0..3 {
        e.sim.tick_entities(&mut pose);
    }
    assert!(e.sim.entities().unwrap().get(50).unwrap().position()[1] < 66.0);
    e.sim.world_packet(&F::pig()).unwrap();
    for _ in 0..3 {
        e.sim.tick_entities(&mut pose);
    }
    let pig = e.sim.entities().unwrap().get(50).unwrap();
    assert!(
        !pig.is_player() && pig.velocity() == [0.0; 3],
        "{:?}",
        pig.velocity()
    );
    assert_eq!(pig.position(), [10.5, 70.0, 10.5]);
}

/// `FallingBlockEntity.tick`: the first client tick on its own block clears that cell in the
/// client world, and from then on the entity reads the world as it is. A block the server puts
/// back into the cell is solid for it: the sand thrown upwards lands on it (y 65), it does not
/// fall through the cell onto the floor (y 64).
fn restored_own_block_is_solid<F: Fixture>() {
    let mut e = Engine::new(opts(F::GAME), F::sim());
    e.sim.set_entities(crate::client::entity_config(
        crate::Interests::ENTITY_TRACKING | crate::Interests::ENTITY_PHYSICS,
        F::GAME.caps(),
    ));
    e.sim.set_entity_physics(true);
    e.sim.world_packet(&F::chunk(0, 0)).unwrap();
    let sand = F::sand_fill();
    F::set_block(&mut e.sim, 3, 64, 3, &sand);
    let sand_id = F::block_id(&e.sim, 3, 64, 3);
    e.sim.world_packet(&F::falling_sand_up()).unwrap();
    // The server's velocity packet after the spawn, as in the oracle's cases.
    let vel = Body::default()
        .varint(51)
        .bytes(&[0, 0])
        .bytes(&9600i16.to_be_bytes())
        .bytes(&[0, 0])
        .raw(F::packet_id("entity_velocity"));
    e.sim.world_packet(&vel).unwrap();
    let mut pose = e.core.pose;
    e.sim.tick_entities(&mut pose);
    assert_eq!(
        F::block_id(&e.sim, 3, 64, 3),
        0,
        "the first tick clears the cell"
    );
    // The server's block update puts the sand back.
    F::set_block(&mut e.sim, 3, 64, 3, &sand);
    assert_eq!(F::block_id(&e.sim, 3, 64, 3), sand_id);
    let mut lowest = f64::MAX;
    for _ in 0..80 {
        e.sim.tick_entities(&mut pose);
        lowest = lowest.min(e.sim.entities().unwrap().get(51).unwrap().position()[1]);
    }
    assert_eq!(lowest, 65.0);
}

#[test]
fn restored_own_block_is_solid_1_16_5() {
    restored_own_block_is_solid::<V116>();
}

#[test]
fn restored_own_block_is_solid_1_12_2() {
    restored_own_block_is_solid::<V112>();
}

#[test]
fn restored_own_block_is_solid_1_8_9() {
    restored_own_block_is_solid::<V18>();
}

#[test]
fn reused_id_drops_the_old_state_1_16_5() {
    reused_id_drops_the_old_state::<V116>();
}

#[test]
fn reused_id_drops_the_old_state_1_12_2() {
    reused_id_drops_the_old_state::<V112>();
}

#[test]
fn reused_id_drops_the_old_state_1_8_9() {
    reused_id_drops_the_old_state::<V18>();
}

pub(super) struct V116;

impl Fixture for V116 {
    type S = crate::sim::Sim16;
    const GAME: GameVersion = GameVersion::V1_16_5;
    const GOLDEN: &'static str = "1.16.5";
    const KINDS: usize = 15;
    fn snowball() -> RawPacket {
        let ty = ghast_data::v1_16_5::entities()
            .iter()
            .find(|e| e.name == "snowball")
            .unwrap()
            .id;
        let mut b = Body::default()
            .varint(50)
            .bytes(&[9; 16])
            .varint(i32::from(ty));
        for v in [4.5f64, 66.0, 4.5] {
            b = b.bytes(&v.to_be_bytes());
        }
        b.bytes(&[0; 2 + 4 + 6])
            .raw(ghast_protocol::v1_16_5::play::clientbound::id::SPAWN_ENTITY)
    }
    fn pig() -> RawPacket {
        let ty = ghast_data::v1_16_5::entities()
            .iter()
            .find(|e| e.name == "pig")
            .unwrap()
            .id;
        // id, uuid, type, x y z, yaw pitch head, zero motion
        let mut b = Body::default()
            .varint(50)
            .bytes(&[7; 16])
            .varint(i32::from(ty));
        for v in [10.5f64, 70.0, 10.5] {
            b = b.bytes(&v.to_be_bytes());
        }
        b.bytes(&[0; 3 + 6])
            .raw(ghast_protocol::v1_16_5::play::clientbound::id::SPAWN_ENTITY_LIVING)
    }
    fn sim() -> Self::S {
        crate::sim::Sim16::new()
    }
    fn chunk(x: i32, z: i32) -> RawPacket {
        crate::sim::test_chunks::v1_16_5(x, z)
    }
    fn set_block(s: &mut Self::S, x: i32, y: i32, z: i32, fill: &Value) {
        let st =
            ghast_data::v1_16_5::BlockState::from_id(fill[6].as_u64().unwrap() as u16).unwrap();
        s.test_set_block(x, y, z, st);
    }
    fn block_id(s: &Self::S, x: i32, y: i32, z: i32) -> u64 {
        u64::from(s.test_block_id(x, y, z))
    }
    fn sand_fill() -> Value {
        let sand = ghast_data::v1_16_5::Block::SAND.default_state().id();
        serde_json::json!([0, 0, 0, 0, 0, 0, sand])
    }
    fn falling_sand_up() -> RawPacket {
        let ty = ghast_data::v1_16_5::entities()
            .iter()
            .find(|e| e.name == "falling_block")
            .unwrap()
            .id;
        let sand = ghast_data::v1_16_5::Block::SAND.default_state().id();
        // id, uuid, type, x y z, pitch yaw, data (the block state), motion.
        let mut b = Body::default()
            .varint(51)
            .bytes(&[5; 16])
            .varint(i32::from(ty));
        for v in [3.5f64, 64.0, 3.5] {
            b = b.bytes(&v.to_be_bytes());
        }
        b.bytes(&[0, 0])
            .bytes(&i32::from(sand).to_be_bytes())
            .bytes(&[0, 0])
            .bytes(&9600i16.to_be_bytes())
            .bytes(&[0, 0])
            .raw(ghast_protocol::v1_16_5::play::clientbound::id::SPAWN_ENTITY)
    }
    fn packet_id(name: &str) -> i32 {
        use ghast_protocol::v1_16_5::play::clientbound::id;
        legacy_id(
            name,
            [
                id::SPAWN_ENTITY,
                id::SPAWN_ENTITY_EXPERIENCE_ORB,
                id::ENTITY_VELOCITY,
                id::REL_ENTITY_MOVE,
                id::ENTITY_LOOK,
                id::ENTITY_MOVE_LOOK,
                id::ENTITY,
                id::ENTITY_TELEPORT,
                id::ENTITY_METADATA,
                id::ENTITY_DESTROY,
                id::PLAYER_INFO,
                id::NAMED_ENTITY_SPAWN,
                id::COLLECT,
            ],
        )
    }
}

fn legacy_id(name: &str, ids: [i32; 13]) -> i32 {
    let i = match name {
        "spawn_entity" => 0,
        "spawn_entity_experience_orb" => 1,
        "entity_velocity" => 2,
        "rel_entity_move" => 3,
        "entity_look" => 4,
        "entity_move_look" => 5,
        "entity" => 6,
        "entity_teleport" => 7,
        "entity_metadata" => 8,
        "entity_destroy" => 9,
        "player_info" => 10,
        "named_entity_spawn" => 11,
        "collect" => 12,
        n => panic!("unknown packet {n}"),
    };
    ids[i]
}

/// Compares the tracker with one tick line; returns the number of entities compared.
fn compare<S: Sim>(e: &Engine<S>, rec: &Value, at: &str) -> usize {
    let t = e.sim.entities().unwrap();
    // The other players (orb cases): where the client draws them is what the orbs read.
    for w in rec["players"].as_array().into_iter().flatten() {
        let id = w["id"].as_i64().unwrap() as i32;
        let p = t
            .get(id)
            .unwrap_or_else(|| panic!("{at}: player {id} missing"));
        let pos: Vec<u64> = (0..3).map(|k| hex64(&w["pos"][k]).to_bits()).collect();
        let got: Vec<u64> = p.drawn_position().iter().map(|v| v.to_bits()).collect();
        assert_eq!(got, pos, "{at}: player {id} pos {:?}", p.drawn_position());
    }
    let want = rec["entities"].as_array().unwrap();
    let mut got: Vec<i32> = t
        .iter()
        .filter(|e| !e.is_player())
        .map(ghast_entity::Entity::id)
        .collect();
    got.sort_unstable();
    let ids: Vec<i32> = want
        .iter()
        .map(|w| w["id"].as_i64().unwrap() as i32)
        .collect();
    assert_eq!(got, ids, "{at}: entity ids");
    for w in want {
        let id = w["id"].as_i64().unwrap() as i32;
        let x = t.get(id).unwrap();
        let ty = w["type"].as_str().unwrap();
        let pos: Vec<f64> = (0..3).map(|k| hex64(&w["pos"][k])).collect();
        let vel: Vec<f64> = (0..3).map(|k| hex64(&w["vel"][k])).collect();
        let bits = |a: &[f64]| a.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(
            bits(&x.position()),
            bits(&pos),
            "{at}: {ty} {id} pos {:?} want {pos:?}",
            x.position()
        );
        assert_eq!(
            bits(&x.velocity()),
            bits(&vel),
            "{at}: {ty} {id} vel {:?} want {vel:?}",
            x.velocity()
        );
        let rot = [hex32(&w["rot"][0]), hex32(&w["rot"][1])];
        assert_eq!(
            [x.yaw().to_bits(), x.pitch().to_bits()],
            [rot[0].to_bits(), rot[1].to_bits()],
            "{at}: {ty} {id} rot {:?} want {rot:?}",
            [x.yaw(), x.pitch()]
        );
        assert_eq!(
            x.on_ground(),
            w["ground"].as_bool().unwrap(),
            "{at}: {ty} {id} ground"
        );
        // Pickup cases: an item's stack size.
        if let Some(n) = w["count"].as_i64() {
            let got = x.item().map_or(0, |i| i64::from(i.count));
            assert_eq!(got, n, "{at}: item {id} count");
        }
    }
    want.len()
}

/// Replays the version's golden (or `GHAST_NONLIVING_<version>` = a larger run of the same
/// dump, `oracle/run.sh nonliving-tracking --seed N --cases N --out FILE`).
fn replay<F: Fixture>() {
    let var = format!("GHAST_NONLIVING_{}", F::GOLDEN.replace('.', "_"));
    let path = std::env::var(&var).unwrap_or_else(|_| {
        format!(
            "{}/../../tests/golden/{}/nonliving_tracking.jsonl.gz",
            env!("CARGO_MANIFEST_DIR"),
            F::GOLDEN
        )
    });
    let t = replay_file::<F>(&path);
    eprintln!(
        "{} non-living physics: {} cases ({} with orbs around players, {} with {} pickups), {} ticks, {} entity states and {} client-world cells identical, kinds {:?}",
        F::GOLDEN,
        t.cases,
        t.orb_cases,
        t.pickup_cases,
        t.pickups,
        t.ticks,
        t.compared,
        t.cells,
        t.kinds
    );
    // nonliving_falling_own_block
    assert!(t.cells >= 300, "{}", t.cells);
    assert!(
        t.cases >= 10 && t.orb_cases >= 3 && t.ticks >= 400 && t.compared >= 2000,
        "{} {} {} {}",
        t.cases,
        t.orb_cases,
        t.ticks,
        t.compared
    );
    assert!(
        t.pickup_cases >= 3 && t.pickups >= 30,
        "{} {}",
        t.pickup_cases,
        t.pickups
    );
    assert!(t.kinds.len() >= F::KINDS, "{:?}", t.kinds);
}

/// The cached large runs of a version (`oracle/cache/<version>/fuzz-nonliving/*.jsonl.gz`,
/// git-ignored; made by `MC=<version> oracle/run.sh nonliving-tracking --seed N --cases N
/// --ticks N --out FILE`), one line in memory at a time.
fn replay_cache<F: Fixture>() {
    let dir = format!(
        "{}/../../oracle/cache/{}/fuzz-nonliving",
        env!("CARGO_MANIFEST_DIR"),
        F::GOLDEN
    );
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "{dir}: no runs");
    let mut all = Totals::default();
    for f in files {
        let t = replay_file::<F>(f.to_str().unwrap());
        all.cases += t.cases;
        all.orb_cases += t.orb_cases;
        all.pickup_cases += t.pickup_cases;
        all.pickups += t.pickups;
        all.ticks += t.ticks;
        all.compared += t.compared;
    }
    eprintln!(
        "{} non-living cache: {} cases ({} with orbs around players, {} with {} pickups), {} ticks, {} entity states identical",
        F::GOLDEN,
        all.cases,
        all.orb_cases,
        all.pickup_cases,
        all.pickups,
        all.ticks,
        all.compared
    );
}

/// What one replayed file held.
#[derive(Default)]
struct Totals {
    cases: usize,
    orb_cases: usize,
    /// Cases with collect packets, and how many those were.
    pickup_cases: usize,
    pickups: usize,
    ticks: usize,
    compared: usize,
    /// Client-world cells compared (`cells` lines).
    cells: usize,
    kinds: std::collections::BTreeSet<String>,
}

/// Replays one dump file through the version's sim; panics at the first difference.
fn replay_file<F: Fixture>(path: &str) -> Totals {
    let f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut lines = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str::<Value>(&l.unwrap()).unwrap())
        .peekable();
    let mut t = Totals::default();
    let (cases, ticks, compared, kinds) =
        (&mut t.cases, &mut t.ticks, &mut t.compared, &mut t.kinds);
    while let Some(sc) = lines.next() {
        assert_eq!(sc["type"], "scenario");
        *cases += 1;
        let name = sc["name"].as_str().unwrap().to_owned();
        let me = sc["tracking"]["player_id"].as_i64().unwrap() as i32;
        let mut e = Engine::new(opts(F::GAME), F::sim());
        // Pickup cases compare item counts: with entity metadata (1.8 / 1.12 keep an item's
        // stack only then).
        let pickup = sc["tracking"]["pickup"].as_bool() == Some(true);
        let mut interests = crate::Interests::ENTITY_TRACKING | crate::Interests::ENTITY_PHYSICS;
        if pickup {
            t.pickup_cases += 1;
            interests |= crate::Interests::ENTITIES;
        }
        e.sim
            .set_entities(crate::client::entity_config(interests, F::GAME.caps()));
        e.sim.set_entity_physics(true);
        e.sim.test_set_own_id(me);
        if let Some(login) = F::login(me) {
            e.sim.world_packet(&login).unwrap();
        }
        if sc["tracking"]["orbs"].as_bool() == Some(true) {
            // Our player stands still where it spawned (survival): the orbs read it there.
            t.orb_cases += 1;
            let s = &sc["tracking"];
            let at = |k: &str| hex64(&s[k][1]);
            e.sim
                .set_player_pos(Vec3::new(at("own_x"), at("own_y"), at("own_z")));
        }
        for r in sc["loaded_chunks"].as_array().unwrap() {
            let r: Vec<i32> = (0..4).map(|k| r[k].as_i64().unwrap() as i32).collect();
            for x in r[0]..=r[2] {
                for z in r[1]..=r[3] {
                    e.sim.world_packet(&F::chunk(x, z)).unwrap();
                }
            }
        }
        for fill in sc["fills"].as_array().unwrap() {
            let v: Vec<i32> = (0..6).map(|k| fill[k].as_i64().unwrap() as i32).collect();
            for x in v[0]..=v[3] {
                for y in v[1]..=v[4] {
                    for z in v[2]..=v[5] {
                        F::set_block(&mut e.sim, x, y, z, fill);
                    }
                }
            }
        }
        let mut pose = e.core.pose;
        while let Some(rec) = lines.next_if(|l| l["type"] == "tick") {
            let k = rec["tick"].as_i64().unwrap();
            for p in rec["packets"].as_array().unwrap() {
                if p[0] == "collect" {
                    t.pickups += 1;
                }
                let raw = RawPacket {
                    id: F::packet_id(p[0].as_str().unwrap()),
                    body: unhex(p[1].as_str().unwrap()),
                };
                e.sim.world_packet(&raw).unwrap();
            }
            for w in rec["entities"].as_array().unwrap() {
                kinds.insert(w["type"].as_str().unwrap().to_owned());
            }
            // Orb cases: the real client's player stood still (the replay keeps ours there).
            if let Some(o) = rec["own"].as_array() {
                let s = &sc["tracking"];
                for (i, c) in ["own_x", "own_y", "own_z"].iter().enumerate() {
                    assert_eq!(
                        hex64(&o[i]),
                        hex64(&s[c][1]),
                        "{name} tick {k}: player moved"
                    );
                }
            }
            *compared += compare(&e, &rec, &format!("{name} tick {k}"));
            // The client world's blocks at the listed cells (before the tick).
            if let Some(want) = rec["cells"].as_array() {
                let at = listed_cells(F::GOLDEN, &name);
                assert_eq!(at.len(), want.len(), "{name}: cells listed");
                for (c, w) in at.iter().zip(want) {
                    let got = F::block_id(&e.sim, c[0], c[1], c[2]);
                    assert_eq!(got, w.as_u64().unwrap(), "{name} tick {k}: block at {c:?}");
                    t.cells += 1;
                }
            }
            e.sim.tick_entities(&mut pose);
            *ticks += 1;
        }
    }
    t
}

#[test]
fn nonliving_physics_matches_the_oracle_1_16_5() {
    replay::<V116>();
}

#[test]
#[ignore = "needs the cached oracle runs"]
fn nonliving_cache_matches_the_oracle_1_16_5() {
    replay_cache::<V116>();
}

#[test]
#[ignore = "needs the cached oracle runs"]
fn nonliving_cache_matches_the_oracle_1_12_2() {
    replay_cache::<V112>();
}

#[test]
#[ignore = "needs the cached oracle runs"]
fn nonliving_cache_matches_the_oracle_1_8_9() {
    replay_cache::<V18>();
}

#[test]
fn nonliving_physics_only_with_the_interest_1_16_5() {
    only_with_the_interest::<V116>();
}

#[test]
fn nonliving_physics_matches_the_oracle_1_12_2() {
    replay::<V112>();
}

#[test]
fn nonliving_physics_only_with_the_interest_1_12_2() {
    only_with_the_interest::<V112>();
}

#[test]
fn nonliving_physics_matches_the_oracle_1_8_9() {
    replay::<V18>();
}

#[test]
fn nonliving_physics_only_with_the_interest_1_8_9() {
    only_with_the_interest::<V18>();
}
