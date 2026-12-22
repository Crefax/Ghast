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

fn effect(id: i8, amplifier: i16) -> Inbound {
    Inbound::EffectApplied(crate::common::StatusEffect {
        entity_id: 7,
        id,
        amplifier: amplifier.clamp(-128, 127) as i8,
        full_amplifier: amplifier,
        duration: 600,
        flags: 0,
    })
}

/// Mining fatigue 255 (servers stop players from breaking blocks with it) arrives as the byte
/// -1 on the legacy versions: the strongest fatigue, not none. Haste -1 is no haste.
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
        assert_eq!(f.haste, 0, "{v:?}: {f:?}");
    }
}

/// 26.x takes amplifiers up to 255 (`MobEffectInstance`): from the packet to the physics.
#[test]
fn amplifier_255_on_26() {
    use ghast_protocol::v26_1::play::clientbound as cb;
    let raw = RawPacket::from_packet(&cb::EntityEffect {
        entity_id: 7,
        effect_id: 7, // jump boost
        amplifier: 300,
        duration: 600,
        flags: 0,
    })
    .unwrap();
    let mut wire = V26_1::wire_for(GameVersion::V26_1);
    let p = V26_1::decode_play(&raw, &mut wire).unwrap().unwrap();
    let mut e = joined(GameVersion::V26_1);
    e.handle(p);
    let mut seen = Vec::new();
    tick(&mut e, |ctx| {
        seen = ctx
            .effects()
            .iter()
            .map(|a| (a.id, a.amplifier, a.full_amplifier))
            .collect();
    });
    assert_eq!(seen, [(8, 127, 255)]);
    let jump = e.sim.modern_player().unwrap().effects.jump_boost;
    assert_eq!(jump, Some(255));
}

fn open_sign(e: &mut Engine<Box<dyn Sim>>) {
    e.core.sign = Some(crate::sign::OpenSign {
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
        assert!(e.core.sign.is_none(), "{v:?}");
        assert_eq!(signs(e.outbound()), 1, "{v:?}");
    }
    // 26.x: every respawn waits behind the loading screen, also in the same world.
    let mut e = joined(GameVersion::V26_1);
    open_sign(&mut e);
    respawn(&mut e, "0");
    assert!(e.core.sign.is_none());
    // The connection leaves the play state: nothing may be sent, the editor is gone.
    let mut e = joined(GameVersion::V26_1);
    open_sign(&mut e);
    e.handle(Inbound::StartConfiguration);
    assert!(e.core.sign.is_none());
    assert_eq!(signs(e.outbound()), 0);
}

/// 26.x: a respawn's loading screen replaces an open dialog.
#[test]
fn a_respawn_closes_the_dialog() {
    let mut e = joined(GameVersion::V26_1);
    e.handle(Inbound::ShowDialog(Arc::new(
        crate::dialog::decode_reference(0, None),
    )));
    assert!(e.core.dialog.is_some());
    respawn(&mut e, "0");
    assert!(e.core.dialog.is_none());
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

/// A join's player has the default attack attributes until the server sends its own.
#[test]
fn join_resets_the_attack_attributes() {
    let mut e = joined(GameVersion::V26_1);
    e.core.attack_speed = 1024.0;
    e.core.attack_bases = (1024.0, true);
    e.core.attack_knockback = true;
    e.handle(Inbound::StartConfiguration);
    e.handle(Inbound::JoinGame(JoinGame {
        entity_id: 7,
        game_mode: GameMode::Survival,
        dimension: "0".into(),
        hardcore: false,
        dimension_nbt: None,
        respawn_screen: true,
    }));
    assert_eq!(e.core.attack_speed, 4.0);
    assert_eq!(e.core.hands.attack_speed, 4.0);
    assert_eq!(e.core.attack_bases, (4.0, false));
    assert!(!e.core.attack_knockback);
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
