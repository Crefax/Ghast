//! A new client player (join, respawn, reconfiguration) and the player's state around it: the
//! held slot, the sign editor, dialogs, being alive again; the enchanting button's packet, very
//! high effect amplifiers, and the event lists of a behaviour that has finished.

use super::tests::{Script, engine, join};
use super::*;
use crate::common::JoinGame;
use crate::version::{ClientVersion, V1_8, V1_12_2, V1_16_5, V26_1};
use ghast_inventory::Stack;
use ghast_protocol::{FrameDecoder, FrameEncoder, RawPacket};

const VERSIONS: [GameVersion; 5] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    GameVersion::V26_2,
];

fn joined(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    join(&mut e);
    e.note_inbound(Instant::now());
    for _ in 0..3 {
        e.tick(&mut Idle, Instant::now());
    }
    e.outbound().clear();
    e
}

fn respawn(e: &mut Engine<Box<dyn Sim>>, dimension: &str) {
    e.handle(Inbound::Respawn {
        dimension: dimension.into(),
        game_mode: GameMode::Survival,
        keep: 0,
    });
}

fn place(e: &mut Engine<Box<dyn Sim>>) {
    e.handle(Inbound::Teleport(crate::common::Teleport {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        teleport_id: Some(9),
        ..Default::default()
    }));
    e.core.test_set_loaded();
}

/// One tick of `f` as the behaviour; what it and the tick sent.
fn tick(e: &mut Engine<Box<dyn Sim>>, f: impl FnMut(&mut TickContext<'_>)) -> Vec<Outbound> {
    let now = Instant::now();
    e.note_inbound(now);
    e.tick(&mut Script(f), now);
    std::mem::take(e.outbound())
}

fn slots(out: &[Outbound]) -> Vec<i16> {
    out.iter()
        .filter_map(|o| match o {
            Outbound::HeldSlot(s) => Some(*s),
            _ => None,
        })
        .collect()
}

/// A new player's inventory starts at hotbar slot 0; the interaction manager still knows the
/// slot it sent last and tells the server the new one with its next tick
/// (`syncSelectedSlot` / `ensureHasSentCarriedItem`), so selecting the old slot again sends it.
#[test]
fn respawn_starts_at_slot_zero_and_says_so() {
    for v in VERSIONS {
        let mut e = joined(v);
        assert_eq!(slots(&tick(&mut e, |ctx| ctx.select_slot(3))), [3], "{v:?}");
        respawn(&mut e, "0");
        place(&mut e);
        let mut held = 9;
        let out = tick(&mut e, |ctx| held = ctx.held_slot());
        assert_eq!((held, slots(&out)), (0, vec![0]), "{v:?}");
        let out = tick(&mut e, |ctx| ctx.select_slot(3));
        assert_eq!(slots(&out), [3], "{v:?}: the old slot again");
        assert_eq!(e.core.inv.selected(), 3, "{v:?}");
    }
}

/// The server's held slot after a respawn (a dimension change sends the old one back) wins.
#[test]
fn respawn_keeps_the_slot_the_server_sends() {
    for v in VERSIONS {
        let mut e = joined(v);
        tick(&mut e, |ctx| ctx.select_slot(3));
        respawn(&mut e, "0");
        e.handle(Inbound::HeldSlot(3));
        place(&mut e);
        let mut held = 9;
        let out = tick(&mut e, |ctx| held = ctx.held_slot());
        assert_eq!((held, slots(&out)), (3, vec![]), "{v:?}");
    }
}

/// A join has a new interaction manager too: slot 0 on both sides, nothing to tell.
#[test]
fn join_starts_at_slot_zero() {
    for v in VERSIONS {
        let mut e = joined(v);
        tick(&mut e, |ctx| ctx.select_slot(3));
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        place(&mut e);
        let mut held = 9;
        let out = tick(&mut e, |ctx| held = ctx.held_slot());
        assert_eq!((held, slots(&out)), (0, vec![]), "{v:?}");
    }
}

/// The bytes a version writes for `o`, as one packet.
fn written<V: ClientVersion>(o: &Outbound) -> Option<RawPacket> {
    let mut enc = FrameEncoder::new();
    let mut wire = V::wire_for(V::GAME);
    V::write_play(&mut enc, o, &mut wire).unwrap();
    let mut dec = FrameDecoder::new();
    dec.push(&enc.take());
    dec.next_packet().unwrap()
}

/// The enchanting table's button reaches the wire on every legacy version.
#[test]
fn enchant_button_is_written() {
    fn check<V: ClientVersion>(v: GameVersion, lapis: Stack, sword: Stack) {
        use ghast_inventory::WindowKind;
        let mut e = joined(v);
        let inv = e.inventory_mut();
        inv.on_open_window(5, Some(WindowKind::Enchanting), "{}".into());
        inv.on_window_items(5, vec![Some(sword), Some(lapis)]);
        inv.set_experience_level(30);
        for (p, x) in [(0, 5), (1, 6), (2, 7)] {
            inv.on_window_property(5, p, x);
        }
        let mut r = None;
        let out = tick(&mut e, |ctx| r = Some(ctx.click_button(0)));
        assert!(matches!(r, Some(Ok(()))), "{v:?}: {r:?}");
        let o = out
            .iter()
            .find(|o| matches!(o, Outbound::Inventory(_)))
            .expect("the button's action");
        let raw = written::<V>(o).expect("a packet for the button");
        assert_eq!(&raw.body[..], [5, 0], "{v:?}");
    }
    let id16 = |n: &str| i32::from(ghast_data::v1_16_5::Item::from_name(n).unwrap().id());
    check::<V1_8>(
        GameVersion::V1_8_9,
        Stack::new(351, 10, 4),
        Stack::new(276, 1, 0),
    );
    check::<V1_12_2>(
        GameVersion::V1_12_2,
        Stack::new(351, 10, 4),
        Stack::new(276, 1, 0),
    );
    check::<V1_16_5>(
        GameVersion::V1_16_5,
        Stack::new(id16("lapis_lazuli"), 10, 0),
        Stack::new(id16("diamond_sword"), 1, 0),
    );
}

fn effect(id: i32, amplifier: i16) -> Inbound {
    Inbound::EffectApplied(crate::common::StatusEffect {
        entity_id: 7,
        id,
        amplifier,
        duration: 600,
        flags: 0,
    })
}

/// Mining fatigue 255 (servers stop players from breaking blocks with it) arrives as the byte
/// -1 on the legacy versions: the strongest fatigue, not none. Haste -1 is no haste, but on
/// 1.16.5 the first level (`StatusEffectUtil.getHasteAmplifier`: at least 0).
#[test]
fn amplifier_255_mining_levels() {
    for v in [
        GameVersion::V1_8_9,
        GameVersion::V1_12_2,
        GameVersion::V1_16_5,
    ] {
        let mut e = joined(v);
        e.handle(effect(4, -1));
        e.handle(effect(3, -1));
        let f = items::dig_factors(&e.core, false);
        assert!(f.fatigue >= 4, "{v:?}: {f:?}");
        let haste = u8::from(v == GameVersion::V1_16_5);
        assert_eq!(f.haste, haste, "{v:?}: {f:?}");
    }
}

/// 1.16.5 `StatusEffectUtil.hasHaste` / `getHasteAmplifier`: conduit power (29) digs like haste,
/// the larger amplifier counts. 1.8.9 and 1.12.2 have no such effect.
#[test]
fn conduit_power_digs_like_haste_1_16_5() {
    for (v, effects, want) in [
        (GameVersion::V1_16_5, vec![(29, 1)], 2),
        (GameVersion::V1_16_5, vec![(3, 0), (29, 1)], 2),
        (GameVersion::V1_16_5, vec![(3, 2), (29, 1)], 3),
        (GameVersion::V1_16_5, vec![(3, -1), (29, 0)], 1),
        (GameVersion::V1_16_5, vec![(2, 1)], 0),
        (GameVersion::V1_12_2, vec![(3, 0), (29, 1)], 1),
        (GameVersion::V1_8_9, vec![(29, 1)], 0),
    ] {
        let mut e = joined(v);
        for (id, amplifier) in &effects {
            e.handle(effect(*id, *amplifier));
        }
        let f = items::dig_factors(&e.core, false);
        assert_eq!(f.haste, want, "{v:?} {effects:?}");
    }
}

/// The held left button digs with it too: the block breaks after fewer ticks.
#[test]
fn a_held_dig_uses_conduit_power_1_16_5() {
    let ticks = |effects: &[(i32, i16)]| {
        let mut e = joined(GameVersion::V1_16_5);
        let floor =
            RawPacket::from_packet(&ghast_protocol::v1_16_5::play::clientbound::BlockChange {
                location: ghast_protocol::BlockPos::new(8, 63, 8),
                r#type: 1, // stone (the test chunks are empty)
            });
        e.sim.world_packet(&floor.unwrap()).unwrap();
        place(&mut e);
        for (id, amplifier) in effects {
            e.handle(effect(*id, *amplifier));
        }
        let finish = crate::common::DigStatus::Finish;
        (1..400)
            .find(|_| {
                tick(&mut e, |ctx| {
                    ctx.set_aim(90.0, 90.0);
                    ctx.set_buttons(Buttons {
                        left: true,
                        right: false,
                    });
                })
                .iter()
                .any(|o| matches!(o, Outbound::Dig { status, .. } if *status == finish))
            })
            .expect("the block breaks")
    };
    let plain = ticks(&[]);
    let conduit = ticks(&[(29, 4)]);
    assert!(conduit < plain, "{conduit} / {plain}");
    assert_eq!(conduit, ticks(&[(3, 4)]));
}

/// `entity_effect` (jump boost, amplifier `sent`) from the packet to the behaviour's view and
/// the engine's own table.
fn jump_boost_seen<V: ClientVersion>(
    v: GameVersion,
    raw: &RawPacket,
) -> (i16, Engine<Box<dyn Sim>>) {
    let mut wire = V::wire_for(v);
    let p = V::decode_play(raw, &mut wire).unwrap().unwrap();
    let mut e = joined(v);
    e.handle(p);
    let mut seen = Vec::new();
    tick(&mut e, |ctx| {
        seen = ctx.effects().iter().map(|a| (a.id, a.amplifier)).collect();
    });
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, 8);
    assert_eq!(e.core.effects.get(&8), Some(&seen[0].1));
    (seen[0].1, e)
}

/// 26.x takes amplifiers up to 255 (`MobEffectInstance`): from the packet to the physics.
#[test]
fn high_amplifiers_on_26() {
    use ghast_protocol::v26_1::play::clientbound as cb;
    for (sent, want) in [(127, 127), (128, 128), (255, 255), (300, 255), (-1, 0)] {
        let raw = RawPacket::from_packet(&cb::EntityEffect {
            entity_id: 7,
            effect_id: 7, // jump boost
            amplifier: sent,
            duration: 600,
            flags: 0,
        })
        .unwrap();
        let (seen, e) = jump_boost_seen::<V26_1>(GameVersion::V26_1, &raw);
        assert_eq!(seen, want, "{sent}");
        let jump = e.sim.modern_player().unwrap().effects.jump_boost;
        assert_eq!(jump, Some(want.into()), "{sent}");
    }
}

/// 1.8.9 reads the packet's byte signed: a server's 128 is -128 and its 255 is -1.
#[test]
fn high_amplifiers_on_1_8() {
    use ghast_protocol::v1_8::play::clientbound as cb;
    for (sent, want) in [(127u8, 127), (128, -128), (255, -1)] {
        let raw = RawPacket::from_packet(&cb::EntityEffect {
            entity_id: 7,
            effect_id: 8,
            amplifier: sent as i8,
            duration: 600,
            hide_particles: false,
        })
        .unwrap();
        let (seen, _) = jump_boost_seen::<V1_8>(GameVersion::V1_8_9, &raw);
        assert_eq!(seen, want, "{sent}");
    }
}

fn open_sign(e: &mut Engine<Box<dyn Sim>>) {
    e.core.screens.sign = Some(crate::sign::OpenSign {
        editor: crate::sign::SignEditor {
            pos: ghast_protocol::BlockPos::new(8, 64, 9),
            front: true,
        },
        check_first_tick: false,
    });
    e.core.update_rare();
}

fn signs(out: &[Outbound]) -> usize {
    out.iter()
        .filter(|o| matches!(o, Outbound::UpdateSign { .. }))
        .count()
}

/// Another world's loading screen replaces an open sign editor, which sends its lines then
/// (`removed()`); no editor is left to hold the keys.
#[test]
fn a_new_world_closes_the_sign_editor() {
    for v in VERSIONS {
        let mut e = joined(v);
        open_sign(&mut e);
        respawn(&mut e, "-1");
        assert!(e.core.screens.sign.is_none(), "{v:?}");
        assert_eq!(signs(e.outbound()), 1, "{v:?}");
    }
    // 26.x: every respawn waits behind the loading screen, also in the same world.
    let mut e = joined(GameVersion::V26_1);
    open_sign(&mut e);
    respawn(&mut e, "0");
    assert!(e.core.screens.sign.is_none());
    // The connection leaves the play state: nothing may be sent, the editor is gone.
    let mut e = joined(GameVersion::V26_1);
    open_sign(&mut e);
    e.handle(Inbound::StartConfiguration);
    assert!(e.core.screens.sign.is_none());
    assert_eq!(signs(e.outbound()), 0);
}

/// 26.x: a respawn's loading screen replaces an open dialog.
#[test]
fn a_respawn_closes_the_dialog() {
    let mut e = joined(GameVersion::V26_1);
    e.handle(Inbound::ShowDialog(Arc::new(
        crate::dialog::decode_reference(0, None),
    )));
    assert!(e.core.screens.dialog.is_some());
    respawn(&mut e, "0");
    assert!(e.core.screens.dialog.is_none());
}

/// Answering a sign while dead leaves the player dead for the tick's key handling.
#[test]
fn sign_written_while_dead_stays_dead() {
    let mut e = joined(GameVersion::V1_8_9);
    open_sign(&mut e);
    e.handle(Inbound::Health(crate::common::Health {
        health: 0.0,
        ..Default::default()
    }));
    tick(&mut e, |ctx| ctx.write_sign(&["x"]).unwrap());
    assert!(e.core.dead && e.core.rare);
    tick(&mut e, |_| {});
}

/// Health above 0 without a respawn (a plugin revives the player): alive again, and the
/// immediate-respawn rule stops asking.
#[test]
fn health_above_zero_revives() {
    for v in VERSIONS {
        let mut e = joined(v);
        let health = |h: f32| {
            Inbound::Health(crate::common::Health {
                health: h,
                food: 20,
                ..Default::default()
            })
        };
        e.handle(health(0.0));
        tick(&mut e, |_| {});
        assert!(e.core.dead, "{v:?}");
        e.handle(health(20.0));
        e.core.respawn_screen = false;
        let mut alive = false;
        let out = tick(&mut e, |ctx| alive = !ctx.is_dead());
        assert!(alive && !e.core.dead && !e.core.rare, "{v:?}");
        assert!(!out.iter().any(|o| matches!(o, Outbound::Respawn)), "{v:?}");
    }
}

/// The 20th tick of a death removes the player from the client's world: no movement packets after
/// it (26.3+: none in it), `tick_end` goes on. A respawn and a plugin that heals the dead player
/// bring the ticks back; the next death counts anew.
#[test]
fn a_dead_player_stops_ticking() {
    let health = |h: f32| {
        Inbound::Health(Health {
            health: h,
            food: 20,
            saturation: 5.0,
            absorption: 0.0,
        })
    };
    for v in all_versions() {
        let mut e = joined(v);
        let last = if v.caps().sends_changes_after_entities {
            19
        } else {
            20
        };
        // the last of 60 dead ticks that sent a movement packet
        let dead = |e: &mut Engine<Box<dyn Sim>>| {
            e.handle(health(0.0));
            let mut sent = 0;
            for t in 1..=60 {
                // (falling: a packet in every tick)
                e.sim.velocity(Vec3::new(0.3, 0.0, 0.0), false);
                let out = tick(e, |ctx| assert!(ctx.is_dead()));
                if out.iter().any(|o| matches!(o, Outbound::Move(_))) {
                    sent = t;
                }
                let ends = out.iter().filter(|o| **o == Outbound::TickEnd).count();
                assert_eq!(ends, usize::from(v.caps().sends_tick_end), "{v:?}");
            }
            sent
        };
        assert_eq!(dead(&mut e), last, "{v:?}");
        // healed without a respawn
        e.handle(health(20.0));
        e.sim.velocity(Vec3::new(0.3, 0.0, 0.0), false);
        let out = tick(&mut e, |_| {});
        assert!(
            out.iter().any(|o| matches!(o, Outbound::Move(_))),
            "{v:?}: {out:?}"
        );
        assert_eq!(dead(&mut e), last, "{v:?}: a second death");
        respawn(&mut e, "0");
        place(&mut e);
        e.sim.velocity(Vec3::new(0.3, 0.0, 0.0), false);
        let out = tick(&mut e, |_| {});
        assert!(
            out.iter().any(|o| matches!(o, Outbound::Move(_))),
            "{v:?}: respawned {out:?}"
        );
    }
}

/// `set_camera`: while the client looks through another entity its keys do not move the player and
/// no movement packet goes out; the sneak key is told, teleports are answered. Its own id, and a
/// respawn, give the eyes back; an entity the tracker does not know changes nothing.
#[test]
fn a_spectator_looking_through_an_entity_sends_no_movement() {
    use super::tests_combat::{Kind, put};
    let camera = |e: &mut Engine<Box<dyn Sim>>, id: u8| {
        let raw = RawPacket::new(0, bytes::Bytes::copy_from_slice(&[id]));
        e.handle(crate::version::set_camera(&raw).unwrap().unwrap());
    };
    let moves = |out: &[Outbound]| {
        out.iter()
            .filter(|o| matches!(o, Outbound::Move(_)))
            .count()
    };
    let sneaks = |out: &[Outbound]| {
        out.iter()
            .filter(|o| matches!(o, Outbound::EntityAction { .. } | Outbound::PlayerInput(_)))
            .count()
    };
    let keys = |sneak: bool| Controls {
        forward: true,
        sneak,
        ..Controls::default()
    };
    for v in all_versions() {
        let mut e = joined(v);
        e.handle(Inbound::GameState {
            reason: 3,
            value: 3.0,
        });
        for _ in 0..5 {
            tick(&mut e, |_| {});
        }
        let at = e.core.pose.pos;
        camera(&mut e, 42);
        for _ in 0..30 {
            let out = tick(&mut e, |ctx| {
                assert_eq!(ctx.camera_entity(), Some(42));
                ctx.set_controls(keys(false));
            });
            assert_eq!(moves(&out), 0, "{v:?}: {out:?}");
        }
        let now = e.core.pose.pos;
        assert_eq!((now.x, now.z), (at.x, at.z), "{v:?}: the keys do nothing");
        let out = tick(&mut e, |ctx| ctx.set_controls(keys(true)));
        assert_eq!((moves(&out), sneaks(&out)), (0, 1), "{v:?}: {out:?}");
        for _ in 0..5 {
            tick(&mut e, |ctx| ctx.set_controls(keys(true)));
        }
        assert_eq!(e.core.pose.pos, now, "{v:?}: sneaking does not sink either");
        // the server gives the eyes back: a teleport, then the camera packet
        place(&mut e);
        let answers = std::mem::take(e.outbound());
        assert!(!answers.is_empty(), "{v:?}");
        camera(&mut e, 7);
        let out = tick(&mut e, |ctx| {
            assert_eq!(ctx.camera_entity(), None);
            ctx.set_controls(keys(false));
        });
        assert_eq!(moves(&out), 1, "{v:?}: {out:?}");
        // sneaking sinks a flying player again, and where it drifts to while it looks through the
        // entity is told at once after that (nobody was told before)
        let y = e.core.pose.pos.y;
        let out = tick(&mut e, |ctx| {
            ctx.set_controls(Controls {
                sneak: true,
                ..Controls::default()
            });
        });
        assert!(e.core.pose.pos.y < y && moves(&out) == 1, "{v:?}: {out:?}");
        let y = e.core.pose.pos.y;
        camera(&mut e, 42);
        for _ in 0..60 {
            assert_eq!(moves(&tick(&mut e, |_| {})), 0, "{v:?}");
        }
        assert!(e.core.pose.pos.y < y, "{v:?}: drifts");
        camera(&mut e, 7);
        let out = tick(&mut e, |ctx| ctx.set_controls(Controls::default()));
        assert_eq!(moves(&out), 1, "{v:?}: {out:?}");
        camera(&mut e, 42);
        respawn(&mut e, "0");
        assert_eq!(e.core.camera, None, "{v:?}");

        let mut e = joined(v);
        e.sim.set_entities(crate::client::entity_config(
            crate::Interests::ENTITY_TRACKING,
            v.caps(),
        ));
        camera(&mut e, 42);
        assert_eq!(e.core.camera, None, "{v:?}: unknown");
        put(&mut e, 42, Kind::Zombie, Vec3::new(10.5, 64.0, 8.5));
        camera(&mut e, 42);
        assert_eq!(e.core.camera, Some(42), "{v:?}");
    }
}

/// 26.x `LocalPlayer.onGameModeChanged`: a player who turns spectator stops falling; the other mode
/// changes, a repeated one and the older versions leave the motion.
#[test]
fn spectator_mode_stops_the_fall_on_26() {
    let mode = |value: f32| Inbound::GameState { reason: 3, value };
    for v in all_versions() {
        let mut e = joined(v);
        let falling = Vec3::new(0.25, -0.5, 0.125);
        let speed = |e: &Engine<Box<dyn Sim>>| {
            let v = e.sim.velocity_now();
            (v.x, v.y, v.z)
        };
        let stops = v.caps().configuration_state;
        for (to, stops) in [(1.0, false), (3.0, stops), (3.0, false), (0.0, false)] {
            e.sim.velocity(falling, false);
            e.handle(mode(to));
            let y = if stops { 0.0 } else { falling.y };
            assert_eq!(speed(&e), (falling.x, y, falling.z), "{v:?} to {to}");
        }
    }
}

/// A join's player has the default attack attributes until the server sends its own.
#[test]
fn join_resets_the_attack_attributes() {
    let mut e = joined(GameVersion::V26_1);
    e.core.attack.speed = 1024.0;
    e.core.attack.bases = (1024.0, true);
    e.core.attack.knockback = true;
    e.handle(Inbound::StartConfiguration);
    e.handle(Inbound::JoinGame(JoinGame {
        entity_id: 7,
        game_mode: GameMode::Survival,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    }));
    assert_eq!(e.core.attack.speed, 4.0);
    assert_eq!(e.core.hands.attack_speed, 4.0);
    assert_eq!(e.core.attack.bases, (4.0, false));
    assert!(!e.core.attack.knockback);
}

/// A behaviour that has finished on its first tick, with the entity events on.
struct Done;
impl Behavior for Done {
    fn name(&self) -> &str {
        "done"
    }
    fn interests(&self) -> Interests {
        Interests::ENTITIES | Interests::ENTITY_EVENTS
    }
    fn tick(&mut self, _: &mut TickContext<'_>) {}
    fn running(&self) -> bool {
        false
    }
}

/// A finished behaviour stays connected (the player idles); nobody reads the events any more,
/// so they do not pile up.
#[test]
fn a_finished_behaviour_keeps_no_events() {
    let mut e = joined(GameVersion::V1_8_9);
    let now = Instant::now();
    e.note_inbound(now);
    e.tick(&mut Done, now);
    for _ in 0..50 {
        for _ in 0..20 {
            e.handle(effect(1, 0));
            e.handle(Inbound::EffectRemoved {
                entity_id: 7,
                id: 1,
            });
        }
        e.tick(&mut Done, now);
    }
    assert!(e.core.pending.more().effects.len() <= 40);
}

/// Every version of the engine tests, the newest ones included.
fn all_versions() -> Vec<GameVersion> {
    let mut v = VERSIONS.to_vec();
    #[cfg(feature = "v26_3")]
    v.push(GameVersion::V26_3);
    #[cfg(feature = "v26_4")]
    v.push(GameVersion::V26_4);
    v
}

fn respawn_keep(e: &mut Engine<Box<dyn Sim>>, keep: u8) {
    e.handle(Inbound::Respawn {
        dimension: "-1".into(),
        game_mode: GameMode::Survival,
        keep,
    });
}

/// A teleport to (8.5, 64, 8.5) with the look and the motion relative (bits 3 – 7, what a nether
/// portal sends) and `more` relative bits.
fn portal(yaw: f32, more: u32) -> Inbound {
    let relative = 0b1111_1000 | more;
    Inbound::Teleport(crate::common::Teleport {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        yaw,
        flags: (relative & 0x1f) as i8,
        relative,
        teleport_id: Some(9),
        ..Default::default()
    })
}

/// 26.x `ClientPacketListener.handleRespawn` with `KEEP_ENTITY_DATA` (a portal): the new player
/// takes the old one's entity data (sprinting, swimming, gliding, the pose, the spin), motion and
/// look; the portal's teleport is relative to them. Without it the player is new.
#[test]
fn a_portal_keeps_the_motion_and_the_look() {
    use ghast_physics::modern::{PlayerExt, PlayerState, Pose as BodyPose};
    const VEL: [f64; 3] = [0.25, -0.125, 0.5];
    for v in all_versions() {
        if !v.caps().configuration_state {
            continue;
        }
        let start = |keep: u8| {
            let mut e = joined(v);
            let mut p = PlayerState::new([8.5, 64.0, 8.5], 90.0, 30.0);
            p.vel = VEL;
            p.set_sprinting(true);
            p.swimming = true;
            p.set_pose(BodyPose::Swimming);
            let mut x = PlayerExt::default();
            x.fall_flying = true;
            x.spin_attack = true;
            e.sim.test_set_modern(p, x);
            (e.core.pose.yaw, e.core.pose.pitch) = (90.0, 30.0);
            respawn_keep(&mut e, keep);
            e
        };
        let body = |e: &Engine<Box<dyn Sim>>| {
            let p = e.sim.modern_player().unwrap();
            (p.sprinting, p.swimming, e.sim.gliding(), p.pose)
        };
        for keep in [2, 3] {
            let mut e = start(keep);
            e.handle(portal(0.0, 0));
            assert_eq!(e.sim.modern_player().unwrap().vel, VEL, "{v:?} keep {keep}");
            assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (90.0, 30.0), "{v:?}");
            let want = (true, true, true, BodyPose::Swimming);
            assert_eq!(body(&e), want, "{v:?} keep {keep}");

            // a portal across the other axis: the look turns and the motion with it
            let mut e = start(keep);
            e.handle(portal(90.0, 1 << 8));
            assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (180.0, 30.0), "{v:?}");
            let vel = e.sim.modern_player().unwrap().vel;
            for (got, want) in vel.iter().zip([-VEL[2], VEL[1], VEL[0]]) {
                assert!((got - want).abs() < 1e-3, "{v:?}: {vel:?}");
            }

            // an absolute teleport replaces both, the entity data stays
            let mut e = start(keep);
            place(&mut e);
            assert_eq!(e.sim.modern_player().unwrap().vel, [0.0; 3], "{v:?}");
            assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (0.0, 0.0), "{v:?}");
            assert_eq!(body(&e), want, "{v:?} keep {keep}");
        }
        for keep in [0, 1] {
            let mut e = start(keep);
            e.handle(portal(0.0, 0));
            assert_eq!(e.sim.modern_player().unwrap().vel, [0.0; 3], "{v:?}");
            let want = (false, false, false, BodyPose::Standing);
            assert_eq!(body(&e), want, "{v:?} keep {keep}");
        }
    }
}

/// The new player of a join and of a respawn looks along yaw -180, pitch 0 until the server's
/// position (1.8.9 / 1.12.2 `ClientPlayerInteractionManager.flipPlayer`, 1.16.5
/// `onGameJoin` / `onPlayerRespawn`, 26.x `handleLogin` / `handleRespawn` without
/// `KEEP_ENTITY_DATA`): a relative turn starts there.
#[test]
fn a_new_player_looks_along_minus_180() {
    for v in all_versions() {
        let mut e = engine(v);
        join(&mut e);
        (e.core.pose.yaw, e.core.pose.pitch) = (45.0, 30.0);
        respawn_keep(&mut e, 0);
        assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (-180.0, 0.0), "{v:?}");
        e.handle(portal(10.0, 0));
        assert_eq!(e.core.pose.yaw, -170.0, "{v:?}");
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        assert_eq!((e.core.pose.yaw, e.core.pose.pitch), (-180.0, 0.0), "{v:?}");
    }
}

/// 26.x `AttributeMap.assignAllValues` / `assignBaseValues` of a respawn mark the attributes
/// changed: the new player's box takes the `scale` of the old one in its first tick
/// (`refreshDirtyAttributes`), in the kept pose too.
#[test]
fn a_respawn_keeps_the_scaled_box() {
    use ghast_physics::modern::{AttributeKind, PlayerExt, PlayerState};
    for v in all_versions() {
        if !v.caps().configuration_state {
            continue;
        }
        for keep in [0, 1, 2, 3] {
            let mut e = joined(v);
            let mut p = PlayerState::new([8.5, 64.0, 8.5], 0.0, 0.0);
            p.apply_attribute(AttributeKind::Scale, 2.0, &[]);
            e.sim.test_set_modern(p, PlayerExt::default());
            respawn_keep(&mut e, keep);
            place(&mut e);
            tick(&mut e, |_| {});
            let p = e.sim.modern_player().unwrap();
            let size = [p.bb.max_x - p.bb.min_x, p.bb.max_y - p.bb.min_y];
            for (got, want) in size.iter().zip([1.2, 3.6]) {
                assert!((got - want).abs() < 1e-4, "{v:?} keep {keep}: {size:?}");
            }
        }
    }
}

/// A flying speed no server means (its sweep would hold the thread) is limited, not a number is
/// the normal one; the fastest that plugins set stays as it is.
#[test]
fn a_wild_flying_speed_is_limited() {
    for v in all_versions() {
        for (speed, kept) in [
            (1.0e9, 16.0),
            (f32::NEG_INFINITY, -16.0),
            (f32::NAN, 0.05),
            (10.0, 10.0),
            (0.05, 0.05),
        ] {
            let mut e = joined(v);
            place(&mut e);
            e.handle(Inbound::Abilities(crate::common::Abilities {
                flags: 6,
                flying_speed: speed,
                ..Default::default()
            }));
            assert_eq!(e.core.abilities.flying_speed, kept, "{v:?} {speed}");
            for _ in 0..40 {
                tick(&mut e, |ctx| {
                    ctx.set_controls(Controls {
                        forward: true,
                        jump: true,
                        sprint: true,
                        ..Controls::default()
                    });
                });
            }
            let p = e.core.pose.pos;
            let far = [p.x, p.y, p.z].iter().all(|c| c.abs() < 1.0e5);
            assert!(far, "{v:?} {speed}: {p:?}");
        }
    }
}

/// A motion no server means (not finite, or thousands of blocks per tick on two axes, whose sweep
/// would hold the thread) is ignored: the player keeps its own and the tick goes on. What a
/// cannon can do stays. The packets that carry one: the explosion's floats before 26.x (their
/// velocity packet ends at 4.1), on 26.x every motion packet and the teleport's delta.
#[test]
fn a_wild_motion_is_ignored() {
    let push = |e: &mut Engine<Box<dyn Sim>>, m: Vec3| e.handle(Inbound::ExplosionPush(m));
    let set = |e: &mut Engine<Box<dyn Sim>>, motion: Vec3| {
        e.handle(Inbound::Velocity {
            entity_id: 7,
            motion,
        });
    };
    let add = |e: &mut Engine<Box<dyn Sim>>, impulse: Vec3| {
        e.handle(Inbound::AddVelocity {
            entity_id: 7,
            impulse,
        });
    };
    let teleport = |e: &mut Engine<Box<dyn Sim>>, delta: Vec3| {
        let Inbound::Teleport(t) = portal(0.0, 0) else {
            unreachable!()
        };
        e.handle(Inbound::Teleport(crate::common::Teleport { delta, ..t }));
    };
    // an absolute motion, with ROTATE_DELTA
    let teleport_to = |e: &mut Engine<Box<dyn Sim>>, delta: Vec3| {
        let Inbound::Teleport(t) = portal(0.0, 0) else {
            unreachable!()
        };
        e.handle(Inbound::Teleport(crate::common::Teleport {
            delta,
            yaw: 90.0,
            relative: t.relative & 0x1f | 1 << 8,
            ..t
        }));
    };
    for v in all_versions() {
        let modern = v.caps().configuration_state;
        type Way<'a> = &'a dyn Fn(&mut Engine<Box<dyn Sim>>, Vec3);
        let ways: &[(&str, Way<'_>)] = if modern {
            &[
                ("push", &push),
                ("set", &set),
                ("add", &add),
                ("teleport", &teleport),
                ("teleport to", &teleport_to),
            ]
        } else {
            &[("push", &push), ("set", &set)]
        };
        for (name, send) in ways {
            let mut e = joined(v);
            place(&mut e);
            set(&mut e, Vec3::new(0.1, 0.2, 0.3));
            let before = e.sim.velocity_now();
            for m in [
                Vec3::new(1e9, 0.0, 1e9),
                Vec3::new(5e3, 0.0, -5e3),
                Vec3::new(0.0, 2e4, 0.0),
                Vec3::new(f64::NAN, 0.0, 0.0),
                Vec3::new(0.0, f64::NEG_INFINITY, 0.0),
            ] {
                send(&mut e, m);
                assert_eq!(e.sim.velocity_now(), before, "{v:?} {name} {m:?}");
            }
            // many pushes add up: no more than one of them could bring
            for _ in 0..100 {
                push(&mut e, Vec3::new(150.0, 0.0, 150.0));
            }
            let far = e.sim.velocity_now();
            assert!(far.x > 150.0 && far.x < 1e4, "{v:?} {name}: {far:?}");
            let start = Instant::now();
            for _ in 0..5 {
                tick(&mut e, |_| {});
            }
            // (a move of many blocks is swept through the world; generous, for a busy machine)
            assert!(start.elapsed().as_secs() < 60, "{v:?} {name}: too slow");
        }
    }
}
