//! 26.1 known-answer tests, and the real vanilla 26.1.2 capture
//! (`ghast-protocol/tests/fixtures/capture_26_1_2.bin.zz`) through the tracker.

mod common;

use std::io::Read as _;

use bytes::Bytes;
use common::W;
use ghast_entity::v26_1::{self, Tracker};
use ghast_entity::{Applied, Config, EntityClass, EntityType};
use ghast_protocol::codec::Reader;
use ghast_protocol::v26_1::play::clientbound::{ClientboundPlayPacket, id};
use ghast_protocol::{PacketSet, RawPacket};

const SELF: i32 = 1;
const ZOMBIE: i32 = 150;
const PIG: i32 = 100;
const SLIME: i32 = 117;
const ARMOR_STAND: i32 = 5;
const ITEM: i32 = 71;
const PLAYER: i32 = 155;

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
        .varint(0)
        .str(dimension)
        .i64(0)
        .i8(0)
        .u8(0xFF)
        .bool(false)
        .bool(false)
        .bool(false)
        .varint(0)
        .varint(63)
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

fn spawn(t: &mut Tracker, eid: i32, ty: i32, p: [f64; 3], rot: [i8; 3]) -> Applied {
    let w = W::new()
        .varint(eid)
        .uuid(0x1000 + eid as u128)
        .varint(ty)
        .f64(p[0])
        .f64(p[1])
        .f64(p[2])
        .u8(0) // zero LpVec3
        .i8(rot[0])
        .i8(rot[1])
        .i8(rot[2])
        .varint(0);
    t.apply(&w.raw(id::SPAWN_ENTITY)).unwrap()
}

fn metadata(t: &mut Tracker, eid: i32, entries: W) {
    let w = W::new().varint(eid).bytes(&entries.raw(0).body).u8(0xFF);
    assert_eq!(t.apply(&w.raw(id::ENTITY_METADATA)), Ok(Applied::Changed));
}

#[test]
fn spawn_rotations_and_types() {
    let mut t = tracker(Config::default());
    assert_eq!(
        spawn(&mut t, 10, ZOMBIE, [0.5, 64.0, 0.5], [32, 64, -64]),
        Applied::Changed
    );
    let z = t.get(10).unwrap();
    assert_eq!(z.class(), EntityClass::Mob);
    assert_eq!(z.position(), [0.5, 64.0, 0.5]);
    assert_eq!((z.pitch(), z.yaw(), z.head_yaw()), (45.0, 90.0, -90.0));
    assert_eq!(v26_1::body_yaw(z), -90.0);
    // Zombie: 0.6 x 1.95 (the box is the centred dimensions box).
    let b = z.bounding_box().unwrap();
    assert_eq!(
        b,
        [
            0.5 - f64::from(0.6f32 / 2.0),
            64.0,
            0.5 - f64::from(0.6f32 / 2.0),
            0.5 + f64::from(0.6f32 / 2.0),
            64.0 + f64::from(1.95f32),
            0.5 + f64::from(0.6f32 / 2.0)
        ]
    );
    assert!(t.pickable(z));
    // A non-living entity: pitch clamped, no head.
    spawn(&mut t, 11, ITEM, [1.0, 64.0, 1.0], [127, 0, 0]);
    let i = t.get(11).unwrap();
    assert_eq!(i.class(), EntityClass::Item);
    assert_eq!(i.pitch(), 90.0);
    assert!(!t.pickable(i));
    // Unknown type ids spawn nothing.
    assert_eq!(spawn(&mut t, 12, 4000, [0.0; 3], [0; 3]), Applied::Ignored);
    // A player needs its tab list entry first.
    assert_eq!(
        spawn(&mut t, 13, PLAYER, [0.0; 3], [0; 3]),
        Applied::Ignored
    );
    let info = W::new()
        .u8(0x01 | 0x04)
        .varint(1)
        .uuid(0x1000 + 13)
        .str("someone")
        .varint(0)
        .varint(3);
    t.apply(&info.raw(id::PLAYER_INFO)).unwrap();
    assert_eq!(
        spawn(&mut t, 13, PLAYER, [0.0, 64.0, 0.0], [0; 3]),
        Applied::Changed
    );
    let p = t.get(13).unwrap();
    assert_eq!(p.entity_type(), EntityType::Player);
    assert_eq!(t.player_name(13), Some("someone"));
    assert!(!t.pickable(p), "spectators are not picked");
    // Same id again: replaced; same UUID under another id: refused.
    assert_eq!(
        spawn(&mut t, 10, PIG, [2.0, 64.0, 2.0], [0; 3]),
        Applied::Changed
    );
    assert_eq!(
        v26_1::info(t.get(10).unwrap().entity_type()).unwrap().name,
        "pig"
    );
    let dup = W::new()
        .varint(14)
        .uuid(0x1000 + 13)
        .varint(PIG)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .u8(0)
        .i8(0)
        .i8(0)
        .i8(0)
        .varint(0);
    assert_eq!(t.apply(&dup.raw(id::SPAWN_ENTITY)), Ok(Applied::Ignored));
    assert!(t.get(14).is_none());
}

#[test]
fn moves_interpolate_over_three_ticks() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
    // +1 block in x (4096 units): the packet only sets the target.
    let mv = W::new().varint(10).i16(4096).i16(0).i16(0).bool(true);
    t.apply(&mv.raw(id::REL_ENTITY_MOVE)).unwrap();
    let z = t.get(10).unwrap();
    assert_eq!(z.position(), [0.0, 64.0, 0.0]);
    assert_eq!(v26_1::server_position(z), [1.0, 64.0, 0.0]);
    assert!(z.on_ground());
    let mut xs = Vec::new();
    for _ in 0..4 {
        t.tick();
        xs.push(t.get(10).unwrap().position()[0]);
    }
    let a = 0.0 + (1.0 / 3.0) * (1.0 - 0.0);
    let b = a + 0.5 * (1.0 - a);
    assert_eq!(xs, vec![a, b, 1.0, 1.0]);
    // An item moves at once.
    spawn(&mut t, 11, ITEM, [0.0, 64.0, 0.0], [0; 3]);
    t.apply(
        &W::new()
            .varint(11)
            .i16(-2048)
            .i16(0)
            .i16(0)
            .bool(false)
            .raw(id::REL_ENTITY_MOVE),
    )
    .unwrap();
    assert_eq!(t.get(11).unwrap().position(), [-0.5, 64.0, 0.0]);
}

#[test]
fn sync_snaps_far_and_teleports_are_relative_to_the_target() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
    let sync = |x: f64| {
        W::new()
            .varint(10)
            .f64(x)
            .f64(64.0)
            .f64(0.0)
            .f64(0.0)
            .f64(0.0)
            .f64(0.0)
            .f32(10.0)
            .f32(5.0)
            .bool(false)
            .raw(id::SYNC_ENTITY_POSITION)
    };
    t.apply(&sync(70.0)).unwrap();
    assert_eq!(
        t.get(10).unwrap().position(),
        [70.0, 64.0, 0.0],
        "> 64 blocks snaps"
    );
    t.apply(&sync(72.0)).unwrap();
    assert_eq!(
        t.get(10).unwrap().position(),
        [70.0, 64.0, 0.0],
        "near interpolates"
    );
    // Relative x teleport of +1 from the target (72), absolute y / z.
    let tp = W::new()
        .varint(10)
        .f64(1.0)
        .f64(70.0)
        .f64(3.0)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .f32(0.0)
        .f32(0.0)
        .i32(1)
        .bool(true)
        .raw(id::ENTITY_TELEPORT);
    t.apply(&tp).unwrap();
    let z = t.get(10).unwrap();
    assert_eq!(v26_1::interpolation_target(z).unwrap().0, [73.0, 70.0, 3.0]);
    assert_eq!(
        v26_1::server_position(z),
        [72.0, 64.0, 0.0],
        "teleports keep the codec base"
    );
}

#[test]
fn size_metadata_and_scale() {
    let mut t = tracker(Config::default().with_metadata(false));
    spawn(&mut t, 10, PIG, [0.0, 64.0, 0.0], [0; 3]);
    let adult = t.get(10).unwrap().size().unwrap();
    metadata(&mut t, 10, W::new().u8(16).varint(8).bool(true));
    let baby = t.get(10).unwrap().size().unwrap();
    assert!(baby.0 < adult.0 && baby.1 < adult.1);
    // Sleeping pose: the living entity constant.
    metadata(&mut t, 10, W::new().u8(6).varint(20).varint(2));
    assert_eq!(t.get(10).unwrap().size(), Some((0.2, 0.2)));
    // Slime size 3.
    spawn(&mut t, 11, SLIME, [0.0, 64.0, 0.0], [0; 3]);
    metadata(&mut t, 11, W::new().u8(16).varint(1).varint(3));
    assert_eq!(t.get(11).unwrap().size(), Some((0.52 * 3.0, 0.52 * 3.0)));
    // Armor stand marker: no size, not pickable.
    spawn(&mut t, 12, ARMOR_STAND, [0.0, 64.0, 0.0], [0; 3]);
    metadata(&mut t, 12, W::new().u8(15).varint(0).u8(0x10));
    assert_eq!(t.get(12).unwrap().size(), Some((0.0, 0.0)));
    assert!(!t.pickable(t.get(12).unwrap()));
    // Scale 2 on the zombie: applied in the entity's next tick.
    spawn(&mut t, 13, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
    let attrs = W::new()
        .varint(13)
        .varint(1)
        .varint(v26_1::SCALE_ATTRIBUTE)
        .f64(2.0)
        .varint(0);
    t.apply(&attrs.raw(id::ENTITY_UPDATE_ATTRIBUTES)).unwrap();
    assert_eq!(t.get(13).unwrap().size(), Some((0.6, 1.95)));
    t.tick();
    assert_eq!(t.get(13).unwrap().size(), Some((0.6 * 2.0, 1.95 * 2.0)));
    assert_eq!(v26_1::scale(t.get(13).unwrap()), 2.0);
}

/// `handleRespawn`: all attributes with `KEEP_ATTRIBUTE_MODIFIERS` (1), else their base values
/// (`assignBaseValues`).
#[test]
fn a_respawn_resets_the_maximum_health() {
    use ghast_protocol::v26_1::play::clientbound::EntityUpdateAttributesPropertiesKey as Key;
    let mut t = tracker(Config::default().with_max_health(true));
    let attribute = |base: f64| {
        let w = W::new().varint(SELF).varint(1);
        let w = w.varint(Key::GENERIC_MAX_HEALTH.0).f64(base);
        let w = w.varint(1).str("a:a").f64(10.0).varint(0);
        w.raw(id::ENTITY_UPDATE_ATTRIBUTES)
    };
    let respawn = |world: &str, keep: u8| {
        let w = W::new().varint(0).str(world).i64(0).i8(0).u8(0xFF);
        let w = w.bool(false).bool(false).bool(false).varint(0);
        w.varint(32).u8(keep).raw(id::RESPAWN)
    };
    for world in ["minecraft:overworld", "minecraft:the_nether"] {
        for (base, keep, health) in [
            (20.0, 1, 30.0),
            (20.0, 3, 30.0),
            (20.0, 2, 20.0),
            (20.0, 0, 20.0),
            (26.0, 1, 36.0),
            (26.0, 0, 26.0),
        ] {
            t.apply(&attribute(base)).unwrap();
            assert_eq!(t.me().unwrap().max_health(), Some(base as f32 + 10.0));
            t.apply(&respawn(world, keep)).unwrap();
            let me = t.me().unwrap();
            assert_eq!(me.max_health(), Some(health), "{world} {base} {keep}");
        }
    }
}

#[test]
fn chunks_respawn_and_pickups() {
    let mut t = tracker(Config::default());
    spawn(&mut t, 10, ZOMBIE, [40.0, 64.0, 40.0], [0; 3]);
    let z = t.get(10).unwrap();
    assert!(t.is_ticking(z));
    let key = 2u64 | (2u64 << 32);
    t.apply(&W::new().i64(key as i64).raw(id::UNLOAD_CHUNK))
        .unwrap();
    assert!(!t.is_ticking(t.get(10).unwrap()));
    t.apply(
        &W::new()
            .varint(10)
            .i16(4096)
            .i16(0)
            .i16(0)
            .bool(false)
            .raw(id::REL_ENTITY_MOVE),
    )
    .unwrap();
    t.tick();
    assert_eq!(
        t.get(10).unwrap().position()[0],
        40.0,
        "no interpolation in an unloaded chunk"
    );
    t.mark_column_loaded(2, 2);
    assert!(t.is_ticking(t.get(10).unwrap()));
    t.tick();
    assert!(t.get(10).unwrap().position()[0] > 40.0);
    t.mark_column_unloaded(2, 2);
    assert!(!t.is_ticking(t.get(10).unwrap()));
    // A floating item with 5 in its stack: picking up 2 leaves 3, then 3 more removes it.
    spawn(&mut t, 11, ITEM, [0.0, 64.0, 0.0], [0; 3]);
    metadata(
        &mut t,
        11,
        W::new()
            .u8(8)
            .varint(7)
            .varint(5)
            .varint(1)
            .varint(0)
            .varint(0),
    );
    assert_eq!(v26_1::item_count(t.get(11).unwrap()), 5);
    assert_eq!(v26_1::item_stack(t.get(11).unwrap()).unwrap().id, 1);
    let take = |n: i32| W::new().varint(11).varint(SELF).varint(n).raw(id::COLLECT);
    t.apply(&take(2)).unwrap();
    assert_eq!(v26_1::item_count(t.get(11).unwrap()), 3);
    t.apply(&take(3)).unwrap();
    assert!(t.get(11).is_none());
    // An item whose stack never arrived is discarded in its first tick.
    spawn(&mut t, 12, ITEM, [0.0, 64.0, 0.0], [0; 3]);
    t.tick();
    assert!(t.get(12).is_none());
    // Respawn into another dimension clears everything but the bot.
    let respawn = W::new()
        .varint(1)
        .str("minecraft:the_nether")
        .i64(0)
        .i8(0)
        .u8(0xFF)
        .bool(false)
        .bool(false)
        .bool(false)
        .varint(0)
        .varint(32)
        .u8(0);
    t.apply(&respawn.raw(id::RESPAWN)).unwrap();
    assert_eq!(t.iter().count(), 0);
    assert_eq!(t.self_id(), Some(SELF));
}

const FIXTURE: &[u8] = include_bytes!("../../ghast-protocol/tests/fixtures/capture_26_1_2.bin.zz");

/// Every clientbound play packet of the real capture through the tracker (metadata on and off):
/// no errors, spawns at the packet coordinates, the tab list holds the captured player.
#[test]
fn pickup_events_keep_orbs_and_partial_stacks() {
    let orb = ghast_data::v26_1::entities::entity_types()
        .iter()
        .find(|t| t.name == "experience_orb")
        .unwrap()
        .id;
    let mut t = tracker(Config::default().with_events(true));
    spawn(&mut t, 11, ITEM, [0.0, 64.0, 0.0], [0; 3]);
    // 5 of item 1
    metadata(
        &mut t,
        11,
        W::new()
            .u8(8)
            .varint(7)
            .varint(5)
            .varint(1)
            .varint(0)
            .varint(0),
    );
    spawn(&mut t, 12, i32::from(orb), [0.0, 64.0, 0.0], [0; 3]);
    spawn(&mut t, 13, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
    t.store_mut().drain_events().for_each(drop);
    let take = |e: i32, by: i32, n: i32| W::new().varint(e).varint(by).varint(n).raw(id::COLLECT);
    t.apply(&take(11, SELF, 2)).unwrap();
    t.apply(&take(12, 13, 1)).unwrap();
    t.apply(&take(11, 4242, 3)).unwrap();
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
    assert_eq!(
        got,
        [
            (11, true, EntityClass::Item, Some(2), Some((1, 5)), false),
            // The client never removes an orb for a pickup (the server's removal does).
            (12, false, EntityClass::ExperienceOrb, Some(1), None, false),
            (11, true, EntityClass::Item, Some(3), Some((1, 3)), true),
        ]
    );
    assert!(t.get(12).is_some() && t.get(11).is_none());
}

#[test]
fn real_capture_26_1_2() {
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
        let (mut spawns, mut applied, mut metas) = (0, 0, 0);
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
                    assert_eq!(v26_1::server_position(e), [p.x, p.y, p.z]);
                    assert!(v26_1::entity_type(e).is_some());
                }
                ClientboundPlayPacket::EntityMetadata(_) if res == Applied::Changed => metas += 1,
                _ => {}
            }
            t.tick();
        }
        assert!(spawns > 0, "the capture has summons");
        assert!(metas > 0 && applied > spawns);
        eprintln!(
            "{config:?}: {spawns} spawns, {metas} metadata packets, {applied} changes, {} entities",
            t.len()
        );
    }
}

/// Random and truncated bodies for every packet the tracker wants never panic (errors are fine),
/// and ticking afterwards stays sound.
#[test]
fn garbage_never_panics() {
    let mut t = tracker(Config::default().with_skins(true));
    spawn(&mut t, 10, ZOMBIE, [0.5, 64.0, 0.5], [0; 3]);
    spawn(&mut t, 11, ITEM, [0.5, 64.0, 0.5], [0; 3]);
    let ids: Vec<i32> = t
        .packet_ids()
        .filter(|&i| i != id::LOGIN && i != id::RESPAWN)
        .collect();
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..20_000 {
        let pid = ids[(next() % ids.len() as u64) as usize];
        let len = (next() % 48) as usize;
        let mut body: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        if !body.is_empty() && next() % 2 == 0 {
            body[0] = [10u8, 11][(next() % 2) as usize]; // aim at the tracked ids
        }
        let _ = t.apply_body(pid, &Bytes::from(body));
        if next() % 16 == 0 {
            t.tick();
        }
    }
    t.tick();
}

/// The death event (`entity_status` 3) sets the health to 0 (dead while the body stays),
/// with and without metadata tracking.
#[test]
fn death_event_ends_alive() {
    for config in [Config::default(), Config::default().with_metadata(false)] {
        let mut t = tracker(config);
        spawn(&mut t, 10, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
        assert!(t.get(10).unwrap().is_alive());
        t.apply(&W::new().i32(10).i8(2).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(t.get(10).unwrap().is_alive());
        t.apply(&W::new().i32(10).i8(3).raw(id::ENTITY_STATUS))
            .unwrap();
        assert!(!t.get(10).unwrap().is_alive());
        assert!(!v26_1::alive(t.get(10).unwrap()));
    }
}

/// 26.x client view clocks: the drawn position is the entity's position; the clocks stamp the
/// interpolation target of each move and the damage event (with its attacker).
#[test]
fn client_view_clocks_and_damage_event() {
    let mut t = tracker(Config::default().with_client_motion(true).with_events(true));
    t.store_mut().set_tick(1);
    spawn(&mut t, 10, ZOMBIE, [0.0, 64.0, 0.0], [0; 3]);
    t.store_mut().set_tick(3);
    let mv = W::new().varint(10).i16(4096).i16(0).i16(0).bool(true);
    t.apply(&mv.raw(id::REL_ENTITY_MOVE)).unwrap();
    let z = t.get(10).unwrap();
    assert_eq!(z.drawn_position(), z.position());
    assert_eq!(z.drawn_bounding_box(), z.bounding_box());
    assert_eq!(z.spawn_tick(), Some(1));
    assert_eq!(z.position_tick(), Some(3));
    assert_eq!(z.estimated_velocity(), Some([0.5, 0.0, 0.0]));
    t.store_mut().drain_events().for_each(drop);
    // damage_event: entity, source type, cause id + 1, direct id + 1, no source position.
    t.store_mut().set_tick(4);
    let w = W::new()
        .varint(10)
        .varint(3)
        .varint(43)
        .varint(43)
        .bool(false);
    assert_eq!(t.apply(&w.raw(id::DAMAGE_EVENT)), Ok(Applied::Changed));
    assert_eq!(t.get(10).unwrap().last_hurt_tick(), Some(4));
    let ev: Vec<ghast_entity::Event> = t.store_mut().drain_events().collect();
    assert_eq!(
        ev,
        [ghast_entity::Event::Hurt {
            id: 10,
            attacker: Some(42)
        }]
    );
}

/// `Config::kept_types`: with equipment and effects off, the kept types' equipment and effects
/// are still tracked; the packets of other types are dropped after the entity id.
#[test]
fn kept_types_keep_equipment_and_effects() {
    static KEPT: &[u16] = &[PIG as u16];
    let mut t = tracker(
        Config::default()
            .with_equipment(false)
            .with_effects(false)
            .with_kept_types(KEPT),
    );
    assert_eq!(
        spawn(&mut t, 10, PIG, [0.5, 64.0, 0.5], [0, 0, 0]),
        Applied::Changed
    );
    assert_eq!(
        spawn(&mut t, 11, ZOMBIE, [2.5, 64.0, 0.5], [0, 0, 0]),
        Applied::Changed
    );
    // Saddle slot 7: one item 1 with no components.
    let equip = |eid| W::new().varint(eid).u8(7).varint(1).varint(1).u8(0).u8(0);
    assert_eq!(
        t.apply(&equip(10).raw(id::ENTITY_EQUIPMENT)),
        Ok(Applied::Changed)
    );
    assert_eq!(
        t.apply(&equip(11).raw(id::ENTITY_EQUIPMENT)),
        Ok(Applied::Ignored)
    );
    assert!(t.get(10).unwrap().equipment(7).is_some());
    assert!(t.get(11).unwrap().equipment(7).is_none());
    let effect = |eid| W::new().varint(eid).varint(17).varint(0).varint(100).u8(0);
    assert_eq!(
        t.apply(&effect(10).raw(id::ENTITY_EFFECT)),
        Ok(Applied::Changed)
    );
    assert_eq!(
        t.apply(&effect(11).raw(id::ENTITY_EFFECT)),
        Ok(Applied::Ignored)
    );
    assert!(t.get(10).unwrap().effect(18).is_some());
    assert!(t.get(11).unwrap().effect(18).is_none());
    let remove = W::new().varint(10).varint(17);
    t.apply(&remove.raw(id::REMOVE_ENTITY_EFFECT)).unwrap();
    assert!(t.get(10).unwrap().effect(18).is_none());
    // Without kept types the packets do not reach the tracker at all.
    let plain = Tracker::new(Config::default().with_equipment(false).with_effects(false));
    assert!(!plain.wants(id::ENTITY_EQUIPMENT));
}

/// Equipment and effects on, next to kept types (the ghast client's configuration with
/// `Interests::ENTITY_EQUIPMENT`): every type keeps them, e.g. an armor stand's helmet.
#[test]
fn equipment_on_keeps_every_type() {
    static KEPT: &[u16] = &[PIG as u16];
    let mut t = tracker(
        Config::default()
            .with_equipment(true)
            .with_effects(true)
            .with_kept_types(KEPT),
    );
    spawn(&mut t, 12, ARMOR_STAND, [0.5, 64.0, 0.5], [0, 0, 0]);
    // Head slot 5: item 7, count 1, no components.
    let equip = W::new().varint(12).u8(5).varint(1).varint(7).u8(0).u8(0);
    assert_eq!(
        t.apply(&equip.raw(id::ENTITY_EQUIPMENT)),
        Ok(Applied::Changed)
    );
    let head = t.get(12).unwrap().equipment(5).expect("helmet kept");
    assert_eq!((head.id, head.count), (7, 1));
    // Counts are the packet's VarInt, over a byte too.
    let equip = W::new().varint(12).u8(5).varint(300).varint(7).u8(0).u8(0);
    t.apply(&equip.raw(id::ENTITY_EQUIPMENT)).unwrap();
    assert_eq!(t.get(12).unwrap().equipment(5).unwrap().count, 300);
    let effect = W::new().varint(12).varint(13).varint(1).varint(200).u8(0);
    assert_eq!(
        t.apply(&effect.raw(id::ENTITY_EFFECT)),
        Ok(Applied::Changed)
    );
    assert!(t.get(12).unwrap().effect(14).is_some());
    // Amplifiers run from 0 to 255 (`MobEffectInstance`).
    for (sent, want) in [(127, 127), (128, 128), (255, 255), (300, 255), (-1, 0)] {
        let effect = W::new()
            .varint(12)
            .varint(13)
            .varint(sent)
            .varint(200)
            .u8(0);
        t.apply(&effect.raw(id::ENTITY_EFFECT)).unwrap();
        let e = t.get(12).unwrap().effect(14).unwrap();
        assert_eq!(e.amplifier, want, "{sent}");
    }
    // The id is the registry id + 1, not cut to a byte: 256 is not speed (0).
    for sent in [0, 127, 255, 256] {
        let effect = W::new().varint(12).varint(sent).varint(0).varint(200);
        t.apply(&effect.u8(0).raw(id::ENTITY_EFFECT)).unwrap();
    }
    let ids: Vec<i32> = t.get(12).unwrap().effects().iter().map(|e| e.id).collect();
    assert_eq!(ids, [14, 1, 128, 256, 257]);
    t.apply(
        &W::new()
            .varint(12)
            .varint(256)
            .raw(id::REMOVE_ENTITY_EFFECT),
    )
    .unwrap();
    let e = t.get(12).unwrap();
    assert!(e.effect(257).is_none() && e.effect(1).is_some());
}

/// `Config::motion_types`: the client copy's own motion (`LivingEntity.aiStep` of a copy the
/// client does not simulate): set by `set_entity_motion` and teleports, x 0.98 on a tick without
/// an interpolation, cut under 0.003 per axis, pushed by the player; other types keep none.
#[test]
fn motion_types_keep_a_decaying_motion() {
    use ghast_protocol::types::LpVec3;
    static MOVING: &[u16] = &[PIG as u16];
    let mut t = tracker(Config::default().with_motion_types(MOVING));
    spawn(&mut t, 10, PIG, [0.5, 64.0, 0.5], [0, 0, 0]);
    spawn(&mut t, 11, ZOMBIE, [4.5, 64.0, 0.5], [0, 0, 0]);
    assert_eq!(t.client_motion(10), Some([0.0; 3]));
    assert_eq!(t.client_motion(11), None);
    let v = LpVec3::from_vec3([0.1, -0.0784, 0.0]).to_vec3();
    let motion = |eid: i32| {
        let mut b = bytes::BytesMut::new();
        LpVec3::from_vec3([0.1, -0.0784, 0.0]).write(&mut b);
        W::new().varint(eid).bytes(&b)
    };
    t.apply(&motion(10).raw(id::ENTITY_VELOCITY)).unwrap();
    t.apply(&motion(11).raw(id::ENTITY_VELOCITY)).unwrap();
    assert_eq!(t.client_motion(10), Some(v));
    t.tick();
    let one = [v[0] * 0.98, v[1] * 0.98, 0.0];
    assert_eq!(t.client_motion(10), Some(one));
    // A relative move starts an interpolation: no slowdown while it runs (26.1, 26.2).
    t.apply(
        &W::new()
            .varint(10)
            .i16(40)
            .i16(0)
            .i16(0)
            .bool(true)
            .raw(id::REL_ENTITY_MOVE),
    )
    .unwrap();
    t.tick();
    assert_eq!(t.client_motion(10), Some(one));
    t.push_motion(10, [0.05, -0.01]);
    t.push_motion(11, [0.05, -0.01]);
    assert_eq!(t.client_motion(10), Some([one[0] + 0.05, one[1], -0.01]));
    assert_eq!(t.client_motion(11), None);
    // Runs out: every axis under 0.003 is cut.
    for _ in 0..400 {
        t.tick();
    }
    assert_eq!(t.client_motion(10), Some([0.0; 3]));
}

/// The bot dies and respawns: `is_alive` follows, with and without metadata tracking, also when
/// a health above 0 arrives without a respawn (a revive).
#[test]
fn own_death_ends_with_the_respawn() {
    for keep in [true, false] {
        let mut t = tracker(Config::default().with_metadata(keep));
        let respawn = |world: &str| {
            W::new()
                .varint(0)
                .str(world)
                .i64(0)
                .i8(0)
                .u8(0xFF)
                .bool(false)
                .bool(false)
                .bool(false)
                .varint(0)
                .varint(32)
                .u8(0)
                .raw(id::RESPAWN)
        };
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
            .u8(9)
            .varint(3)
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
        spawn(&mut t, id, PIG, [0.0, 64.0, 0.0], [0; 3]);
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
