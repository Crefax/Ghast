//! The player side of attacks and the movement keys on every version: the attack slow-down
//! (`PlayerEntity.attack`: velocity x/z × 0.6 and `setSprinting(false)` on a hit with
//! knockback), our own entity data's flags byte, the dead player's and an open screen's
//! released keys, the server velocity before the step and the step's collision flags.

use super::tests::{Script, engine, join, names};
use super::*;
use crate::common::{DigStatus, EntityAction};
use bytes::BufMut;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::McWrite;

/// Every version the client engine runs.
#[cfg(not(feature = "v26_3"))]
const VERSIONS: [GameVersion; 5] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
];
/// With 26.3.
#[cfg(feature = "v26_3")]
const VERSIONS: [GameVersion; 6] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
    GameVersion::V26_3,
];

/// What an attack target is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Player,
    Zombie,
}

fn uuid(id: i32) -> uuid::Uuid {
    uuid::Uuid::from_u128(0x7465_7374_0000 + id as u128)
}

/// Spawns a player or a zombie at `pos`, facing south (26.x: a player's tab-list entry first,
/// the client adds no player without one).
pub(super) fn put(e: &mut Engine<Box<dyn Sim>>, id: i32, kind: Kind, pos: Vec3) {
    let v = e.core.opts.caps.version;
    if kind == Kind::Player && v.caps().configuration_state {
        // player_info: actions {add player}, one entry (uuid, name, no properties).
        let mut b = bytes::BytesMut::new();
        b.put_u8(1);
        b.put_varint(1);
        b.put_u128(uuid(id).as_u128());
        b.put_varint(6);
        b.put_slice(b"Target");
        b.put_varint(0);
        let pid = modern_cb_id!(v, PLAYER_INFO);
        e.sim
            .world_packet(&RawPacket::new(pid, b.freeze()))
            .unwrap();
    }
    e.sim.world_packet(&spawn(v, id, kind, pos)).unwrap();
}

/// A stone floor at y 63 under x −15 … 15, z 7 … 9 (1.16.5's test columns are empty).
fn floor(e: &mut Engine<Box<dyn Sim>>) {
    if e.core.opts.caps.version != GameVersion::V1_16_5 {
        return;
    }
    let id = ghast_protocol::v1_16_5::play::clientbound::id::BLOCK_CHANGE;
    for x in -15i64..=15 {
        for z in 7i64..=9 {
            let pos = ((x & 0x3ff_ffff) << 38) | ((z & 0x3ff_ffff) << 12) | 63;
            let mut b = bytes::BytesMut::new();
            b.put_i64(pos);
            b.put_varint(1);
            e.sim.world_packet(&RawPacket::new(id, b.freeze())).unwrap();
        }
    }
}

/// The version's spawn packet of a player or a zombie at `pos`, facing south.
fn spawn(v: GameVersion, id: i32, kind: Kind, pos: Vec3) -> RawPacket {
    let fixed = |d: f64| (d * 32.0).floor() as i32;
    let vel = ghast_protocol::defs::p47::types::Vec3i16 { x: 0, y: 0, z: 0 };
    match v.instance() {
        GameVersion::V1_8_9 => {
            use ghast_protocol::v1_8::play::clientbound as cb;
            match kind {
                Kind::Player => RawPacket::from_packet(&cb::NamedEntitySpawn {
                    entity_id: id,
                    player_uuid: uuid(id),
                    x: fixed(pos.x),
                    y: fixed(pos.y),
                    z: fixed(pos.z),
                    yaw: 0,
                    pitch: 0,
                    current_item: 0,
                    metadata: Vec::new(),
                }),
                Kind::Zombie => RawPacket::from_packet(&cb::SpawnEntityLiving {
                    entity_id: id,
                    r#type: 54,
                    x: fixed(pos.x),
                    y: fixed(pos.y),
                    z: fixed(pos.z),
                    yaw: 0,
                    pitch: 0,
                    head_pitch: 0,
                    velocity: vel,
                    metadata: Vec::new(),
                }),
            }
        }
        GameVersion::V1_12_2 => {
            use ghast_protocol::v1_12_2::play::clientbound as cb;
            match kind {
                Kind::Player => RawPacket::from_packet(&cb::NamedEntitySpawn {
                    entity_id: id,
                    player_uuid: uuid(id),
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    yaw: 0,
                    pitch: 0,
                    metadata: Vec::new(),
                }),
                Kind::Zombie => RawPacket::from_packet(&cb::SpawnEntityLiving {
                    entity_id: id,
                    entity_uuid: uuid(id),
                    r#type: 54,
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    yaw: 0,
                    pitch: 0,
                    head_pitch: 0,
                    velocity: vel,
                    metadata: Vec::new(),
                }),
            }
        }
        GameVersion::V1_16_5 => {
            use ghast_protocol::v1_16_5::play::clientbound as cb;
            match kind {
                Kind::Player => RawPacket::from_packet(&cb::NamedEntitySpawn {
                    entity_id: id,
                    player_uuid: uuid(id),
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    yaw: 0,
                    pitch: 0,
                }),
                Kind::Zombie => RawPacket::from_packet(&cb::SpawnEntityLiving {
                    entity_id: id,
                    entity_uuid: uuid(id),
                    r#type: ghast_data::v1_16_5::entities()
                        .iter()
                        .find(|e| e.name == "zombie")
                        .map(|e| i32::from(e.id))
                        .unwrap(),
                    x: pos.x,
                    y: pos.y,
                    z: pos.z,
                    yaw: 0,
                    pitch: 0,
                    head_pitch: 0,
                    velocity: vel,
                }),
            }
        }
        modern => {
            let name = match kind {
                Kind::Player => "player",
                Kind::Zombie => "zombie",
            };
            let (ty, id_spawn) = (
                modern_entity_type!(modern, name),
                modern_cb_id!(modern, SPAWN_ENTITY),
            );
            let mut b = bytes::BytesMut::new();
            b.put_varint(id);
            b.put_u128(uuid(id).as_u128());
            b.put_varint(i32::from(ty));
            for c in [pos.x, pos.y, pos.z] {
                b.put_f64(c);
            }
            b.put_u8(0);
            b.put_i8(0);
            b.put_i8(0);
            b.put_i8(0);
            b.put_varint(0);
            return RawPacket::new(id_spawn, b.freeze());
        }
    }
    .unwrap()
}

/// Our entity data with only the flags byte (index 0).
fn own_flags(v: GameVersion, flags: u8) -> RawPacket {
    if v.instance() == GameVersion::V1_8_9 {
        // type 0 (byte) << 5 | index 0, the byte, the end marker.
        return RawPacket::new(
            ghast_protocol::v1_8::play::clientbound::id::ENTITY_METADATA,
            bytes::Bytes::copy_from_slice(&[7, 0, flags, 0x7f]),
        );
    }
    own_byte(v, 0, flags)
}

/// Our entity data with only the living flags (1.9+; bit 1 using an item, bit 2 the off hand).
fn own_living_flags(v: GameVersion, flags: u8) -> RawPacket {
    let index = match v.instance() {
        GameVersion::V1_12_2 => 6,
        GameVersion::V1_16_5 => 7,
        _ => 8,
    };
    own_byte(v, index, flags)
}

/// Our 1.9+ entity data with one byte.
fn own_byte(v: GameVersion, index: u8, value: u8) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(7);
    let id = match v.instance() {
        GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::ENTITY_METADATA,
        GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_METADATA,
        v => modern_cb_id!(v, ENTITY_METADATA),
    };
    // the index, type 0 (byte), the byte, the end marker.
    b.put_u8(index);
    b.put_u8(0);
    b.put_u8(value);
    b.put_u8(0xff);
    RawPacket::new(id, b.freeze())
}

/// A joined engine with entity tracking, full food (sprinting needs it) and our entity id
/// known to the sim, standing at (8.5, 64, 8.5) facing west.
pub(super) fn setup(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    join(&mut e);
    floor(&mut e);
    e.sim.test_set_own_id(7);
    e.sim.set_entities(Some(ghast_entity::Config::default()));
    e.handle(Inbound::Health(Health {
        health: 20.0,
        food: 20,
        saturation: 5.0,
        ..Health::default()
    }));
    e
}

/// One tick with a behaviour closure; returns the tick's packet names.
fn tick(
    e: &mut Engine<Box<dyn Sim>>,
    t0: Instant,
    f: impl FnMut(&mut TickContext<'_>),
) -> Vec<&'static str> {
    e.note_inbound(t0);
    let mut b = Script(f);
    e.tick(&mut b, t0);
    names(e.outbound())
}

/// The tick's sprint actions.
fn sprint_actions(out: &[Outbound]) -> Vec<EntityAction> {
    out.iter()
        .filter_map(|o| match o {
            Outbound::EntityAction { action, .. }
                if matches!(
                    action,
                    EntityAction::StartSprinting | EntityAction::StopSprinting
                ) =>
            {
                Some(*action)
            }
            _ => None,
        })
        .collect()
}

const RUN: Controls = Controls {
    forward: true,
    sprint: true,
    ..Controls::NONE
};
const WALK: Controls = Controls {
    forward: true,
    ..Controls::NONE
};

/// Sprints west for 8 ticks, then walks on with the sprint key up (still sprinting), the
/// target 1.5 blocks ahead of the sent position; returns the engine just before the attack
/// tick.
fn sprinting_at(v: GameVersion, kind: Kind, t0: Instant) -> Engine<Box<dyn Sim>> {
    let mut e = setup(v);
    for _ in 0..8 {
        tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
    }
    tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
    assert!(e.core.pose.sprinting, "{v}: sprinting");
    let s = e.core.sent.pos;
    put(&mut e, 50, kind, Vec3::new(s.x - 1.5, s.y, s.z));
    e
}

/// The attack tick: `attack` decides whether the behaviour attacks entity 50. Returns the
/// tick's sprint actions, the motion after the step and the attack's result.
fn attack_tick(
    e: &mut Engine<Box<dyn Sim>>,
    t0: Instant,
    controls: Controls,
    attack: bool,
) -> (Vec<EntityAction>, Vec3, bool) {
    let mut hit = false;
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ctx.set_controls(controls);
        if attack {
            hit = ctx.attack(50);
        }
    });
    e.tick(&mut b, t0);
    let actions = sprint_actions(e.outbound());
    e.outbound().clear();
    (actions, e.core.pose.motion, hit)
}

/// A sprint hit on a player with the sprint key up: the attack unsprints (a stop goes out)
/// and slows; on a zombie (not hurt on the client) nothing happens. Every version.
#[test]
fn sprint_hit_slows_and_unsprints_on_players_only() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = sprinting_at(v, Kind::Player, t0);
        let (actions, _, hit) = attack_tick(&mut e, t0, WALK, true);
        assert!(hit, "{v}: the attack went out");
        assert_eq!(actions, [EntityAction::StopSprinting], "{v}");
        assert!(!e.core.pose.sprinting, "{v}");

        let mut e = sprinting_at(v, Kind::Zombie, t0);
        let (actions, _, hit) = attack_tick(&mut e, t0, WALK, true);
        assert!(hit, "{v}: the attack went out");
        assert!(actions.is_empty(), "{v}: {actions:?}");
        assert!(e.core.pose.sprinting, "{v}");
    }
}

/// With the sprint key held the sprint starts again in the same movement update (no packet)
/// and the step starts from 0.6 × the horizontal velocity: the motion differs from the same
/// tick without the attack by exactly −0.4 × v × the ground friction (0.6 × 0.91).
#[test]
fn sprint_hit_keeps_the_held_sprint_and_slows_by_0_6() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut a = sprinting_at(v, Kind::Player, t0);
        let mut b = sprinting_at(v, Kind::Player, t0);
        let v0 = a.core.pose.motion;
        assert_eq!(v0, b.core.pose.motion, "{v}");
        assert!(v0.x < -0.1, "{v}: running west {v0:?}");
        let (_, plain, _) = attack_tick(&mut a, t0, RUN, false);
        let (actions, slowed, hit) = attack_tick(&mut b, t0, RUN, true);
        assert!(hit, "{v}");
        assert!(actions.is_empty(), "{v}: {actions:?}");
        assert!(b.core.pose.sprinting, "{v}");
        let f = f64::from(0.6f32 * 0.91);
        for (p, s, v0) in [(plain.x, slowed.x, v0.x), (plain.z, slowed.z, v0.z)] {
            let want = p - 0.4 * v0 * f;
            assert!(
                (s - want).abs() < 1e-9,
                "{v}: {s} vs {want} (plain {p}, v0 {v0})"
            );
        }
        assert_eq!(plain.y, slowed.y, "{v}");
    }
}

/// 1.9+: the sprint bonus needs full attack strength (above 0.9). An attack on a zombie resets
/// the cooldown; the player hit on the next tick then has no knockback and changes nothing.
/// 1.8 has no cooldown: the second hit unsprints.
#[test]
fn weak_hit_keeps_the_sprint_on_1_9_plus() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = sprinting_at(v, Kind::Zombie, t0);
        let (actions, _, hit) = attack_tick(&mut e, t0, WALK, true);
        assert!(hit && actions.is_empty(), "{v}: {actions:?}");
        // The zombie is replaced by a player at the same spot.
        let s = e.core.sent.pos;
        let destroy = destroy(v, 50);
        e.sim.world_packet(&destroy).unwrap();
        put(&mut e, 50, Kind::Player, Vec3::new(s.x - 1.5, s.y, s.z));
        let (actions, _, hit) = attack_tick(&mut e, t0, WALK, true);
        assert!(hit, "{v}");
        if v.caps().combat_1_9 {
            assert!(actions.is_empty(), "{v}: {actions:?}");
        } else {
            assert_eq!(actions, [EntityAction::StopSprinting], "{v}");
        }
    }
}

/// The version's packet removing entity `id`.
fn destroy(v: GameVersion, id: i32) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(1);
    b.put_varint(id);
    let pid = match v.instance() {
        GameVersion::V1_8_9 => ghast_protocol::v1_8::play::clientbound::id::ENTITY_DESTROY,
        GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::ENTITY_DESTROY,
        GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::ENTITY_DESTROY,
        v => modern_cb_id!(v, ENTITY_DESTROY),
    };
    RawPacket::new(pid, b.freeze())
}

/// A knockback sword slows a walking (not sprinting) attacker on 1.8 – 1.16.5 (the client reads
/// the enchantment); the same hit without the enchantment changes nothing.
#[test]
fn knockback_enchantment_slows_without_sprint() {
    let t0 = Instant::now();
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        let run = |kb: Option<u8>, attack: bool| {
            let mut e = setup(v);
            if let Some(level) = kb {
                e.inventory_mut()
                    .on_set_slot(0, 36, Some(knockback_sword(v, level)));
            }
            for _ in 0..8 {
                tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
            }
            assert!(!e.core.pose.sprinting, "{v}");
            let s = e.core.sent.pos;
            put(&mut e, 50, Kind::Player, Vec3::new(s.x - 1.5, s.y, s.z));
            let v0 = e.core.pose.motion;
            let (actions, after, hit) = attack_tick(&mut e, t0, WALK, attack);
            assert!(hit == attack && actions.is_empty(), "{v}");
            (v0, after)
        };
        let (v0, plain) = run(Some(1), false);
        let (_, slowed) = run(Some(1), true);
        let f = f64::from(0.6f32 * 0.91);
        let want = plain.x - 0.4 * v0.x * f;
        assert!(
            (slowed.x - want).abs() < 1e-9,
            "{v}: {} vs {want}",
            slowed.x
        );
        let (_, no_kb) = run(None, true);
        assert_eq!(no_kb, plain, "{v}: no knockback, no slow-down");
    }
}

/// A diamond sword with Knockback `level` (1.8 / 1.12 `ench` id 19, 1.16 `minecraft:knockback`).
fn knockback_sword(v: GameVersion, level: u8) -> ghast_inventory::Stack {
    let mut b = vec![10, 0, 0, 9];
    if v == GameVersion::V1_16_5 {
        let id = b"minecraft:knockback";
        b.extend_from_slice(&[0, 12]);
        b.extend_from_slice(b"Enchantments");
        b.push(10);
        b.extend_from_slice(&1i32.to_be_bytes());
        b.extend_from_slice(&[8, 0, 2]);
        b.extend_from_slice(b"id");
        b.extend_from_slice(&(id.len() as u16).to_be_bytes());
        b.extend_from_slice(id);
    } else {
        b.extend_from_slice(&[0, 4]);
        b.extend_from_slice(b"ench");
        b.push(10);
        b.extend_from_slice(&1i32.to_be_bytes());
        b.extend_from_slice(&[2, 0, 2]);
        b.extend_from_slice(b"id");
        b.extend_from_slice(&19i16.to_be_bytes());
    }
    b.extend_from_slice(&[2, 0, 3]);
    b.extend_from_slice(b"lvl");
    b.extend_from_slice(&i16::from(level).to_be_bytes());
    b.extend_from_slice(&[0, 0]);
    let id = match v {
        GameVersion::V1_16_5 => i32::from(
            ghast_data::v1_16_5::Item::from_name("diamond_sword")
                .unwrap()
                .id(),
        ),
        _ => 276,
    };
    ghast_inventory::Stack::new(id, 1, 0).with_nbt(Some(
        ghast_protocol::nbt::RawNbt::from_bytes(bytes::Bytes::from(b)).unwrap(),
    ))
}

/// Our flags byte from the server: the sprint bit sets the flag only. With it cleared while
/// sprinting (sprint key up) the client reports the stop on its next movement update, the
/// accessors show the byte, and an attack then is no sprint attack.
#[test]
fn own_flags_byte_sets_the_sprint_flag() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = setup(v);
        let mut seen = None;
        tick(&mut e, t0, |ctx| seen = Some(ctx.server_flags()));
        assert_eq!(seen, Some(None), "{v}");
        for _ in 0..8 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        e.sim.world_packet(&own_flags(v, 0x08)).unwrap();
        let mut seen = (None, false);
        tick(&mut e, t0, |ctx| {
            ctx.set_controls(WALK);
            seen = (ctx.server_flags(), ctx.server_sprinting());
        });
        assert_eq!(seen, (Some(0x08), true), "{v}");
        assert!(e.core.pose.sprinting, "{v}");
        e.sim.world_packet(&own_flags(v, 0)).unwrap();
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(WALK);
            seen = (ctx.server_flags(), ctx.server_sprinting());
        });
        e.tick(&mut b, t0);
        let actions = sprint_actions(e.outbound());
        e.outbound().clear();
        assert_eq!(seen, (Some(0), false), "{v}");
        assert_eq!(actions, [EntityAction::StopSprinting], "{v}");
        assert!(!e.core.pose.sprinting, "{v}");
        // Not ours: ignored.
        let mut other = bytes::BytesMut::from(&own_flags(v, 0x08).body[..]);
        other[0] = 8;
        let id = own_flags(v, 0).id;
        e.sim
            .world_packet(&RawPacket::new(id, other.freeze()))
            .unwrap();
        tick(&mut e, t0, |ctx| {
            seen = (ctx.server_flags(), ctx.server_sprinting())
        });
        assert_eq!(seen, (Some(0), false), "{v}");
        // A new client player forgets it.
        e.sim.reset_player();
        tick(&mut e, t0, |ctx| {
            seen = (ctx.server_flags(), ctx.server_sprinting())
        });
        assert_eq!(seen, (None, false), "{v}");
    }
}

/// A respawn's new player: before 26.x it always gets the old one's entity data
/// (`writeUpdatedEntries`), the flags byte included; 26.x only with KEEP_ENTITY_DATA.
#[test]
fn respawn_keeps_the_flags_byte_before_26() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = setup(v);
        tick(&mut e, t0, |_| {});
        e.sim.world_packet(&own_flags(v, 0x08)).unwrap();
        e.sim.respawn_player(0);
        let mut seen = None;
        tick(&mut e, t0, |ctx| seen = Some(ctx.server_flags()));
        let legacy = matches!(
            v.instance(),
            GameVersion::V1_8_9 | GameVersion::V1_12_2 | GameVersion::V1_16_5
        );
        let want = if legacy { Some(0x08) } else { None };
        assert_eq!(seen, Some(want), "{v}");
    }
}

/// A respawn's new player starts with a full food level on every version (a fresh
/// `HungerManager` / `FoodData`, nothing of it copied): too hungry to sprint before, it sprints
/// at once after, until the server's health update (legacy oracle `respawn_hungry_sprinting`).
#[test]
fn respawn_starts_with_full_food() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = setup(v);
        e.handle(Inbound::Health(Health {
            health: 20.0,
            food: 6,
            saturation: 0.0,
            ..Health::default()
        }));
        for _ in 0..4 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        assert!(!e.core.pose.sprinting, "{v}: food 6 does not sprint");
        e.sim.respawn_player(0);
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: 8.5,
            y: 64.0,
            z: 8.5,
            yaw: 90.0,
            pitch: 0.0,
            ..crate::common::Teleport::default()
        }));
        for _ in 0..4 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        assert!(e.core.pose.sprinting, "{v}: the new player sprints");
    }
}

/// A dead player's keys do nothing (`isMovementBlocked`); after the respawn they apply again.
#[test]
fn dead_player_does_not_walk() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = setup(v);
        tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
        e.handle(Inbound::Health(Health {
            health: 0.0,
            food: 20,
            saturation: 0.0,
            ..Health::default()
        }));
        let x0 = e.core.pose.pos.x;
        for _ in 0..20 {
            tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
        }
        // The walk's motion runs out (0.546 friction): far less than 20 ticks of walking.
        let moved = x0 - e.core.pose.pos.x;
        assert!(moved < 0.25, "{v}: moved {moved}");
        assert!(e.core.pose.motion.x.abs() < 1e-3, "{v}");
    }
}

/// An open screen releases the keys (the sprint and the sneak end); with the option off the
/// controls apply through it.
#[test]
fn open_inventory_releases_the_keys() {
    let t0 = Instant::now();
    for v in VERSIONS {
        for release in [true, false] {
            let mut e = setup(v);
            e.core.opts.gui_releases_keys = release;
            for _ in 0..8 {
                tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
            }
            assert!(e.core.pose.sprinting, "{v}");
            e.note_inbound(t0);
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                ctx.set_controls(RUN);
                ctx.open_inventory().unwrap();
            });
            e.tick(&mut b, t0);
            let actions = sprint_actions(e.outbound());
            e.outbound().clear();
            if release {
                assert_eq!(actions, [EntityAction::StopSprinting], "{v}");
            } else {
                assert!(actions.is_empty(), "{v}: {actions:?}");
            }
            let x0 = e.core.pose.pos.x;
            for _ in 0..20 {
                tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
            }
            let moved = x0 - e.core.pose.pos.x;
            assert_eq!(moved < 0.5, release, "{v}: moved {moved}");
            // Closed: the held keys apply again.
            tick(&mut e, t0, |ctx| {
                ctx.set_controls(RUN);
                ctx.close_window().unwrap();
            });
            let x1 = e.core.pose.pos.x;
            for _ in 0..5 {
                tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
            }
            assert!(x1 - e.core.pose.pos.x > 0.5, "{v}");
        }
    }
}

/// 1.16.5's own inventory passes keys pressed while it is open (`InventoryScreen.passEvents`):
/// the keys held through the opening stay released, let go and pressed again they walk and
/// sprint. The other versions' screens take every key.
#[test]
fn own_inventory_passes_new_presses_on_1_16_5() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let passes = v.caps().own_inventory_passes_keys;
        assert_eq!(passes, v == GameVersion::V1_16_5, "{v}");
        let mut e = setup(v);
        for _ in 0..8 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        tick(&mut e, t0, |ctx| {
            ctx.set_controls(RUN);
            ctx.open_inventory().unwrap();
        });
        // Held through the opening: released.
        let x0 = e.core.pose.pos.x;
        for _ in 0..20 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        let moved = x0 - e.core.pose.pos.x;
        assert!(moved < 0.5, "{v}: moved {moved}");
        assert!(!e.core.pose.sprinting, "{v}");
        // Let go for a tick, then pressed again with the screen still open.
        tick(&mut e, t0, |ctx| ctx.set_controls(Controls::NONE));
        e.outbound().clear();
        let x1 = e.core.pose.pos.x;
        for _ in 0..10 {
            tick(&mut e, t0, |ctx| ctx.set_controls(RUN));
        }
        let moved = x1 - e.core.pose.pos.x;
        assert_eq!(moved > 1.0, passes, "{v}: moved {moved}");
        assert_eq!(e.core.pose.sprinting, passes, "{v}");
        assert!(e.core.inv.inventory_open(), "{v}");
        // A newly pressed key next to one held through the opening: only the new one applies.
        tick(&mut e, t0, |ctx| {
            ctx.set_controls(Controls::NONE);
            ctx.close_window().unwrap();
        });
        for _ in 0..8 {
            tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
        }
        tick(&mut e, t0, |ctx| {
            ctx.set_controls(WALK);
            ctx.open_inventory().unwrap();
        });
        let strafe = Controls { left: true, ..WALK };
        let z0 = e.core.pose.pos.z;
        let x2 = e.core.pose.pos.x;
        for _ in 0..20 {
            tick(&mut e, t0, |ctx| ctx.set_controls(strafe));
        }
        let (dx, dz) = (x2 - e.core.pose.pos.x, z0 - e.core.pose.pos.z);
        assert!(dx.abs() < 0.5, "{v}: forward stays released, moved {dx}");
        assert_eq!(dz.abs() > 1.0, passes, "{v}: strafe {dz}");
    }
}

/// `ctx.velocity()` shows the server's velocity before the step; the step's collisions show
/// the floor.
#[test]
fn velocity_and_collisions() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = setup(v);
        for _ in 0..3 {
            tick(&mut e, t0, |_| {});
        }
        let mut seen = (Vec3::default(), false, false);
        tick(&mut e, t0, |ctx| {
            seen = (
                ctx.velocity(),
                ctx.horizontal_collision(),
                ctx.vertical_collision(),
            );
        });
        assert!(!seen.1 && seen.2, "{v}: standing on the floor {seen:?}");
        assert_eq!(seen.0, e.core.pose.motion, "{v}");
        let push = Vec3::new(0.25, 0.375, -0.125);
        e.handle(Inbound::Velocity {
            entity_id: 7,
            motion: push,
        });
        tick(&mut e, t0, |ctx| seen.0 = ctx.velocity());
        assert_eq!(seen.0, push, "{v}");
    }
}

/// A tick that attacks keeps its look: the server judges the attack with the movement packet
/// after it, and a vanilla client's pick look is always that packet's look (1.8 Grim checks the
/// reach with it only). The aimed turn follows on the next tick. Every version.
#[test]
fn an_attack_tick_holds_the_turn() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = sprinting_at(v, Kind::Player, t0);
        let before = (e.core.pose.yaw, e.core.pose.pitch);
        let aim = (before.0 + 20.0, 30.0);
        let mut hit = false;
        e.note_inbound(t0);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(WALK);
            ctx.set_aim(aim.0, aim.1);
            hit = ctx.attack(50);
        });
        e.tick(&mut b, t0);
        assert!(hit, "{v}: the attack went out");
        assert_eq!(
            (e.core.pose.yaw, e.core.pose.pitch),
            before,
            "{v}: the turn was held"
        );
        let looks: Vec<(f32, f32)> = e
            .outbound()
            .iter()
            .filter_map(|o| match o {
                Outbound::Move(
                    MovePacket::Look { yaw, pitch, .. }
                    | MovePacket::PositionLook { yaw, pitch, .. },
                ) => Some((*yaw, *pitch)),
                _ => None,
            })
            .collect();
        assert!(
            looks.is_empty(),
            "{v}: no new look on the attack tick: {looks:?}"
        );
        e.outbound().clear();
        // The next tick turns.
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_controls(WALK);
            ctx.set_aim(aim.0, aim.1);
        });
        e.tick(&mut b, t0);
        assert_ne!(
            (e.core.pose.yaw, e.core.pose.pitch),
            before,
            "{v}: turned a tick later"
        );
    }
}

/// `sprinting()` is the sim's flag after this tick's packets: a sprint-off flags byte clears it
/// at once (while the pose still shows the last step's sprint), `attack_slows` then says no and
/// the attack indeed changes nothing. Without the packet both say yes, and after a first hit in
/// the tick `attack_slows` says no. Every version.
#[test]
fn sprint_queries_follow_the_server_flags() {
    let t0 = Instant::now();
    for v in VERSIONS {
        // Sprinting, no packet: a sprint hit slows; the second one in the tick does not.
        let mut e = sprinting_at(v, Kind::Player, t0);
        let mut seen = Vec::new();
        tick(&mut e, t0, |ctx| {
            ctx.set_controls(WALK);
            seen.push((ctx.sprinting(), ctx.attack_slows(50)));
            assert!(ctx.attack(50));
            seen.push((ctx.sprinting(), ctx.attack_slows(50)));
            // A mob or an unknown entity never slows.
            seen.push((ctx.pose().sprinting, ctx.attack_slows(999)));
        });
        assert_eq!(seen, [(true, true), (true, false), (true, false)], "{v}");
        assert!(!e.core.pose.sprinting, "{v}: the hit ended the sprint");

        // The server's sprint-off flags byte before the attack tick.
        let run = |attack: bool| {
            let mut e = sprinting_at(v, Kind::Player, t0);
            e.sim.world_packet(&own_flags(v, 0x08)).unwrap();
            tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
            e.sim.world_packet(&own_flags(v, 0)).unwrap();
            let mut seen = None;
            tick(&mut e, t0, |ctx| {
                ctx.set_controls(WALK);
                seen = Some((ctx.pose().sprinting, ctx.sprinting(), ctx.attack_slows(50)));
                if attack {
                    assert!(ctx.attack(50));
                }
            });
            (seen, e.core.pose.motion)
        };
        let (plain_seen, plain) = run(false);
        let (seen, hit) = run(true);
        assert_eq!(seen, Some((true, false, false)), "{v}");
        assert_eq!(plain_seen, seen, "{v}");
        assert_eq!(hit, plain, "{v}: no slow-down");
    }
}

/// `press_slows` says what a queued left press on the pick does to the player, on every
/// version: a sprint hit slows (motion and sprint as after the press), a press after this
/// tick's `attack` does not, and on 1.9+ a press one tick before full sprint strength (the key
/// handling counts that tick first) slows where `attack_slows` says no.
#[test]
fn press_slows_matches_the_press() {
    let t0 = Instant::now();
    for v in VERSIONS {
        // (ticks since the last swing before the tick, attack() first) -> (attack_slows,
        // press_slows, the press slowed)
        let run = |since: Option<u32>, attack_first: bool, press: bool| {
            let mut e = sprinting_at(v, Kind::Player, t0);
            if let Some(t) = since {
                e.core.hands.ticks_since_swing = t;
            }
            let mut seen = (false, false);
            tick(&mut e, t0, |ctx| {
                ctx.set_controls(WALK);
                if attack_first {
                    assert!(ctx.attack(50));
                }
                seen = (ctx.attack_slows(50), ctx.press_slows(50));
                if press {
                    assert!(matches!(
                        ctx.press_preview(crate::hands::Button::Left),
                        crate::hands::PressOutcome::Entity(h) if h.id == 50
                    ));
                    assert!(ctx.press(crate::hands::Button::Left));
                }
            });
            (seen, e.core.pose.motion, e.core.pose.sprinting)
        };
        let slowed = |since: Option<u32>, attack_first: bool| {
            let (seen, with, sprint) = run(since, attack_first, true);
            let (_, without, _) = run(since, attack_first, false);
            (seen, with != without, sprint)
        };
        let (seen, slow, sprint) = slowed(None, false);
        assert_eq!(
            (seen.1, slow, sprint),
            (true, true, false),
            "{v}: a fresh press"
        );
        let (seen, slow, _) = slowed(None, true);
        assert_eq!((seen, slow), ((false, false), false), "{v}: after attack()");
        if v != GameVersion::V1_8_9 {
            let (seen, slow, _) = slowed(Some(4), false);
            assert_eq!((seen, slow), ((false, true), true), "{v}: one tick short");
            let (seen, slow, _) = slowed(Some(3), false);
            assert_eq!(
                (seen, slow),
                ((false, false), false),
                "{v}: two ticks short"
            );
        }
    }
}

/// `set_turn_rate` changes the aim's cap from this tick's turn on and stays; `turn_rate` reads
/// it; a bad value keeps the axis's cap.
#[test]
fn turn_rate_changes_mid_session() {
    let t0 = Instant::now();
    let v = VERSIONS[0];
    let mut e = setup(v);
    tick(&mut e, t0, |_| {});
    let y0 = e.core.pose.yaw;
    let mut rate = (0.0, 0.0);
    tick(&mut e, t0, |ctx| {
        rate = ctx.turn_rate();
        ctx.set_aim(y0 + 90.0, 0.0);
    });
    assert_eq!(rate, (14.0, 10.5));
    let d1 = e.core.pose.yaw - y0;
    assert!(d1 > 13.0 && d1 < 14.5, "{d1}");
    tick(&mut e, t0, |ctx| {
        ctx.set_turn_rate(40.0, f64::NAN);
        rate = ctx.turn_rate();
        ctx.set_aim(y0 + 90.0, 0.0);
    });
    assert_eq!(rate, (40.0, 10.5));
    let d2 = e.core.pose.yaw - y0 - d1;
    assert!(d2 > 39.0 && d2 < 41.0, "{d2}");
    // Kept on the next ticks.
    tick(&mut e, t0, |ctx| {
        rate = ctx.turn_rate();
        ctx.set_aim(y0 + 90.0, 0.0);
    });
    assert_eq!(rate, (40.0, 10.5));
    assert!((e.core.pose.yaw - y0 - 90.0).abs() < 0.2);
}

// ---- queued presses (`TickContext::press`) ----

/// A player 2.5 blocks west of the bot (eye level), the bot looking at `look`, the entity's
/// drawn position settled.
fn facing(v: GameVersion, look: (f32, f32), t0: Instant) -> Engine<Box<dyn Sim>> {
    let mut e = setup(v);
    tick(&mut e, t0, |_| {});
    let s = e.core.pose.pos;
    put(&mut e, 50, Kind::Player, Vec3::new(s.x - 2.5, s.y, s.z));
    e.core.force_look(look);
    for _ in 0..4 {
        tick(&mut e, t0, |_| {});
    }
    assert_eq!((e.core.pose.yaw, e.core.pose.pitch), look, "{v}");
    e
}

/// The tick's hand packets in order: `swing` (a swing or a 26.3 punch), `attack`, others left
/// out. Asserts that they all come before the tick's movement packets.
fn hand_order(out: &[Outbound]) -> Vec<&'static str> {
    let last_hand = out.iter().rposition(|o| {
        matches!(
            o,
            Outbound::Swing | Outbound::Punch | Outbound::UseEntity { .. }
        )
    });
    let first_move = out.iter().position(|o| matches!(o, Outbound::Move(_)));
    if let (Some(h), Some(m)) = (last_hand, first_move) {
        assert!(h < m, "hand packets after the movement: {out:?}");
    }
    out.iter()
        .filter_map(|o| match o {
            Outbound::Swing | Outbound::Punch => Some("swing"),
            Outbound::UseEntity {
                target: 50,
                action: crate::common::EntityUse::Attack,
                ..
            } => Some("attack"),
            Outbound::UseEntity { .. } => Some("other use_entity"),
            _ => None,
        })
        .collect()
}

/// One tick: `presses` queued left presses after `f`; returns the tick's packets.
fn press_tick(
    e: &mut Engine<Box<dyn Sim>>,
    t0: Instant,
    presses: usize,
    mut f: impl FnMut(&mut TickContext<'_>),
) -> Vec<Outbound> {
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        f(ctx);
        for _ in 0..presses {
            assert!(ctx.press(hands::Button::Left));
        }
    });
    e.tick(&mut b, t0);
    std::mem::take(e.outbound())
}

/// N presses in one tick are N attacks on the crosshair's entity in the key handling, each with
/// its swing in the version's order (1.8: swing first; 1.9+: after the attack), all before the
/// movement packet; 1.9+ resets the cooldown on each. A right press is not queued.
#[test]
fn queued_presses_attack_in_the_version_order() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = facing(v, (90.0, 0.0), t0);
        let mut right = true;
        let out = press_tick(&mut e, t0, 2, |ctx| {
            right = ctx.press(hands::Button::Right);
        });
        assert!(!right, "{v}: the right button is not queued");
        let want: &[&str] = if v.caps().combat_1_9 {
            &["attack", "swing", "attack", "swing"]
        } else {
            &["swing", "attack", "swing", "attack"]
        };
        assert_eq!(hand_order(&out), want, "{v}");
        if v.caps().combat_1_9 {
            assert_eq!(e.core.hands.ticks_since_swing, 0, "{v}: cooldown reset");
        }
        // The presses were this tick's only: the next tick clicks nothing.
        let out = press_tick(&mut e, t0, 0, |_| {});
        assert_eq!(hand_order(&out), [] as [&str; 0], "{v}");
    }
}

/// Two sprint hits in one tick: the first unsprints and slows, the second (no sprint, no
/// knockback item) does not slow again; one stop goes out.
#[test]
fn queued_sprint_hits_slow_once() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = sprinting_at(v, Kind::Player, t0);
        let out = press_tick(&mut e, t0, 2, |ctx| ctx.set_controls(WALK));
        assert_eq!(
            hand_order(&out).iter().filter(|&&n| n == "attack").count(),
            2,
            "{v}: {out:?}"
        );
        assert_eq!(sprint_actions(&out), [EntityAction::StopSprinting], "{v}");
        assert!(!e.core.pose.sprinting, "{v}");
    }
}

/// On a tick with queued presses the turn comes first: the pitch turns onto the target (the old
/// look passes above its head) and the presses attack it, the movement packet carrying the
/// pick's look. The held button's press edge without queued presses picks after the turn too
/// (vanilla's key handling always reads the look the frames turned to before the tick).
#[test]
fn queued_presses_pick_after_the_turn() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = facing(v, (90.0, -10.0), t0);
        let out = press_tick(&mut e, t0, 1, |ctx| ctx.set_aim(90.0, 0.0));
        let want: &[&str] = if v.caps().combat_1_9 {
            &["attack", "swing"]
        } else {
            &["swing", "attack"]
        };
        assert_eq!(hand_order(&out), want, "{v}");
        let now = (e.core.pose.yaw, e.core.pose.pitch);
        assert!(now.0 == 90.0 && now.1.abs() < 0.2, "{v}: turned {now:?}");
        let looks: Vec<(f32, f32)> = out
            .iter()
            .filter_map(|o| match o {
                Outbound::Move(
                    MovePacket::Look { yaw, pitch, .. }
                    | MovePacket::PositionLook { yaw, pitch, .. },
                ) => Some((*yaw, *pitch)),
                _ => None,
            })
            .collect();
        assert_eq!(looks, [now], "{v}: the pick's look goes out");

        // The button edge alone: picked after the turn as well, a hit.
        // The preview and the planned look before the aim describe the old look (a miss),
        // after it the turned one (the hit the key handling then makes).
        let mut e = facing(v, (90.0, -10.0), t0);
        let mut seen = None;
        let out = press_tick(&mut e, t0, 0, |ctx| {
            let before = ctx.press_preview(hands::Button::Left);
            ctx.set_aim(90.0, 0.0);
            seen = Some((
                before,
                ctx.press_preview(hands::Button::Left),
                ctx.planned_look(),
            ));
            ctx.set_buttons(Buttons {
                left: true,
                right: false,
            });
        });
        assert_eq!(hand_order(&out), want, "{v}");
        let (before, after, planned) = seen.unwrap();
        assert!(
            matches!(before, hands::PressOutcome::Nothing),
            "{v}: {before:?}"
        );
        assert!(
            matches!(after, hands::PressOutcome::Entity(_)),
            "{v}: {after:?}"
        );
        assert_eq!(planned, now, "{v}");
        assert_eq!((e.core.pose.yaw, e.core.pose.pitch), now, "{v}");
    }
}

/// 1.8 picks with the head yaw (the yaw before this tick's turn) and every press of the tick
/// acts on that one pick: a yaw turn away from the target still attacks three times. 1.9+ pick
/// with the new yaw: the first press misses, and its miss delay holds back the other two (one
/// swing); with the button up the delay ends with the tick, so the next tick's press swings
/// again. In creative a miss has no delay: three swings.
#[test]
fn queued_presses_share_one_pick_and_the_miss_delay() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = facing(v, (90.0, 0.0), t0);
        let out = press_tick(&mut e, t0, 3, |ctx| ctx.set_aim(102.0, 0.0));
        assert!((e.core.pose.yaw - 102.0).abs() < 0.2, "{v}: turned");
        let order = hand_order(&out);
        if v.caps().combat_1_9 {
            assert_eq!(order, ["swing"], "{v}: one miss");
            assert_eq!(e.core.hands.ticks_since_swing, 0, "{v}: a miss resets");
        } else {
            assert_eq!(
                order,
                ["swing", "attack", "swing", "attack", "swing", "attack"],
                "{v}: one pick (head yaw)"
            );
        }
        // Looking at the sky: one swing per tick however many presses, the delay ends with
        // the tick (the button is up).
        e.core.force_look((90.0, -60.0));
        tick(&mut e, t0, |_| {});
        for _ in 0..2 {
            let out = press_tick(&mut e, t0, 3, |_| {});
            assert_eq!(hand_order(&out), ["swing"], "{v}");
        }
        // Held: the delay stays, the presses of the next ticks do nothing.
        let held = Buttons {
            left: true,
            right: false,
        };
        let out = press_tick(&mut e, t0, 2, |ctx| ctx.set_buttons(held));
        assert_eq!(hand_order(&out), ["swing"], "{v}");
        let out = press_tick(&mut e, t0, 2, |ctx| ctx.set_buttons(held));
        assert_eq!(hand_order(&out), [] as [&str; 0], "{v}");
        tick(&mut e, t0, |ctx| ctx.set_buttons(Buttons::default()));
        // Creative: no miss delay.
        e.core.game_mode = GameMode::Creative;
        let out = press_tick(&mut e, t0, 3, |_| {});
        assert_eq!(hand_order(&out), ["swing", "swing", "swing"], "{v}");
    }
}

/// An open screen or death drops the presses (and they do not wait for the next tick).
#[test]
fn queued_presses_dropped_behind_a_screen() {
    let t0 = Instant::now();
    for v in VERSIONS {
        let mut e = facing(v, (90.0, 0.0), t0);
        let out = press_tick(&mut e, t0, 2, |ctx| {
            ctx.open_inventory().unwrap();
        });
        assert_eq!(hand_order(&out), [] as [&str; 0], "{v}");
        let out = press_tick(&mut e, t0, 0, |ctx| {
            ctx.close_window().unwrap();
        });
        assert_eq!(hand_order(&out), [] as [&str; 0], "{v}");
    }
}

/// 1.16.5: a passenger's crosshair turns with the head yaw the last tick left
/// (`ClientPlayerEntity.getYaw(1.0F)` → `LivingEntity.getYaw`: `headYaw`, set by `tickNewAi`),
/// not with this tick's turn: in a minecart, a press right after turning away from a player
/// still attacks it; on foot (`this.yaw`) the same press misses.
#[test]
fn passenger_picks_with_the_last_head_yaw_1_16_5() {
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    let t0 = Instant::now();
    let v = GameVersion::V1_16_5;
    let run = |ride: bool| {
        let mut e = facing(v, (90.0, 0.0), t0);
        if ride {
            let s = e.core.pose.pos;
            let cart = ghast_data::v1_16_5::entities()
                .iter()
                .find(|e| e.name == "minecart")
                .map(|e| i32::from(e.id))
                .unwrap();
            let spawn = RawPacket::from_packet(&cb::SpawnEntity {
                entity_id: 60,
                object_uuid: uuid(60),
                r#type: cart,
                x: s.x,
                y: s.y,
                z: s.z,
                pitch: 0,
                yaw: 0,
                object_data: 0,
                velocity: ghast_protocol::defs::p47::types::Vec3i16 { x: 0, y: 0, z: 0 },
            })
            .unwrap();
            e.sim.world_packet(&spawn).unwrap();
            let board = RawPacket::from_packet(&cb::SetPassengers {
                entity_id: 60,
                passengers: vec![7],
            })
            .unwrap();
            e.sim.world_packet(&board).unwrap();
            assert!(e.sim.vehicle().is_some(), "riding the minecart");
            // Settle the seat (the head yaw follows the 90° look).
            for _ in 0..3 {
                tick(&mut e, t0, |_| {});
            }
        }
        e.outbound().clear();
        // This tick turns away to the north, then presses.
        e.core.force_look((180.0, 0.0));
        hand_order(&press_tick(&mut e, t0, 1, |_| {}))
    };
    assert_eq!(run(true), ["attack", "swing"], "riding: the old head yaw");
    assert_eq!(run(false), ["swing"], "on foot: this tick's yaw");
}

/// 26.x: the client's knockback is its `attack_knockback` attribute (`LivingEntity.getKnockback`
/// on a client level: the attribute / 2, no enchantment): a walking (not sprinting) hit on a
/// player slows the bot once the server synced a positive value, and not without it.
#[test]
fn attack_knockback_attribute_slows_without_sprint_26() {
    let t0 = Instant::now();
    for v in modern_versions() {
        let run = |kb: Option<f64>, attack: bool| {
            let mut e = setup(v);
            if let Some(base) = kb {
                e.handle(Inbound::Attributes {
                    entity_id: 7,
                    attributes: vec![crate::common::AttributeUpdate {
                        name: "attack_knockback",
                        base,
                        modifiers: Vec::new(),
                    }],
                });
            }
            for _ in 0..8 {
                tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
            }
            assert!(!e.core.pose.sprinting, "{v}");
            let s = e.core.sent.pos;
            put(&mut e, 50, Kind::Player, Vec3::new(s.x - 1.5, s.y, s.z));
            let mut slows = false;
            e.note_inbound(t0);
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                ctx.set_controls(WALK);
                slows = ctx.attack_slows(50);
                if attack {
                    assert!(ctx.attack(50));
                }
            });
            e.tick(&mut b, t0);
            (slows, e.core.pose.motion)
        };
        let (_, plain) = run(Some(1.0), false);
        let (slows, slowed) = run(Some(1.0), true);
        assert!(slows, "{v}");
        assert_ne!(slowed, plain, "{v}: slowed");
        let (slows, no_kb) = run(None, true);
        assert!(!slows, "{v}");
        let (_, walk) = run(None, false);
        assert_eq!(no_kb, walk, "{v}: no attribute, no slow-down");
        let (slows, zero) = run(Some(0.0), true);
        assert!(!slows && zero == walk, "{v}: a zero attribute");
    }
}

/// 1.16.5: a moving piston head that touches an entity the client view holds no section place
/// for (no packet path makes one; the tracker's test hook does) cannot move that entity's copy:
/// the tick is flagged `piston_uncertain`. The same push with the entity filed is modelled and
/// not flagged.
#[test]
fn piston_flags_an_entity_without_a_search_order_1_16_5() {
    let t0 = Instant::now();
    let v = GameVersion::V1_16_5;
    let block = |e: &mut Engine<Box<dyn Sim>>, id: i32, p: [i64; 3], tail: &[u8]| {
        let pos = ((p[0] & 0x3ff_ffff) << 38) | ((p[2] & 0x3ff_ffff) << 12) | (p[1] & 0xfff);
        let mut b = bytes::BytesMut::new();
        b.put_i64(pos);
        b.put_slice(tail);
        e.sim.world_packet(&RawPacket::new(id, b.freeze())).unwrap();
    };
    let run = |drop: bool| {
        use ghast_protocol::v1_16_5::play::clientbound as cb;
        let mut e = setup(v);
        tick(&mut e, t0, |_| {});
        let s = e.core.pose.pos;
        let p = [s.x.floor() as i64 - 6, 64, s.z.floor() as i64];
        // `piston[extended=false,facing=east]`, then its push (block 100, east = 5): the
        // head moves into the next cell east, where the zombie stands.
        block(&mut e, cb::id::BLOCK_CHANGE, p, &[0xcb, 0x0a]); // state 1355
        put(
            &mut e,
            50,
            Kind::Zombie,
            Vec3::new(p[0] as f64 + 1.5, 64.0, p[2] as f64 + 0.5),
        );
        tick(&mut e, t0, |_| {});
        if drop {
            e.sim.test_drop_search_order(50);
        }
        block(&mut e, cb::id::BLOCK_ACTION, p, &[0, 5, 100]);
        let mut flagged = false;
        for _ in 0..3 {
            tick(&mut e, t0, |_| {});
            flagged |= e.sim.piston_uncertain();
        }
        flagged
    };
    assert!(!run(false), "a filed zombie: modelled");
    assert!(run(true), "a zombie without a section place: flagged");
}

/// A respawn's new client player and its attributes. 26.x `ClientPacketListener.handleRespawn`:
/// `KEEP_ATTRIBUTE_MODIFIERS` keeps them all (`assignAllValues`), else only the base values
/// (`assignBaseValues`: the modifiers go). 1.16.5 copies them all with `copyMetadata`, else the
/// new player has the defaults, like every 1.12.2 respawn. Checked on the attack speed and
/// knockback the engine keeps and on the walking speed of the sim's player.
#[test]
fn respawn_keeps_what_the_new_player_keeps() {
    let t0 = Instant::now();
    let m = uuid::Uuid::from_u128(0x1234);
    let respawn = |e: &mut Engine<Box<dyn Sim>>, keep: u8| {
        e.handle(Inbound::Respawn {
            dimension: "0".into(),
            game_mode: GameMode::Survival,
            keep,
        });
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: 8.5,
            y: 64.0,
            z: 8.5,
            teleport_id: Some(2),
            ..Default::default()
        }));
        e.handle(Inbound::GameState {
            reason: 13,
            value: 0.0,
        });
    };
    // Legacy: attack speed base 1.6 plus 0.4.
    for (v, keep, want) in [
        (GameVersion::V1_12_2, 0, 4.0),
        (GameVersion::V1_16_5, 0, 4.0),
        (GameVersion::V1_16_5, 1, 2.0),
    ] {
        let mut e = setup(v);
        e.handle(Inbound::LegacyAttributes {
            entity_id: 7,
            movement_speed: None,
            attack_speed: Some((1.6, vec![(m, 0.4, 0)])),
        });
        assert_eq!(e.core.attack.speed, 2.0, "{v}");
        respawn(&mut e, keep);
        assert_eq!(e.core.attack.speed, want, "{v} keep {keep}");
        assert_eq!(e.core.hands.attack_speed, want, "{v} keep {keep}");
    }
    let attr = |name, base, modifiers| crate::common::AttributeUpdate {
        name,
        base,
        modifiers,
    };
    let id = || ghast_protocol::types::ByteString::from_static("minecraft:test");
    for v in modern_versions() {
        // Walks 12 ticks after a respawn; `speed`: the movement speed attribute before it.
        let walk = |speed: Option<(f64, bool)>, keep: u8| {
            let mut e = setup(v);
            let mut list = vec![
                attr("attack_speed", 1.6, vec![(id(), 0.4, 0)]),
                attr("attack_knockback", 1.0, vec![(id(), -1.0, 0)]),
            ];
            if let Some((base, modified)) = speed {
                let mods = if modified {
                    vec![(id(), 1.0, 1)]
                } else {
                    Vec::new()
                };
                list.push(attr("movement_speed", base, mods));
            }
            e.handle(Inbound::Attributes {
                entity_id: 7,
                attributes: list,
            });
            let before = (e.core.attack.speed, e.core.attack.knockback);
            assert_eq!(before, (2.0, false), "{v}");
            respawn(&mut e, keep);
            let attack = (e.core.attack.speed, e.core.attack.knockback);
            for _ in 0..12 {
                tick(&mut e, t0, |ctx| ctx.set_controls(WALK));
            }
            (attack, e.core.pose.pos)
        };
        let (attack, modified) = walk(Some((0.2, true)), 0);
        assert_eq!(attack, (1.6, true), "{v}: the base values");
        let (_, base_only) = walk(Some((0.2, false)), 0);
        assert_eq!(modified, base_only, "{v}: the speed modifier is gone");
        let (_, default) = walk(None, 0);
        assert_ne!(base_only, default, "{v}: the speed base stays");
        let (attack, kept) = walk(Some((0.2, true)), 1);
        assert_eq!(attack, (2.0, false), "{v}: all kept");
        assert_ne!(kept, base_only, "{v}: the speed modifier is kept");
    }
}

/// `TickContext::attack` of a spectator does what its attack key does. 26.x
/// `Minecraft.startAttack`: `MultiPlayerGameMode.spectate` (26.1 `spectate_entity`, 26.2+
/// `spectator_action`), no attack packet, no swing. 1.12.2 / 1.16.5
/// `ClientPlayerInteractionManager.attackEntity`: the attack packet (the server spectates
/// with it) and the swing, but no `attack` and no attack strength reset.
#[test]
fn spectator_attack_spectates() {
    let t0 = Instant::now();
    let mut versions = vec![GameVersion::V1_12_2, GameVersion::V1_16_5];
    versions.extend(modern_versions());
    for v in versions {
        let mut e = sprinting_at(v, Kind::Player, t0);
        e.handle(Inbound::GameState {
            reason: 3,
            value: 3.0,
        });
        tick(&mut e, t0, |_| {});
        e.core.hands.ticks_since_swing = 7;
        let mut hit = false;
        let names = tick(&mut e, t0, |ctx| hit = ctx.attack(50));
        let count = |n: &str| names.iter().filter(|x| **x == n).count();
        assert!(hit, "{v}");
        if v.caps().item_model == crate::version::ItemModel::Components {
            assert_eq!(
                (count("spectate"), count("use_entity"), count("swing")),
                (1, 0, 0),
                "{v}: {names:?}"
            );
        } else {
            assert_eq!(
                (count("spectate"), count("use_entity"), count("swing")),
                (0, 1, 1),
                "{v}: {names:?}"
            );
        }
        assert!(e.core.hands.attacks.is_empty(), "{v}: no attack");
        assert!(
            e.core.hands.ticks_since_swing >= 7,
            "{v}: no attack strength reset ({})",
            e.core.hands.ticks_since_swing
        );
    }
}

/// The modern versions this build has.
fn modern_versions() -> Vec<GameVersion> {
    let mut v = vec![GameVersion::V26_1, GameVersion::V26_2];
    #[cfg(feature = "v26_3")]
    v.push(GameVersion::V26_3);
    #[cfg(feature = "v26_4")]
    v.push(GameVersion::V26_4);
    v
}

/// A modern version's item id by name.
fn modern_item(v: GameVersion, name: &str) -> i32 {
    let id = match v {
        GameVersion::V26_1 => ghast_data::v26_1::Item::from_name(name).map(|i| i.id()),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ghast_data::v26_3::Item::from_name(name).map(|i| i.id()),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ghast_data::v26_4::Item::from_name(name).map(|i| i.id()),
        _ => ghast_data::v26_2::Item::from_name(name).map(|i| i.id()),
    };
    i32::from(id.unwrap())
}

/// 26.x `ctx.attack` with a spear in the main hand does what vanilla's attack key does with it
/// (`Minecraft.startAttack`, oracle `attacks.jsonl.gz`: the spear cases send no attack): below
/// the spear's `minimum_attack_charge` nothing at all, at full charge the `STAB` player action
/// (26.1 / 26.2 with the swing) and the attack strength ticker resets; never a `use_entity`
/// attack, and `attack_slows` / `press_slows` say no (a sprinting bot keeps its sprint). A
/// sword still attacks.
#[test]
fn spear_attack_stabs_like_the_attack_key() {
    let t0 = Instant::now();
    for v in modern_versions() {
        let run = |item: &str, since: u32| {
            let mut e = sprinting_at(v, Kind::Player, t0);
            e.inventory_mut().on_set_slot(
                0,
                36,
                Some(ghast_inventory::Stack::new(modern_item(v, item), 1, 0)),
            );
            e.core.hands.ticks_since_swing = since;
            let mut seen = (false, false, false);
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                ctx.set_controls(WALK);
                let slows = (ctx.attack_slows(50), ctx.press_slows(50));
                seen = (slows.0, slows.1, ctx.attack(50));
            });
            e.note_inbound(t0);
            e.tick(&mut b, t0);
            let reset = e.core.hands.ticks_since_swing;
            let out = e.outbound();
            let stabs = out
                .iter()
                .filter(|o| {
                    matches!(
                        o,
                        Outbound::Dig {
                            status: crate::common::DigStatus::Stab,
                            ..
                        }
                    )
                })
                .count();
            let names = names(out);
            let attacks = names.iter().filter(|n| **n == "use_entity").count();
            let swings = names.iter().filter(|n| **n == "swing").count();
            (seen, stabs, attacks, swings, e.core.pose.sprinting, reset)
        };
        let swing = usize::from(!v.caps().sends_punch);
        // Full charge (1.0 at 20 / 4 = 5 ticks with the default attack speed 4.0).
        let (seen, stabs, attacks, swings, sprinting, reset) = run("iron_spear", 100);
        assert_eq!(seen, (false, false, true), "{v}: full charge");
        assert_eq!((stabs, attacks, swings), (1, 0, swing), "{v}: full charge");
        assert!(sprinting, "{v}: a stab keeps the sprint");
        assert!(reset <= 1, "{v}: the ticker reset ({reset})");
        // Below the charge: nothing.
        let (seen, stabs, attacks, swings, _, _) = run("iron_spear", 1);
        assert_eq!(seen, (false, false, false), "{v}: below the charge");
        assert_eq!((stabs, attacks, swings), (0, 0, 0), "{v}: below the charge");
        // A sword attacks and slows as before.
        let (seen, stabs, attacks, _, sprinting, _) = run("iron_sword", 100);
        assert_eq!(seen, (true, true, true), "{v}: sword");
        assert_eq!((stabs, attacks), (0, 1), "{v}: sword");
        assert!(!sprinting, "{v}: the sword hit ended the sprint");
    }
}

/// A stick with an `attack_range` component: `min`, `max` (the creative pair too) and the hitbox
/// margin.
fn reaching_stick(v: GameVersion, [min, max, margin]: [f32; 3]) -> ghast_inventory::Stack {
    use ghast_protocol::types::slot::v775::ComponentPatch;
    type FromParts = fn(&[(i32, &[u8])], &[i32]) -> ComponentPatch;
    let (iv, patch): (_, FromParts) = match v {
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => (
            ghast_inventory::Version::V26_4,
            ComponentPatch::from_parts_778,
        ),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => (
            ghast_inventory::Version::V26_3,
            ComponentPatch::from_parts_777,
        ),
        GameVersion::V26_1 => (ghast_inventory::Version::V26_1, ComponentPatch::from_parts),
        _ => (
            ghast_inventory::Version::V26_2,
            ComponentPatch::from_parts_776,
        ),
    };
    let ty = ghast_inventory::modern::component_id(iv, "attack_range").unwrap();
    let body: Vec<u8> = [min, max, min, max, margin, 1.0f32]
        .iter()
        .flat_map(|f| f.to_be_bytes())
        .collect();
    let data =
        ghast_inventory::ItemData::Components(Box::new(patch(&[(ty, body.as_slice())], &[])));
    ghast_inventory::Stack::new(modern_item(v, "stick"), 1, 0).with_data(data)
}

/// 26.x: `entity_interaction_range` and an item's `attack_range` go up to 64 blocks
/// (`RangedAttribute(3.0, 0.0, 64.0)`, `AttackRange`'s codec): a press reaches a player 30 blocks
/// away when one of them does, and only then.
#[test]
fn a_long_reach_picks_far_entities_26() {
    let t0 = Instant::now();
    for v in modern_versions() {
        let run = |range: Option<f64>, reach: Option<f32>| {
            let mut e = facing(v, (90.0, 0.0), t0);
            let s = e.core.pose.pos;
            // (the near one of `facing` goes out of the way)
            e.sim.world_packet(&destroy(v, 50)).unwrap();
            put(&mut e, 50, Kind::Player, Vec3::new(s.x - 30.0, s.y, s.z));
            if let Some(base) = range {
                e.handle(Inbound::Attributes {
                    entity_id: 7,
                    attributes: vec![crate::common::AttributeUpdate {
                        name: "entity_interaction_range",
                        base,
                        modifiers: Vec::new(),
                    }],
                });
            }
            if let Some(max) = reach {
                e.inventory_mut()
                    .on_set_slot(0, 36, Some(reaching_stick(v, [0.0, max, 1.0])));
            }
            for _ in 0..4 {
                tick(&mut e, t0, |_| {});
            }
            let out = press_tick(&mut e, t0, 1, |_| {});
            hand_order(&out).contains(&"attack")
        };
        assert!(!run(None, None), "{v}: 3 blocks");
        assert!(run(Some(40.0), None), "{v}: the attribute");
        assert!(!run(Some(20.0), None), "{v}: an attribute too short");
        assert!(run(None, Some(40.0)), "{v}: the held item");
        assert!(!run(None, Some(20.0)), "{v}: an item too short");
    }
}

/// The crosshair picks read a list without the entities outside the pick's search box
/// (`PickAim::area`). Random crowds, looks, reaches and game modes on every version, with an
/// attack-range item in hand (26.x), without the client view and with an entity whose search
/// order is unknown (1.16.5): `target` / `target_entity`, `press_preview` and the key handling
/// find the same block, entity and hit point as with the whole list, and send the same.
#[test]
fn the_pick_area_changes_no_pick() {
    use super::pick::{LEFT_OUT, WHOLE_LISTS};
    fn whole<T>(f: impl FnOnce() -> T) -> T {
        WHOLE_LISTS.set(true);
        let r = f();
        WHOLE_LISTS.set(false);
        r
    }
    let t0 = Instant::now();
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut rnd = move |lo: f64, hi: f64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        lo + (seed >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
    };
    let mut versions = vec![
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ];
    versions.extend(modern_versions());
    for v in versions {
        let modern = v.caps().configuration_state;
        // Entities picked: by the sent pose, by the key handling, by an item's own ray; lists
        // that lost entities.
        let (mut sent, mut keys, mut item, mut shorter) = (0, 0, 0, 0);
        for round in 0..80 {
            // 0 / 1: plain; 2: creative; 3: long ranges (26.x); 4: an attack-range item (26.x).
            let kind = round % 5;
            let view = round % 4 != 3;
            let drop_order = v == GameVersion::V1_16_5 && round % 3 == 1;
            let ranges = [rnd(1.0, 40.0), rnd(1.0, 40.0)];
            let stick = [
                rnd(0.0, 2.0) as f32,
                rnd(2.0, 12.0) as f32,
                rnd(0.0, 1.0) as f32,
            ];
            let crowd: Vec<(Kind, Vec3)> = (0..40)
                .map(|k| {
                    let r = if k < 4 { 0.5 } else { 7.0 };
                    let far = if k % 8 == 7 { 3.0 } else { 1.0 };
                    (
                        if k % 3 == 0 {
                            Kind::Player
                        } else {
                            Kind::Zombie
                        },
                        Vec3::new(
                            8.5 + rnd(-r, r) * far,
                            64.0 + rnd(-r, r) * 0.4 * far,
                            8.5 + rnd(-r, r) * far,
                        ),
                    )
                })
                .collect();
            let mut engines = [(); 2].map(|()| {
                let mut e = setup(v);
                e.sim.set_entities(Some(
                    ghast_entity::Config::default()
                        .with_metadata(true)
                        .with_client_motion(view),
                ));
                e.core.test.record_hits = true;
                if kind == 2 {
                    e.handle(Inbound::GameState {
                        reason: 3,
                        value: 1.0,
                    });
                }
                if modern && kind == 3 {
                    let attribute = |name, base| crate::common::AttributeUpdate {
                        name,
                        base,
                        modifiers: Vec::new(),
                    };
                    e.handle(Inbound::Attributes {
                        entity_id: 7,
                        attributes: vec![
                            attribute("entity_interaction_range", ranges[0]),
                            attribute("block_interaction_range", ranges[1]),
                        ],
                    });
                }
                if modern && kind == 4 {
                    e.inventory_mut()
                        .on_set_slot(0, 36, Some(reaching_stick(v, stick)));
                }
                for (k, (kind, p)) in crowd.iter().enumerate() {
                    put(&mut e, 50 + k as i32, *kind, *p);
                }
                if drop_order {
                    e.sim.test_drop_search_order(50 + round);
                }
                e
            });
            for _ in 0..12 {
                let at = Vec3::new(rnd(7.5, 9.5), rnd(64.0, 65.0), rnd(7.5, 9.5));
                // Half of the looks go at an entity.
                let look = if rnd(0.0, 1.0) < 0.5 {
                    let p = crowd[rnd(0.0, 40.0) as usize].1;
                    let d = [p.x - at.x, p.y + 0.9 - (at.y + 1.62), p.z - at.z];
                    let flat = (d[0] * d[0] + d[2] * d[2]).sqrt();
                    (
                        (-d[0]).atan2(d[2]).to_degrees() as f32,
                        -d[1].atan2(flat).to_degrees() as f32,
                    )
                } else {
                    (rnd(-900.0, 900.0) as f32, rnd(-90.0, 90.0) as f32)
                };
                let buttons = Buttons {
                    left: rnd(0.0, 1.0) < 0.6,
                    right: rnd(0.0, 1.0) < 0.3,
                };
                let mut seen = Vec::new();
                for (n, e) in engines.iter_mut().enumerate() {
                    e.handle(Inbound::Teleport(crate::common::Teleport {
                        x: at.x,
                        y: at.y,
                        z: at.z,
                        yaw: look.0,
                        pitch: look.1,
                        teleport_id: Some(3),
                        ..Default::default()
                    }));
                    e.core.force_look(look);
                    let mut picks = (None, None);
                    let mut run = || {
                        press_tick(e, t0, 1, |ctx| {
                            ctx.set_buttons(buttons);
                            let before = LEFT_OUT.get();
                            let s = ctx.pick_sent();
                            WHOLE_LISTS.set(false);
                            let short = [
                                ctx.press_preview(hands::Button::Left),
                                ctx.press_preview(hands::Button::Right),
                            ];
                            let s2 = ctx.pick_sent();
                            shorter += u32::from(LEFT_OUT.get() > before);
                            let full = whole(|| {
                                (
                                    ctx.pick_sent(),
                                    [
                                        ctx.press_preview(hands::Button::Left),
                                        ctx.press_preview(hands::Button::Right),
                                    ],
                                )
                            });
                            WHOLE_LISTS.set(n == 1);
                            assert_eq!((s2, short), full, "{v} round {round}: {look:?}");
                            assert_eq!(s, s2);
                            picks = s;
                        })
                    };
                    let out = if n == 1 { whole(run) } else { run() };
                    sent += u32::from(picks.1.is_some());
                    let hit = e.core.test.hit.take().map(|c| match c {
                        Crosshair::Entity { index, hit } => {
                            keys += 1;
                            item += u32::from(modern && kind == 4);
                            (e.core.pick.ids[index].0, Some(hit), None)
                        }
                        Crosshair::Block(b) => (-1, None, b),
                    });
                    seen.push((format!("{out:?}"), hit, picks));
                }
                assert_eq!(seen[0], seen[1], "{v} round {round}: {look:?} from {at:?}");
            }
        }
        println!("{v}: {sent} sent, {keys} keys, {item} item, {shorter} shorter");
        assert!(sent > 200 && keys > 200 && shorter > 1000, "{v}");
        assert!(!modern || item > 50, "{v}");
    }
}

/// 1.12.2, 1.16.5 and the modern versions, each with the ids of two foods.
fn versions_with_living_flags() -> Vec<(GameVersion, i32, i32)> {
    let id16 = |n| i32::from(ghast_data::v1_16_5::Item::from_name(n).unwrap().id());
    let mut all = vec![
        (GameVersion::V1_12_2, 322, 260),
        (
            GameVersion::V1_16_5,
            id16("golden_apple"),
            id16("chorus_fruit"),
        ),
    ];
    for v in modern_versions() {
        let id = |n| modern_item(v, n);
        all.push((v, id("golden_apple"), id("chorus_fruit")));
    }
    all
}

/// `slot` of the hotbar holds `count` of `item`, from the server.
fn hotbar(e: &mut Engine<Box<dyn Sim>>, slot: i16, item: i32, count: i32) {
    let stack = Some(ghast_inventory::Stack::new(item, count, 0));
    if e.core.opts.caps.window_confirm {
        e.core.inv.on_set_slot(0, 36 + slot, stack);
    } else {
        e.core.inv.on_set_slot_modern(0, 0, 36 + slot, stack);
    }
}

/// [`tick`], with the packets themselves.
fn sent(
    e: &mut Engine<Box<dyn Sim>>,
    t0: Instant,
    f: impl FnMut(&mut TickContext<'_>),
) -> Vec<Outbound> {
    e.outbound().clear();
    e.note_inbound(t0);
    e.tick(&mut Script(f), t0);
    std::mem::take(e.outbound())
}

const USE: Buttons = Buttons {
    left: false,
    right: true,
};

/// `ClientPlayerEntity.onTrackedDataSet` / `LocalPlayer.onSyncedDataUpdated`: our living flags from
/// the server end a use (an axe on the shield, a plugin): no release packet follows, and that same
/// tick walks at full speed. They begin one too, which the raised button then releases.
#[test]
fn the_servers_living_flags_end_and_begin_a_use() {
    use crate::common::UseEvent;
    let t0 = Instant::now();
    for (v, apple, _) in versions_with_living_flags() {
        let walk = |ctx: &mut TickContext<'_>, buttons| {
            ctx.set_controls(Controls {
                forward: true,
                ..Controls::NONE
            });
            ctx.set_buttons(buttons);
        };
        // `flags`: the server ends the use; else the released button does
        let end = |flags: bool| {
            let mut e = setup(v);
            hotbar(&mut e, 0, apple, 8);
            for _ in 0..5 {
                tick(&mut e, t0, |ctx| walk(ctx, USE));
            }
            e.sim.world_packet(&own_living_flags(v, 1)).unwrap();
            tick(&mut e, t0, |ctx| walk(ctx, USE));
            assert!(e.core.hands.using_item(), "{v}");
            if flags {
                e.sim.world_packet(&own_living_flags(v, 0)).unwrap();
            }
            let (mut using, mut seen) = (None, Vec::new());
            let out = sent(&mut e, t0, |ctx| {
                using = Some(ctx.using_item());
                seen = ctx.events().item_use().to_vec();
                walk(ctx, Buttons::default());
            });
            assert_eq!(using, Some(!flags), "{v}");
            assert!(!e.core.hands.using_item(), "{v}");
            let releases = out.iter().filter(|o| {
                matches!(o, Outbound::Dig { status, .. } if *status == DigStatus::ReleaseUseItem)
            });
            assert_eq!(releases.count(), usize::from(!flags), "{v}");
            tick(&mut e, t0, |ctx| walk(ctx, Buttons::default()));
            (e.core.pose.pos, seen)
        };
        let (by_server, seen) = end(true);
        assert!(
            matches!(seen[..], [UseEvent::Interrupted { .. }]),
            "{v}: {seen:?}"
        );
        assert_eq!(by_server, end(false).0, "{v}: walks like after a release");

        let mut e = setup(v);
        hotbar(&mut e, 0, apple, 8);
        e.sim.world_packet(&own_living_flags(v, 1)).unwrap();
        let mut using = false;
        let out = tick(&mut e, t0, |ctx| using = ctx.using_item());
        assert!(using && !e.core.hands.using_item(), "{v}: {out:?}");
    }
}

/// 1.16.5 `tickActiveItemStack`, 26.x `updatingUsingItem`: after the key handling, a use ends when
/// the hand holds another item (so the held button uses that one a tick later), and goes on over
/// another stack of the same item.
#[test]
fn a_slot_change_during_a_use_ends_it_only_for_another_item() {
    let t0 = Instant::now();
    let uses = |out: &[Outbound]| {
        out.iter()
            .filter(|o| matches!(o, Outbound::UseItem { .. }))
            .count()
    };
    for (v, apple, fruit) in versions_with_living_flags() {
        if v == GameVersion::V1_12_2 {
            continue; // the stack object counts there
        }
        for by_server in [false, true] {
            let mut e = setup(v);
            hotbar(&mut e, 0, apple, 8);
            hotbar(&mut e, 1, apple, 3);
            hotbar(&mut e, 2, fruit, 3);
            for _ in 0..6 {
                tick(&mut e, t0, |ctx| ctx.set_buttons(USE));
            }
            assert!(e.core.hands.using_item(), "{v}");
            let select = |e: &mut Engine<Box<dyn Sim>>, slot: u8| {
                if by_server {
                    e.handle(Inbound::HeldSlot(slot as i8));
                    e.core.inv.select(slot); // (the inventory reads the packet itself)
                }
                let out = sent(e, t0, |ctx| {
                    if !by_server {
                        ctx.select_slot(slot);
                    }
                });
                (uses(&out), e.core.hands.using_item())
            };
            assert_eq!(
                select(&mut e, 1),
                (0, true),
                "{v} {by_server}: the same item"
            );
            assert_eq!(
                select(&mut e, 2),
                (0, false),
                "{v} {by_server}: another item"
            );
            assert_eq!(
                select(&mut e, 2),
                (1, true),
                "{v} {by_server}: a tick later"
            );
        }
    }
}
