//! Phases of `Engine::tick_with` that depend on an option or on two things falling into one tick:
//! the correction history and the kinds of a teleport, the turn beside a slot change, the keys
//! under a screen, a fatigued dig, a behaviour that panics in `after_tick` or finishes.

use super::tests::{engine, opts};
use super::tests_answers::{all_versions, modern_versions, run, settled};
use super::*;
use crate::common::{DigStatus, Teleport};
use crate::version::DataSet;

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
        let (ring, sent) = (e.core.sent_ring.clone(), e.core.sent);
        e.handle(to(at(i), 0));
        (e.core.sent_ring, e.core.sent) = (ring, sent);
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
            e.core.screens.sign = Some(crate::sign::OpenSign {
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
            e.core.screens.held_keys = None;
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

/// The server opens a chest.
fn chest(e: &mut Engine<Box<dyn Sim>>) {
    let kind = ghast_inventory::WindowKind::Chest { rows: 3 };
    e.core.inv.on_open_window(5, Some(kind), "Menu".into());
    e.handle(Inbound::OpenWindow(5));
}

/// The dig packets of a tick with these buttons.
fn digs(
    e: &mut Engine<Box<dyn Sim>>,
    left: bool,
    right: bool,
    mut f: impl FnMut(&mut TickContext<'_>),
) -> Vec<DigStatus> {
    let out = run(e, |ctx| {
        ctx.set_buttons(Buttons { left, right });
        f(ctx);
    });
    let status = |o: &Outbound| match o {
        Outbound::Dig { status, .. } => Some(*status),
        _ => None,
    };
    out.iter().filter_map(status).collect()
}

/// Using the held stack (a golden apple; any item does on 26.x), the right button held.
fn eating(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = settled(engine(v));
    let apple = match e.core.opts.caps.data {
        DataSet::V1_8 | DataSet::V1_12 => 322,
        DataSet::V1_16_5 => i32::from(
            ghast_data::v1_16_5::Item::from_name("golden_apple")
                .unwrap()
                .id(),
        ),
        _ => 900,
    };
    let stack = Some(ghast_inventory::Stack::new(apple, 8, 0));
    if e.core.opts.caps.window_confirm {
        e.core.inv.on_set_slot(0, 36, stack);
    } else {
        e.core.inv.on_set_slot_modern(0, 0, 36, stack);
    }
    e.core.hands.test_start_using(apple as u16);
    assert_eq!(digs(&mut e, false, true, |_| {}), []);
    assert!(e.core.hands.using_item(), "{v:?}");
    e.core.hands.use_events.clear();
    e
}

/// `MinecraftClient.tick` handles no keys while a screen is open (`currentScreen == null`): a use
/// goes on behind a menu the server opens, to its finish or to the release after the menu.
#[test]
fn a_use_goes_on_behind_the_servers_screen() {
    use crate::common::UseEvent;
    for v in all_versions() {
        // finished behind it, the button held or not
        for held in [true, false] {
            let mut e = eating(v);
            chest(&mut e);
            for _ in 0..40 {
                assert_eq!(digs(&mut e, false, held, |_| {}), [], "{v:?}");
                assert!(e.core.hands.using_item(), "{v:?}");
            }
            e.handle(Inbound::EntityStatus {
                entity_id: 7,
                status: 9,
            });
            assert!(
                matches!(
                    e.core.hands.use_events[..],
                    [UseEvent::Finished { ticks: 41, .. }]
                ),
                "{v:?}: {:?}",
                e.core.hands.use_events
            );
            assert_eq!(digs(&mut e, false, held, |_| {}), [], "{v:?}");
        }
        // the menu closes first: a raised button releases in that tick, a held one goes on
        for held in [true, false] {
            let mut e = eating(v);
            chest(&mut e);
            digs(&mut e, false, held, |_| {});
            let out = digs(&mut e, false, held, |ctx| ctx.close_window().unwrap());
            let release: &[DigStatus] = if held {
                &[]
            } else {
                &[DigStatus::ReleaseUseItem]
            };
            assert_eq!(out, release, "{v:?}");
            assert_eq!(e.core.hands.using_item(), held, "{v:?}");
        }
        // the player's own inventory: at once
        let mut e = eating(v);
        let out = digs(&mut e, false, true, |ctx| ctx.open_inventory().unwrap());
        assert_eq!(out, [DigStatus::ReleaseUseItem], "{v:?}");
        // death: the player is replaced, nothing is released
        let mut e = eating(v);
        e.handle(Inbound::Health(Health {
            health: 0.0,
            ..Health::default()
        }));
        for _ in 0..5 {
            assert_eq!(digs(&mut e, false, false, |_| {}), [], "{v:?}");
        }
    }
}

/// A dig behind a menu the server opens: aborted in the first key handling after it (the button
/// was released, the next press starts anew), on 26.4 as it opens (`Gui.setScreen`).
#[test]
fn a_dig_goes_on_behind_the_servers_screen() {
    for v in all_versions() {
        let digging = || {
            let mut e = settled(engine(v));
            // (the turn takes some ticks)
            for _ in 0..20 {
                digs(&mut e, false, false, |ctx| ctx.set_aim(90.0, 89.5));
            }
            digs(&mut e, false, false, |_| {});
            assert_eq!(digs(&mut e, true, false, |_| {}), [DigStatus::Start]);
            assert_eq!(digs(&mut e, true, false, |_| {}), [], "{v:?}");
            e
        };
        let at_once = v.caps().screen_stops_dig;
        let abort = |now: bool| if now { vec![DigStatus::Abort] } else { vec![] };
        let mut e = digging();
        chest(&mut e);
        assert_eq!(digs(&mut e, true, false, |_| {}), abort(at_once), "{v:?}");
        for _ in 0..5 {
            assert_eq!(digs(&mut e, true, false, |_| {}), [], "{v:?}");
            assert_eq!(e.core.hands.mining().is_some(), !at_once, "{v:?}");
        }
        let out = digs(&mut e, true, false, |ctx| ctx.close_window().unwrap());
        assert_eq!(out, abort(!at_once), "{v:?}");
        let out = digs(&mut e, true, false, |_| {});
        assert_eq!(out, [DigStatus::Start], "{v:?}");
        let mut e = digging();
        let out = digs(&mut e, true, false, |ctx| ctx.open_inventory().unwrap());
        assert_eq!(out, [DigStatus::Abort], "{v:?}: the own inventory");
    }
}

/// Every tick of a screen sets the miss delay (`attackCooldown = 10000`), which the first key
/// handling with the left button up ends: a left click in the first tick after the screen does
/// nothing, one in the second counts. The right button waits for nothing.
#[test]
fn the_first_left_click_after_a_screen_is_lost() {
    use crate::hands::Button;
    let swings = |out: &[Outbound]| count_swings(out) + punches(out);
    fn punches(out: &[Outbound]) -> u64 {
        out.iter().filter(|o| **o == Outbound::Punch).count() as u64
    }
    for v in all_versions() {
        for own in [false, true] {
            let mut e = settled(engine(v));
            let click = |e: &mut _| swings(&run(e, |ctx| assert!(ctx.press(Button::Left))));
            assert_eq!(click(&mut e), 1, "{v:?}: a plain click");
            run(&mut e, |_| {});
            if own {
                run(&mut e, |ctx| ctx.open_inventory().unwrap());
            } else {
                chest(&mut e);
            }
            run(&mut e, |_| {});
            assert_eq!(click(&mut e), 0, "{v:?}: under the screen");
            let out = run(&mut e, |ctx| {
                ctx.close_window().unwrap();
                ctx.press(Button::Left);
            });
            assert_eq!(swings(&out), 0, "{v:?} own {own}: the first tick");
            assert_eq!(click(&mut e), 1, "{v:?} own {own}: the second");
        }
        // the right button: an item use in the first tick
        let mut e = eating(v);
        digs(&mut e, false, false, |_| {});
        chest(&mut e);
        digs(&mut e, false, false, |_| {});
        let right = Buttons {
            left: false,
            right: true,
        };
        let out = run(&mut e, |ctx| {
            ctx.close_window().unwrap();
            ctx.set_buttons(right);
        });
        let uses = |o: &Outbound| matches!(o, Outbound::Place { .. } | Outbound::UseItem { .. });
        assert!(out.iter().any(uses), "{v:?}: {out:?}");
    }
}

/// An open dialog (26.x) is a screen: both buttons and the presses are up, a use goes on behind
/// it, and after it the buttons reach the world again.
#[test]
fn a_dialog_takes_the_buttons() {
    use crate::hands::Button;
    for v in modern_versions() {
        let dialog = || Arc::new(crate::dialog::decode_reference(0, None));
        let mut e = eating(v);
        e.handle(Inbound::ShowDialog(dialog()));
        for _ in 0..5 {
            assert_eq!(digs(&mut e, true, false, |_| {}), [], "{v:?}");
            assert!(e.core.hands.using_item(), "{v:?}");
        }
        e.handle(Inbound::ClearDialog);
        let out = digs(&mut e, false, false, |_| {});
        assert_eq!(out, [DigStatus::ReleaseUseItem], "{v:?}");

        let mut e = settled(engine(v));
        for _ in 0..20 {
            digs(&mut e, false, false, |ctx| ctx.set_aim(90.0, 89.5));
        }
        e.handle(Inbound::ShowDialog(dialog()));
        for _ in 0..3 {
            let out = run(&mut e, |ctx| {
                ctx.set_buttons(Buttons {
                    left: true,
                    right: true,
                });
                ctx.press(Button::Left);
            });
            let acts = |o: &Outbound| {
                matches!(
                    o,
                    Outbound::Dig { .. }
                        | Outbound::Swing
                        | Outbound::Place { .. }
                        | Outbound::UseItem { .. }
                )
            };
            assert!(!out.iter().any(acts), "{v:?}: {out:?}");
        }
        // answered by the behaviour (Escape): the next tick but one digs
        let out = digs(&mut e, true, false, |ctx| {
            ctx.answer_dialog(&crate::dialog::DialogAnswer::close())
                .unwrap();
            assert!(ctx.dialog().is_none());
        });
        assert_eq!(out, [], "{v:?}");
        let out = digs(&mut e, true, false, |_| {});
        assert_eq!(out, [DigStatus::Start], "{v:?}");
    }
}

/// The screen before a respawn holds the first left click back too: the death screen, the loading
/// screen of a new dimension (26.x: of every respawn). A respawn without one (1.8.9 – 1.16.5, the
/// same dimension, alive) does not.
#[test]
fn the_first_left_click_after_a_respawn_is_lost() {
    use crate::hands::Button;
    for v in all_versions() {
        for (dead, elsewhere) in [(true, false), (false, true), (false, false)] {
            let mut e = settled(engine(v));
            run(&mut e, |_| {});
            if dead {
                e.handle(Inbound::Health(Health {
                    health: 0.0,
                    ..Health::default()
                }));
            }
            let dimension = if elsewhere {
                "elsewhere".into()
            } else {
                e.core.dimension.clone()
            };
            e.handle(Inbound::Respawn {
                dimension,
                game_mode: GameMode::Survival,
                keep: 0,
            });
            // the terrain screen of 1.8.9 ticks here
            run(&mut e, |_| {});
            e.handle(Inbound::Teleport(crate::common::Teleport {
                x: 8.5,
                y: 64.0,
                z: 8.5,
                teleport_id: Some(2),
                ..Default::default()
            }));
            // (26.x: the level's chunks follow)
            e.handle(Inbound::GameState {
                reason: 13,
                value: 0.0,
            });
            // the behaviour runs once the player stands in the world
            let (mut lost, mut ticks) = (None, 0);
            while lost.is_none() {
                let mut asked = false;
                let out = run(&mut e, |ctx| {
                    asked = true;
                    assert!(ctx.press(Button::Left));
                });
                if asked {
                    lost = Some(
                        !out.iter()
                            .any(|o| matches!(o, Outbound::Swing | Outbound::Punch)),
                    );
                }
                ticks += 1;
                assert!(ticks < 200, "{v:?}: no tick after the respawn");
            }
            let screen = dead || elsewhere || v.caps().configuration_state;
            assert_eq!(
                lost,
                Some(screen),
                "{v:?} dead {dead} elsewhere {elsewhere}"
            );
            let out = run(&mut e, |ctx| assert!(ctx.press(Button::Left)));
            let swung = out
                .iter()
                .any(|o| matches!(o, Outbound::Swing | Outbound::Punch));
            assert!(swung, "{v:?}: the second click");
        }
    }
}

/// So does the loading screen of the join itself; the button held down from then on, or pressed
/// again, reaches the world one tick later.
#[test]
fn the_first_left_click_after_the_join_is_lost() {
    for v in all_versions() {
        let swung = |out: &[Outbound]| {
            out.iter()
                .any(|o| matches!(o, Outbound::Swing | Outbound::Punch))
        };
        let press = |hold: bool| {
            let mut e = engine(v);
            super::tests::join_from_screen(&mut e);
            let mut seen: Vec<Vec<Outbound>> = Vec::new();
            for _ in 0..200 {
                let mut asked = false;
                let out = run(&mut e, |ctx| {
                    asked = true;
                    let down = hold || !seen.len().is_multiple_of(2);
                    ctx.set_buttons(Buttons {
                        left: down,
                        right: false,
                    });
                });
                if asked {
                    seen.push(out);
                }
                if seen.len() == 4 {
                    return seen;
                }
            }
            panic!("{v:?}: no tick after the join");
        };
        let held = press(true);
        assert!(!swung(&held[0]) && swung(&held[1]), "{v:?}: {held:?}");
        // the first press a tick later is no first one
        let again = press(false);
        assert!(!swung(&again[0]) && swung(&again[1]), "{v:?}: {again:?}");
    }
}
