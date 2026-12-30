//! What a join, a respawn and a reconfiguration leave of a session in full swing: every part of
//! the player's state is set to something else first, so that a reset that is forgotten shows.

use super::tests::{engine, join};
use super::tests_answers::{all_versions, run, settled};
use super::*;
use crate::common::{
    ActiveEffect, AttributeUpdate, EffectEvent, Experience, JoinGame, StatusEffect, Teleport,
    TimeUpdate, Weather,
};

/// Our attributes as the version's packet has them: attack speed 6 (base 5), maximum health 30
/// (base 26), armor 7, attack knockback 1.5 (base 1).
fn attributes(e: &mut Engine<Box<dyn Sim>>) {
    if e.core.opts.caps.configuration_state {
        let a = |name, base, more: f64| AttributeUpdate {
            name,
            base,
            modifiers: vec![("ghast:test".into(), more, 0)],
        };
        e.handle(Inbound::Attributes {
            entity_id: 7,
            attributes: vec![
                a("attack_speed", 5.0, 1.0),
                a("max_health", 26.0, 4.0),
                a("armor", 2.0, 5.0),
                a("attack_knockback", 1.0, 0.5),
            ],
        });
    } else {
        let id = uuid::Uuid::from_u128(1);
        e.handle(Inbound::LivingAttributes {
            entity_id: 7,
            movement_speed: Some((0.1, vec![])),
            attack_speed: Some((5.0, vec![(id, 1.0, 0)])),
            max_health: Some(30.0),
            armor: Some(7.0),
        });
    }
}

/// A session with something in every place: slot 4, flying in creative, hurt, poisoned, asleep,
/// a sign editor and a dialog open, buttons and keys down, an aim, rain, experience.
fn busy(v: GameVersion) -> Engine<Box<dyn Sim>> {
    let mut e = settled(engine(v));
    e.track_hud(true, true);
    e.track_teams(true);
    e.track_scoreboard(true);
    e.track_maps(true);
    e.handle(Inbound::GameState {
        reason: 3,
        value: 1.0,
    });
    attributes(&mut e);
    e.handle(Inbound::Health(Health {
        health: 11.0,
        food: 13,
        saturation: 1.5,
        absorption: 0.0,
    }));
    e.core.health.absorption = 4.0;
    e.handle(Inbound::Experience(Experience::new(9, 0.5, 200)));
    for (reason, value) in [(1, 0.0), (7, 0.75), (8, 0.25)] {
        e.handle(Inbound::GameState { reason, value });
    }
    e.handle(Inbound::EffectApplied(StatusEffect {
        entity_id: 7,
        id: 1,
        amplifier: 2,
        duration: 300,
        flags: 3,
    }));
    e.handle(Inbound::EntityStatus {
        entity_id: 7,
        status: 2,
    });
    e.handle(Inbound::Title(crate::hud::TitleOp::Title(
        crate::hud::Text::from_text("title"),
    )));
    e.handle(Inbound::HeldSlot(4));
    e.handle(Inbound::Abilities(Abilities {
        flags: 1 | 2 | 4 | 8,
        ..Abilities::default()
    }));
    run(&mut e, |ctx| {
        ctx.set_aim(10.0, 20.0);
        ctx.set_controls(Controls {
            forward: true,
            sneak: true,
            ..Controls::NONE
        });
        ctx.set_buttons(Buttons {
            left: true,
            right: false,
        });
    });
    e.handle(Inbound::OpenWindow(3));
    if v.caps().configuration_state {
        let d = crate::dialog::decode_reference(0, None);
        e.handle(Inbound::ShowDialog(Arc::new(d)));
        e.handle(Inbound::TickingState {
            rate: 10.0,
            frozen: true,
        });
    }
    let c = &mut e.core;
    // (26.x opens an editor only where a sign stands)
    c.screens.sign = Some(crate::sign::OpenSign {
        editor: crate::sign::SignEditor::new(ghast_protocol::BlockPos::new(9, 64, 9), true),
        check_first_tick: false,
    });
    c.screens.sleeping = Some(ghast_protocol::BlockPos::new(1, 64, 1));
    c.update_rare();
    c.pending.clear();
    c.out.clear();
    assert!(c.abilities.flying() && c.abilities.creative_mode(), "{v:?}");
    assert_eq!((c.slot.held, c.attack.speed), (4, 6.0), "{v:?}");
    e
}

/// `UpdateSign` packets among `out`.
fn signs(out: &[Outbound]) -> usize {
    out.iter()
        .filter(|o| matches!(o, Outbound::UpdateSign { .. }))
        .count()
}

/// The new client player itself, after a join and after every respawn.
fn check_new_player(e: &Engine<Box<dyn Sim>>, what: &str) {
    let c = &e.core;
    assert!(
        !c.teleported_once && !c.ready && !c.dead && !c.aimed,
        "{what}"
    );
    assert_eq!(
        c.rare,
        c.screens.sign.is_some() || c.screens.sleeping.is_some(),
        "{what}"
    );
    assert_eq!(c.open_window, 0, "{what}");
    assert_eq!(c.sent, Pose::default(), "{what}");
    assert_eq!(c.controls, Controls::default(), "{what}");
    assert_eq!(c.buttons, Buttons::default(), "{what}");
    assert!(
        c.effects.is_empty() && c.active_effects.is_empty(),
        "{what}"
    );
    assert_eq!(c.pending.effects(), [EffectEvent::Cleared], "{what}");
    assert_eq!(c.last_hurt, None, "{what}");
    assert_eq!(c.shown.experience, Experience::default(), "{what}");
    assert_eq!(c.hands.attack_speed, c.attack.speed, "{what}");
    assert!((c.level.wait, c.level.near_loaded) == (0, 0) && !c.level.started);
    assert_ne!(c.level.gate, LevelGate::Loaded, "{what}");
}

/// Every respawn: into the same and another dimension, with each `keep` value of the packet
/// (bit 0 attributes, bit 1 entity data).
#[test]
fn a_respawn_makes_a_new_player() {
    for v in all_versions() {
        let caps = v.caps();
        let modern = caps.configuration_state;
        for dimension in ["0", "-1"] {
            for keep in 0..4u8 {
                let what = format!("{v:?} to {dimension} keep {keep}");
                let mut e = busy(v);
                let old = e.core.pose;
                e.handle(Inbound::Respawn {
                    dimension: dimension.into(),
                    game_mode: GameMode::Survival,
                    keep,
                });
                check_new_player(&e, &what);
                let c = &e.core;
                let other = dimension != "0";
                assert_eq!(c.dimension, dimension, "{what}");
                assert_eq!(c.game_mode, GameMode::Survival, "{what}");
                assert!(c.screens.sleeping.is_none(), "{what}");
                assert!(c.pending.respawned && !c.pending.joined, "{what}");
                assert!(c.respawned_unplaced && c.joined, "{what}");
                // the loading screen takes a sign editor, whose lines go out, and a dialog
                let screens = other || modern;
                assert_eq!(c.screens.sign.is_none(), screens, "{what}");
                assert_eq!(signs(&c.out), usize::from(screens), "{what}");
                assert!(c.screens.dialog.is_none(), "{what}");
                // a new level is dry, the same one keeps its weather
                let dry = c.shown.weather == Weather::default();
                assert_eq!(dry, other, "{what}");
                assert_eq!(
                    c.screens.terrain.is_some(),
                    other && caps.terrain_screen_keep_alive,
                    "{what}"
                );
                // the server hears of slot 0 at the next slot sync
                assert!(c.slot.from_server && c.armed & armed::SLOT != 0, "{what}");
                assert_eq!((c.slot.held, c.slot.sent), (0, 4), "{what}");
                // survival: no flight
                assert!(!c.abilities.flying() && !c.pose.flying, "{what}");
                assert!(!c.abilities.may_fly(), "{what}");
                // KEEP_ENTITY_DATA: the look and the motion
                if keep & 2 != 0 {
                    assert_eq!((c.pose.yaw, c.pose.pitch), (old.yaw, old.pitch), "{what}");
                    assert_eq!(c.pose.motion, old.motion, "{what}");
                } else {
                    assert_eq!((c.pose.yaw, c.pose.pitch), (-180.0, 0.0), "{what}");
                    assert_eq!(c.pose.motion, Vec3::default(), "{what}");
                }
                // KEEP_ATTRIBUTE_MODIFIERS: all of them; 26.x else the bases, before it nothing
                let (speed, health, armor) = if keep & 1 != 0 {
                    (6.0, 30.0, 7.0)
                } else if caps.respawn_keeps_attribute_bases {
                    (5.0, 26.0, 0.0)
                } else {
                    (4.0, 20.0, 0.0)
                };
                assert_eq!(c.attack.speed, speed, "{what}");
                assert_eq!(
                    (c.shown.max_health, c.shown.armor),
                    (health, armor),
                    "{what}"
                );
                let bases = caps.respawn_keeps_attribute_bases || (modern && keep & 1 != 0);
                assert_eq!(c.attack.knockback, bases, "{what}");
                // the food is the new player's; the health is full (before 26.x the maximum of the
                // attributes, and the old absorption) unless 26.x keeps the old data
                assert_eq!((c.health.food, c.health.saturation), (20, 5.0), "{what}");
                let healed = !modern || keep & 2 == 0;
                let want = match (modern, healed) {
                    (false, _) => (health, 4.0),
                    (true, true) => (20.0, 0.0),
                    (true, false) => (11.0, 4.0),
                };
                assert_eq!((c.health.health, c.health.absorption), want, "{what}");
                assert_eq!(c.pending.health_changed, healed, "{what}");
                // the server's own state goes on
                assert_eq!(c.time.tick_rate().frozen, modern, "{what}");
                let hud = c.hud.as_deref().unwrap();
                assert!(hud.title().is_some(), "{what}: the title stays");
                // and the session goes on from there
                back_in(&mut e, &what);
            }
        }
    }
}

/// Another login makes everything new, the level's own state included.
#[test]
fn a_join_makes_everything_new() {
    for v in all_versions() {
        let caps = v.caps();
        let what = format!("{v:?}");
        let mut e = busy(v);
        e.handle(Inbound::JoinGame(JoinGame {
            entity_id: 21,
            game_mode: GameMode::Spectator,
            dimension: "1".into(),
            hardcore: true,
            dimension_nbt: None,
            respawn_screen: false,
        }));
        check_new_player(&e, &what);
        let c = &e.core;
        assert_eq!((c.entity_id, &*c.dimension), (21, "1"), "{what}");
        assert_eq!(c.game_mode, GameMode::Spectator, "{what}");
        assert!(
            c.joined && c.pending.joined && !c.pending.respawned,
            "{what}"
        );
        assert!(!c.respawn_screen && c.shown.hardcore, "{what}");
        assert!(
            c.screens.dialog.is_none() && c.screens.sign.is_none(),
            "{what}"
        );
        assert!(c.screens.sleeping.is_none(), "{what}");
        assert_eq!(signs(&c.out), 0, "{what}: the old connection's sign");
        assert_eq!((c.slot.held, c.slot.sent), (0, 0), "{what}");
        assert!(!c.slot.from_server, "{what}");
        assert_eq!(c.health, Health::default(), "{what}");
        assert_eq!((c.attack.speed, c.attack.knockback), (4.0, false), "{what}");
        assert_eq!(c.attack.bases, (4.0, false), "{what}");
        assert_eq!((c.shown.max_health, c.shown.armor), (20.0, 0.0), "{what}");
        assert_eq!(c.shown.weather, Weather::default(), "{what}");
        assert_eq!(
            c.time.tick_rate(),
            crate::common::TickRate::default(),
            "{what}"
        );
        assert_eq!(c.pose.yaw, -180.0, "{what}");
        // `GameType.updatePlayerAbilities`: a spectator flies
        assert!(c.abilities.flying() && c.pose.flying, "{what}");
        assert_eq!(
            c.screens.terrain,
            caps.terrain_screen_keep_alive.then_some(0),
            "{what}"
        );
        // before 26.x the join sends the settings, then the brand
        let greeting = matches!(c.out[..], [Outbound::Settings(_), Outbound::Brand(_)]);
        assert_eq!(greeting, !caps.configuration_state, "{what}");
        assert!(greeting || c.out.is_empty(), "{what}: {:?}", c.out);
        back_in(&mut e, &what);
    }
}

/// `handleConfigurationStart`: the level and the player are gone, and with them the HUD, the
/// dialog and an open sign editor (whose lines have nowhere to go); no player ticks until the
/// next join.
#[test]
fn a_reconfiguration_drops_the_level() {
    for v in all_versions() {
        if !v.caps().configuration_state {
            continue;
        }
        let what = format!("{v:?}");
        let mut e = busy(v);
        e.handle(Inbound::StartConfiguration);
        // (the experience and the attributes stay until the login)
        e.core.shown.experience = Experience::default();
        check_new_player(&e, &what);
        assert!(!e.joined(), "{what}");
        let c = &e.core;
        assert!(
            c.screens.dialog.is_none() && c.screens.sign.is_none(),
            "{what}"
        );
        assert_eq!(signs(&c.out), 0, "{what}");
        assert!(c.hud.as_deref().unwrap().title().is_none(), "{what}");
        // (the sleep is forgotten by the login only; nothing reads it before)
        assert!(c.screens.sleeping.is_some(), "{what}");
        for _ in 0..3 {
            assert_eq!(run(&mut e, |_| panic!("ticked without a level")), []);
        }
        join(&mut e);
        back_in(&mut e, &what);
    }
}

/// The server places the player and the behaviour goes on: its keys move it again.
fn back_in(e: &mut Engine<Box<dyn Sim>>, what: &str) {
    e.handle(Inbound::Teleport(Teleport {
        x: 8.5,
        y: 64.0,
        z: 8.5,
        teleport_id: Some(3),
        ..Default::default()
    }));
    e.handle(Inbound::Time(TimeUpdate::legacy(100, 6000)));
    e.core.test_set_loaded();
    e.outbound().clear();
    let mut ticks = 0;
    for _ in 0..4 {
        run(e, |ctx| {
            ticks += 1;
            ctx.set_aim(-90.0, 0.0);
            ctx.set_controls(Controls {
                forward: true,
                ..Controls::NONE
            });
        });
    }
    assert_eq!(ticks, 4, "{what}");
}

/// A refreshed effect replaces the old one, a removed one is gone; both are events, and another
/// entity's effects are not ours.
#[test]
fn effects_are_replaced_and_removed() {
    let effect = |entity_id, id, amplifier| {
        Inbound::EffectApplied(StatusEffect {
            entity_id,
            id,
            amplifier,
            duration: 100,
            flags: 1,
        })
    };
    for v in all_versions() {
        let mut e = settled(engine(v));
        let at = e.core.tick + 1;
        let active = |id, amplifier| ActiveEffect {
            id,
            amplifier,
            duration: 100,
            flags: 1,
            received_tick: at,
        };
        for p in [
            effect(7, 1, 0),
            effect(7, 5, 1),
            effect(8, 3, 1),
            effect(7, 1, 2),
        ] {
            e.handle(p);
        }
        assert_eq!(e.core.active_effects, [active(1, 2), active(5, 1)], "{v:?}");
        for entity_id in [8, 7] {
            e.handle(Inbound::EffectRemoved { entity_id, id: 1 });
        }
        assert_eq!(e.core.active_effects, [active(5, 1)], "{v:?}");
        assert_eq!(e.core.effects.keys().collect::<Vec<_>>(), [&5], "{v:?}");
        let mut seen = Vec::new();
        run(&mut e, |ctx| seen = ctx.events().effects().to_vec());
        assert_eq!(
            seen,
            [
                EffectEvent::Applied(active(1, 0)),
                EffectEvent::Applied(active(5, 1)),
                EffectEvent::Applied(active(1, 2)),
                EffectEvent::Removed(1),
            ],
            "{v:?}"
        );
    }
}
