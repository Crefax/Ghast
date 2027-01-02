//! 1.12.2 known-answer tests (formulas from the vanilla 1.12.2 client's packet handlers).

mod common;

use common::{W, player_add};
use ghast_entity::v1_12::{self, Tracker, meta};
use ghast_entity::{Applied, Config, EntityClass, EntityType, MetaValue};
use ghast_protocol::v1_12_2::play::clientbound::id;

const SELF: i32 = 1;

fn login(dim: i32) -> ghast_protocol::RawPacket {
    // entity id, game mode, dimension (int), difficulty, max players, level type, reduced debug.
    W::new()
        .i32(SELF)
        .u8(0)
        .i32(dim)
        .u8(2)
        .u8(20)
        .str("default")
        .bool(false)
        .raw(id::LOGIN)
}

fn tracker(config: Config) -> Tracker {
    let mut t = Tracker::new(config);
    assert_eq!(t.apply(&login(0)), Ok(Applied::Changed));
    t
}

/// Mob spawn with empty metadata.
fn spawn_mob(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3], v: [i16; 3]) -> Applied {
    let w = W::new()
        .varint(eid)
        .uuid(u128::from(eid as u32))
        .varint(ty)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .i8(64)
        .i8(0)
        .i8(-64)
        .i16(v[0])
        .i16(v[1])
        .i16(v[2])
        .u8(0xFF);
    t.apply(&w.raw(id::SPAWN_ENTITY_LIVING)).unwrap()
}

fn spawn_object(t: &mut Tracker, eid: i32, ty: i8, p: [f64; 3], data: i32, v: [i16; 3]) -> Applied {
    let w = W::new()
        .varint(eid)
        .uuid(7)
        .i8(ty)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .i8(0)
        .i8(0)
        .i32(data)
        .i16(v[0])
        .i16(v[1])
        .i16(v[2]);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap()
}

fn rel(eid: i32, d: [i16; 3]) -> ghast_protocol::RawPacket {
    W::new()
        .varint(eid)
        .i16(d[0])
        .i16(d[1])
        .i16(d[2])
        .bool(true)
        .raw(id::REL_ENTITY_MOVE)
}

#[test]
fn tracked_fixed_point_moves() {
    let mut t = tracker(Config::default());
    assert_eq!(
        spawn_mob(&mut t, 7, 54, [0.1, 64.0, -0.1], [1, 0, 0]),
        Applied::Changed
    );
    let e = t.get(7).unwrap();
    assert_eq!(e.entity_type(), EntityType::LegacyMob(54));
    assert_eq!(v1_12::info(e.entity_type()).unwrap().name, "zombie");
    assert_eq!(e.position(), [0.1, 64.0, -0.1]);
    assert_eq!(
        e.velocity()[0],
        f64::from(1.0f32 / 8000.0),
        "mob spawn divides in float"
    );
    assert_eq!((e.yaw(), e.head_yaw()), (90.0, -90.0));
    // Unlike 1.16, every axis snaps to the tracked 1/4096 grid, also with delta 0:
    // lfloor(0.1 * 4096) = 409, lfloor(-0.1 * 4096) = -410.
    t.apply(&rel(7, [0, 0, 0])).unwrap();
    assert_eq!(
        t.get(7).unwrap().position(),
        [409.0 / 4096.0, 64.0, -410.0 / 4096.0]
    );
    t.apply(&rel(7, [1, -4096, -5])).unwrap();
    assert_eq!(
        t.get(7).unwrap().position(),
        [410.0 / 4096.0, 63.0, -415.0 / 4096.0]
    );
    // The bare `entity` packet also re-derives the position and clears on_ground.
    t.apply(&W::new().varint(7).raw(id::ENTITY)).unwrap();
    assert!(!t.get(7).unwrap().on_ground());
    // move_look / look.
    let w = W::new()
        .varint(7)
        .i16(0)
        .i16(1)
        .i16(0)
        .i8(-128)
        .i8(1)
        .bool(true)
        .raw(id::ENTITY_MOVE_LOOK);
    t.apply(&w).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position()[1], (63 * 4096 + 1) as f64 / 4096.0);
    assert_eq!((e.yaw(), e.pitch(), e.on_ground()), (-180.0, 1.40625, true));
    // Teleport: the exact doubles, and the tracked value restarts from them.
    let w = W::new()
        .varint(7)
        .f64(1e7 + 0.123)
        .f64(-3.3)
        .f64(5.5)
        .i8(0)
        .i8(0)
        .bool(true)
        .raw(id::ENTITY_TELEPORT);
    t.apply(&w).unwrap();
    assert_eq!(t.get(7).unwrap().position(), [1e7 + 0.123, -3.3, 5.5]);
    t.apply(&rel(7, [0, 0, 1])).unwrap();
    let x = ((1e7_f64 + 0.123) * 4096.0).floor();
    let y = (-3.3f64 * 4096.0).floor();
    assert_eq!(
        t.get(7).unwrap().position(),
        [x / 4096.0, y / 4096.0, (5.5 * 4096.0 + 1.0) / 4096.0]
    );
    // Velocity divides in double.
    let w = W::new()
        .varint(7)
        .i16(-1)
        .i16(8000)
        .i16(0)
        .raw(id::ENTITY_VELOCITY);
    t.apply(&w).unwrap();
    assert_eq!(t.get(7).unwrap().velocity(), [-1.0 / 8000.0, 1.0, 0.0]);
}

#[test]
fn spawns_objects_and_unknown_types() {
    let mut t = tracker(Config::default());
    // Item (object 2): velocity only with positive object data.
    spawn_object(&mut t, 10, 2, [1.0, 2.0, 3.0], 1, [800, 0, -800]);
    let e = t.get(10).unwrap();
    assert_eq!(e.entity_type(), EntityType::LegacyObject(2));
    assert_eq!(e.class(), EntityClass::Item);
    assert_eq!(e.velocity(), [0.1, 0.0, -0.1]);
    spawn_object(&mut t, 11, 60, [0.0; 3], 0, [800, 0, 0]);
    assert_eq!(
        t.get(11).unwrap().velocity(),
        [0.0; 3],
        "arrow without shooter: no velocity"
    );
    // Falling block: data is the block state, reset before the velocity decision.
    spawn_object(&mut t, 12, 70, [0.0; 3], 12 | (1 << 12), [800, 0, 0]);
    assert_eq!(t.get(12).unwrap().velocity(), [0.0; 3]);
    assert_eq!(t.get(12).unwrap().data(), 12 | (1 << 12));
    // Llama spit takes its velocity through the constructor.
    spawn_object(&mut t, 13, 68, [0.0; 3], 0, [0, 8000, 0]);
    assert_eq!(t.get(13).unwrap().velocity(), [0.0, 1.0, 0.0]);
    // Unknown object type and an orphan fishing bobber spawn nothing.
    assert_eq!(
        spawn_object(&mut t, 14, 4, [0.0; 3], 0, [0; 3]),
        Applied::Ignored
    );
    assert_eq!(
        spawn_object(&mut t, 15, 90, [0.0; 3], 99, [0; 3]),
        Applied::Ignored
    );
    assert_eq!(
        spawn_object(&mut t, 15, 90, [0.0; 3], SELF, [0; 3]),
        Applied::Changed
    );
    // Unknown mob id.
    assert_eq!(
        spawn_mob(&mut t, 16, 5000, [0.0; 3], [0; 3]),
        Applied::Ignored
    );
    // Player (metadata in the packet), orb, painting, lightning.
    let uuid = 0xAAu128 << 64 | 0x55;
    t.apply(&player_add(uuid, "Alice", true).raw(id::PLAYER_INFO))
        .unwrap();
    let w = W::new()
        .varint(20)
        .uuid(uuid)
        .f64(0.5)
        .f64(70.0)
        .f64(-0.5)
        .i8(32)
        .i8(0)
        .u8(meta::FLAGS)
        .varint(0)
        .i8(0x02)
        .u8(0xFF);
    t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    let p = t.get(20).unwrap();
    assert_eq!(t.player_name(20), Some("Alice"));
    assert_eq!((p.yaw(), p.position()), (45.0, [0.5, 70.0, -0.5]));
    assert_eq!(v1_12::flags(p), 0x02);
    assert_eq!(
        p.size(),
        Some((0.6, 1.65)),
        "sneaking players are 1.65 high"
    );
    let w = W::new().varint(21).f64(1.0).f64(2.0).f64(3.0).i16(17);
    t.apply(&w.raw(id::SPAWN_ENTITY_EXPERIENCE_ORB)).unwrap();
    assert_eq!(t.get(21).unwrap().class(), EntityClass::ExperienceOrb);
    assert_eq!(t.get(21).unwrap().data(), 17);
    let pos = ((10i64 & 0x3FF_FFFF) << 38) | ((64i64 & 0xFFF) << 26) | (-5i64 & 0x3FF_FFFF);
    let w = W::new().varint(22).uuid(3).str("Kebab").i64(pos).u8(1);
    t.apply(&w.raw(id::SPAWN_ENTITY_PAINTING)).unwrap();
    // Hung on the block facing west: 0.46875 towards its back (oracle attack_painting_* cases).
    assert_eq!(t.get(22).unwrap().position(), [10.96875, 64.5, -4.5]);
    assert_eq!(t.get(22).unwrap().data(), 1);
    assert_eq!(t.get(22).unwrap().class(), EntityClass::Painting);
    let w = W::new().varint(23).i8(1).f64(0.0).f64(0.0).f64(0.0);
    assert_eq!(
        t.apply(&w.raw(id::SPAWN_ENTITY_WEATHER)),
        Ok(Applied::Ignored)
    );
    assert!(t.get(23).is_none());
}

/// Every 1.12 metadata serializer 0..=13.
#[test]
fn metadata_all_serializers() {
    let mut t = tracker(Config::default());
    spawn_mob(&mut t, 7, 54, [0.0; 3], [0; 3]);
    let pos = (1i64 << 38) | (2i64 << 26) | 3;
    let w = W::new()
        .varint(7)
        .u8(0)
        .varint(0)
        .i8(0x22)
        .u8(1)
        .varint(1)
        .varint(300)
        .u8(7)
        .varint(2)
        .f32(12.5)
        .u8(2)
        .varint(3)
        .str("Bob")
        .u8(20)
        .varint(4)
        .str("{}")
        .u8(21)
        .varint(5)
        .i16(1)
        .i8(2)
        .i16(3)
        .u8(0)
        .u8(12)
        .varint(6)
        .bool(true)
        .u8(13)
        .varint(7)
        .f32(1.0)
        .f32(2.0)
        .f32(3.0)
        .u8(14)
        .varint(8)
        .i64(pos)
        .u8(15)
        .varint(9)
        .bool(true)
        .i64(pos)
        .u8(16)
        .varint(10)
        .varint(3)
        .u8(17)
        .varint(11)
        .bool(true)
        .uuid(9)
        .u8(18)
        .varint(12)
        .varint(1 << 4)
        .u8(19)
        .varint(13)
        .bytes(&[10, 0, 0, 0])
        .u8(0xFF);
    assert_eq!(t.apply(&w.raw(id::ENTITY_METADATA)), Ok(Applied::Changed));
    let e = t.get(7).unwrap();
    let m = e.metadata();
    assert_eq!(m.len(), 14);
    assert_eq!(v1_12::flags(e), 0x22);
    assert_eq!(v1_12::health(e), Some(12.5));
    assert_eq!(v1_12::custom_name(e), Some("Bob"));
    assert_eq!(m.get(1), Some(&MetaValue::VarInt(300)));
    let it = m.item(21).unwrap().unwrap();
    assert_eq!((it.id, it.count, it.damage), (1, 2, 3));
    assert_eq!(m.get(14), Some(&MetaValue::BlockPos([1, 2, 3])));
    assert_eq!(m.get(15), Some(&MetaValue::OptBlockPos(Some([1, 2, 3]))));
    assert_eq!(m.get(18), Some(&MetaValue::BlockState(16)));
    // Baby zombie (boolean at 12).
    assert_eq!(e.size(), Some((0.3, 0.975)));
    // Unknown serializer: error, nothing applied.
    let w = W::new()
        .varint(7)
        .u8(7)
        .varint(2)
        .f32(1.0)
        .u8(30)
        .varint(14)
        .u8(0xFF);
    assert!(t.apply(&w.raw(id::ENTITY_METADATA)).is_err());
    assert_eq!(v1_12::health(t.get(7).unwrap()), Some(12.5));
}

fn item_meta(eid: i32, count: i8) -> ghast_protocol::RawPacket {
    W::new()
        .varint(eid)
        .u8(meta::ITEM)
        .varint(5)
        .i16(264)
        .i8(count)
        .i16(0)
        .u8(0)
        .u8(0xFF)
        .raw(id::ENTITY_METADATA)
}

#[test]
fn pickup_events_carry_the_stack_and_the_collector() {
    for metadata in [true, false] {
        let mut t = tracker(Config::default().with_events(true).with_metadata(metadata));
        spawn_object(&mut t, 10, 2, [0.0; 3], 1, [0; 3]);
        t.apply(&item_meta(10, 5)).unwrap();
        spawn_object(&mut t, 11, 60, [0.0; 3], 0, [0; 3]);
        spawn_mob(&mut t, 12, 54, [0.0; 3], [0; 3]);
        let collect =
            |e: i32, by: i32, n: i32| W::new().varint(e).varint(by).varint(n).raw(id::COLLECT);
        t.store_mut().drain_events().for_each(drop);
        t.apply(&collect(10, SELF, 2)).unwrap();
        t.apply(&collect(11, 12, 1)).unwrap();
        let got: Vec<_> = t
            .store_mut()
            .drain_events()
            .filter_map(|e| match e {
                ghast_entity::Event::PickedUp(p) => {
                    Some((p.collected, p.by_self, p.class, p.amount, p.item, p.removed))
                }
                _ => None,
            })
            .collect();
        // The stack is kept without metadata tracking too.
        let item = Some((264, 5));
        assert_eq!(
            got,
            [
                (10, true, EntityClass::Item, Some(2), item, true),
                (11, false, EntityClass::Object, Some(1), None, true),
            ]
        );
    }
}

#[test]
fn pickup_removes_and_item_stacks() {
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 10, 2, [0.0; 3], 1, [0; 3]);
    t.apply(&item_meta(10, 5)).unwrap();
    let e = t.get(10).unwrap();
    assert_eq!(v1_12::item(e).unwrap().count, 5);
    assert_eq!(e.item().unwrap().id, 264);
    // 1.12 always removes the collected entity, whatever the count.
    let w = W::new().varint(10).varint(SELF).varint(2).raw(id::COLLECT);
    assert_eq!(t.apply(&w), Ok(Applied::Changed));
    assert!(t.get(10).is_none());
    // Without metadata tracking the stack is kept too.
    let mut t = tracker(Config::default().with_metadata(false));
    spawn_object(&mut t, 10, 2, [0.0; 3], 1, [0; 3]);
    assert_eq!(t.apply(&item_meta(10, 5)), Ok(Applied::Changed));
    assert_eq!(t.get(10).unwrap().item().unwrap().count, 5);
}

/// Without the metadata store the values the boxes read are kept, for the types that have them
/// and only where they say something: the same boxes as with the store, no entry for an adult
/// or for anything else.
#[test]
fn boxes_without_the_store() {
    let byte = |i: u8, v: u8| W::new().u8(i).varint(0).u8(v);
    let int = |i: u8, v: i32| W::new().u8(i).varint(1).varint(v);
    let flag = |i: u8, v: bool| W::new().u8(i).varint(6).bool(v);
    // Type, entity data (without its end), entries kept.
    let mobs = [
        (55, int(12, 4), 1),      // a big slime
        (62, int(12, 1), 1),      // a small magma cube
        (92, flag(12, true), 1),  // calf
        (92, flag(12, false), 0), // cow
        (92, byte(0, 1), 0),      // burning cow
        (23, flag(12, true), 1),  // baby husk
        (103, flag(12, false), 1),
        (103, flag(12, true), 1),
        (51, flag(12, true), 0), // a skeleton that draws its bow
    ];
    let mut lean = tracker(Config::default().with_metadata(false));
    let mut full = tracker(Config::default());
    for (i, (ty, data, kept)) in mobs.iter().enumerate() {
        // In the spawn packet, and in one after it.
        for later in [false, true] {
            let eid = 100 + 2 * i as i32 + i32::from(later);
            for t in [&mut lean, &mut full] {
                let w = W::new().varint(eid).uuid(eid as u128).varint(*ty);
                let mut w = w.f64(0.5).f64(64.0).f64(0.5).bytes(&[0; 9]);
                if !later {
                    w = w.bytes(&data.0);
                }
                t.apply(&w.u8(0xFF).raw(id::SPAWN_ENTITY_LIVING)).unwrap();
                if later {
                    let w = W::new().varint(eid).bytes(&data.0).u8(0xFF);
                    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
                }
            }
            let (a, b) = (lean.get(eid).unwrap(), full.get(eid).unwrap());
            assert_eq!(a.bounding_box(), b.bounding_box(), "type {ty} {later}");
            assert_eq!(a.metadata().len(), *kept, "type {ty} {later}");
        }
    }
    // Armor stands.
    for (eid, flags) in [(200, 0x10), (201, 0x01), (202, 0)] {
        for t in [&mut lean, &mut full] {
            spawn_object(t, eid, 78, [0.5, 64.0, 0.5], 0, [0; 3]);
            let w = W::new().varint(eid).bytes(&byte(11, flags).0).u8(0xFF);
            t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
        }
        let (a, b) = (lean.get(eid).unwrap(), full.get(eid).unwrap());
        assert_eq!(a.bounding_box(), b.bounding_box(), "{eid}");
    }
    // A player sneaks and stands up again.
    for t in [&mut lean, &mut full] {
        let w = W::new().varint(300).uuid(300).f64(0.5).f64(64.0).f64(0.5);
        let w = w.i8(0).i8(0).u8(0xFF);
        t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    }
    assert_eq!(lean.get(300).unwrap().metadata().len(), 0);
    for (flags, height) in [(0x08, 1.8f32), (0x0A, 1.65), (0x08, 1.8)] {
        for t in [&mut lean, &mut full] {
            let w = W::new().varint(300).bytes(&byte(0, flags).0).u8(0xFF);
            t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
            assert_eq!(t.get(300).unwrap().size(), Some((0.6, height)));
        }
    }
}

#[test]
fn passengers_leash_and_controlled_boat() {
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 20, 1, [0.0, 64.0, 0.0], 0, [0; 3]); // boat
    spawn_mob(&mut t, 21, 90, [0.0; 3], [0; 3]); // pig
    let pass = |v: i32, ids: &[i32]| {
        let mut w = W::new().varint(v).varint(ids.len() as i32);
        for &i in ids {
            w = w.varint(i);
        }
        w.raw(id::SET_PASSENGERS)
    };
    t.apply(&pass(20, &[SELF, 21])).unwrap();
    assert_eq!(t.get(20).unwrap().passengers(), &[SELF, 21]);
    assert_eq!(t.me().unwrap().vehicle(), Some(20));
    // Steered by the bot: moves and teleports leave position and rotation alone, but the
    // tracked value keeps counting.
    assert_eq!(t.apply(&rel(20, [4096, 0, 0])), Ok(Applied::Ignored));
    assert_eq!(t.get(20).unwrap().position(), [0.0, 64.0, 0.0]);
    t.apply(&pass(20, &[21, SELF])).unwrap();
    t.apply(&rel(20, [4096, 0, 0])).unwrap();
    assert_eq!(t.get(20).unwrap().position(), [2.0, 64.0, 0.0]);
    t.apply(&pass(20, &[])).unwrap();
    assert_eq!(t.me().unwrap().vehicle(), None);
    // Leash: mobs only; an unknown holder detaches.
    t.apply(&W::new().i32(21).i32(SELF).raw(id::ATTACH_ENTITY))
        .unwrap();
    assert_eq!(t.get(21).unwrap().leash_holder(), Some(SELF));
    t.apply(&W::new().i32(21).i32(999).raw(id::ATTACH_ENTITY))
        .unwrap();
    assert_eq!(t.get(21).unwrap().leash_holder(), None);
    assert_eq!(
        t.apply(&W::new().i32(20).i32(SELF).raw(id::ATTACH_ENTITY)),
        Ok(Applied::Ignored),
        "a boat cannot be leashed"
    );
}

#[test]
fn equipment_and_effects() {
    let mut t = tracker(Config::default());
    spawn_mob(&mut t, 7, 54, [0.0; 3], [0; 3]);
    let eq = |slot: i32, item: i16| {
        W::new()
            .varint(7)
            .varint(slot)
            .i16(item)
            .i8(1)
            .i16(0)
            .u8(0)
            .raw(id::ENTITY_EQUIPMENT)
    };
    t.apply(&eq(0, 267)).unwrap();
    t.apply(&eq(1, 442)).unwrap();
    t.apply(&eq(5, 310)).unwrap();
    assert_eq!(t.apply(&eq(6, 1)), Ok(Applied::Ignored));
    let e = t.get(7).unwrap();
    assert_eq!(
        (
            e.equipment(0).unwrap().id,
            e.equipment(1).unwrap().id,
            e.equipment(5).unwrap().id
        ),
        (267, 442, 310)
    );
    let w = W::new().varint(7).i8(1).i8(1).varint(100).i8(2);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    assert_eq!(t.get(7).unwrap().effect(1).unwrap().flags, 2);
    t.apply(&W::new().varint(7).i8(1).raw(id::REMOVE_ENTITY_EFFECT))
        .unwrap();
    assert!(t.get(7).unwrap().effects().is_empty());
    // Non-living entities keep no effects.
    spawn_object(&mut t, 8, 1, [0.0; 3], 0, [0; 3]);
    let w = W::new().varint(8).i8(1).i8(1).varint(100).i8(2);
    assert_eq!(t.apply(&w.raw(id::ENTITY_EFFECT)), Ok(Applied::Ignored));
}

fn respawn(dim: i32) -> ghast_protocol::RawPacket {
    W::new()
        .i32(dim)
        .u8(2)
        .u8(0)
        .str("default")
        .raw(id::RESPAWN)
}

#[test]
fn respawn_rules() {
    let mut t = tracker(Config::default());
    spawn_mob(&mut t, 7, 54, [0.0; 3], [0; 3]);
    let w = W::new().varint(SELF).i8(1).i8(1).varint(100).i8(0);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let w = W::new().varint(SELF).u8(0).varint(0).i8(2).u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    t.apply(&respawn(0)).unwrap();
    assert!(t.get(7).is_some());
    let me = t.me().unwrap();
    assert!(me.effects().is_empty());
    assert_eq!(
        me.metadata().byte(0),
        Some(2),
        "1.12 copies the player's metadata"
    );
    t.apply(&respawn(-1)).unwrap();
    assert!(t.get(7).is_none());
    t.apply(&login(1)).unwrap();
    assert_eq!(t.self_id(), Some(SELF));
}

/// A respawn makes a new player with the default attributes.
#[test]
fn a_respawn_resets_the_maximum_health() {
    let mut t = tracker(Config::default().with_max_health(true));
    for dim in [0, -1] {
        let w = W::new().varint(SELF).i32(1).str("generic.maxHealth");
        let w = w.f64(30.0).varint(1).uuid(1).f64(10.0).i8(0);
        t.apply(&w.raw(id::ENTITY_UPDATE_ATTRIBUTES)).unwrap();
        assert_eq!(t.me().unwrap().max_health(), Some(40.0));
        t.apply(&respawn(dim)).unwrap();
        assert_eq!(t.me().unwrap().max_health(), Some(20.0), "{dim}");
    }
}

#[test]
fn sizes_and_variants() {
    let mut t = tracker(Config::default());
    spawn_mob(&mut t, 7, 54, [1.0, 64.0, 1.0], [0; 3]);
    assert_eq!(t.get(7).unwrap().size(), Some((0.6, 1.95)));
    let b = t.get(7).unwrap().bounding_box().unwrap();
    assert_eq!(b[1], 64.0);
    // Slime size VarInt at 12.
    spawn_mob(&mut t, 8, 55, [0.0; 3], [0; 3]);
    let w = W::new()
        .varint(8)
        .u8(meta::SLIME_SIZE)
        .varint(1)
        .varint(4)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(8).unwrap().size(), Some((2.0400002, 2.0400002)));
    // Baby pig.
    spawn_mob(&mut t, 9, 90, [0.0; 3], [0; 3]);
    let w = W::new()
        .varint(9)
        .u8(meta::BABY)
        .varint(6)
        .bool(true)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(9).unwrap().size(), Some((0.45, 0.45)));
    // Small armor stand (object 78), flags at 11.
    spawn_object(&mut t, 10, 78, [0.0; 3], 0, [0; 3]);
    assert_eq!(t.get(10).unwrap().size(), Some((0.5, 1.975)));
    let w = W::new()
        .varint(10)
        .u8(meta::ARMOR_STAND_FLAGS)
        .varint(0)
        .i8(1)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(10).unwrap().size(), Some((0.25, 0.9875)));
    // Boat, minecart, item frame (hanging: no box).
    spawn_object(&mut t, 11, 1, [0.0; 3], 0, [0; 3]);
    assert_eq!(t.get(11).unwrap().size(), Some((1.375, 0.5625)));
    spawn_object(&mut t, 12, 10, [0.0; 3], 0, [0; 3]);
    assert_eq!(t.get(12).unwrap().size(), Some((0.98, 0.7)));
    spawn_object(&mut t, 13, 71, [0.0; 3], 0, [0; 3]);
    assert_eq!(t.get(13).unwrap().size(), None);
    // The bot itself.
    assert_eq!(t.me().unwrap().size(), Some((0.6, 1.8)));
}

/// Every 1.12.2 mob type of the oracle's entity-size dump (`tests/golden/1.12.2/entity_sizes.jsonl.gz`,
/// the real client spawn path) against the tracker: without entity data the constructor's size
/// (`default`), with the baby flag set its `baby` variant, and with it cleared (every real spawn
/// carries the flag: `PassiveEntity.setScale(1.0)` from the last `setSize` of the constructor)
/// twice the baby size. Only the llama's constructor sizes it twice to different sizes.
#[test]
fn sizes_match_the_oracle_dump() {
    use std::io::BufRead;
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/1.12.2/entity_sizes.jsonl.gz"
    );
    let Ok(f) = std::fs::File::open(path) else {
        eprintln!("skipped: {path} not found");
        return;
    };
    let mut rows: std::collections::BTreeMap<(i64, String), (f32, f32)> = Default::default();
    let f32v = |v: &serde_json::Value| v[0].as_f64().unwrap() as f32;
    for l in std::io::BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let e: serde_json::Value = serde_json::from_str(&l.unwrap()).unwrap();
        if e["spawn"] != "mob" || e.get("width").is_none() {
            continue;
        }
        rows.insert(
            (
                e["id"].as_i64().unwrap(),
                e["variant"].as_str().unwrap().to_owned(),
            ),
            (f32v(&e["width"]), f32v(&e["height"])),
        );
    }
    let mut t = tracker(Config::default());
    let (mut checked, mut eid) = (0, 1000);
    let baby = |t: &mut Tracker, eid: i32, on: bool| {
        let w = W::new()
            .varint(eid)
            .u8(meta::BABY)
            .varint(6)
            .bool(on)
            .u8(0xFF);
        t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    };
    for ((ty, variant), size) in &rows {
        if variant != "default" {
            continue;
        }
        let ty = *ty as i32;
        eid += 1;
        spawn_mob(&mut t, eid, ty, [0.5, 64.0, 0.5], [0; 3]);
        assert_eq!(t.get(eid).unwrap().size(), Some(*size), "mob {ty} default");
        checked += 1;
        if let Some(&(bw, bh)) = rows.get(&(i64::from(ty), "baby".to_owned())) {
            baby(&mut t, eid, true);
            assert_eq!(t.get(eid).unwrap().size(), Some((bw, bh)), "mob {ty} baby");
            eid += 1;
            spawn_mob(&mut t, eid, ty, [0.5, 64.0, 0.5], [0; 3]);
            baby(&mut t, eid, false);
            let adult = ((bw / 0.5), (bh / 0.5));
            assert_eq!(t.get(eid).unwrap().size(), Some(adult), "mob {ty} adult");
            checked += 2;
        }
    }
    assert!(checked > 80, "{checked} sizes checked");
}

#[test]
fn filters_and_destroy() {
    let t = Tracker::new(Config::default().with_metadata(false).with_equipment(false));
    assert!(t.wants(id::SPAWN_ENTITY) && t.wants(id::SET_PASSENGERS));
    // (Entity data for the boxes and the item stacks.)
    assert!(t.wants(id::ENTITY_METADATA) && !t.wants(id::ENTITY_EQUIPMENT));
    let mut t = tracker(Config::default());
    for i in 30..33 {
        spawn_mob(&mut t, i, 54, [0.0; 3], [0; 3]);
    }
    let w = W::new()
        .varint(2)
        .varint(30)
        .varint(32)
        .raw(id::ENTITY_DESTROY);
    t.apply(&w).unwrap();
    assert!(t.get(30).is_none() && t.get(31).is_some() && t.get(32).is_none());
    // Moves of our own entity are ignored.
    assert_eq!(t.apply(&rel(SELF, [1, 1, 1])), Ok(Applied::Ignored));
}

/// The death event (`entity_status` 3) sets the health to 0 (dead while the body stays).
#[test]
fn death_event_ends_alive() {
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let mut t = tracker(config);
        spawn_mob(&mut t, 7, 54, [0.0, 64.0, 0.0], [0; 3]);
        assert!(t.get(7).unwrap().is_alive());
        t.apply(&W::new().i32(7).i8(2).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(t.get(7).unwrap().is_alive());
        t.apply(&W::new().i32(7).i8(3).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(!t.get(7).unwrap().is_alive());
    }
}

/// The 1.12 client view: 3-step interpolation of living entities in 1/4096 moves; a teleport
/// within 1/32 of the drawn position keeps it with 0 steps (no further movement); hurt statuses
/// 2 / 33 / 36 / 37 stamp the hurt clock, others do not.
#[test]
fn client_view_interpolates_living_entities() {
    let mut t = tracker(Config::default().with_client_motion(true));
    t.store_mut().set_tick(5);
    assert_eq!(
        spawn_mob(&mut t, 7, 54, [0.5, 64.0, 0.5], [0; 3]),
        Applied::Changed
    );
    // +1.5 blocks on z (6144 / 4096).
    let w = W::new().varint(7).i16(0).i16(0).i16(6144).bool(true);
    t.store_mut().set_tick(6);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position()[2], 2.0);
    assert_eq!(e.drawn_position()[2], 0.5);
    assert_eq!(e.estimated_velocity(), Some([0.0, 0.0, 1.5]));
    t.tick_client();
    assert_eq!(t.get(7).unwrap().drawn_position()[2], 1.0);
    let tp = |x: f64, y: f64, z: f64| {
        W::new()
            .varint(7)
            .f64(x)
            .f64(y)
            .f64(z)
            .i8(0)
            .i8(0)
            .bool(true)
            .raw(id::ENTITY_TELEPORT)
    };
    // Near the drawn position (1.0): kept, 0 steps.
    t.apply(&tp(0.5, 64.0, 1.02)).unwrap();
    assert_eq!(t.get(7).unwrap().interpolation(), None);
    t.tick_client();
    assert_eq!(t.get(7).unwrap().drawn_position(), [0.5, 64.0, 1.0]);
    // Far: 3 steps.
    t.apply(&tp(0.5, 64.0, 4.0)).unwrap();
    assert_eq!(
        t.get(7).unwrap().interpolation(),
        Some(([0.5, 64.0, 4.0], 3))
    );
    for (status, hurt) in [(9, None), (33, Some(6))] {
        let w = W::new().i32(7).i8(status);
        t.apply(&w.raw(id::ENTITY_STATUS)).unwrap();
        assert_eq!(t.get(7).unwrap().last_hurt_tick(), hurt, "status {status}");
    }
}

/// Typed metadata: the baby flag (the boolean at 12, which other types use for other things),
/// an item frame's item (index 6) and the custom name as text.
#[test]
fn baby_frame_item_and_name() {
    let mut t = tracker(Config::default());
    let bool12 = |eid: i32| {
        W::new()
            .varint(eid)
            .u8(meta::BABY)
            .varint(6)
            .bool(true)
            .u8(meta::CUSTOM_NAME)
            .varint(3)
            .str("Tiny")
            .u8(0xFF)
            .raw(id::ENTITY_METADATA)
    };
    // A zombie (54) and a guardian (68, whose boolean at 12 is "moving").
    spawn_mob(&mut t, 7, 54, [0.0; 3], [0; 3]);
    spawn_mob(&mut t, 8, 68, [0.0; 3], [0; 3]);
    assert!(!t.get(7).unwrap().is_baby());
    for eid in [7, 8] {
        t.apply(&bool12(eid)).unwrap();
    }
    let (z, g) = (t.get(7).unwrap(), t.get(8).unwrap());
    assert!(v1_12::is_baby(z) && z.is_baby());
    assert!(!v1_12::is_baby(g) && !g.is_baby());
    assert_eq!(z.custom_name_text().as_deref(), Some("Tiny"));
    // An item frame (object 71) holding 5 of item 264.
    spawn_object(&mut t, 12, 71, [0.5, 64.5, 0.5], 0, [0; 3]);
    assert!(v1_12::frame_item(t.get(12).unwrap()).is_none());
    let w = W::new()
        .varint(12)
        .u8(meta::FRAME_ITEM)
        .varint(5)
        .i16(264)
        .i8(5)
        .i16(0)
        .u8(0)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(v1_12::frame_item(t.get(12).unwrap()).unwrap().count, 5);
    assert!(v1_12::frame_item(t.get(7).unwrap()).is_none());
}

/// The item frame's tracked-data indices as the 1.12.2 jar registers them: `Entity` registers
/// six entries (0 – 5: flags, air, custom name, name visible, silent, no gravity),
/// `AbstractDecorationEntity` none, then `ItemFrameEntity` its `ITEM_STACK` (6) and `ROTATION`
/// (7, an integer). The literal numbers pin the constants, and one packet carries both.
#[test]
fn frame_metadata_indices_match_the_jar() {
    assert_eq!((meta::FRAME_ITEM, meta::FRAME_ROTATION), (6, 7));
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 12, 71, [0.5, 64.5, 0.5], 3, [0; 3]);
    let w = W::new()
        .varint(12)
        .u8(6) // item stack (serializer 5): diamond x2, damage 0, no tag
        .varint(5)
        .i16(264)
        .i8(2)
        .i16(0)
        .u8(0)
        .u8(7) // rotation (serializer 1, VarInt)
        .varint(1)
        .varint(3)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let e = t.get(12).unwrap();
    let item = v1_12::frame_item(e).unwrap();
    assert_eq!((item.id, item.count, item.damage), (264, 2, 0));
    assert_eq!(e.metadata().get(7), Some(&MetaValue::VarInt(3)));
    // An emptied frame (an empty stack is id -1) has no item.
    let w = W::new().varint(12).u8(6).varint(5).i16(-1).u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert!(v1_12::frame_item(t.get(12).unwrap()).is_none());
}

/// The bot dies and respawns: `is_alive` follows, with and without metadata tracking, also when
/// a health above 0 arrives without a respawn (a revive).
#[test]
fn own_death_ends_with_the_respawn() {
    for keep in [true, false] {
        let mut t = tracker(Config::default().with_metadata(keep));
        let die = || W::new().i32(SELF).i8(3).raw(id::ENTITY_STATUS);
        t.apply(&die()).unwrap();
        assert!(!t.me().unwrap().is_alive(), "metadata {keep}: dead");
        t.apply(&respawn(0)).unwrap();
        assert!(t.me().unwrap().is_alive(), "metadata {keep}: same world");
        t.apply(&die()).unwrap();
        t.apply(&respawn(-1)).unwrap();
        assert!(t.me().unwrap().is_alive(), "metadata {keep}: other world");
    }
    let mut t = tracker(Config::default());
    t.apply(&W::new().i32(SELF).i8(3).raw(id::ENTITY_STATUS))
        .unwrap();
    t.apply(
        &W::new()
            .varint(SELF)
            .u8(7)
            .varint(2)
            .f32(20.0)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    assert!(t.me().unwrap().is_alive(), "health 20 without a respawn");
}

/// `set_passengers` tells who got on and who got off (not who stays); so does the vehicle's
/// removal.
#[test]
fn mount_events() {
    let mut t = tracker(Config::default().with_events(true));
    spawn_object(&mut t, 20, 1, [0.0; 3], 0, [0; 3]);
    spawn_mob(&mut t, 21, 90, [0.0; 3], [0; 3]);
    spawn_object(&mut t, 22, 1, [0.0; 3], 0, [0; 3]);
    let mut mounts = |p: &ghast_protocol::RawPacket| -> Vec<(i32, Option<i32>)> {
        t.store_mut().drain_events().for_each(drop);
        t.apply(p).unwrap();
        t.store_mut()
            .drain_events()
            .filter_map(|e| match e {
                ghast_entity::Event::Mounted { id, vehicle } => Some((id, vehicle)),
                _ => None,
            })
            .collect()
    };
    let pass = |v: i32, ids: &[i32]| {
        let w = W::new().varint(v).varint(ids.len() as i32);
        ids.iter()
            .fold(w, |w, &i| w.varint(i))
            .raw(id::SET_PASSENGERS)
    };
    assert_eq!(mounts(&pass(20, &[21])), [(21, Some(20))]);
    assert_eq!(mounts(&pass(20, &[21, SELF])), [(SELF, Some(20))]);
    assert_eq!(mounts(&pass(20, &[SELF, 21])), [], "only the order");
    assert_eq!(mounts(&pass(20, &[SELF])), [(21, None)]);
    assert_eq!(mounts(&pass(20, &[21])), [(SELF, None), (21, Some(20))]);
    // to another vehicle: one change
    assert_eq!(mounts(&pass(22, &[21])), [(21, Some(22))]);
    assert_eq!(
        mounts(&W::new().varint(1).varint(22).raw(id::ENTITY_DESTROY)),
        [(21, None)],
        "the vehicle is gone"
    );
    assert_eq!(mounts(&pass(20, &[21])), [(21, Some(20))]);
    assert_eq!(mounts(&pass(20, &[])), [(21, None)]);
}
