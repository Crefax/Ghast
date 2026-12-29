//! Phases of `Engine::tick_with` that depend on an option or on two things falling into one tick:
//! the correction history and the kinds of a teleport, the turn beside a slot change, the keys
//! under a screen, a fatigued dig, a behaviour that panics in `after_tick` or finishes.

use super::tests::{engine, opts};
use super::tests_answers::{all_versions, run, settled};
use super::*;
use crate::common::Teleport;

fn to(p: Vec3, relative: u32) -> Inbound {
    Inbound::Teleport(Teleport {
        x: p.x,
        y: p.y,
        z: p.z,
        yaw: 90.0,
        flags: (relative & 0x1f) as i8,
        relative,
        teleport_id: Some(1),
        ..Default::default()
    })
}

/// An engine with changed options.
fn with(v: GameVersion, f: impl FnOnce(&mut CoreOptions)) -> Engine<Box<dyn Sim>> {
    let mut o = opts(v);
    f(&mut o);
    Engine::new(o, engine(v).sim)
}

fn last_kind(e: &Engine<Box<dyn Sim>>) -> TeleportKind {
    e.core.pending.teleports.last().expect("a teleport").kind
}

const FORWARD: Controls = Controls {
    forward: true,
    ..Controls::NONE
};

/// [`TeleportKind`]: the first position is the spawn, the one after a respawn the respawn, one
/// back to the exact position sent last a correction, any other one other.
#[test]
fn teleports_are_told_apart() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        let mut kinds = Vec::new();
        let mut now = |e: &Engine<Box<dyn Sim>>| kinds.push(last_kind(e));
        let sent = e.core.sent.pos;
        e.handle(to(sent, 0));
        now(&e);
        e.handle(to(Vec3::new(sent.x + 1.0, sent.y, sent.z), 0));
        now(&e);
        // no absolute position: not a correction, wherever it leads
        e.handle(to(Vec3::default(), 0b111));
        now(&e);
        e.handle(Inbound::Respawn {
            dimension: "0".into(),
            game_mode: GameMode::Survival,
            keep: 0,
        });
        e.handle(to(sent, 0));
        now(&e);
        e.handle(to(sent, 0));
        now(&e);
        e.handle(Inbound::JoinGame(crate::common::JoinGame {
            entity_id: 7,
            game_mode: GameMode::Survival,
            dimension: "0".into(),
            hardcore: false,
            dimension_nbt: None,
            respawn_screen: true,
        }));
        // (a respawn that was never placed does not outlive the join: it was placed here)
        e.handle(to(sent, 0));
        now(&e);
        use TeleportKind::{Correction, Other, Respawn, Spawn};
        assert_eq!(
            kinds,
            [Correction, Other, Other, Respawn, Correction, Spawn],
            "{v:?}"
        );
    }
}

/// [`crate::Client::correction_history`]: under lag the server puts the player back to a position
/// sent several packets ago. With the history on that is a correction as long as the position is
/// among the last [`SENT_RING`]; standing still does not use up the ring; with it off only the
/// last position counts.
#[test]
fn an_old_position_is_a_correction_with_the_history_on() {
    for v in all_versions() {
        for history in [false, true] {
            let what = format!("{v:?} history {history}");
            let mut e = settled(with(v, |o| o.correction_history = history));
            let mut sent: Vec<Vec3> = Vec::new();
            let mut walk = |e: &mut Engine<Box<dyn Sim>>, ticks: usize| {
                for _ in 0..ticks {
                    // (from the middle of the chunk along the diagonal, slowly: still loaded)
                    run(e, |ctx| ctx.set_controls(FORWARD));
                    let p = e.core.sent.pos;
                    if sent.last() != Some(&p) {
                        sent.push(p);
                    }
                }
                sent.clone()
            };
            let way = walk(&mut e, 8);
            assert!(way.len() >= 6, "{what}: {way:?}");
            // still for longer than the ring is
            for _ in 0..40 {
                run(&mut e, |ctx| ctx.set_controls(Controls::NONE));
            }
            let old = way[way.len() - 4];
            e.handle(to(old, 0));
            let want = if history {
                TeleportKind::Correction
            } else {
                TeleportKind::Other
            };
            assert_eq!(last_kind(&e), want, "{what}");
            // the position the client had sent before that answer counts too
            let before = way[way.len() - 1];
            e.handle(to(Vec3::new(before.x, before.y + 1.0, before.z), 0));
            assert_eq!(last_kind(&e), TeleportKind::Other, "{what}");
            e.handle(to(old, 0));
            assert_eq!(last_kind(&e), want, "{what}");
        }
    }
}

/// `sent_ring` holds [`SENT_RING`] positions: an older one is not recognised any more.
#[test]
fn the_correction_history_has_an_end() {
    let v = GameVersion::V1_8_9;
    let mut e = settled(with(v, |o| o.correction_history = true));
    let at = |i: u8| Vec3::new(8.5, 64.0 + f64::from(i), 8.5);
    for i in 1..=SENT_RING + 2 {
        e.handle(to(at(i), 0));
    }
    // in the ring: the positions before the last, `SENT_RING` of them
    let kind = |e: &mut Engine<Box<dyn Sim>>, i| {
        let (ring, n, sent) = (e.core.sent_ring, e.core.sent_ring_at, e.core.sent);
        e.handle(to(at(i), 0));
        (e.core.sent_ring, e.core.sent_ring_at, e.core.sent) = (ring, n, sent);
        last_kind(e)
    };
    assert_eq!(kind(&mut e, SENT_RING + 2), TeleportKind::Correction);
    assert_eq!(kind(&mut e, 2), TeleportKind::Correction);
    assert_eq!(kind(&mut e, 1), TeleportKind::Other);
}

/// A slot change does not cost the tick its turn: the held slot goes out, and the movement packet
/// carries the look the aim turned to.
#[test]
fn a_tick_turns_and_changes_the_slot() {
    for v in all_versions() {
        let mut e = settled(engine(v));
        let before = e.core.pose.yaw;
        e.handle(Inbound::HeldSlot(5));
        let out = run(&mut e, |ctx| ctx.set_aim(before + 20.0, 5.0));
        let slot = out.iter().position(|o| *o == Outbound::HeldSlot(5));
        let look = out.iter().position(|o| {
            matches!(
                o,
                Outbound::Move(MovePacket::Look { .. } | MovePacket::PositionLook { .. })
            )
        });
        assert!(slot.is_some() && slot < look, "{v:?}: {out:?}");
        assert_ne!(e.core.sent.yaw, before, "{v:?}");
        assert!(e.core.turned && !e.core.aimed, "{v:?}");
        // nothing is left armed: the next tick is a plain one
        run(&mut e, |_| {});
        assert_eq!(e.core.armed & armed::TURN, 0, "{v:?}");
    }
}

/// [`crate::Client::gui_releases_keys`] off: the keys go on moving the player under a sign editor.
/// A dead player does not move all the same.
#[test]
fn keys_under_a_sign_editor_without_the_release() {
    for v in all_versions() {
        for releases in [true, false] {
            let what = format!("{v:?} releases {releases}");
            let mut e = settled(with(v, |o| o.gui_releases_keys = releases));
            e.core.sign = Some(crate::sign::OpenSign {
                editor: crate::sign::SignEditor::new(ghast_protocol::BlockPos::new(9, 64, 9), true),
                check_first_tick: false,
            });
            e.core.update_rare();
            e.core.controls = FORWARD;
            let keys = movement_controls(&mut e.core);
            assert_eq!(keys.forward, !releases, "{what}");
            e.core.dead = true;
            assert_eq!(movement_controls(&mut e.core), Controls::NONE, "{what}");
        }
    }
}

/// 1.16.5's own inventory: each key held when it opened stays released until it was let go of
/// once, each key pressed after that applies; the other versions release all of them.
#[test]
fn the_own_inventory_passes_each_key_pressed_anew() {
    let keys = |i: usize| {
        let on = |k| i == k || i == 7;
        Controls {
            forward: on(0),
            back: on(1),
            left: on(2),
            right: on(3),
            jump: on(4),
            sneak: on(5),
            sprint: on(6),
        }
    };
    for v in all_versions() {
        let mut e = settled(engine(v));
        run(&mut e, |ctx| ctx.open_inventory().unwrap());
        for i in 0..7 {
            // as if it had just opened
            e.core.screen_keys = None;
            let mut with = |c: Controls| {
                e.core.controls = c;
                movement_controls(&mut e.core)
            };
            let what = format!("{v:?} key {i}");
            assert_eq!(with(keys(7)), Controls::NONE, "{what}: all held");
            // key i let go of and pressed again: it alone applies
            let mut others = keys(7);
            let one = keys(i);
            others.forward &= !one.forward;
            others.back &= !one.back;
            others.left &= !one.left;
            others.right &= !one.right;
            others.jump &= !one.jump;
            others.sneak &= !one.sneak;
            others.sprint &= !one.sprint;
            assert_eq!(with(others), Controls::NONE, "{what}: let go of");
            let want = if v.caps().own_inventory_passes_keys {
                one
            } else {
                Controls::NONE
            };
            assert_eq!(with(keys(7)), want, "{what}: pressed again");
        }
    }
}

/// `getBlockBreakingSpeed`: mining fatigue slows a held dig, the first level to 0.3.
#[test]
fn a_held_dig_is_slowed_by_mining_fatigue() {
    use crate::common::DigStatus;
    let ticks = |v: GameVersion, fatigue: bool| {
        let mut e = settled(engine(v));
        if fatigue {
            e.handle(Inbound::EffectApplied(crate::common::StatusEffect {
                entity_id: 7,
                id: 4,
                amplifier: 0,
                duration: 9999,
                flags: 0,
            }));
        }
        (1..1200)
            .find(|_| {
                run(&mut e, |ctx| {
                    ctx.set_aim(90.0, 90.0);
                    ctx.set_buttons(Buttons {
                        left: true,
                        right: false,
                    });
                })
                .iter()
                .any(|o| matches!(o, Outbound::Dig { status, .. } if *status == DigStatus::Finish))
            })
            .unwrap_or_else(|| panic!("{v:?}: the block breaks"))
    };
    for v in all_versions() {
        let (plain, slow) = (ticks(v, false), ticks(v, true));
        let ratio = f64::from(slow) / f64::from(plain);
        assert!((3.0..3.5).contains(&ratio), "{v:?}: {plain} then {slow}");
    }
}

/// A behaviour that panics in `after_tick` is stopped (told so once), and the bot goes on: it
/// ticks, answers the server and wants no packets any more.
#[test]
fn a_panic_in_after_tick_stops_the_behaviour_only() {
    #[derive(Default)]
    struct Bad {
        ticks: u32,
        stopped: Vec<String>,
    }
    impl Behavior for Bad {
        fn interests(&self) -> Interests {
            Interests::CHAT
        }
        fn raw_packets(&self, _: GameVersion) -> std::borrow::Cow<'static, [i32]> {
            std::borrow::Cow::Borrowed(&[5])
        }
        fn tick(&mut self, _: &mut TickContext<'_>) {
            self.ticks += 1;
        }
        fn after_tick(&mut self, _: &TickView<'_>) {
            assert!(self.ticks < 3, "a panic on purpose");
        }
        fn stop(&mut self, reason: &str) {
            self.stopped.push(reason.to_owned());
        }
    }
    for v in all_versions() {
        let mut e = settled(engine(v));
        let mut b = Bad::default();
        let now = Instant::now();
        e.note_inbound(now);
        let before = e.core.tick;
        for i in 0..6 {
            assert_eq!(e.interests(&b) == Interests::CHAT, i < 3, "{v:?} {i}");
            assert_eq!(e.raw_packets(&b).len(), usize::from(i < 3), "{v:?} {i}");
            e.tick(&mut b, now);
            e.outbound().clear();
        }
        e.stop(&mut b, "over");
        assert_eq!((b.ticks, &*b.stopped), (3, &["panic".to_owned()][..]));
        assert_eq!(e.core.tick, before + 6, "{v:?}");
        assert_eq!(e.interests(&b), Interests::NONE, "{v:?}");
    }
}

/// 26.x: `Client::click_settle_ticks` reaches the inventory.
#[test]
fn the_click_settle_ticks_reach_the_inventory() {
    for v in all_versions() {
        let text = |n| format!("{:?}", with(v, |o| o.click_settle_ticks = n).core.inv);
        assert_ne!(text(Some(9)), text(None), "{v:?}");
        assert!(text(Some(9)).contains("settle: 9"), "{v:?}");
    }
}

/// A finished behaviour reads nothing any more, entity events included.
#[test]
fn a_finished_behaviour_leaves_no_entity_events() {
    use ghast_protocol::v1_8::play::clientbound::id;
    struct Done;
    impl Behavior for Done {
        fn tick(&mut self, _: &mut TickContext<'_>) {}
        fn running(&self) -> bool {
            false
        }
    }
    let mut e = settled(engine(GameVersion::V1_8_9));
    e.sim.set_entities(crate::client::entity_config(
        Interests::ENTITIES | Interests::ENTITY_EVENTS,
        GameVersion::V1_8_9.caps(),
    ));
    let now = Instant::now();
    for i in 1..=5u8 {
        // a zombie (type 54)
        let mut b = vec![100 + i, 54];
        for v in [8.5f64, 64.0, 4.5] {
            b.extend(((v * 32.0) as i32).to_be_bytes());
        }
        b.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0x7f]);
        let raw = ghast_protocol::RawPacket::new(id::SPAWN_ENTITY_LIVING, b.into());
        e.sim.world_packet(&raw).unwrap();
        e.note_inbound(now);
        e.tick(&mut Done, now);
        let store = e.sim.entities_mut().expect("tracked");
        assert_eq!(store.len(), usize::from(i));
        assert_eq!(store.drain_events().len(), 0, "tick {i}");
    }
}
