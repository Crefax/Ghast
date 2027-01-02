//! 1.16.5 known-answer tests.

mod common;

use common::{W, player_add};
use ghast_entity::v1_16_5::{self, Tracker, meta};
use ghast_entity::{Applied, Config, EntityType, MetaValue};
use ghast_protocol::v1_16_5::play::clientbound::id;

const SELF: i32 = 1;

fn tracker(config: Config) -> Tracker {
    let mut t = Tracker::new(config);
    // login: entity id, hardcore, gamemode, previous gamemode, world names, codec, dimension, ...
    let w = W::new()
        .i32(SELF)
        .bool(false)
        .u8(0)
        .u8(0xFF)
        .varint(1)
        .str("minecraft:overworld")
        .bytes(&[10, 0, 0, 0]) // empty compound
        .bytes(&[10, 0, 0, 0])
        .str("minecraft:overworld")
        .i64(0)
        .varint(20)
        .varint(10)
        .bool(false)
        .bool(true)
        .bool(false)
        .bool(false);
    assert_eq!(t.apply(&w.raw(id::LOGIN)), Ok(Applied::Changed));
    t
}

fn spawn_living(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3], v: [i16; 3]) {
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
        .i16(v[2]);
    assert_eq!(
        t.apply(&w.raw(id::SPAWN_ENTITY_LIVING)),
        Ok(Applied::Changed)
    );
}

fn spawn_object(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3], data: i32, v: [i16; 3]) {
    let w = W::new()
        .varint(eid)
        .uuid(7)
        .varint(ty)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .i8(0)
        .i8(0)
        .i32(data)
        .i16(v[0])
        .i16(v[1])
        .i16(v[2]);
    assert_eq!(t.apply(&w.raw(id::SPAWN_ENTITY)), Ok(Applied::Changed));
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
fn fixed_point_relative_moves() {
    let mut t = tracker(Config::default());
    spawn_living(&mut t, 7, 102, [0.1, 64.0, -0.1], [1, 0, 0]);
    let e = t.get(7).unwrap();
    assert_eq!(v1_16_5::info(e.entity_type()).unwrap().name, "zombie");
    assert_eq!(e.position(), [0.1, 64.0, -0.1]);
    assert_eq!(
        e.velocity()[0],
        f64::from(1.0f32 / 8000.0),
        "mob spawn divides in float"
    );
    assert_eq!((e.yaw(), e.head_yaw()), (90.0, -90.0));
    // Delta 0 keeps the exact double; non-zero deltas go through floor(x * 4096).
    t.apply(&rel(7, [0, 0, 0])).unwrap();
    assert_eq!(t.get(7).unwrap().position(), [0.1, 64.0, -0.1]);
    t.apply(&rel(7, [1, -4096, -5])).unwrap();
    // floor(0.1 * 4096) = 409; floor(-0.1 * 4096) = floor(-409.6) = -410.
    assert_eq!(
        t.get(7).unwrap().position(),
        [410.0 / 4096.0, 63.0, -415.0 / 4096.0]
    );
    // move_look / look.
    let w = W::new()
        .varint(7)
        .i16(0)
        .i16(1)
        .i16(0)
        .i8(-128)
        .i8(1)
        .bool(false)
        .raw(id::ENTITY_MOVE_LOOK);
    t.apply(&w).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position()[1], (63 * 4096 + 1) as f64 / 4096.0);
    assert_eq!(
        (e.yaw(), e.pitch(), e.on_ground()),
        (-180.0, 1.40625, false)
    );
    // Teleport sets the exact doubles.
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
    // Velocity divides in double.
    let w = W::new()
        .varint(7)
        .i16(-1)
        .i16(8000)
        .i16(0)
        .raw(id::ENTITY_VELOCITY);
    t.apply(&w).unwrap();
    assert_eq!(t.get(7).unwrap().velocity(), [-1.0 / 8000.0, 1.0, 0.0]);
    // Bare `entity` packet clears on_ground.
    t.apply(&W::new().varint(7).raw(id::ENTITY)).unwrap();
    assert!(!t.get(7).unwrap().on_ground());
}

#[test]
fn spawns_and_unknown_types() {
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 10, 2, [1.0, 2.0, 3.0], 0, [800, 0, -800]);
    let e = t.get(10).unwrap();
    assert_eq!(e.entity_type(), EntityType::Registry(2));
    assert_eq!(e.velocity(), [0.1, 0.0, -0.1]);
    let w = W::new()
        .varint(11)
        .uuid(1)
        .varint(5000)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .i8(0)
        .i8(0)
        .i32(0)
        .i16(0)
        .i16(0)
        .i16(0);
    assert_eq!(t.apply(&w.raw(id::SPAWN_ENTITY)), Ok(Applied::Ignored));
    // Player, orb, painting.
    let uuid = 0xAAu128 << 64 | 0x55;
    t.apply(&player_add(uuid, "Alice", true).raw(id::PLAYER_INFO))
        .unwrap();
    let w = W::new()
        .varint(12)
        .uuid(uuid)
        .f64(0.5)
        .f64(70.0)
        .f64(-0.5)
        .i8(32)
        .i8(0);
    t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    assert_eq!(t.player_name(12), Some("Alice"));
    assert_eq!(t.get(12).unwrap().yaw(), 45.0);
    let w = W::new().varint(13).f64(1.0).f64(2.0).f64(3.0).i16(17);
    t.apply(&w.raw(id::SPAWN_ENTITY_EXPERIENCE_ORB)).unwrap();
    assert_eq!(t.get(13).unwrap().entity_type(), EntityType::Registry(24));
    assert_eq!(t.get(13).unwrap().data(), 17);
    let pos = ((10i64 & 0x3FF_FFFF) << 38) | ((-5i64 & 0x3FF_FFFF) << 12) | (64 & 0xFFF);
    let w = W::new().varint(14).uuid(3).varint(4).i64(pos).u8(1);
    t.apply(&w.raw(id::SPAWN_ENTITY_PAINTING)).unwrap();
    // Hung on the block facing west (oracle attack_painting_* cases).
    assert_eq!(t.get(14).unwrap().position(), [10.96875, 64.5, -4.5]);
}

/// Every metadata serializer 0..=18.
#[test]
fn metadata_all_serializers() {
    let mut t = tracker(Config::default());
    spawn_living(&mut t, 7, 102, [0.0; 3], [0; 3]);
    let pos = ((1i64) << 38) | ((3i64) << 12) | 2;
    let w = W::new()
        .varint(7)
        .u8(0)
        .varint(0)
        .i8(0x22)
        .u8(1)
        .varint(1)
        .varint(300)
        .u8(8)
        .varint(2)
        .f32(12.5)
        .u8(9)
        .varint(3)
        .str("s")
        .u8(10)
        .varint(4)
        .str("{}")
        .u8(2)
        .varint(5)
        .bool(true)
        .str("{\"text\":\"N\"}")
        .u8(11)
        .varint(6)
        .bool(true)
        .varint(1)
        .i8(2)
        .u8(0)
        .u8(12)
        .varint(7)
        .bool(true)
        .u8(13)
        .varint(8)
        .f32(1.0)
        .f32(2.0)
        .f32(3.0)
        .u8(14)
        .varint(9)
        .i64(pos)
        .u8(15)
        .varint(10)
        .bool(true)
        .i64(pos)
        .u8(16)
        .varint(11)
        .varint(3)
        .u8(17)
        .varint(12)
        .bool(true)
        .uuid(9)
        .u8(18)
        .varint(13)
        .varint(1)
        .u8(19)
        .varint(14)
        .bytes(&[10, 0, 0, 0])
        .u8(20)
        .varint(15)
        .varint(3)
        .varint(1) // particle 3 (block) with a block state
        .u8(21)
        .varint(16)
        .varint(1)
        .varint(2)
        .varint(3)
        .u8(22)
        .varint(17)
        .varint(5)
        .u8(23)
        .varint(18)
        .varint(1)
        .u8(0xFF);
    assert_eq!(t.apply(&w.raw(id::ENTITY_METADATA)), Ok(Applied::Changed));
    let e = t.get(7).unwrap();
    let m = e.metadata();
    assert_eq!(m.len(), 19);
    assert_eq!(v1_16_5::flags(e), 0x22);
    assert_eq!(v1_16_5::health(e), Some(12.5));
    assert_eq!(v1_16_5::custom_name(e), Some("{\"text\":\"N\"}"));
    assert_eq!(m.get(1), Some(&MetaValue::VarInt(300)));
    assert_eq!(m.item(11).unwrap().unwrap().id, 1);
    assert_eq!(m.get(14), Some(&MetaValue::BlockPos([1, 2, 3])));
    assert_eq!(m.get(15), Some(&MetaValue::OptBlockPos(Some([1, 2, 3]))));
    assert_eq!(m.get(20), Some(&MetaValue::Particle(3)));
    assert_eq!(m.get(21), Some(&MetaValue::VillagerData([1, 2, 3])));
    assert_eq!(m.get(23), Some(&MetaValue::Pose(1)));
    // Unknown serializer: error, nothing applied.
    let w = W::new()
        .varint(7)
        .u8(8)
        .varint(2)
        .f32(1.0)
        .u8(30)
        .varint(99)
        .u8(0xFF);
    assert!(t.apply(&w.raw(id::ENTITY_METADATA)).is_err());
    assert_eq!(v1_16_5::health(t.get(7).unwrap()), Some(12.5));
}

fn item_meta(eid: i32, count: i8) -> ghast_protocol::RawPacket {
    W::new()
        .varint(eid)
        .u8(meta::ITEM)
        .varint(6)
        .bool(true)
        .varint(1)
        .i8(count)
        .u8(0)
        .u8(0xFF)
        .raw(id::ENTITY_METADATA)
}

/// One pickup event: `(collected, by_self, amount, item, removed)`.
type Picked = (i32, bool, Option<i32>, Option<(i32, i32)>, bool);

/// The pickup events of a packet stream.
fn pickups(t: &mut Tracker) -> Vec<Picked> {
    t.store_mut()
        .drain_events()
        .filter_map(|e| match e {
            ghast_entity::Event::PickedUp(p) => {
                Some((p.collected, p.by_self, p.amount, p.item, p.removed))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn pickup_events_carry_the_stack_and_the_collector() {
    let mut t = tracker(Config::default().with_events(true));
    spawn_object(&mut t, 10, 37, [0.0; 3], 1, [0; 3]);
    t.apply(&item_meta(10, 5)).unwrap();
    spawn_object(&mut t, 11, 2, [0.0; 3], 0, [0; 3]);
    spawn_living(&mut t, 12, 102, [0.0; 3], [0; 3]);
    let _ = pickups(&mut t);
    let collect =
        |e: i32, by: i32, n: i32| W::new().varint(e).varint(by).varint(n).raw(id::COLLECT);
    // Partial, by us: the item stays with 3.
    t.apply(&collect(10, SELF, 2)).unwrap();
    // The rest, by an unknown collector (the client's own player in vanilla).
    t.apply(&collect(10, 777, 3)).unwrap();
    // An arrow, by another entity.
    t.apply(&collect(11, 12, 1)).unwrap();
    // Unknown entity: nothing.
    t.apply(&collect(99, SELF, 1)).unwrap();
    assert_eq!(
        pickups(&mut t),
        [
            (10, true, Some(2), Some((1, 5)), false),
            (10, true, Some(3), Some((1, 3)), true),
            (11, false, Some(1), None, true),
        ]
    );
    // Events off: nothing queued, the state still changes.
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 10, 37, [0.0; 3], 1, [0; 3]);
    t.apply(&item_meta(10, 5)).unwrap();
    t.apply(&collect(10, SELF, 5)).unwrap();
    assert!(t.get(10).is_none() && pickups(&mut t).is_empty());
}

#[test]
fn pickup_shrinks_item_stacks() {
    for metadata in [true, false] {
        let mut t = tracker(Config::default().with_metadata(metadata));
        spawn_object(&mut t, 10, 37, [0.0; 3], 1, [0; 3]);
        t.apply(&item_meta(10, 5)).unwrap();
        assert_eq!(v1_16_5::item(t.get(10).unwrap()).unwrap().count, 5);
        let collect = |n: i32| W::new().varint(10).varint(SELF).varint(n).raw(id::COLLECT);
        t.apply(&collect(2)).unwrap();
        assert_eq!(v1_16_5::item(t.get(10).unwrap()).unwrap().count, 3);
        t.apply(&collect(3)).unwrap();
        assert!(t.get(10).is_none());
        // XP orbs and arrows go at once.
        spawn_object(&mut t, 11, 2, [0.0; 3], 0, [0; 3]);
        t.apply(&W::new().varint(11).varint(SELF).varint(1).raw(id::COLLECT))
            .unwrap();
        assert!(t.get(11).is_none());
        // Without metadata only item entities keep their stack.
        spawn_living(&mut t, 12, 102, [0.0; 3], [0; 3]);
        let w = W::new().varint(12).u8(8).varint(2).f32(5.0).u8(0xFF);
        t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
        assert_eq!(v1_16_5::health(t.get(12).unwrap()).is_some(), metadata);
    }
}

#[test]
fn passengers_leash_and_controlled_boat() {
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 20, 6, [0.0, 64.0, 0.0], 0, [0; 3]); // boat
    spawn_living(&mut t, 21, 59, [0.0; 3], [0; 3]); // pig
    let pass = |v: i32, ids: &[i32]| {
        let mut w = W::new().varint(v).varint(ids.len() as i32);
        for &i in ids {
            w = w.varint(i);
        }
        w.raw(id::SET_PASSENGERS)
    };
    t.apply(&pass(20, &[21])).unwrap();
    assert_eq!(t.get(20).unwrap().passengers(), &[21]);
    t.apply(&pass(20, &[SELF, 21])).unwrap();
    assert_eq!(t.get(20).unwrap().passengers(), &[SELF, 21]);
    assert_eq!(t.me().unwrap().vehicle(), Some(20));
    // The bot steers the boat: relative moves are ignored, teleports set the packet position
    // but not the rotation.
    assert_eq!(t.apply(&rel(20, [4096, 0, 0])), Ok(Applied::Ignored));
    assert_eq!(t.get(20).unwrap().position(), [0.0, 64.0, 0.0]);
    let w = W::new()
        .varint(20)
        .f64(5.0)
        .f64(64.0)
        .f64(1.0)
        .i8(64)
        .i8(0)
        .bool(true);
    t.apply(&w.raw(id::ENTITY_TELEPORT)).unwrap();
    assert_eq!(t.get(20).unwrap().position(), [5.0, 64.0, 1.0]);
    assert_eq!(t.get(20).unwrap().yaw(), 0.0);
    // Pig as first passenger: the boat moves normally again.
    t.apply(&pass(20, &[21, SELF])).unwrap();
    t.apply(&rel(20, [4096, 0, 0])).unwrap();
    assert_eq!(t.get(20).unwrap().position(), [6.0, 64.0, 1.0]);
    t.apply(&pass(20, &[])).unwrap();
    assert_eq!(t.me().unwrap().vehicle(), None);
    // Leash: holder id, 0 = none.
    t.apply(&W::new().i32(21).i32(SELF).raw(id::ATTACH_ENTITY))
        .unwrap();
    assert_eq!(t.get(21).unwrap().leash_holder(), Some(SELF));
    t.apply(&W::new().i32(21).i32(0).raw(id::ATTACH_ENTITY))
        .unwrap();
    assert_eq!(t.get(21).unwrap().leash_holder(), None);
}

#[test]
fn equipment_list_and_effects() {
    let mut t = tracker(Config::default());
    spawn_living(&mut t, 7, 102, [0.0; 3], [0; 3]);
    // main hand (0, more follow), head (5, last).
    let w = W::new()
        .varint(7)
        .u8(0x80)
        .bool(true)
        .varint(600)
        .i8(1)
        .u8(0)
        .u8(5)
        .bool(true)
        .varint(601)
        .i8(1)
        .u8(0);
    t.apply(&w.raw(id::ENTITY_EQUIPMENT)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(
        (e.equipment(0).unwrap().id, e.equipment(5).unwrap().id),
        (600, 601)
    );
    assert!(e.equipment(1).is_none());
    let w = W::new().varint(7).i8(1).i8(1).varint(100).i8(6);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    assert_eq!(t.get(7).unwrap().effect(1).unwrap().flags, 6);
}

fn respawn(name: &str) -> ghast_protocol::RawPacket {
    respawn_keeping(name, true)
}

fn respawn_keeping(name: &str, attributes: bool) -> ghast_protocol::RawPacket {
    W::new()
        .bytes(&[10, 0, 0, 0])
        .str(name)
        .i64(0)
        .u8(0)
        .u8(0xFF)
        .bool(false)
        .bool(false)
        .bool(attributes)
        .raw(id::RESPAWN)
}

/// A respawn makes a new player with the default attributes, unless the packet keeps the old
/// one's.
#[test]
fn a_respawn_resets_the_maximum_health() {
    let mut t = tracker(Config::default().with_max_health(true));
    for world in ["minecraft:overworld", "minecraft:the_nether"] {
        let w = W::new().varint(SELF).i32(1);
        let w = w.str("minecraft:generic.max_health").f64(30.0);
        let w = w.varint(1).uuid(1).f64(10.0).i8(0);
        t.apply(&w.raw(id::ENTITY_UPDATE_ATTRIBUTES)).unwrap();
        for (keep, health) in [(true, 40.0), (false, 20.0), (true, 20.0)] {
            t.apply(&respawn_keeping(world, keep)).unwrap();
            let me = t.me().unwrap();
            assert_eq!(me.max_health(), Some(health), "{world} {keep}");
        }
    }
}

#[test]
fn respawn_rules() {
    let mut t = tracker(Config::default());
    spawn_living(&mut t, 7, 102, [0.0; 3], [0; 3]);
    let w = W::new().varint(SELF).i8(1).i8(1).varint(100).i8(0);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let w = W::new().varint(SELF).u8(0).varint(0).i8(2).u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    t.apply(&respawn("minecraft:overworld")).unwrap();
    assert!(t.get(7).is_some());
    let me = t.me().unwrap();
    assert!(me.effects().is_empty());
    assert_eq!(
        me.metadata().byte(0),
        Some(2),
        "1.16 copies the player's metadata"
    );
    t.apply(&respawn("minecraft:the_nether")).unwrap();
    assert!(t.get(7).is_none());
}

#[test]
fn class_item_and_box() {
    use ghast_entity::EntityClass;
    let mut t = tracker(Config::default().with_metadata(false));
    spawn_living(&mut t, 7, 102, [1.0, 64.0, 1.0], [0; 3]);
    spawn_object(&mut t, 8, 37, [0.0; 3], 1, [0; 3]);
    spawn_object(&mut t, 9, 6, [0.0; 3], 0, [0; 3]);
    t.apply(&item_meta(8, 3)).unwrap();
    assert_eq!(t.get(7).unwrap().class(), EntityClass::Mob);
    assert_eq!(t.get(8).unwrap().class(), EntityClass::Item);
    assert_eq!(t.get(8).unwrap().item().unwrap().count, 3);
    assert_eq!(t.get(9).unwrap().class(), EntityClass::Object);
    assert_eq!(t.get(7).unwrap().size(), Some((0.6, 1.95)));
    let b = t.get(7).unwrap().bounding_box().unwrap();
    assert_eq!(b[1], 64.0);
    assert!((b[0] - 0.7).abs() < 1e-6 && (b[4] - 65.95).abs() < 1e-6);
    // Metadata off: variants need metadata, so this tracker keeps the adult size.
    let mut t = tracker(Config::default());
    spawn_living(&mut t, 7, 102, [0.0; 3], [0; 3]);
    let baby = W::new().varint(7).u8(15).varint(7).bool(true).u8(0xFF);
    t.apply(&baby.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(
        t.get(7).unwrap().size(),
        Some((0.3, 0.975)),
        "1.16 baby zombie"
    );
    // Slime size 3, small armor stand, crouching / swimming player.
    spawn_living(&mut t, 8, 75, [0.0; 3], [0; 3]);
    t.apply(
        &W::new()
            .varint(8)
            .u8(15)
            .varint(1)
            .varint(3)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    let s3 = ghast_data::v1_16_5::slime_dimensions(3);
    assert_eq!(t.get(8).unwrap().size(), Some((s3.width, s3.height)));
    spawn_object(&mut t, 9, 1, [0.0; 3], 0, [0; 3]);
    t.apply(
        &W::new()
            .varint(9)
            .u8(14)
            .varint(0)
            .i8(1)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    assert_eq!(t.get(9).unwrap().size(), Some((0.25, 0.9875)));
    let w = W::new()
        .varint(12)
        .uuid(5)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .i8(0)
        .i8(0);
    t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    assert_eq!(t.get(12).unwrap().size(), Some((0.6, 1.8)));
    t.apply(
        &W::new()
            .varint(12)
            .u8(6)
            .varint(18)
            .varint(5)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    assert_eq!(t.get(12).unwrap().size(), Some((0.6, 1.5)), "crouching");
    t.apply(
        &W::new()
            .varint(12)
            .u8(6)
            .varint(18)
            .varint(3)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    assert_eq!(t.get(12).unwrap().size(), Some((0.6, 0.6)), "swimming");
    // Paintings have no box from the size table: theirs comes from the facing (west, a 1x1
    // motive: one pixel thick along x).
    let pos = ((10i64 & 0x3FF_FFFF) << 38) | ((-5i64 & 0x3FF_FFFF) << 12) | (64 & 0xFFF);
    t.apply(
        &W::new()
            .varint(14)
            .uuid(3)
            .varint(4)
            .i64(pos)
            .u8(1)
            .raw(id::SPAWN_ENTITY_PAINTING),
    )
    .unwrap();
    assert_eq!(
        t.get(14).unwrap().bounding_box(),
        Some([10.9375, 64.0, -5.0, 11.0, 65.0, -4.0])
    );
    assert_eq!(t.near([10.96875, 64.5, -4.5], 0.5).count(), 1);
}

/// The death event (`entity_status` 3) sets the health to 0 (dead while the body stays).
#[test]
fn death_event_ends_alive() {
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let mut t = tracker(config);
        spawn_living(&mut t, 7, 102, [0.0, 64.0, 0.0], [0; 3]);
        assert!(t.get(7).unwrap().is_alive());
        t.apply(&W::new().i32(7).i8(2).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(t.get(7).unwrap().is_alive());
        t.apply(&W::new().i32(7).i8(3).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(!t.get(7).unwrap().is_alive());
    }
}

/// The 1.16.5 client view: the drawn position and box are the client view's (3-step
/// interpolation of living entities), the clocks stamp the server's moves and the hurt
/// statuses (44: sweet berry bush).
#[test]
fn client_view_drawn_position() {
    let mut t = tracker(Config::default().with_client_motion(true));
    assert!(t.tracks_client_motion());
    t.store_mut().set_tick(3);
    spawn_living(&mut t, 7, 102, [0.5, 64.0, 0.5], [0; 3]);
    t.store_mut().set_tick(4);
    t.apply(&rel(7, [4096 * 3, 0, 0])).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position()[0], 3.5);
    assert_eq!(e.drawn_position()[0], 0.5);
    assert_eq!(e.estimated_velocity(), Some([3.0, 0.0, 0.0]));
    t.tick_client(|_, _| true);
    let e = t.get(7).unwrap();
    assert_eq!(e.drawn_position()[0], 1.5);
    assert_eq!(Some(e.drawn_position()), t.client_position(7));
    assert_eq!(e.drawn_bounding_box(), t.client_box(7));
    assert_ne!(e.drawn_bounding_box(), e.bounding_box());
    t.store_mut().set_tick(9);
    let w = W::new().i32(7).i8(44);
    t.apply(&w.raw(id::ENTITY_STATUS)).unwrap();
    assert_eq!(t.get(7).unwrap().last_hurt_tick(), Some(9));
}

/// Typed metadata: the baby flag (the boolean at 15, 16 for piglins; other types use 15 for
/// other things), an item frame's item (index 7, kept without metadata tracking too) and the
/// custom name's chat JSON as text.
#[test]
fn baby_frame_item_and_name() {
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let full = config.metadata;
        let mut t = tracker(config);
        let flag = |eid: i32, idx: u8| {
            W::new()
                .varint(eid)
                .u8(idx)
                .varint(7)
                .bool(true)
                .u8(meta::CUSTOM_NAME)
                .varint(5)
                .bool(true)
                .str(r#"{"text":"Ti","extra":[{"text":"ny"}]}"#)
                .u8(0xFF)
                .raw(id::ENTITY_METADATA)
        };
        // A zombie (102), a piglin (60) and a guardian (31, whose boolean at 15 is "moving").
        for (eid, ty, idx) in [(7, 102, 15), (8, 60, 16), (9, 31, 15)] {
            spawn_living(&mut t, eid, ty, [0.0; 3], [0; 3]);
            assert!(!t.get(eid).unwrap().is_baby());
            t.apply(&flag(eid, idx)).unwrap();
        }
        for (eid, baby) in [(7, full), (8, full), (9, false)] {
            let e = t.get(eid).unwrap();
            assert_eq!((v1_16_5::is_baby(e), e.is_baby()), (baby, baby), "{eid}");
        }
        let name = t.get(7).unwrap().custom_name_text();
        assert_eq!(name.as_deref(), full.then_some("Tiny"));
        // An item frame (38) holding 5 of item 1.
        spawn_object(&mut t, 12, 38, [0.5, 64.5, 0.5], 0, [0; 3]);
        assert!(v1_16_5::frame_item(t.get(12).unwrap()).is_none());
        t.apply(&item_meta(12, 5)).unwrap();
        assert_eq!(v1_16_5::frame_item(t.get(12).unwrap()).unwrap().count, 5);
        assert!(v1_16_5::frame_item(t.get(7).unwrap()).is_none());
    }
}

/// The item frame's tracked-data indices as the 1.16.5 jar registers them: `Entity` registers
/// seven entries (0 – 6: flags, air, custom name, name visible, silent, no gravity, pose),
/// `AbstractDecorationEntity` none, then `ItemFrameEntity` its `ITEM_STACK` (7) and `ROTATION`
/// (8, an integer). The literal numbers pin the constants, and one packet carries both.
#[test]
fn frame_metadata_indices_match_the_jar() {
    assert_eq!((meta::FRAME_ITEM, meta::FRAME_ROTATION), (7, 8));
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 12, 38, [0.5, 64.5, 0.5], 3, [0; 3]);
    let w = W::new()
        .varint(12)
        .u8(7) // item stack (serializer 6): present, item 1 x2, no tag
        .varint(6)
        .bool(true)
        .varint(1)
        .i8(2)
        .u8(0)
        .u8(8) // rotation (serializer 1, VarInt)
        .varint(1)
        .varint(3)
        .u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let e = t.get(12).unwrap();
    let item = v1_16_5::frame_item(e).unwrap();
    assert_eq!((item.id, item.count), (1, 2));
    assert_eq!(e.metadata().get(8), Some(&MetaValue::VarInt(3)));
    // An emptied frame (no stack present) has no item.
    let w = W::new().varint(12).u8(7).varint(6).bool(false).u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert!(v1_16_5::frame_item(t.get(12).unwrap()).is_none());
}

/// The map a 1.16.5 item frame shows: a framed `filled_map` (733) and its `map` tag
/// (`FilledMapItem.getMapId`: 0 without the tag, any number type), nothing for other items and
/// an empty frame; the rotation entry. The stack is kept without metadata tracking too.
#[test]
fn framed_map_id() {
    // Root compound "" { <ty> "map": <payload> }.
    let tag = |ty: u8, payload: &[u8]| {
        let mut b = vec![10, 0, 0, ty, 0, 3, b'm', b'a', b'p'];
        b.extend_from_slice(payload);
        b.push(0);
        b
    };
    let stack = |item: i32, nbt: &[u8]| {
        W::new()
            .varint(12)
            .u8(7)
            .varint(6)
            .bool(true)
            .varint(item)
            .i8(1)
            .bytes(nbt)
            .u8(0xFF)
            .raw(id::ENTITY_METADATA)
    };
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let full = config.metadata;
        let mut t = tracker(config);
        spawn_object(&mut t, 12, 38, [0.5, 64.5, 0.5], 3, [0; 3]);
        let e = t.get(12).unwrap();
        assert_eq!((e.framed_map(), e.frame_facing()), (None, Some(3)));
        t.apply(&stack(733, &tag(3, &42_i32.to_be_bytes())))
            .unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), Some(42));
        // Another map, its id as a short.
        t.apply(&stack(733, &tag(2, &7_i16.to_be_bytes()))).unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), Some(7));
        // A filled map without a tag is map 0; a string "map" is not a number.
        t.apply(&stack(733, &[0])).unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), Some(0));
        t.apply(&stack(733, &tag(8, &[0, 1, b'5']))).unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), Some(0));
        // Another item with a map tag is no map.
        t.apply(&stack(1, &tag(3, &42_i32.to_be_bytes()))).unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), None);
        // Emptied.
        let w = W::new().varint(12).u8(7).varint(6).bool(false).u8(0xFF);
        t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
        assert_eq!(t.get(12).unwrap().framed_map(), None);
        // Rotation 6 (with metadata tracking).
        let w = W::new().varint(12).u8(8).varint(1).varint(6).u8(0xFF);
        t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
        assert_eq!(t.get(12).unwrap().frame_rotation(), full.then_some(6));
    }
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
        t.apply(&respawn("minecraft:overworld")).unwrap();
        assert!(t.me().unwrap().is_alive(), "metadata {keep}: same world");
        t.apply(&die()).unwrap();
        t.apply(&respawn("minecraft:the_nether")).unwrap();
        assert!(t.me().unwrap().is_alive(), "metadata {keep}: other world");
    }
    let mut t = tracker(Config::default());
    t.apply(&W::new().i32(SELF).i8(3).raw(id::ENTITY_STATUS))
        .unwrap();
    t.apply(
        &W::new()
            .varint(SELF)
            .u8(8)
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
    for id in [20, 21, 22] {
        spawn_living(&mut t, id, 65, [0.0; 3], [0; 3]);
    }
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

/// A pickup of the bot itself (no real server sends one) leaves it in the client view too.
#[test]
fn collecting_the_bot_changes_nothing() {
    let mut t = tracker(Config::default().with_client_motion(true));
    spawn_living(&mut t, 7, 102, [0.0; 3], [0; 3]);
    assert!(t.client_tick_rank(SELF).is_some());
    let w = W::new().varint(SELF).varint(7).varint(1);
    t.apply(&w.raw(id::COLLECT)).unwrap();
    assert!(t.me().is_some());
    assert!(t.client_tick_rank(SELF).is_some());
}

/// A player that is not in the tab list has no client entity, nor that of the entity whose id
/// it takes over.
#[test]
fn an_unlisted_player_does_not_move_like_the_last_entity() {
    let mut t = tracker(Config::default().with_client_motion(true));
    spawn_living(&mut t, 7, 102, [1.0, 64.0, 1.0], [0; 3]);
    assert!(t.client_position(7).is_some());
    let w = W::new().varint(7).uuid(99);
    let w = w.f64(50.0).f64(64.0).f64(50.0).i8(0).i8(0);
    t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    assert_eq!(t.get(7).unwrap().position(), [50.0, 64.0, 50.0]);
    assert_eq!(t.client_position(7), None);
}

/// Counts no real server sends do not panic.
#[test]
fn collecting_from_a_negative_stack() {
    let mut t = tracker(Config::default());
    spawn_object(&mut t, 10, 37, [0.0; 3], 0, [0; 3]);
    let item = W::new().bool(true).varint(1).i8(-128).u8(0);
    let w = W::new().varint(10).u8(7).varint(6).bytes(&item.0).u8(0xFF);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(v1_16_5::item(t.get(10).unwrap()).unwrap().count, -128);
    let w = W::new().varint(10).varint(SELF).varint(i32::MAX);
    t.apply(&w.raw(id::COLLECT)).unwrap();
    assert!(t.get(10).is_none());
}
