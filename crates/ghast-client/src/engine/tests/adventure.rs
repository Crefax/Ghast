//! Digs where the client may not dig: adventure mode without a matching `CanDestroy` /
//! `can_break`, spectators, blocks beyond the world border (`attackBlock` /
//! `updateBlockBreakingProgress` / `breakBlock` of every version); right clicks beyond the
//! border; and the clicks of a player whose hands paddle a boat.

use super::tests::{Script, engine, join, names};
use super::*;
use crate::common::{DigStatus, Face};
use ghast_inventory::Stack;
use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt, Tag};
use ghast_protocol::{BlockPos, RawPacket};

const VERSIONS: &[GameVersion] = &[
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_1,
    #[cfg(feature = "v26_2")]
    GameVersion::V26_2,
    #[cfg(feature = "v26_3")]
    GameVersion::V26_3,
    #[cfg(feature = "v26_4")]
    GameVersion::V26_4,
];

/// The block under the player's feet (stone).
const UNDER: BlockPos = BlockPos::new(8, 63, 8);

/// A block change of [`UNDER`] to stone on 1.16.5 (its test columns are empty).
fn stone_under(e: &mut Engine<Box<dyn Sim>>) {
    let raw = RawPacket::from_packet(&ghast_protocol::v1_16_5::play::clientbound::BlockChange {
        location: UNDER,
        r#type: 1,
    });
    e.sim.world_packet(&raw.unwrap()).unwrap();
}

/// A player looking down at the stone it stands on, the left button up.
fn looking_down(v: GameVersion) -> (Engine<Box<dyn Sim>>, Instant) {
    let mut e = engine(v);
    join(&mut e);
    if v == GameVersion::V1_16_5 {
        stone_under(&mut e);
    }
    let t0 = Instant::now();
    for _ in 0..40 {
        tick(&mut e, t0, false);
    }
    assert!(e.core.broken_now.is_empty());
    (e, t0)
}

/// One tick with the look down and the left button up or held: the packet names and the digs.
fn tick(
    e: &mut Engine<Box<dyn Sim>>,
    t: Instant,
    left: bool,
) -> (Vec<&'static str>, Vec<DigStatus>) {
    tick_with(e, t, |ctx| {
        ctx.set_aim(0.0, 90.0);
        ctx.set_buttons(Buttons { left, right: false });
    })
}

/// One tick with `f`: the packet names and the digs.
fn tick_with(
    e: &mut Engine<Box<dyn Sim>>,
    t: Instant,
    f: impl FnMut(&mut TickContext<'_>),
) -> (Vec<&'static str>, Vec<DigStatus>) {
    e.outbound().clear();
    e.note_inbound(t);
    e.tick(&mut Script(f), t);
    let digs = e
        .outbound()
        .iter()
        .filter_map(|o| match o {
            Outbound::Dig { status, .. } => Some(*status),
            _ => None,
        })
        .collect();
    (names(e.outbound()), digs)
}

fn mode(e: &mut Engine<Box<dyn Sim>>, mode: f32) {
    e.handle(Inbound::GameState {
        reason: 3,
        value: mode,
    });
}

fn count(n: &[&str], what: &[&str]) -> usize {
    n.iter().filter(|x| what.contains(x)).count()
}

/// The swings of a tick (26.3: `punch`).
fn swings(n: &[&str]) -> usize {
    count(n, &["swing", "punch"])
}

/// Holds the left button for 12 ticks: digs none of them, swings on the press only.
fn no_dig(e: &mut Engine<Box<dyn Sim>>, t: Instant, what: &str) {
    for k in 0..12 {
        let (n, digs) = tick(e, t, true);
        assert!(digs.is_empty(), "{what}: {n:?}");
        assert_eq!(swings(&n), usize::from(k == 0), "{what} tick {k}: {n:?}");
    }
    tick(e, t, false);
}

/// `can_break` of 26.x with `body`, `CanDestroy` with `names` before.
fn tool(v: GameVersion, names: &[&str], body: &[u8]) -> Stack {
    use ghast_protocol::types::slot::v775::ComponentPatch;
    let nbt = |names: &[&str]| {
        RawNbt::from_named(&NamedTag {
            name: String::new(),
            tag: Tag::Compound(Compound(vec![(
                "CanDestroy".into(),
                Tag::List(List {
                    elem_type: 8,
                    items: names.iter().map(|s| Tag::String((*s).into())).collect(),
                }),
            )])),
        })
        .unwrap()
    };
    // `can_break` is 15 in each version's component registry.
    let parts: [(i32, &[u8]); 1] = [(15, body)];
    let patch = match v {
        GameVersion::V1_8_9 | GameVersion::V1_12_2 | GameVersion::V1_16_5 => {
            return Stack::new(1, 1, 0).with_nbt(Some(nbt(names)));
        }
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => ComponentPatch::from_parts_776(&parts, &[]),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ComponentPatch::from_parts_777(&parts, &[]),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ComponentPatch::from_parts_778(&parts, &[]),
        _ => ComponentPatch::from_parts(&parts, &[]),
    };
    Stack::new(1, 1, 0).with_data(ghast_inventory::ItemData::Components(Box::new(patch)))
}

/// `can_break` with one predicate: the blocks with these registry ids, nothing else asked.
fn blocks(ids: &[u8]) -> Vec<u8> {
    let mut b = vec![1, 1, ids.len() as u8 + 1];
    b.extend_from_slice(ids);
    b.extend_from_slice(&[0, 0, 0, 0]);
    b
}

fn hold(e: &mut Engine<Box<dyn Sim>>, stack: Option<Stack>) {
    match e.core.opts.caps.version {
        GameVersion::V1_8_9 | GameVersion::V1_12_2 | GameVersion::V1_16_5 => {
            e.core.inv.on_set_slot(0, 36, stack);
        }
        _ => e.core.inv.on_set_slot_modern(0, 0, 36, stack),
    }
}

/// Everything beyond a border of 2 blocks around (100, 100).
fn far_border(e: &mut Engine<Box<dyn Sim>>, v: GameVersion) {
    macro_rules! legacy {
        ($v:ident) => {{
            use ghast_protocol::$v::play::clientbound::WorldBorder;
            let none = WorldBorder {
                action: 0,
                radius: None,
                x: None,
                z: None,
                old_radius: None,
                new_radius: None,
                speed: None,
                portal_boundary: None,
                warning_time: None,
                warning_blocks: None,
            };
            vec![
                RawPacket::from_packet(&WorldBorder {
                    radius: Some(2.0),
                    ..none.clone()
                }),
                RawPacket::from_packet(&WorldBorder {
                    action: 2,
                    x: Some(100.0),
                    z: Some(100.0),
                    ..none
                }),
            ]
        }};
    }
    macro_rules! modern {
        ($v:ident) => {{
            use ghast_protocol::$v::play::clientbound as cb;
            vec![
                RawPacket::from_packet(&cb::WorldBorderSize { diameter: 2.0 }),
                RawPacket::from_packet(&cb::WorldBorderCenter { x: 100.0, z: 100.0 }),
            ]
        }};
    }
    let raws = match v {
        GameVersion::V1_8_9 => legacy!(v1_8),
        GameVersion::V1_12_2 => legacy!(v1_12_2),
        GameVersion::V1_16_5 => legacy!(v1_16_5),
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => modern!(v26_2),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => modern!(v26_3),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => modern!(v26_4),
        _ => modern!(v26_1),
    };
    for r in raws {
        e.sim.world_packet(&r.unwrap()).unwrap();
    }
}

/// `blockActionRestricted`: adventure mode digs nothing with an empty hand or a stack whose
/// `CanDestroy` / `can_break` does not name the block; with one that does it digs. The press
/// swings either way, the held ticks only while they dig.
#[test]
fn adventure_digs_only_what_the_stack_allows() {
    for &v in VERSIONS {
        let (mut e, t) = looking_down(v);
        mode(&mut e, 2.0);
        no_dig(&mut e, t, &format!("{v:?} empty hand"));
        hold(&mut e, Some(Stack::new(1, 1, 0)));
        no_dig(&mut e, t, &format!("{v:?} plain item"));
        hold(
            &mut e,
            Some(tool(v, &["minecraft:bedrock"], &blocks(&[90]))),
        );
        no_dig(&mut e, t, &format!("{v:?} another block"));
        // (stone's block id is 1 on 26.x)
        hold(
            &mut e,
            Some(tool(
                v,
                &["minecraft:bedrock", "minecraft:stone"],
                &blocks(&[90, 1]),
            )),
        );
        assert_eq!(tick(&mut e, t, true).1, [DigStatus::Start], "{v:?}");
        let (n, _) = tick(&mut e, t, true);
        assert_eq!(swings(&n), 1, "{v:?} held: {n:?}");
        // survival needs none
        tick(&mut e, t, false);
        hold(&mut e, None);
        mode(&mut e, 0.0);
        assert_eq!(tick(&mut e, t, true).1, [DigStatus::Start], "{v:?}");
    }
}

/// A block beyond the world border is not dug, in creative neither.
#[test]
fn no_dig_beyond_the_border() {
    for &v in VERSIONS {
        for m in [0.0, 1.0] {
            let (mut e, t) = looking_down(v);
            mode(&mut e, m);
            far_border(&mut e, v);
            no_dig(&mut e, t, &format!("{v:?} mode {m}"));
        }
    }
}

/// The mode changes in mid-dig: the held button digs on and sends the finish
/// (`updateBlockBreakingProgress` asks for no mode), but `breakBlock` breaks nothing.
#[test]
fn a_dig_in_progress_breaks_nothing_in_adventure() {
    for &v in VERSIONS {
        let (mut e, t) = looking_down(v);
        assert_eq!(tick(&mut e, t, true).1, [DigStatus::Start], "{v:?}");
        mode(&mut e, 2.0);
        let finished = (0..400).any(|_| tick(&mut e, t, true).1.contains(&DigStatus::Finish));
        assert!(finished, "{v:?}");
        assert_eq!(e.core.hands.broken, 0, "{v:?}");
        let q = e.sim.block_query(UNDER.x, UNDER.y, UNDER.z).unwrap();
        assert!(!q.air, "{v:?}: predicted a break");
    }
}

/// `TickContext::dig` is refused (nothing sent) where the client would not start the dig.
#[test]
fn dig_action_is_refused() {
    for &v in VERSIONS {
        let dig = |e: &mut Engine<Box<dyn Sim>>, t: Instant| {
            let mut taken = false;
            let (n, digs) = tick_with(e, t, |ctx| taken = ctx.dig(UNDER, Face::Up));
            assert_eq!(swings(&n), usize::from(taken), "{v:?}: {n:?}");
            assert_eq!(!digs.is_empty(), taken, "{v:?}");
            taken
        };
        let (mut e, t) = looking_down(v);
        for m in [2.0, 3.0] {
            mode(&mut e, m);
            assert!(!dig(&mut e, t), "{v:?} mode {m}");
        }
        for m in [0.0, 1.0] {
            let (mut e, t) = looking_down(v);
            mode(&mut e, m);
            far_border(&mut e, v);
            assert!(!dig(&mut e, t), "{v:?} mode {m} beyond the border");
        }
        let (mut e, t) = looking_down(v);
        assert!(dig(&mut e, t), "{v:?}");
    }
}

fn right(ctx: &mut TickContext<'_>) {
    ctx.set_aim(0.0, 90.0);
    ctx.set_buttons(Buttons {
        left: false,
        right: true,
    });
}

/// A right click on a block beyond the border: no block packet. 1.8.9 / 1.12.2 use the held
/// item in the air then; from 1.16.5 on the click fails and ends the key (no item use, no off
/// hand).
#[test]
fn right_click_beyond_the_border() {
    for &v in VERSIONS {
        let (mut e, t) = looking_down(v);
        far_border(&mut e, v);
        for held in [None, Some(Stack::new(1, 16, 0))] {
            let has_item = held.is_some();
            hold(&mut e, held);
            for _ in 0..6 {
                tick(&mut e, t, false);
            }
            e.outbound().clear();
            e.note_inbound(t);
            e.tick(&mut Script(right), t);
            let out = e.outbound();
            let blocks = out
                .iter()
                .any(|o| matches!(o, Outbound::Place { .. } | Outbound::PlaceInside { .. }));
            let items = out.iter().any(|o| matches!(o, Outbound::UseItem { .. }));
            assert!(!blocks, "{v:?}: {:?}", names(out));
            let legacy = matches!(v, GameVersion::V1_8_9 | GameVersion::V1_12_2);
            assert_eq!(items, legacy && has_item, "{v:?} {has_item}");
        }
    }
}

/// `TickContext::place` on a block beyond the border is refused.
#[test]
fn place_action_beyond_the_border() {
    for &v in VERSIONS {
        for far in [false, true] {
            let (mut e, t) = looking_down(v);
            hold(&mut e, None);
            if far {
                far_border(&mut e, v);
            }
            let mut taken = false;
            let (n, _) = tick_with(&mut e, t, |ctx| {
                taken = ctx.place(UNDER, Face::Up, Vec3::new(8.5, 64.0, 8.5));
            });
            assert_eq!(taken, !far, "{v:?} {far}: {n:?}");
        }
    }
}

/// A right click on an entity whose block is beyond the border: 26.x clicks nothing, the older
/// clients click it.
#[cfg(feature = "v26_2")]
#[test]
fn entity_click_beyond_the_border() {
    use super::tests_combat::{Kind, put, setup};
    for &v in VERSIONS {
        for far in [false, true] {
            let mut e = setup(v);
            put(&mut e, 50, Kind::Zombie, Vec3::new(6.5, 64.0, 8.5));
            if far {
                far_border(&mut e, v);
            }
            let t = Instant::now();
            let mut clicked = false;
            for _ in 0..30 {
                e.outbound().clear();
                e.note_inbound(t);
                let mut b = Script(|ctx: &mut TickContext<'_>| {
                    ctx.set_aim(90.0, 10.0);
                    ctx.set_buttons(Buttons {
                        left: false,
                        right: ctx.pose().pitch > 8.0,
                    });
                });
                e.tick(&mut b, t);
                clicked |= e
                    .outbound()
                    .iter()
                    .any(|o| matches!(o, Outbound::UseEntity { .. }));
            }
            let modern = v.caps().configuration_state;
            assert_eq!(clicked, !(far && modern), "{v:?} {far}");
        }
    }
}

/// The player boards a boat (entity 60) where it stands.
#[cfg(feature = "v26_2")]
fn board(e: &mut Engine<Box<dyn Sim>>, v: GameVersion) {
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    let mut b = bytes::BytesMut::new();
    b.put_varint(60);
    b.put_u128(60);
    let (spawn, passengers) = match v {
        GameVersion::V1_12_2 => {
            use ghast_protocol::v1_12_2::play::clientbound::id;
            b.put_u8(1);
            (id::SPAWN_ENTITY, id::SET_PASSENGERS)
        }
        GameVersion::V1_16_5 => {
            use ghast_protocol::v1_16_5::play::clientbound::id;
            let ty = ghast_data::v1_16_5::entities()
                .iter()
                .find(|e| e.name == "boat");
            b.put_varint(i32::from(ty.unwrap().id));
            (id::SPAWN_ENTITY, id::SET_PASSENGERS)
        }
        v => {
            b.put_varint(i32::from(modern_entity_type!(v, "oak_boat")));
            (
                modern_cb_id!(v, SPAWN_ENTITY),
                modern_cb_id!(v, SET_PASSENGERS),
            )
        }
    };
    for c in [8.5, 64.0, 8.5] {
        b.put_f64(c);
    }
    if v.caps().configuration_state {
        // no motion, pitch, yaw, head yaw, data
        b.put_slice(&[0; 5]);
    } else {
        // pitch, yaw, data, motion
        b.put_slice(&[0; 12]);
    }
    e.sim
        .world_packet(&RawPacket::new(spawn, b.freeze()))
        .unwrap();
    let mut b = bytes::BytesMut::new();
    b.put_varint(60);
    b.put_varint(1);
    b.put_varint(7);
    e.sim
        .world_packet(&RawPacket::new(passengers, b.freeze()))
        .unwrap();
}

/// 1.12.2+: `doAttack` / `doItemUse` do nothing while a movement key paddles the boat the
/// player sits in (the keys of the last tick, not of this one).
#[cfg(feature = "v26_2")]
#[test]
fn no_clicks_while_paddling() {
    use super::tests_combat::{Kind, put, setup};
    use crate::common::{Controls, EntityUse};
    for &v in VERSIONS.iter().filter(|v| **v != GameVersion::V1_8_9) {
        for paddling in [false, true] {
            let mut e = setup(v);
            hold(&mut e, Some(Stack::new(1, 16, 0)));
            board(&mut e, v);
            put(&mut e, 50, Kind::Zombie, Vec3::new(6.2, 64.0, 8.5));
            let t = Instant::now();
            let keys = Controls {
                right: paddling,
                ..Controls::default()
            };
            let mut run = |keys: Controls, press: bool, right: bool| {
                e.outbound().clear();
                e.note_inbound(t);
                let mut b = Script(|ctx: &mut TickContext<'_>| {
                    ctx.set_aim(90.0, 0.0);
                    ctx.set_controls(keys);
                    ctx.set_buttons(Buttons { left: false, right });
                    if press {
                        assert!(ctx.press(crate::hands::Button::Left));
                    }
                });
                e.tick(&mut b, t);
                std::mem::take(e.outbound())
            };
            for _ in 0..20 {
                run(Controls::default(), false, false);
            }
            let what = format!("{v:?} paddling {paddling}");
            run(keys, false, false);
            let out = run(Controls::default(), true, false);
            let hits = out.iter().filter(|o| {
                matches!(
                    o,
                    Outbound::UseEntity {
                        target: 50,
                        action: EntityUse::Attack,
                        ..
                    } | Outbound::Swing
                        | Outbound::Punch
                )
            });
            assert_eq!(
                hits.count(),
                if paddling { 0 } else { 2 },
                "{what}: {out:?}"
            );
            run(keys, false, false);
            let out = run(keys, false, true);
            let used = out
                .iter()
                .any(|o| matches!(o, Outbound::UseEntity { .. } | Outbound::UseItem { .. }));
            assert_eq!(used, !paddling, "{what}: {out:?}");
            // the next key-up tick frees the hands for the one after
            for _ in 0..5 {
                run(Controls::default(), false, false);
            }
            let out = run(keys, true, false);
            assert!(
                out.iter().any(|o| matches!(o, Outbound::UseEntity { .. })),
                "{what}, keys up before: {out:?}"
            );
        }
    }
}

/// The behaviour's own actions while a movement key paddles the boat: `attack` and `place` are
/// refused like the clicks. `dig` goes out: the held left button digs there too
/// (`handleBlockBreaking` / `continueAttack` do not ask whether the hands are busy), with the same
/// packets.
#[cfg(feature = "v26_2")]
#[test]
fn actions_while_paddling() {
    use super::tests_combat::{Kind, put, setup};
    let t = Instant::now();
    for &v in VERSIONS.iter().filter(|v| **v != GameVersion::V1_8_9) {
        for paddling in [false, true] {
            let what = format!("{v:?} paddling {paddling}");
            let keys = Controls {
                right: paddling,
                ..Controls::default()
            };
            // In a boat that is (not) paddled since the last tick; the look goes over its edge, to
            // a zombie or down to the ground.
            let rowing = |pitch: f32| {
                let mut e = setup(v);
                board(&mut e, v);
                if pitch == 0.0 {
                    put(&mut e, 50, Kind::Zombie, Vec3::new(6.2, 64.0, 8.5));
                }
                for k in 0..42 {
                    tick_with(&mut e, t, |ctx| {
                        if k < 40 {
                            ctx.set_aim(90.0, pitch);
                        }
                        ctx.set_controls(if k == 41 { keys } else { Controls::default() });
                    });
                }
                e
            };
            let mut e = rowing(0.0);
            let mut done = None;
            let (n, _) = tick_with(&mut e, t, |ctx| {
                assert_eq!(ctx.target_entity().map(|e| e.id), Some(50), "{what}");
                done = Some(ctx.attack(50));
            });
            assert_eq!(done, Some(!paddling), "{what}: {n:?}");
            let hits = ["use_entity", "swing", "punch"];
            assert_eq!(
                n.iter().filter(|x| hits.contains(x)).count(),
                if paddling { 0 } else { 2 },
                "{what}: {n:?}"
            );

            let mut e = rowing(35.0);
            let mut done = None;
            let (n, _) = tick_with(&mut e, t, |ctx| {
                let b = ctx.target().expect("the ground");
                done = Some(ctx.place(b.pos, b.face, b.hit));
            });
            assert_eq!(done, Some(!paddling), "{what}: {n:?}");
            assert_eq!(n.contains(&"block_place"), !paddling, "{what}: {n:?}");
            assert_eq!(n.contains(&"swing"), !paddling && v.caps().sends_swing);

            let hand = |n: &[&'static str]| -> Vec<&'static str> {
                let hand = ["block_dig", "swing", "punch"];
                n.iter().copied().filter(|x| hand.contains(x)).collect()
            };
            let (by_action, digs) = tick_with(&mut rowing(35.0), t, |ctx| {
                let b = ctx.target().expect("the ground");
                assert!(ctx.dig(b.pos, b.face), "{what}");
                ctx.set_controls(keys);
            });
            assert_eq!(digs.first(), Some(&DigStatus::Start), "{what}");
            let (by_button, digs) = tick_with(&mut rowing(35.0), t, |ctx| {
                ctx.set_buttons(Buttons {
                    left: true,
                    right: false,
                });
                ctx.set_controls(keys);
            });
            assert_eq!(digs.first(), Some(&DigStatus::Start), "{what}");
            if paddling {
                assert_eq!(hand(&by_action)[..2], hand(&by_button)[..2], "{what}");
            }
        }
    }
}
