//! 1.8 known-answer tests: every packet type, hand-built bodies in the vanilla layout.

mod common;

use common::{W, player_add};
use ghast_entity::v1_8::{self, Tracker, meta};
use ghast_entity::{Applied, Config, EntityType, Event, MetaValue};
use ghast_protocol::v1_8::play::clientbound::id;
use uuid::Uuid;

const SELF: i32 = 1;

fn tracker(config: Config) -> Tracker {
    let mut t = Tracker::new(config);
    let login = W::new()
        .i32(SELF)
        .u8(0)
        .i8(0)
        .u8(2)
        .u8(20)
        .str("default")
        .bool(false);
    assert_eq!(t.apply(&login.raw(id::LOGIN)), Ok(Applied::Changed));
    t
}

fn events() -> Config {
    Config::default().with_events(true)
}

/// Zombie (54) at fixed (x, y, z), velocity (vx, vy, vz), with a metadata list.
fn spawn_zombie(t: &mut Tracker, eid: i32, x: i32, y: i32, z: i32, v: [i16; 3], meta: W) {
    let w = W::new()
        .varint(eid)
        .u8(54)
        .i32(x)
        .i32(y)
        .i32(z)
        .i8(64)
        .i8(-32)
        .i8(-128)
        .i16(v[0])
        .i16(v[1])
        .i16(v[2])
        .bytes(&meta.0);
    assert_eq!(
        t.apply(&w.raw(id::SPAWN_ENTITY_LIVING)),
        Ok(Applied::Changed)
    );
}

fn no_meta() -> W {
    W::new().u8(0x7F)
}

#[test]
fn mob_spawn_moves_and_teleport() {
    let mut t = tracker(events());
    spawn_zombie(
        &mut t,
        7,
        100 * 32 + 5,
        64 * 32,
        -3 * 32 - 1,
        [1, -8000, 3],
        no_meta(),
    );
    let e = t.get(7).unwrap();
    assert_eq!(e.entity_type(), EntityType::LegacyMob(54));
    assert_eq!(e.position(), [100.15625, 64.0, -3.03125]);
    assert_eq!(e.fixed_position(), [3205, 2048, -97]);
    assert_eq!((e.yaw(), e.pitch(), e.head_yaw()), (90.0, -45.0, -180.0));
    // Mob spawn velocity is divided in float, then widened.
    assert_eq!(e.velocity()[0], f64::from(1.0f32 / 8000.0));
    assert_ne!(e.velocity()[0], 1.0 / 8000.0);
    assert_eq!(e.velocity()[1], -1.0);
    assert_eq!(v1_8::info(e.entity_type()).unwrap().name, "Zombie");

    // rel_entity_move: deltas in 1/32 added to the fixed position.
    let w = W::new().varint(7).i8(127).i8(-128).i8(1).bool(true);
    assert_eq!(t.apply(&w.raw(id::REL_ENTITY_MOVE)), Ok(Applied::Changed));
    let e = t.get(7).unwrap();
    assert_eq!(e.fixed_position(), [3332, 1920, -96]);
    assert_eq!(e.position(), [104.125, 60.0, -3.0]);
    assert!(e.on_ground());
    assert_eq!(e.yaw(), 90.0, "no rotation in a pure move");

    // entity_move_look and entity_look.
    let w = W::new()
        .varint(7)
        .i8(-1)
        .i8(0)
        .i8(0)
        .i8(1)
        .i8(2)
        .bool(false);
    t.apply(&w.raw(id::ENTITY_MOVE_LOOK)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position()[0], 3331.0 / 32.0);
    assert_eq!((e.yaw(), e.pitch()), (1.40625, 2.8125));
    let w = W::new().varint(7).i8(-64).i8(0).bool(true);
    t.apply(&w.raw(id::ENTITY_LOOK)).unwrap();
    assert_eq!(t.get(7).unwrap().yaw(), -90.0);
    assert!(t.get(7).unwrap().on_ground());

    // The bare `entity` packet goes through the same handler and clears on_ground.
    t.apply(&W::new().varint(7).raw(id::ENTITY)).unwrap();
    assert!(!t.get(7).unwrap().on_ground());

    // Teleport sets the fixed position absolutely.
    let w = W::new()
        .varint(7)
        .i32(-1)
        .i32(2)
        .i32(-33)
        .i8(0)
        .i8(0)
        .bool(true);
    t.apply(&w.raw(id::ENTITY_TELEPORT)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position(), [-0.03125, 0.0625, -1.03125]);

    // Velocity packet divides in double.
    let w = W::new().varint(7).i16(1).i16(0).i16(-1);
    t.apply(&w.raw(id::ENTITY_VELOCITY)).unwrap();
    assert_eq!(
        t.get(7).unwrap().velocity(),
        [1.0 / 8000.0, 0.0, -1.0 / 8000.0]
    );

    // Head rotation.
    t.apply(&W::new().varint(7).i8(32).raw(id::ENTITY_HEAD_ROTATION))
        .unwrap();
    assert_eq!(t.get(7).unwrap().head_yaw(), 45.0);

    // Moves for unknown ids are ignored.
    let w = W::new().varint(99).i8(1).i8(1).i8(1).bool(true);
    assert_eq!(t.apply(&w.raw(id::REL_ENTITY_MOVE)), Ok(Applied::Ignored));

    let ev: Vec<Event> = t.store_mut().drain_events().collect();
    assert!(ev.contains(&Event::Spawned(7)));
    assert!(ev.iter().filter(|e| **e == Event::Moved(7)).count() >= 5);
}

#[test]
fn unknown_and_abstract_mobs_spawn_nothing() {
    let mut t = tracker(Config::default());
    for ty in [48u8, 49, 200] {
        let w = W::new()
            .varint(5)
            .u8(ty)
            .i32(0)
            .i32(0)
            .i32(0)
            .i8(0)
            .i8(0)
            .i8(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .u8(0x7F);
        assert_eq!(
            t.apply(&w.raw(id::SPAWN_ENTITY_LIVING)),
            Ok(Applied::Ignored)
        );
    }
    assert!(t.get(5).is_none());
}

#[test]
fn object_velocity_only_when_data_positive() {
    let mut t = tracker(Config::default());
    // Arrow (60) with data 3 (> 0): velocity present.
    let w = W::new()
        .varint(10)
        .i8(60)
        .i32(32)
        .i32(64)
        .i32(96)
        .i8(0)
        .i8(64)
        .i32(3)
        .i16(800)
        .i16(-800)
        .i16(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    let e = t.get(10).unwrap();
    assert_eq!(e.position(), [1.0, 2.0, 3.0]);
    assert_eq!(e.velocity(), [0.1, -0.1, 0.0]);
    assert_eq!(e.data(), 3);
    assert_eq!(e.yaw(), 90.0);
    // Falling block (70) with a negative data value: no velocity on the wire.
    let w = W::new()
        .varint(11)
        .i8(70)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(-5);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    assert_eq!(t.get(11).unwrap().velocity(), [0.0; 3]);
    assert_eq!(t.get(11).unwrap().data(), -5);
    // Item (2), data 0: no velocity.
    let w = W::new()
        .varint(12)
        .i8(2)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    assert_eq!(
        t.get(12).unwrap().entity_type(),
        EntityType::LegacyObject(2)
    );
    // Unknown object id: nothing.
    let w = W::new()
        .varint(13)
        .i8(42)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(0);
    assert_eq!(t.apply(&w.raw(id::SPAWN_ENTITY)), Ok(Applied::Ignored));
    assert!(t.get(13).is_none());
}

#[test]
fn players_orbs_paintings_and_tab_list() {
    let mut t = tracker(Config::default());
    let uuid = 0x1234_5678_9abc_def0_1122_3344_5566_7788u128;
    t.apply(&player_add(uuid, "Bob", true).raw(id::PLAYER_INFO))
        .unwrap();
    let w = W::new()
        .varint(20)
        .uuid(uuid)
        .i32(16)
        .i32(32)
        .i32(48)
        .i8(0)
        .i8(0)
        .i16(276) // diamond sword in hand
        .u8(0x00) // flags byte entry: type 0, index 0
        .i8(0x02)
        .u8(0x7F);
    t.apply(&w.raw(id::NAMED_ENTITY_SPAWN)).unwrap();
    let e = t.get(20).unwrap();
    assert!(e.is_player());
    assert_eq!(e.uuid(), Uuid::from_u128(uuid));
    assert_eq!(e.position(), [0.5, 1.0, 1.5]);
    assert_eq!(e.equipment(0).unwrap().id, 276);
    assert_eq!(v1_8::flags(e), 0x02);
    assert_eq!(t.player_name(20), Some("Bob"));
    let info = t.player_info(&Uuid::from_u128(uuid)).unwrap();
    assert_eq!((info.game_mode, info.ping), (1, 42));
    assert_eq!(info.display_name.as_deref(), Some("{\"text\":\"Bob\"}"));
    // Latency, game mode, display name, remove.
    let w = W::new().varint(2).varint(1).uuid(uuid).varint(150);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    let w = W::new().varint(1).varint(1).uuid(uuid).varint(3);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    let w = W::new().varint(3).varint(1).uuid(uuid).bool(false);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    let info = t.player_info(&Uuid::from_u128(uuid)).unwrap();
    assert_eq!(
        (info.game_mode, info.ping, info.display_name.clone()),
        (3, 150, None)
    );
    let w = W::new().varint(4).varint(1).uuid(uuid);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    assert!(t.player_info(&Uuid::from_u128(uuid)).is_none());
    assert_eq!(t.player_name(20), None);

    let w = W::new().varint(21).i32(-32).i32(0).i32(16).i16(7);
    t.apply(&w.raw(id::SPAWN_ENTITY_EXPERIENCE_ORB)).unwrap();
    let e = t.get(21).unwrap();
    assert_eq!(
        (e.entity_type(), e.position(), e.data()),
        (EntityType::ExperienceOrb, [-1.0, 0.0, 0.5], 7)
    );

    let pos = ((10i64 & 0x3FF_FFFF) << 38) | ((64i64 & 0xFFF) << 26) | (-5i64 & 0x3FF_FFFF);
    let w = W::new().varint(22).str("Kebab").i64(pos).u8(2);
    t.apply(&w.raw(id::SPAWN_ENTITY_PAINTING)).unwrap();
    let e = t.get(22).unwrap();
    // Where the client hangs it: the block's centre, 0.46875 towards its back (facing north),
    // and its box from the 16 x 16 motive (oracle: attack_painting_* cases).
    assert_eq!(
        (e.entity_type(), e.position(), e.data()),
        (EntityType::Painting, [10.5, 64.5, -4.03125], 2)
    );
    assert_eq!(
        e.bounding_box(),
        Some([10.0, 64.0, -4.0625, 11.0, 65.0, -4.0])
    );

    // Lightning is not tracked by id.
    let w = W::new().varint(23).i8(1).i32(0).i32(0).i32(0);
    assert_eq!(
        t.apply(&w.raw(id::SPAWN_ENTITY_WEATHER)),
        Ok(Applied::Ignored)
    );
}

#[test]
fn metadata_equipment_effects() {
    let mut t = tracker(Config::default());
    // Spawn with flags (byte), health (float idx 6), custom name (string idx 2).
    let meta_list = W::new()
        .u8(0) // byte 0
        .i8(0x01)
        .u8((3 << 5) | 6)
        .f32(20.0)
        .u8((4 << 5) | 2)
        .str("Grumm")
        .u8(0x7F);
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], meta_list);
    let e = t.get(7).unwrap();
    assert_eq!(v1_8::health(e), Some(20.0));
    assert_eq!(v1_8::custom_name(e), Some("Grumm"));
    assert_eq!(v1_8::flags(e), 1);
    // Update: health, a short (air), an item, block pos and rotation entries.
    let w = W::new()
        .varint(7)
        .u8((3 << 5) | 6)
        .f32(3.5)
        .u8((1 << 5) | 1)
        .i16(300)
        .u8((5 << 5) | 10)
        .i16(264)
        .i8(3)
        .i16(0)
        .u8(0) // no NBT
        .u8((6 << 5) | 11)
        .i32(1)
        .i32(2)
        .i32(3)
        .u8((7 << 5) | 12)
        .f32(1.0)
        .f32(2.0)
        .f32(3.0)
        .u8((2 << 5) | 13)
        .i32(-7)
        .u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let e = t.get(7).unwrap();
    let m = e.metadata();
    assert_eq!(v1_8::health(e), Some(3.5));
    assert_eq!(m.get(meta::AIR), Some(&MetaValue::Short(300)));
    assert_eq!(m.item(10).unwrap().unwrap().count, 3);
    assert_eq!(m.get(11), Some(&MetaValue::BlockPos([1, 2, 3])));
    assert_eq!(m.get(12), Some(&MetaValue::Rotation([1.0, 2.0, 3.0])));
    assert_eq!(m.get(13), Some(&MetaValue::Int(-7)));
    assert_eq!(m.len(), 8, "updates overwrite in place");
    // A truncated metadata packet errors and changes nothing.
    let w = W::new()
        .varint(7)
        .u8((3 << 5) | 6)
        .f32(1.0)
        .u8((3 << 5) | 7);
    assert!(t.apply(&w.raw(id::ENTITY_METADATA)).is_err());
    assert_eq!(v1_8::health(t.get(7).unwrap()), Some(3.5));

    // Equipment: helmet (slot 4) with NBT; slot 5 is out of range in 1.8.
    let nbt = [10u8, 0, 0, 1, 0, 1, b'a', 5, 0]; // compound "" { byte "a" = 5 }
    let w = W::new().varint(7).i16(4).i16(298).i8(1).i16(0).bytes(&nbt);
    t.apply(&w.raw(id::ENTITY_EQUIPMENT)).unwrap();
    let it = t.get(7).unwrap().equipment(4).unwrap();
    assert_eq!((it.id, it.nbt.as_deref()), (298, Some(&nbt[..])));
    let w = W::new().varint(7).i16(5).i16(298).i8(1).i16(0).u8(0);
    assert_eq!(t.apply(&w.raw(id::ENTITY_EQUIPMENT)), Ok(Applied::Ignored));

    // Effects: add, overwrite, remove.
    let w = W::new().varint(7).i8(1).i8(0).varint(600).bool(true);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let w = W::new().varint(7).i8(1).i8(2).varint(100).bool(false);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let w = W::new().varint(7).i8(8).i8(0).varint(20).bool(false);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.effects().len(), 2);
    assert_eq!(e.effect(1).unwrap().amplifier, 2);
    t.apply(&W::new().varint(7).i8(1).raw(id::REMOVE_ENTITY_EFFECT))
        .unwrap();
    assert!(t.get(7).unwrap().effect(1).is_none());
    assert!(t.get(7).unwrap().effect(8).is_some());

    // The amplifier is the packet's byte, read signed.
    for (sent, want) in [(127u8, 127), (128, -128), (255, -1)] {
        let w = W::new().varint(7).i8(8).i8(sent as i8).varint(20);
        t.apply(&w.bool(false).raw(id::ENTITY_EFFECT)).unwrap();
        let e = t.get(7).unwrap().effect(8).unwrap();
        assert_eq!(e.amplifier, want, "{sent}");
    }
}

#[test]
fn riding_leash_collect_destroy() {
    let mut t = tracker(events());
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], no_meta());
    spawn_zombie(&mut t, 8, 0, 0, 0, [0; 3], no_meta());
    let boat = W::new()
        .varint(9)
        .i8(1)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(0);
    t.apply(&boat.raw(id::SPAWN_ENTITY)).unwrap();
    let attach =
        |e: i32, v: i32, leash: u8| W::new().i32(e).i32(v).u8(leash).raw(id::ATTACH_ENTITY);
    t.apply(&attach(7, 9, 0)).unwrap();
    assert_eq!(t.get(7).unwrap().vehicle(), Some(9));
    assert_eq!(t.get(9).unwrap().passengers(), &[7]);
    // The bot boards the same boat: 1.8 has one rider per vehicle.
    t.apply(&attach(SELF, 9, 0)).unwrap();
    assert_eq!(t.get(9).unwrap().passengers(), &[SELF]);
    assert_eq!(t.me().unwrap().vehicle(), Some(9));
    assert_eq!(t.get(7).unwrap().vehicle(), None);
    // An unknown vehicle id dismounts.
    t.apply(&attach(SELF, 12345, 0)).unwrap();
    assert_eq!(t.me().unwrap().vehicle(), None);
    // Leash.
    t.apply(&attach(8, SELF, 1)).unwrap();
    assert_eq!(t.get(8).unwrap().leash_holder(), Some(SELF));
    t.apply(&attach(8, -1, 1)).unwrap();
    assert_eq!(t.get(8).unwrap().leash_holder(), None);

    // Collect removes the collected entity.
    t.apply(&W::new().varint(8).varint(SELF).raw(id::COLLECT))
        .unwrap();
    assert!(t.get(8).is_none());
    // Destroy several (one unknown).
    let w = W::new().varint(3).varint(7).varint(9).varint(555);
    assert_eq!(t.apply(&w.raw(id::ENTITY_DESTROY)), Ok(Applied::Changed));
    assert_eq!(t.iter().count(), 0);
    let ev: Vec<Event> = t.store_mut().drain_events().collect();
    assert!(ev.contains(&Event::Collected {
        collected: 8,
        collector: SELF
    }));
    assert!(ev.contains(&Event::Removed {
        id: 9,
        ty: EntityType::LegacyObject(1)
    }));
}

#[test]
fn spawn_replaces_and_self_is_not_moved() {
    let mut t = tracker(Config::default());
    spawn_zombie(&mut t, 7, 32, 0, 0, [0; 3], no_meta());
    let w = W::new()
        .varint(7)
        .i8(2)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    assert_eq!(t.get(7).unwrap().entity_type(), EntityType::LegacyObject(2));
    // Movement for the bot's own id is ignored (the client owns its position).
    let w = W::new().varint(SELF).i8(10).i8(10).i8(10).bool(true);
    assert_eq!(t.apply(&w.raw(id::REL_ENTITY_MOVE)), Ok(Applied::Ignored));
    assert_eq!(t.me().unwrap().position(), [0.0; 3]);
    // ... but its effects are tracked.
    let w = W::new().varint(SELF).i8(1).i8(1).varint(200).bool(false);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    assert_eq!(t.me().unwrap().effect(1).unwrap().amplifier, 1);
}

#[test]
fn respawn_and_login() {
    let mut t = tracker(Config::default());
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], no_meta());
    let w = W::new().varint(SELF).i8(1).i8(1).varint(200).bool(false);
    t.apply(&w.raw(id::ENTITY_EFFECT)).unwrap();
    let respawn = |dim: i32| {
        W::new()
            .i32(dim)
            .u8(0)
            .u8(0)
            .str("default")
            .raw(id::RESPAWN)
    };
    t.apply(&respawn(0)).unwrap();
    assert!(t.get(7).is_some(), "same dimension keeps entities");
    assert!(t.me().unwrap().effects().is_empty(), "new player entity");
    t.apply(&respawn(-1)).unwrap();
    assert!(t.get(7).is_none());
    assert_eq!(t.self_id(), Some(SELF));
    let login = W::new()
        .i32(77)
        .u8(0)
        .i8(0)
        .u8(2)
        .u8(20)
        .str("default")
        .bool(false);
    t.apply(&login.raw(id::LOGIN)).unwrap();
    assert_eq!(t.self_id(), Some(77));
    assert!(t.get(SELF).is_none());
}

#[test]
fn config_filters_packets() {
    let t = Tracker::new(
        Config::default()
            .with_metadata(false)
            .with_equipment(false)
            .with_effects(false)
            .with_player_list(false)
            .with_events(false)
            .with_skins(false),
    );
    assert!(t.wants(id::REL_ENTITY_MOVE));
    // (For the boxes and the item stacks.)
    assert!(t.wants(id::ENTITY_METADATA));
    assert!(!t.wants(id::PLAYER_INFO));
    assert!(!t.wants(id::CHAT));
    let mut t = t;
    let w = W::new().varint(7).i16(0).u8(0);
    assert_eq!(
        t.apply(&w.raw(id::ENTITY_EQUIPMENT)),
        Ok(Applied::NotEntityPacket)
    );
    let core = v1_8::CORE_IDS.len() + v1_8::METADATA_IDS.len();
    assert_eq!(t.packet_ids().count(), core);
}

#[test]
fn pickup_events_carry_the_stack_and_the_collector() {
    let mut t = tracker(events());
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], no_meta());
    // An item (object 2, data 1) with 9 of item 4, and an orb.
    let w = W::new()
        .varint(12)
        .i8(2)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(1)
        .i16(0)
        .i16(0)
        .i16(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    let w = W::new()
        .varint(12)
        .u8((5 << 5) | 10)
        .i16(4)
        .i8(9)
        .i16(0)
        .u8(0)
        .u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let orb = W::new().varint(13).i32(0).i32(0).i32(0).i16(7);
    t.apply(&orb.raw(id::SPAWN_ENTITY_EXPERIENCE_ORB)).unwrap();
    t.store_mut().drain_events().for_each(drop);
    t.apply(&W::new().varint(12).varint(555).raw(id::COLLECT))
        .unwrap();
    t.apply(&W::new().varint(13).varint(7).raw(id::COLLECT))
        .unwrap();
    let got: Vec<_> = t
        .store_mut()
        .drain_events()
        .filter_map(|e| match e {
            Event::PickedUp(p) => Some((p.collected, p.by_self, p.amount, p.item, p.removed)),
            _ => None,
        })
        .collect();
    // No count in the 1.8 packet; an unknown collector is our own player.
    assert_eq!(
        got,
        [
            (12, true, None, Some((4, 9)), true),
            (13, false, None, None, true)
        ]
    );
}

#[test]
fn class_item_and_box() {
    use ghast_entity::EntityClass;
    let mut t = tracker(Config::default());
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], no_meta());
    let w = W::new()
        .varint(12)
        .i8(2)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i32(1)
        .i16(0)
        .i16(0)
        .i16(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    let w = W::new()
        .varint(12)
        .u8((5 << 5) | 10)
        .i16(4)
        .i8(9)
        .i16(0)
        .u8(0)
        .u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(7).unwrap().class(), EntityClass::Mob);
    assert_eq!(t.get(12).unwrap().class(), EntityClass::Item);
    assert_eq!(t.get(12).unwrap().item().unwrap().count, 9);
    // Vanilla sizes (oracle-checked in ghast-data): zombie 0.6 x 1.95, box bit-exact.
    assert_eq!(t.get(7).unwrap().size(), Some((0.6, 1.95)));
    let w = W::new()
        .varint(7)
        .i32(16)
        .i32(64 * 32)
        .i32(16)
        .i8(0)
        .i8(0)
        .bool(true);
    t.apply(&w.raw(id::ENTITY_TELEPORT)).unwrap();
    let b = t.get(7).unwrap().bounding_box().unwrap();
    assert_eq!(b[0].to_bits(), 0x3fc9_9999_8000_0000, "{}", b[0]);
    assert_eq!(b[3], 0.800000011920929);
    // A baby zombie keeps the adult box on the 1.8 client.
    let w = W::new().varint(7).u8(12).i8(1).u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(7).unwrap().size(), Some((0.6, 1.95)));
    // Slime size 2.
    let slime = W::new()
        .varint(30)
        .u8(55)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i8(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .u8(16)
        .i8(2)
        .u8(0x7F);
    t.apply(&slime.raw(id::SPAWN_ENTITY_LIVING)).unwrap();
    assert_eq!(t.get(30).unwrap().size(), Some((1.0200001, 1.0200001)));
    // A baby sheep (age byte -1) uses the baby size.
    let sheep = W::new()
        .varint(31)
        .u8(91)
        .i32(0)
        .i32(0)
        .i32(0)
        .i8(0)
        .i8(0)
        .i8(0)
        .i16(0)
        .i16(0)
        .i16(0)
        .u8(12)
        .i8(-1)
        .u8(0x7F);
    t.apply(&sheep.raw(id::SPAWN_ENTITY_LIVING)).unwrap();
    assert_eq!(t.get(31).unwrap().size(), Some((0.45, 0.65)));
    assert_eq!(t.get(12).unwrap().size(), Some((0.25, 0.25)), "item");
}

/// Every 1.8.9 mob type of the oracle's entity-size dump (`tests/golden/1.8.9/entity_sizes.jsonl.gz`,
/// the real client spawn path) against the tracker: without entity data the constructor's size
/// (`default`); with the baby byte (index 12: -1 for an ageable's age, 1 for a zombie's child
/// flag) its `baby` variant (a zombie keeps the adult box on the client) and, cleared again, the
/// default size; a slime's or magma cube's size byte (index 16) its `size_<n>` variant.
#[test]
fn sizes_match_the_oracle_dump() {
    use std::io::BufRead;
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/1.8.9/entity_sizes.jsonl.gz"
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
    let spawn = |t: &mut Tracker, eid: i32, ty: i32, meta: &[(u8, i8)]| {
        let mut w = W::new()
            .varint(eid)
            .u8(ty as u8)
            .i32(16)
            .i32(64 * 32)
            .i32(16)
            .i8(0)
            .i8(0)
            .i8(0)
            .i16(0)
            .i16(0)
            .i16(0);
        for &(index, v) in meta {
            w = w.u8(index).i8(v);
        }
        t.apply(&w.u8(0x7F).raw(id::SPAWN_ENTITY_LIVING)).unwrap();
    };
    let (mut checked, mut eid) = (0, 1000);
    for ((ty, variant), size) in &rows {
        let ty = *ty as i32;
        eid += 1;
        match variant.as_str() {
            "default" => spawn(&mut t, eid, ty, &[]),
            "baby" => {
                let on: i8 = if matches!(ty, 54 | 57) { 1 } else { -1 };
                spawn(&mut t, eid, ty, &[(12, on)]);
                assert_eq!(t.get(eid).unwrap().size(), Some(*size), "mob {ty} baby");
                let w = W::new().varint(eid).u8(12).i8(0).u8(0x7F);
                t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
                let adult = rows[&(i64::from(ty), "default".to_owned())];
                assert_eq!(t.get(eid).unwrap().size(), Some(adult), "mob {ty} grown up");
                checked += 2;
                continue;
            }
            v if v.starts_with("size_") => {
                let n: i8 = v[5..].parse().unwrap();
                spawn(&mut t, eid, ty, &[(16, n)]);
            }
            // Variants set by other entity data (elder guardian, wither skeleton, zombie
            // villager) and the server's own baby size: spot-checked elsewhere.
            _ => continue,
        }
        assert_eq!(
            t.get(eid).unwrap().size(),
            Some(*size),
            "mob {ty} {variant}"
        );
        checked += 1;
    }
    assert!(checked > 40, "{checked} sizes checked");
}

#[test]
fn skin_textures_opt_in() {
    let uuid = 77u128;
    for skins in [false, true] {
        let mut t = tracker(Config::default().with_skins(skins));
        t.apply(&player_add(uuid, "Bob", true).raw(id::PLAYER_INFO))
            .unwrap();
        let info = t.player_info(&Uuid::from_u128(uuid)).unwrap();
        assert_eq!(info.name.as_ref(), "Bob");
        assert_eq!(
            info.textures.as_deref(),
            skins.then(|| "x".repeat(500)).as_deref()
        );
        assert_eq!(
            (info.game_mode, info.ping),
            (1, 42),
            "parsing continues after the properties"
        );
    }
}

/// `Config::player_names`: the names-only tab list (no `PlayerInfo`) answers names and game
/// modes like the full list.
#[test]
fn names_only_tab_list() {
    let mut t = tracker(
        Config::default()
            .with_player_list(false)
            .with_player_names(true),
    );
    assert!(t.wants(id::PLAYER_INFO));
    let uuid = 0x1234_5678_9abc_def0_1122_3344_5566_7788u128;
    let u = Uuid::from_u128(uuid);
    t.apply(&player_add(uuid, "Bob", true).raw(id::PLAYER_INFO))
        .unwrap();
    assert!(t.player_info(&u).is_none());
    assert_eq!(
        (t.tab_name(&u), t.tab_game_mode(&u)),
        (Some("Bob"), Some(1))
    );
    let w = W::new().varint(1).varint(1).uuid(uuid).varint(3);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    assert_eq!(t.tab_game_mode(&u), Some(3));
    let w = W::new().varint(4).varint(1).uuid(uuid);
    t.apply(&w.raw(id::PLAYER_INFO)).unwrap();
    assert_eq!((t.tab_name(&u), t.tab_len()), (None, 0));
    // Off by default: the packets are not wanted.
    let t = tracker(Config::default().with_player_list(false));
    assert!(!t.wants(id::PLAYER_INFO));
}

/// The death event (`entity_status` 3) sets the health to 0: dead during the death animation,
/// tracked until the server removes it; other statuses (2 hurt) leave it alive.
#[test]
fn death_event_ends_alive() {
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let mut t = tracker(config);
        spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], no_meta());
        assert!(t.get(7).unwrap().is_alive());
        let status = |s: i8| W::new().i32(7).i8(s).raw(id::ENTITY_STATUS);
        t.apply(&status(2)).unwrap();
        assert!(t.get(7).unwrap().is_alive());
        t.apply(&status(3)).unwrap();
        assert!(!t.get(7).unwrap().is_alive());
        if config.metadata {
            assert_eq!(v1_8::health(t.get(7).unwrap()), Some(0.0));
        }
    }
}

/// Without the metadata store the values the boxes and `item()` read are kept, for the types that
/// have them and only where they say something: the same boxes as with the store, no entry for
/// an adult or for anything else.
#[test]
fn boxes_and_stacks_without_the_store() {
    let byte = |i: u8, v: i8| W::new().u8(i).i8(v);
    let int = |i: u8, v: i32| W::new().u8(2 << 5 | i).i32(v);
    // Type, entity data (without its end), entries kept.
    let mobs = [
        (55, byte(16, 4), 1),  // a big slime
        (55, byte(16, 1), 1),  // a small one
        (62, byte(16, 2), 1),  // magma cube
        (51, byte(13, 1), 1),  // wither skeleton
        (51, byte(13, 0), 0),  // skeleton
        (68, int(16, 4), 1),   // elder guardian
        (68, int(16, 2), 0),   // guardian
        (92, byte(12, -1), 1), // calf
        (92, byte(12, 0), 0),  // cow
        (92, byte(0, 1), 0),   // burning cow
        (54, byte(12, 1), 1),  // baby zombie
        (50, byte(16, -1), 0), // creeper
    ];
    let mut lean = tracker(Config::default().with_metadata(false));
    let mut full = tracker(Config::default());
    assert!(lean.wants(id::ENTITY_METADATA));
    for (i, (ty, data, kept)) in mobs.iter().enumerate() {
        // In the spawn packet, and in one after it.
        for later in [false, true] {
            let eid = 100 + 2 * i as i32 + i32::from(later);
            for t in [&mut lean, &mut full] {
                let mut w = W::new().varint(eid).u8(*ty).i32(0).i32(2048).i32(0);
                w = w.bytes(&[0; 9]);
                if !later {
                    w = w.bytes(&data.0);
                }
                t.apply(&w.u8(0x7F).raw(id::SPAWN_ENTITY_LIVING)).unwrap();
                if later {
                    let w = W::new().varint(eid).bytes(&data.0).u8(0x7F);
                    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
                }
            }
            let (a, b) = (lean.get(eid).unwrap(), full.get(eid).unwrap());
            assert_eq!(a.bounding_box(), b.bounding_box(), "type {ty} {later}");
            assert_eq!(a.metadata().len(), *kept, "type {ty} {later}");
        }
    }
    // A calf grows up.
    let w = W::new().varint(115).u8(12).i8(0).u8(0x7F);
    lean.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let cow = lean.get(116).unwrap().bounding_box();
    assert_eq!(lean.get(115).unwrap().bounding_box(), cow);
    // Armor stands (78) and an item (2).
    for (eid, ty, data) in [
        (200, 78, byte(10, 0x10)),
        (201, 78, byte(10, 0x01)),
        (202, 78, byte(10, 0)),
        (203, 2, W::new().u8(5 << 5 | 10).i16(264).i8(5).i16(0).u8(0)),
    ] {
        for t in [&mut lean, &mut full] {
            let w = W::new().varint(eid).i8(ty).i32(0).i32(2048).i32(0);
            t.apply(&w.bytes(&[0; 6]).raw(id::SPAWN_ENTITY)).unwrap();
            let w = W::new().varint(eid).bytes(&data.0).u8(0x7F);
            t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
        }
        let (a, b) = (lean.get(eid).unwrap(), full.get(eid).unwrap());
        assert_eq!(a.bounding_box(), b.bounding_box(), "{eid}");
        assert_eq!(a.item(), b.item(), "{eid}");
    }
    assert_eq!(lean.get(203).unwrap().item().unwrap().count, 5);
    assert_eq!(lean.get(202).unwrap().metadata().len(), 0);
}

/// The client view: a living entity's drawn position follows the server position over
/// vanilla's 3 interpolation steps (`LivingEntity.tickMovement`), every move packet restarts
/// them, a teleport near the drawn position freezes it, and the clocks stamp each update.
#[test]
fn client_view_interpolates_living_entities() {
    let mut t = tracker(events().with_client_motion(true));
    t.store_mut().set_tick(10);
    spawn_zombie(&mut t, 7, 0, 64 * 32, 0, [0; 3], no_meta());
    let e = t.get(7).unwrap();
    assert_eq!(e.drawn_position(), [0.0, 64.0, 0.0]);
    assert_eq!((e.spawn_tick(), e.position_tick()), (Some(10), Some(10)));
    let b = e.drawn_bounding_box().unwrap();
    assert_eq!(b, e.bounding_box().unwrap());

    // +3 blocks on x (96 / 32): the server position moves, the drawn one does not yet.
    t.store_mut().set_tick(12);
    let w = W::new().varint(7).i8(96).i8(0).i8(0).bool(true);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.position(), [3.0, 64.0, 0.0]);
    assert_eq!(e.drawn_position(), [0.0, 64.0, 0.0]);
    assert_eq!(e.interpolation(), Some(([3.0, 64.0, 0.0], 3)));
    assert_eq!(e.estimated_velocity(), Some([1.5, 0.0, 0.0]));
    assert_eq!(e.position_tick(), Some(12));
    t.tick_client();
    assert_eq!(t.get(7).unwrap().drawn_position(), [1.0, 64.0, 0.0]);
    let db = t.get(7).unwrap().drawn_bounding_box().unwrap();
    assert_eq!(db[0], 1.0 - f64::from(0.6f32 / 2.0));

    // A look-only packet restarts the 3 steps to the same target.
    let w = W::new().varint(7).i8(0).i8(0).bool(true);
    t.apply(&w.raw(id::ENTITY_LOOK)).unwrap();
    t.tick_client();
    assert_eq!(t.get(7).unwrap().drawn_position()[0], 1.0 + 2.0 / 3.0);
    t.tick_client();
    t.tick_client();
    assert_eq!(t.get(7).unwrap().drawn_position()[0], 3.0);
    assert_eq!(t.get(7).unwrap().interpolation(), None);

    // A teleport within 1/32 of the drawn position keeps it there (3 steps to the same spot).
    let w = W::new()
        .varint(7)
        .i32(3 * 32)
        .i32(64 * 32)
        .i32(0)
        .i8(0)
        .i8(0)
        .bool(true);
    t.apply(&w.raw(id::ENTITY_TELEPORT)).unwrap();
    let e = t.get(7).unwrap();
    assert_eq!(e.interpolation(), Some(([3.0, 64.0, 0.0], 3)));
    // Status 2: the hurt clock and a Hurt event after the Status event.
    t.store_mut().set_tick(20);
    t.store_mut().drain_events().for_each(drop);
    let w = W::new().i32(7).i8(2);
    t.apply(&w.raw(id::ENTITY_STATUS)).unwrap();
    assert_eq!(t.get(7).unwrap().last_hurt_tick(), Some(20));
    let ev: Vec<Event> = t.store_mut().drain_events().collect();
    assert_eq!(
        ev,
        [
            Event::Status { id: 7, status: 2 },
            Event::Hurt {
                id: 7,
                attacker: None
            }
        ]
    );
}

/// Without the client view nothing is boxed and the drawn position is the server position.
#[test]
fn client_view_off_draws_server_position() {
    let mut t = tracker(events());
    spawn_zombie(&mut t, 7, 0, 64 * 32, 0, [0; 3], no_meta());
    let w = W::new().varint(7).i8(96).i8(0).i8(0).bool(true);
    t.apply(&w.raw(id::REL_ENTITY_MOVE)).unwrap();
    t.tick_client();
    let e = t.get(7).unwrap();
    assert_eq!(e.drawn_position(), [3.0, 64.0, 0.0]);
    assert_eq!((e.spawn_tick(), e.estimated_velocity()), (None, None));
    // Turning it on starts at the server position.
    t.track_client_motion(true);
    let e = t.get(7).unwrap();
    assert_eq!(e.drawn_position(), [3.0, 64.0, 0.0]);
    assert!(t.tracks_client_motion());
}

/// Typed metadata: the baby flag (zombie child byte, ageable age byte), an item frame's item
/// (index 8) and the custom name as text, version-free and per version.
#[test]
fn baby_frame_item_and_name() {
    let mut t = tracker(Config::default());
    // A baby zombie with a name.
    let m = W::new().u8(12).i8(1).u8((4 << 5) | 2).str("Tiny").u8(0x7F);
    spawn_zombie(&mut t, 7, 0, 0, 0, [0; 3], m);
    let e = t.get(7).unwrap();
    assert!(v1_8::is_baby(e) && e.is_baby());
    assert_eq!(e.custom_name_text().as_deref(), Some("Tiny"));
    // Pigs (90): a negative age byte is a baby.
    for (eid, age, baby) in [(8, -1_i8, true), (9, 0, false)] {
        let w = W::new()
            .varint(eid)
            .u8(90)
            .i32(0)
            .i32(0)
            .i32(0)
            .i8(0)
            .i8(0)
            .i8(0)
            .i16(0)
            .i16(0)
            .i16(0)
            .u8(12)
            .i8(age)
            .u8(0x7F);
        t.apply(&w.raw(id::SPAWN_ENTITY_LIVING)).unwrap();
        let e = t.get(eid).unwrap();
        assert_eq!((v1_8::is_baby(e), e.is_baby()), (baby, baby), "{eid}");
        assert_eq!(e.custom_name_text(), None);
    }
    // An item frame (object 71) holding 5 of item 264.
    let w = W::new()
        .varint(12)
        .i8(71)
        .i32(32)
        .i32(64 * 32)
        .i32(32)
        .i8(0)
        .i8(0)
        .i32(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    assert!(v1_8::frame_item(t.get(12).unwrap()).is_none());
    let w = W::new()
        .varint(12)
        .u8((5 << 5) | meta::FRAME_ITEM)
        .i16(264)
        .i8(5)
        .i16(0)
        .u8(0)
        .u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    let e = t.get(12).unwrap();
    let item = v1_8::frame_item(e).unwrap();
    assert_eq!(item.count, 5);
    assert!(!e.is_baby());
    // Not an item frame: no frame item.
    assert!(v1_8::frame_item(t.get(7).unwrap()).is_none());
}

/// The map a 1.8 item frame shows: a framed `filled_map` (358) and its damage value, nothing
/// for other items and an empty frame; the rotation byte (index 9).
#[test]
fn framed_map_id() {
    let mut t = tracker(Config::default());
    let w = W::new()
        .varint(12)
        .i8(71)
        .i32(32)
        .i32(64 * 32)
        .i32(32)
        .i8(0)
        .i8(0)
        .i32(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap();
    let e = t.get(12).unwrap();
    // Data 0: facing south (3-D id 3).
    assert_eq!((e.framed_map(), e.frame_facing()), (None, Some(3)));
    let stack = |item: i16, damage: i16| {
        W::new()
            .varint(12)
            .u8((5 << 5) | meta::FRAME_ITEM)
            .i16(item)
            .i8(1)
            .i16(damage)
            .u8(0)
            .u8(meta::FRAME_ROTATION)
            .i8(3)
            .u8(0x7F)
            .raw(id::ENTITY_METADATA)
    };
    t.apply(&stack(358, 42)).unwrap();
    let e = t.get(12).unwrap();
    assert_eq!((e.framed_map(), e.frame_rotation()), (Some(42), Some(3)));
    t.apply(&stack(358, 7)).unwrap();
    assert_eq!(t.get(12).unwrap().framed_map(), Some(7));
    // An empty map (395) and another item are no map.
    t.apply(&stack(395, 7)).unwrap();
    assert_eq!(t.get(12).unwrap().framed_map(), None);
    t.apply(&stack(264, 7)).unwrap();
    assert_eq!(t.get(12).unwrap().framed_map(), None);
    // Emptied: the item entry is an empty slot (id -1).
    let w = W::new()
        .varint(12)
        .u8((5 << 5) | meta::FRAME_ITEM)
        .i16(-1)
        .u8(0x7F);
    t.apply(&w.raw(id::ENTITY_METADATA)).unwrap();
    assert_eq!(t.get(12).unwrap().framed_map(), None);
}

/// A respawn makes a new player with the default attributes.
#[test]
fn a_respawn_resets_the_maximum_health() {
    let mut t = tracker(Config::default().with_max_health(true));
    for dim in [0, -1] {
        let w = W::new().varint(SELF).i32(1).str("generic.maxHealth");
        let w = w.f64(30.0).varint(1).uuid(1).f64(10.0).i8(0);
        t.apply(&w.raw(id::UPDATE_ATTRIBUTES)).unwrap();
        assert_eq!(t.me().unwrap().max_health(), Some(40.0));
        let w = W::new().i32(dim).u8(0).u8(0).str("default");
        t.apply(&w.raw(id::RESPAWN)).unwrap();
        assert_eq!(t.me().unwrap().max_health(), Some(20.0), "{dim}");
    }
}

/// The bot dies and respawns: `is_alive` follows, with and without metadata tracking, also when
/// a health above 0 arrives without a respawn (a revive).
#[test]
fn own_death_ends_with_the_respawn() {
    for keep in [true, false] {
        let mut t = tracker(Config::default().with_metadata(keep));
        let respawn = |dim: i32| {
            W::new()
                .i32(dim)
                .u8(0)
                .u8(0)
                .str("default")
                .raw(id::RESPAWN)
        };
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
            .u8((3 << 5) | 6)
            .f32(20.0)
            .u8(0x7F)
            .raw(id::ENTITY_METADATA),
    )
    .unwrap();
    assert!(t.me().unwrap().is_alive(), "health 20 without a respawn");
}

/// `attach_entity` tells who got on and who got off, also the rider another one replaces.
#[test]
fn mount_events() {
    let mut t = tracker(Config::default().with_events(true));
    for id in [20, 21] {
        spawn_zombie(&mut t, id, 0, 0, 0, [0; 3], no_meta());
    }
    let mut mounts = |rider: i32, vehicle: i32| -> Vec<(i32, Option<i32>)> {
        t.store_mut().drain_events().for_each(drop);
        let w = W::new().i32(rider).i32(vehicle).u8(0);
        t.apply(&w.raw(id::ATTACH_ENTITY)).unwrap();
        t.store_mut()
            .drain_events()
            .filter_map(|e| match e {
                ghast_entity::Event::Mounted { id, vehicle } => Some((id, vehicle)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(mounts(21, 20), [(21, Some(20))]);
    assert_eq!(mounts(21, 20), [], "rides it already");
    assert_eq!(mounts(SELF, 20), [(21, None), (SELF, Some(20))]);
    assert_eq!(mounts(SELF, -1), [(SELF, None)]);
    assert_eq!(mounts(SELF, -1), [], "rode nothing");
}
