//! The client view of other entities through the engine on every version: the crosshair pick
//! tests the drawn (interpolated) box like vanilla's `updateTargetedEntity`, the entity events
//! reach the behaviour, and the store's clock is the tick in which the behaviour sees a packet.

use super::tests::{Script, engine, join};
use super::*;
use crate::common::{JoinGame, Teleport};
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

/// A zombie spawn at `p` in the version's layout.
fn zombie(v: GameVersion, id: i32, p: [f64; 3]) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    let pid = match v {
        GameVersion::V1_8_9 => {
            b.put_u8(54);
            for c in p {
                b.put_i32((c * 32.0).floor() as i32);
            }
            b.put_slice(&[0; 9]);
            b.put_u8(0x7f);
            ghast_protocol::v1_8::play::clientbound::id::SPAWN_ENTITY_LIVING
        }
        GameVersion::V1_12_2 | GameVersion::V1_16_5 => {
            b.put_u128(0x7465_7374 + id as u128);
            b.put_varint(if v == GameVersion::V1_12_2 { 54 } else { 102 });
            for c in p {
                b.put_f64(c);
            }
            b.put_slice(&[0; 9]);
            if v == GameVersion::V1_12_2 {
                b.put_u8(0xff);
                ghast_protocol::v1_12_2::play::clientbound::id::SPAWN_ENTITY_LIVING
            } else {
                ghast_protocol::v1_16_5::play::clientbound::id::SPAWN_ENTITY_LIVING
            }
        }
        _ => {
            b.put_u128(0x7465_7374 + id as u128);
            let (ty, pid) = (
                modern_entity_type!(v, "zombie"),
                modern_cb_id!(v, SPAWN_ENTITY),
            );
            b.put_varint(i32::from(ty));
            for c in p {
                b.put_f64(c);
            }
            // Zero velocity (LpVec3), pitch, yaw, head yaw, data.
            b.put_slice(&[0, 0, 0, 0]);
            b.put_varint(0);
            pid
        }
    };
    RawPacket::new(pid, b.freeze())
}

/// A relative move by `dz` blocks on z (on ground).
fn move_z(v: GameVersion, id: i32, dz: f64) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    let pid = if v == GameVersion::V1_8_9 {
        b.put_slice(&[0, 0, (dz * 32.0) as i8 as u8]);
        ghast_protocol::v1_8::play::clientbound::id::REL_ENTITY_MOVE
    } else if v == GameVersion::V26_3 {
        // 26.3 EntityMoveDelta: the properties VarInt (on ground, no steps) before the delta.
        b.put_varint(1);
        b.put_i16(0);
        b.put_i16(0);
        b.put_i16((dz * 4096.0) as i16);
        return RawPacket::new(modern_cb_id!(v, REL_ENTITY_MOVE), b.freeze());
    } else {
        b.put_i16(0);
        b.put_i16(0);
        b.put_i16((dz * 4096.0) as i16);
        match v {
            GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::REL_ENTITY_MOVE,
            GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::REL_ENTITY_MOVE,
            v => modern_cb_id!(v, REL_ENTITY_MOVE),
        }
    };
    b.put_u8(1);
    RawPacket::new(pid, b.freeze())
}

/// What the client sets up for entity tracking plus [`Interests::ENTITY_EVENTS`].
fn tracking(v: GameVersion) -> ghast_entity::Config {
    crate::client::entity_config(
        Interests::ENTITY_TRACKING | Interests::ENTITY_EVENTS,
        v.caps(),
    )
    .unwrap()
}

/// A zombie 2 blocks west of the eyes (which look west along z = 8.5) moves 0.5 blocks south.
/// Its server box leaves the ray at once, but vanilla's pick tests the drawn box, which
/// follows over the 3 interpolation steps after the packet: the pick keeps the zombie until
/// the drawn box (grown by the 1.8 margin of 0.1) no longer reaches z = 8.5. 26.x: the drawn
/// position was the tracker's position already.
#[test]
fn pick_follows_the_drawn_position() {
    for v in VERSIONS {
        let mut e = engine(v);
        e.sim.set_entities(Some(tracking(v)));
        join(&mut e);
        let t0 = Instant::now();
        e.note_inbound(t0);
        let mut picks = Vec::new();
        let mut events = Vec::new();
        let mut ticks = Vec::new();
        let mut tick = |e: &mut Engine<Box<dyn Sim>>, picks: &mut Vec<bool>| {
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                picks.push(ctx.target_entity().is_some_and(|h| h.id == 50));
                events.extend(ctx.events().entities().iter().copied());
                if let Some(z) = ctx.entities().and_then(|t| t.get(50)) {
                    ticks.push((ctx.tick(), z.spawn_tick(), z.position_tick()));
                }
            });
            e.tick(&mut b, t0);
        };
        // A few ticks until the level is in and the pose is sent.
        for _ in 0..3 {
            tick(&mut e, &mut Vec::new());
        }
        e.sim
            .world_packet(&zombie(v, 50, [6.5, 64.0, 8.5]))
            .unwrap();
        tick(&mut e, &mut picks);
        e.sim.world_packet(&move_z(v, 50, 0.5)).unwrap();
        for _ in 0..4 {
            tick(&mut e, &mut picks);
        }
        drop(tick);
        let expected: &[bool] = match v {
            // Drawn z after each step: 8.5, 8.667, 8.833, 9.0; box half width 0.3 + margin 0.1.
            GameVersion::V1_8_9 => &[true, true, true, true, false],
            // No margin since 1.9: 8.833 - 0.3 > 8.5.
            GameVersion::V1_12_2 | GameVersion::V1_16_5 => &[true, true, true, false, false],
            // 26.x: the tracker's own interpolation.
            _ => &[true, true, true, false, false],
        };
        assert_eq!(picks, expected, "{v:?}");
        // The spawn and the move reached the behaviour as events, in order.
        assert_eq!(events[0], ghast_entity::Event::Spawned(50), "{v:?}");
        assert!(events.contains(&ghast_entity::Event::Moved(50)), "{v:?}");
        // The clocks: spawned and moved in the ticks the behaviour first saw the packets.
        let (spawn_seen, spawned, _) = ticks[0];
        assert_eq!(spawned, Some(spawn_seen), "{v:?}");
        assert_eq!(ticks[1].2, Some(ticks[1].0), "{v:?}");
    }
}

/// The version's `animation` / `animate` packet: entity `id`, `action`.
fn animation(v: GameVersion, id: i32, action: u8) -> RawPacket {
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    b.put_u8(action);
    RawPacket::new(animation_id(v), b.freeze())
}

fn animation_id(v: GameVersion) -> i32 {
    match v {
        GameVersion::V1_8_9 => ghast_protocol::v1_8::play::clientbound::id::ANIMATION,
        GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::ANIMATION,
        GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::ANIMATION,
        v => modern_cb_id!(v, ANIMATION),
    }
}

/// Arm swings of tracked entities reach the behaviour as [`ghast_entity::Event::Swing`] with
/// [`Interests::ENTITY_EVENTS`] (1.9+: action 3 is the off hand; 1.8's action 3 is eating, no
/// swing; other actions and unknown entities give nothing). Without the interest the tracker
/// does not ask for the packet (1.16.5 and 26.x then drop it in the packet filter; 1.8 / 1.12
/// read it for the wake-up anyway) and queues nothing.
#[test]
fn arm_swings_are_entity_events() {
    for v in VERSIONS {
        let anim = animation_id(v);
        let t0 = Instant::now();
        for events in [true, false] {
            let mut e = engine(v);
            let interests = if events {
                Interests::ENTITY_TRACKING | Interests::ENTITY_EVENTS
            } else {
                Interests::ENTITY_TRACKING
            };
            e.sim
                .set_entities(crate::client::entity_config(interests, v.caps()));
            join(&mut e);
            assert_eq!(
                e.sim.entity_packet_ids().contains(&anim),
                events,
                "{v:?} events {events}"
            );
            e.note_inbound(t0);
            e.sim
                .world_packet(&zombie(v, 50, [6.5, 64.0, 8.5]))
                .unwrap();
            let mut seen: Vec<ghast_entity::Event> = Vec::new();
            let mut b = Script(|_: &mut TickContext<'_>| {});
            e.tick(&mut b, t0);
            for action in [0, 3, 1, 2, 4] {
                e.sim.world_packet(&animation(v, 50, action)).unwrap();
            }
            e.sim.world_packet(&animation(v, 51, 0)).unwrap();
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                seen.extend(
                    ctx.events()
                        .entities()
                        .iter()
                        .filter(|ev| matches!(ev, ghast_entity::Event::Swing { .. })),
                );
            });
            e.tick(&mut b, t0);
            let want: &[ghast_entity::Event] = match (events, v) {
                (false, _) => &[],
                (true, GameVersion::V1_8_9) => &[ghast_entity::Event::Swing {
                    id: 50,
                    off_hand: false,
                }],
                (true, _) => &[
                    ghast_entity::Event::Swing {
                        id: 50,
                        off_hand: false,
                    },
                    ghast_entity::Event::Swing {
                        id: 50,
                        off_hand: true,
                    },
                ],
            };
            assert_eq!(seen, want, "{v:?} events {events}");
        }
    }
}

/// Without [`Interests::ENTITY_EVENTS`] nothing is queued.
#[test]
fn entity_events_need_the_interest() {
    let v = GameVersion::V1_8_9;
    let mut e = engine(v);
    e.sim.set_entities(crate::client::entity_config(
        Interests::ENTITY_TRACKING,
        v.caps(),
    ));
    join(&mut e);
    let t0 = Instant::now();
    e.note_inbound(t0);
    e.sim
        .world_packet(&zombie(v, 50, [6.5, 64.0, 8.5]))
        .unwrap();
    let mut n = usize::MAX;
    let mut b = Script(|ctx: &mut TickContext<'_>| n = ctx.events().entities().len());
    e.tick(&mut b, t0);
    assert_eq!(n, 0);
}

/// While the player's column is not loaded the behaviour does not run: the entity events that
/// wait for it stay bounded, and the first tick in the world tells how many were dropped.
#[test]
fn entity_events_stay_bounded_outside_the_world() {
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        let run = |ticks: usize| {
            let mut e = engine(v);
            e.sim.set_entities(Some(tracking(v)));
            e.handle(Inbound::JoinGame(JoinGame {
                entity_id: 7,
                game_mode: GameMode::Survival,
                dimension: "0".into(),
                hardcore: false,
                dimension_nbt: None,
                respawn_screen: true,
            }));
            e.handle(Inbound::Teleport(Teleport {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                ..Default::default()
            }));
            let t0 = Instant::now();
            e.note_inbound(t0);
            e.sim
                .world_packet(&zombie(v, 50, [6.5, 64.0, 8.5]))
                .unwrap();
            for _ in 0..ticks {
                for _ in 0..3000 {
                    e.sim.world_packet(&move_z(v, 50, 0.0)).unwrap();
                }
                e.tick(&mut Script(|_: &mut TickContext<'_>| panic!("ran")), t0);
            }
            e
        };
        let waiting = |mut e: Engine<Box<dyn Sim>>| {
            let store = e.sim.entities_mut().unwrap();
            store.drain_events().len()
        };
        assert_eq!(waiting(run(1)), 3001, "{v:?}");
        assert_eq!(waiting(run(4)), MAX_PENDING_ENTITY_EVENTS, "{v:?}");
        let mut e = run(4);
        super::tests::load(&mut e, 0, 0);
        let mut seen = None;
        for _ in 0..2 {
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                let ev = ctx.events();
                seen.get_or_insert((ev.entities().len(), ev.entities_dropped()));
            });
            e.tick(&mut b, Instant::now());
        }
        let all = 1 + 4 * 3000;
        assert_eq!(
            seen,
            Some((MAX_PENDING_ENTITY_EVENTS, all - MAX_PENDING_ENTITY_EVENTS)),
            "{v:?}"
        );
    }
}

/// An armor stand (object 78) at `p` and its flags byte, in the layouts of 1.8.9 / 1.12.2.
fn armor_stand(v: GameVersion, id: i32, p: [f64; 3], flags: u8) -> [RawPacket; 2] {
    let old = v == GameVersion::V1_8_9;
    let mut b = bytes::BytesMut::new();
    b.put_varint(id);
    if !old {
        b.put_u128(0x7374 + id as u128);
    }
    b.put_u8(78);
    for c in p {
        if old {
            b.put_i32((c * 32.0).floor() as i32);
        } else {
            b.put_f64(c);
        }
    }
    // Pitch, yaw, object data 0 (1.12 always sends the velocity).
    b.put_slice(if old { &[0; 6] } else { &[0; 12] });
    let mut m = bytes::BytesMut::new();
    m.put_varint(id);
    let (spawn, data) = if old {
        m.put_slice(&[10, flags, 0x7f]);
        use ghast_protocol::v1_8::play::clientbound::id;
        (id::SPAWN_ENTITY, id::ENTITY_METADATA)
    } else {
        m.put_slice(&[11, 0, flags, 0xff]);
        use ghast_protocol::v1_12_2::play::clientbound::id;
        (id::SPAWN_ENTITY, id::ENTITY_METADATA)
    };
    [
        RawPacket::new(spawn, b.freeze()),
        RawPacket::new(data, m.freeze()),
    ]
}

/// `ArmorStandEntity.collides` is false for a marker (a hologram line): the crosshair passes
/// it, also where 1.8.9 grows its empty box by the margin of 0.1, with either tracking
/// interest. A plain stand is hit.
#[test]
fn the_crosshair_passes_marker_armor_stands() {
    for v in [GameVersion::V1_8_9, GameVersion::V1_12_2] {
        for interests in [Interests::ENTITIES, Interests::ENTITY_TRACKING] {
            // The feet on the ground, and at the height of the eyes.
            for y in [64.0, 65.625] {
                for (flags, hit) in [(0x10, false), (0x11, false), (0, y == 64.0)] {
                    let mut e = engine(v);
                    e.sim
                        .set_entities(crate::client::entity_config(interests, v.caps()));
                    join(&mut e);
                    let t0 = Instant::now();
                    e.note_inbound(t0);
                    let ids = e.sim.entity_packet_ids();
                    for p in armor_stand(v, 50, [6.5, y, 8.5], flags) {
                        // What `Client`'s packet filter lets through.
                        if ids.contains(&p.id) {
                            e.sim.world_packet(&p).unwrap();
                        }
                    }
                    let mut seen = None;
                    for _ in 0..3 {
                        let mut b = Script(|ctx: &mut TickContext<'_>| {
                            seen = ctx.target_entity().map(|h| h.id);
                        });
                        e.tick(&mut b, t0);
                    }
                    // (On 1.8.9 the margin lets the ray hit a plain stand from below its feet.)
                    let hit = hit || (flags == 0 && v == GameVersion::V1_8_9);
                    assert_eq!(
                        seen,
                        hit.then_some(50),
                        "{v:?} {interests:?} y {y} flags {flags:#x}"
                    );
                }
            }
        }
    }
}
