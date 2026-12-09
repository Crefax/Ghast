//! 26.4 known-answer tests (what differs from 26.3: ids, the new frostbite and ice ball, the
//! weighted stepped interpolation, `startImmediately` on stepped paths, the position sync's head
//! rotation, `add_entity_motion`, armor stands snapping head and body to yRot at spawn, item
//! frames keeping the packet position as codec base), and the real vanilla 26.4 capture
//! (`ghast-protocol/tests/fixtures/capture_26_4.bin.zz`) through the tracker.

mod common;

use std::io::Read as _;

use bytes::Bytes;
use common::W;
use ghast_entity::v26_4::{self, Tracker};
use ghast_entity::{Applied, Config, EntityClass};
use ghast_protocol::codec::Reader;
use ghast_protocol::v26_4::play::clientbound::{ClientboundPlayPacket, id};
use ghast_protocol::{PacketSet, RawPacket};

const SELF: i32 = 1;

/// The 26.4 network id of an entity type, by name.
fn ty(name: &str) -> i32 {
    i32::from(ghast_data::v26_4::entity_by_name(name).unwrap().id)
}

fn login(dimension: &str) -> W {
    W::new()
        .i32(SELF)
        .bool(false)
        .varint(1)
        .str(dimension)
        .varint(20)
        .varint(12)
        .varint(12)
        .bool(false)
        .bool(true)
        .bool(false)
        // spawn info: no hashed seed and no debug flag since 26.4
        .varint(0)
        .str(dimension)
        .varint(0)
        .varint(-1)
        .bool(false)
        .bool(false)
        .varint(0)
        .varint(63)
        // online mode, enforces secure chat
        .bool(false)
        .bool(false)
}

fn tracker(config: Config) -> Tracker {
    let mut t = Tracker::new(config);
    assert_eq!(
        t.apply(&login("minecraft:overworld").raw(id::LOGIN)),
        Ok(Applied::Changed)
    );
    for x in -4..=4 {
        for z in -4..=4 {
            t.apply(&W::new().i32(x).i32(z).raw(id::MAP_CHUNK)).unwrap();
        }
    }
    t
}

fn spawn_rot(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3], yaw: i8, head: i8) -> Applied {
    let w = W::new()
        .varint(eid)
        .uuid(0x1000 + eid as u128)
        .varint(ty)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .u8(0) // zero LpVec3
        .i8(0)
        .i8(yaw)
        .i8(head)
        .varint(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap()
}

fn spawn(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3]) -> Applied {
    spawn_rot(t, eid, ty, p, 0, 0)
}

/// A stepped `move_entity_pos` body: `(ticks, delta)` per step, 26.4's `startImmediately`
/// before them.
fn stepped_move(eid: i32, now: bool, steps: &[(i32, [i16; 3])]) -> W {
    let mut w = W::new()
        .varint(eid)
        .varint((steps.len() as i32) << 1)
        .bool(now);
    for (ticks, d) in steps {
        w = w.varint(*ticks).i16(d[0]).i16(d[1]).i16(d[2]);
    }
    w
}

/// A linear `entity_position_sync` body with 26.4's head rotation.
fn sync(eid: i32, p: [f64; 3], yaw: f32, pitch: f32, head: f32) -> W {
    W::new()
        .varint(eid)
        .varint(0)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .f32(yaw)
        .f32(pitch)
        .f32(head)
        .bool(false)
}

#[test]
fn new_entity_types() {
    let mut t = tracker(Config::default().with_player_list(false));
    assert_eq!(
        spawn(&mut t, 10, ty("frostbite"), [0.5, 64.0, 0.5]),
        Applied::Changed
    );
    let e = t.get(10).unwrap();
    assert_eq!(v26_4::info(e.entity_type()).unwrap().name, "frostbite");
    assert_eq!(e.class(), EntityClass::Mob);
    let d = e.dimensions().unwrap();
    assert_eq!((d.width, d.height, d.eye_height), (0.6, 1.95, 1.74));
    spawn(&mut t, 11, ty("ice_ball"), [0.5, 64.0, 0.5]);
    let e = t.get(11).unwrap();
    assert_eq!(v26_4::info(e.entity_type()).unwrap().name, "ice_ball");
    assert_eq!(e.class(), EntityClass::Object);
    let d = e.dimensions().unwrap();
    assert_eq!((d.width, d.height), (0.25, 0.25));
}

/// A linear move of a living entity: one step weighing the type's update interval, spread
/// over the handler's 3 steps by weight (a third of the way per tick in `f32` fractions, the
/// target on the third).
#[test]
fn linear_moves_spread_by_weight() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    t.tick();
    // 3 blocks in x (4096 units per block).
    let w = W::new().varint(10).varint(0).i16(3 * 4096).i16(0).i16(0);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    let mut xs = Vec::new();
    for _ in 0..4 {
        t.tick();
        xs.push(t.get(10).unwrap().position()[0]);
    }
    // Tick 1: advance weight 3 * 1 / 3 = 1 of the step's 3 (a = 1/3 as an f32); tick 2: 2 / 2
    // = 1 of the 2 left (a = 1/2); tick 3: the step.
    let x1 = f64::from(1.0_f32 / 3.0) * 3.0;
    let x2 = x1 + 0.5 * (3.0 - x1);
    assert_eq!(xs, [x1, x2, 3.0, 3.0]);
    assert_eq!(v26_4::interpolation_target(t.get(10).unwrap()), None);
}

/// Stepped paths: each step weighs its tick count; `startImmediately` drops what is queued
/// and starts from where the entity is.
#[test]
fn stepped_paths_and_start_immediately() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    t.tick();
    // Two steps: +1 x in 1 tick, then +1 x in 2 ticks (weights 1 and 2, 3 ticks).
    let w = stepped_move(10, false, &[(1, [4096, 0, 0]), (2, [4096, 0, 0])]);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    t.tick();
    // advance(1): 1 * 3 / 3 = weight 1: the first step exactly.
    assert_eq!(t.get(10).unwrap().position(), [1.0, 64.0, 0.0]);
    // A path that starts at once (from the codec base, the old path's end x 2, to z 3): the
    // rest of the old queue is dropped and the entity heads straight from where it is.
    let w = stepped_move(10, true, &[(3, [0, 0, 4096 * 3])]);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    t.tick();
    let a = f64::from(1.0_f32 / 3.0);
    assert_eq!(
        t.get(10).unwrap().position(),
        [1.0 + a * (2.0 - 1.0), 64.0, a * 3.0]
    );
    t.tick();
    t.tick();
    assert_eq!(t.get(10).unwrap().position(), [2.0, 64.0, 3.0]);
    // Without startImmediately the new path queues behind the old one.
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    t.tick();
    let w = stepped_move(10, false, &[(3, [4096 * 3, 0, 0])]);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    t.tick();
    assert_eq!(t.get(10).unwrap().position(), [a * 3.0, 64.0, 0.0]);
    let w = stepped_move(10, false, &[(3, [0, 0, 4096 * 3])]);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    t.tick();
    let p = t.get(10).unwrap().position();
    assert!(p[0] > 1.0 && p[2] == 0.0, "{p:?}: still on the first path");
}

/// The position sync carries the head rotation: living entities turn their head to it over 3
/// ticks (`lerpHeadTo`).
#[test]
fn position_sync_turns_the_head() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    t.tick();
    assert_eq!(t.get(10).unwrap().head_yaw(), 0.0);
    t.apply(&sync(10, [0.0, 64.0, 0.0], 0.0, 0.0, 90.0).raw(id::SYNC_ENTITY_POSITION))
        .unwrap();
    let mut heads = Vec::new();
    for _ in 0..3 {
        t.tick();
        heads.push(t.get(10).unwrap().head_yaw());
    }
    assert_eq!(heads[2], 90.0);
    assert!(
        heads[0] > 0.0 && heads[0] < heads[1] && heads[1] < 90.0,
        "{heads:?}"
    );
}

/// `add_entity_motion` adds to the entity's motion (the server's explosion knockback).
#[test]
fn add_entity_motion_adds() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    // set_entity_motion (0, 0.5, 0), then add (1, 0, 0) (LpVec3, read by the generated codec).
    let lp = |v: [f64; 3]| {
        let mut b = bytes::BytesMut::new();
        ghast_protocol::types::LpVec3::from_vec3(v).write(&mut b);
        b.freeze()
    };
    let w = W::new().varint(10).bytes(&lp([0.0, 0.5, 0.0]));
    t.apply(&w.raw(id::ENTITY_VELOCITY)).unwrap();
    let w = W::new().varint(10).bytes(&lp([1.0, 0.0, 0.0]));
    assert_eq!(t.apply(&w.raw(id::ADD_ENTITY_MOTION)), Ok(Applied::Changed));
    let v = t.get(10).unwrap().velocity();
    assert!(
        (v[0] - 1.0).abs() < 1e-3 && (v[1] - 0.5).abs() < 1e-3,
        "{v:?}"
    );
    // Unknown entity: ignored.
    let w = W::new().varint(99).bytes(&lp([1.0, 0.0, 0.0]));
    assert_eq!(t.apply(&w.raw(id::ADD_ENTITY_MOTION)), Ok(Applied::Ignored));
}

/// 26.4 `ArmorStand.recreateFromPacket`: head and body snap to the spawn yRot (the packet's
/// head byte is not used).
#[test]
fn armor_stand_spawn_snaps_head_to_yaw() {
    let mut t = tracker(Config::default());
    // yaw byte 64 = 90 degrees, head byte -64 = -90 degrees.
    spawn_rot(&mut t, 10, ty("armor_stand"), [0.0, 64.0, 0.0], 64, -64);
    let e = t.get(10).unwrap();
    assert_eq!(e.yaw(), 90.0);
    assert_eq!(e.head_yaw(), 90.0);
    assert_eq!(v26_4::body_yaw(e), 90.0);
    // Other living entities keep the head byte.
    spawn_rot(&mut t, 11, ty("zombie"), [0.0, 64.0, 0.0], 64, -64);
    assert_eq!(t.get(11).unwrap().head_yaw(), -90.0);
}

const FIXTURE: &[u8] = include_bytes!("../../ghast-protocol/tests/fixtures/capture_26_4.bin.zz");

/// Every clientbound play packet of the real capture through the tracker (metadata on and off):
/// nothing fails, spawned entities keep the packet's position as their codec base.
#[test]
fn real_capture_26_4() {
    let mut data = Vec::new();
    flate2::read::ZlibDecoder::new(FIXTURE)
        .read_to_end(&mut data)
        .unwrap();
    let data = Bytes::from(data);
    for config in [
        Config::default(),
        Config::default()
            .with_metadata(false)
            .with_player_list(false),
    ] {
        let mut t = Tracker::new(config);
        let mut r = Reader::new(&data);
        let (mut spawns, mut applied, mut moves) = (0, 0, 0);
        while r.remaining() > 0 {
            let state = r.read_u8().unwrap();
            let dir = r.read_u8().unwrap();
            let pid = r.read_varint().unwrap();
            let len = r.read_varint().unwrap() as usize;
            let body = r.read_bytes(len).unwrap();
            if state != 4 || dir != 0 {
                continue;
            }
            let raw = RawPacket::new(pid, body);
            let res = t.apply(&raw).unwrap_or_else(|e| panic!("{pid:#x}: {e:?}"));
            if res == Applied::Changed {
                applied += 1;
            }
            match ClientboundPlayPacket::decode_raw(&raw).unwrap() {
                ClientboundPlayPacket::SpawnEntity(p) if res == Applied::Changed => {
                    spawns += 1;
                    let e = t.get(p.entity_id).unwrap();
                    assert_eq!(v26_4::server_position(e), [p.x, p.y, p.z]);
                    assert!(v26_4::entity_type(e).is_some());
                }
                ClientboundPlayPacket::RelEntityMove(_)
                | ClientboundPlayPacket::EntityMoveLook(_)
                    if res == Applied::Changed =>
                {
                    moves += 1;
                }
                _ => {}
            }
            t.tick();
        }
        assert!(spawns > 0, "the capture has summons");
        assert!(applied > spawns);
        eprintln!(
            "{config:?}: {spawns} spawns, {moves} moves, {applied} changes, {} entities",
            t.len()
        );
    }
}

/// Random bodies for every packet id the tracker reads never panic.
#[test]
fn garbage_never_panics() {
    let mut seed = 0x2604_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ty("zombie"), [0.0, 64.0, 0.0]);
    spawn(&mut t, 11, ty("item_frame"), [0.0, 64.0, 0.0]);
    for _ in 0..20_000 {
        let pid = v26_4::CORE_IDS[(next() % v26_4::CORE_IDS.len() as u64) as usize];
        let len = (next() % 40) as usize;
        let mut body = vec![(10 + next() % 2) as u8];
        body.extend((0..len).map(|_| next() as u8));
        let _ = t.apply(&RawPacket::new(pid, Bytes::from(body)));
        if next() % 4 == 0 {
            t.tick();
        }
    }
    t.tick();
}
