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
    border(e, v, 2.0, (100.0, 100.0));
}

/// A border `size` blocks wide around `center`.
fn border(e: &mut Engine<Box<dyn Sim>>, v: GameVersion, size: f64, center: (f64, f64)) {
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
                    radius: Some(size),
                    ..none.clone()
                }),
                RawPacket::from_packet(&WorldBorder {
                    action: 2,
                    x: Some(center.0),
                    z: Some(center.1),
                    ..none
                }),
            ]
        }};
    }
    macro_rules! modern {
        ($v:ident) => {{
            use ghast_protocol::$v::play::clientbound as cb;
            vec![
                RawPacket::from_packet(&cb::WorldBorderSize { diameter: size }),
                RawPacket::from_packet(&cb::WorldBorderCenter {
                    x: center.0,
                    z: center.1,
                }),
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

/// `WorldView::in_border`: the blocks an edge at 98.5 and 101.5 cuts are inside before 26.x
/// (`WorldBorder.contains(BlockPos)`: a part of them is), on 26.x only with their lower corner
/// inside (`isWithinBounds(BlockPos)`). No border reaches beyond 29,999,984.
#[test]
fn the_blocks_of_the_edge() {
    for &v in VERSIONS {
        let (mut e, _) = looking_down(v);
        let inside = |e: &Engine<Box<dyn Sim>>, x: i32, z: i32| {
            let w: &dyn crate::WorldView = &e.sim;
            w.in_border(ghast_protocol::BlockPos::new(x, 64, z))
        };
        assert!(inside(&e, 29_999_983, 0), "{v:?}");
        assert!(!inside(&e, 29_999_984, 0), "{v:?}");
        border(&mut e, v, 3.0, (100.0, 100.0));
        let low = if v.caps().configuration_state { 99 } else { 98 };
        for (k, want) in [(97, false), (98, low == 98), (99, true), (101, true)] {
            assert_eq!(inside(&e, k, 100), want, "{v:?} x {k}");
            assert_eq!(inside(&e, 100, k), want, "{v:?} z {k}");
        }
        assert!(!inside(&e, 102, 100) && !inside(&e, 100, 102), "{v:?}");
    }
}

/// The version's "initialize" border packet (around 0, 0, `old` to `new` blocks wide within
/// `ticks`, no bound farther than `max`).
fn initialize(v: GameVersion, (x, old, new): (f64, f64, f64), ticks: i64, max: i32) -> RawPacket {
    use bytes::BufMut;
    use ghast_protocol::codec::McWrite;
    use ghast_protocol::{v1_8, v1_12_2, v1_16_5, v26_1};
    let mut b = bytes::BytesMut::new();
    let modern = v.caps().configuration_state;
    if !modern {
        b.put_varint(3);
    }
    for f in [x, 0.0, old, new] {
        b.put_f64(f);
    }
    // A VarLong of a small number: milliseconds before 26.x.
    b.put_varint(ticks as i32 * if modern { 1 } else { 50 });
    b.put_varint(max);
    b.put_varint(5);
    b.put_varint(15);
    let id = match v {
        GameVersion::V1_8_9 => v1_8::play::clientbound::id::WORLD_BORDER,
        GameVersion::V1_12_2 => v1_12_2::play::clientbound::id::WORLD_BORDER,
        GameVersion::V1_16_5 => v1_16_5::play::clientbound::id::WORLD_BORDER,
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => ghast_protocol::v26_2::play::clientbound::id::INITIALIZE_WORLD_BORDER,
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ghast_protocol::v26_3::play::clientbound::id::INITIALIZE_WORLD_BORDER,
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ghast_protocol::v26_4::play::clientbound::id::INITIALIZE_WORLD_BORDER,
        _ => v26_1::play::clientbound::id::INITIALIZE_WORLD_BORDER,
    };
    RawPacket::new(id, b.freeze())
}

/// A moving border goes on by 50 ms in every tick, in the world and after a teleport into a
/// column that is not loaded.
#[test]
fn a_border_moves_on_outside_the_world() {
    for &v in VERSIONS {
        let (mut e, t) = looking_down(v);
        let p = initialize(v, (0.0, 1000.0, 0.0), 200, 29_999_984);
        e.sim.world_packet(&p).unwrap();
        for _ in 0..10 {
            tick(&mut e, t, false);
        }
        let size = |e: &Engine<Box<dyn Sim>>| {
            let w: &dyn crate::WorldView = &e.sim;
            w.border().unwrap().size()
        };
        assert!((size(&e) - 950.0).abs() < 1.0e-3, "{v:?} {}", size(&e));
        e.handle(Inbound::Teleport(crate::common::Teleport {
            x: 300.5,
            y: 64.0,
            z: 300.5,
            ..Default::default()
        }));
        for _ in 0..20 {
            tick(&mut e, t, false);
        }
        // (26.x has no wait for a column once its level is loaded.)
        assert!(!e.core.ready || v.caps().configuration_state, "{v:?}");
        assert!((size(&e) - 850.0).abs() < 1.0e-3, "{v:?} {}", size(&e));
    }
}

/// The server's `max-world-size` (`setMaxWorldBorderRadius` / `setAbsoluteMaxSize`) ends a wider
/// border, for the clicks and for the player's own collision.
#[test]
fn the_servers_maximum_ends_the_border() {
    for &v in VERSIONS {
        let (mut e, t) = looking_down(v);
        // Off centre the cut border is no square: the clicks still know it.
        for (x, size) in [(0.0, 6.0e7), (3000.0, 8000.0)] {
            let p = initialize(v, (x, size, size), 0, 5000);
            e.sim.world_packet(&p).unwrap();
            let w: &dyn crate::WorldView = &e.sim;
            let inside = |x| w.in_border(BlockPos::new(x, 64, 0));
            assert!(inside(4999) && !inside(5000), "{v:?} {x}");
            if x == 0.0 {
                assert!(inside(-5000) && !inside(-5001), "{v:?}");
            }
        }
        // The player walks east from 8.5, its half width 0.3.
        let p = initialize(v, (0.0, 6.0e7, 6.0e7), 0, 9);
        e.sim.world_packet(&p).unwrap();
        for _ in 0..30 {
            tick_with(&mut e, t, |ctx| {
                ctx.set_aim(-90.0, 0.0);
                ctx.set_controls(Controls {
                    forward: true,
                    ..Controls::NONE
                });
            });
        }
        let x = e.core.pose.pos.x;
        assert!((x - 8.7).abs() < 1.0e-6, "{v:?} {x}");
    }
}

/// `predict_throw` at a border (its south edge at z 10, the thrower at 8.5 looking south): the
/// 26.x server clips the projectile's way with it (`clipIncludingBorder`), the older ones'
/// projectiles know none (`World.rayTrace`, `BlockView.raycast`).
#[test]
fn throws_at_the_border() {
    use crate::throw::{Shooter, Throw, predict};
    let shooter = Shooter {
        pos: Vec3::new(8.5, 64.0, 8.5),
        eye_height: 1.62,
        yaw: 0.0,
        pitch: 0.0,
        motion: Vec3::default(),
        on_ground: true,
    };
    for &v in VERSIONS {
        let (mut e, _) = looking_down(v);
        for throw in [Throw::EnderPearl, Throw::Bow { ticks_held: 20 }] {
            border(&mut e, v, 6.0e7, (0.0, 0.0));
            let free = predict(&e.sim, v, throw, &shooter, 60).unwrap();
            assert!(free.hit.is_none_or(|h| !h.border), "{v:?}");
            border(&mut e, v, 20.0, (8.5, 0.0));
            let p = predict(&e.sim, v, throw, &shooter, 60).unwrap();
            if !v.caps().configuration_state {
                assert_eq!(p, free, "{v:?} {throw:?}");
                continue;
            }
            let hit = p.hit.unwrap();
            assert!(hit.border, "{v:?} {throw:?} {hit:?}");
            assert_eq!((hit.block.x, hit.block.z), (8, 9), "{v:?} {throw:?}");
            assert_eq!(hit.face, Face::South, "{v:?} {throw:?}");
            let edge = 10.0 - hit.point.z;
            assert!(edge > 0.0 && edge < 1.0e-4, "{v:?} {throw:?} {edge}");
            assert_eq!(p.path.len(), hit.tick as usize + 1);
            assert_eq!(p.path.last(), Some(&hit.point), "{v:?} {throw:?}");
        }
        if v.caps().configuration_state {
            // The edge moves on, 1 block per tick, while the pearl flies 1.5.
            let mut b = bytes::BytesMut::new();
            bytes::BufMut::put_f64(&mut b, 20.0);
            bytes::BufMut::put_f64(&mut b, 220.0);
            ghast_protocol::codec::McWrite::put_varint(&mut b, 100);
            let id = match v {
                GameVersion::V26_1 => {
                    ghast_protocol::v26_1::play::clientbound::id::WORLD_BORDER_LERP_SIZE
                }
                #[cfg(feature = "v26_2")]
                GameVersion::V26_2 => {
                    ghast_protocol::v26_2::play::clientbound::id::WORLD_BORDER_LERP_SIZE
                }
                #[cfg(feature = "v26_3")]
                GameVersion::V26_3 => {
                    ghast_protocol::v26_3::play::clientbound::id::WORLD_BORDER_LERP_SIZE
                }
                #[cfg(feature = "v26_4")]
                GameVersion::V26_4 => {
                    ghast_protocol::v26_4::play::clientbound::id::WORLD_BORDER_LERP_SIZE
                }
                v => panic!("{v:?}"),
            };
            e.sim.world_packet(&RawPacket::new(id, b.freeze())).unwrap();
            let p = predict(&e.sim, v, Throw::EnderPearl, &shooter, 60).unwrap();
            let hit = p.hit.unwrap();
            let edge = 10.0 + f64::from(hit.tick);
            assert!(hit.border && hit.tick > 2, "{v:?} {hit:?}");
            assert!((hit.point.z - edge).abs() < 1.0e-4, "{v:?} {hit:?}");
        }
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

/// `TickContext::press_preview` says what the buttons then do where the game mode or the border
/// stops them: a left press digs exactly when it names the block, a right press clicks the block,
/// uses the item or does nothing as it says.
#[test]
fn previews_where_a_press_does_nothing() {
    use crate::hands::{Button, PressOutcome as P};
    for &v in VERSIONS {
        for (m, far, holds) in [
            (0.0, false, false),
            (0.0, true, false),
            (0.0, true, true),
            (1.0, true, true),
            (2.0, false, true),
            (2.0, true, true),
            (3.0, false, false),
            (3.0, true, false),
        ] {
            let what = format!("{v:?} mode {m} far {far} holds {holds}");
            let ready = || {
                let (mut e, t) = looking_down(v);
                mode(&mut e, m);
                if far {
                    far_border(&mut e, v);
                }
                hold(&mut e, holds.then(|| Stack::new(1, 16, 0)));
                tick(&mut e, t, false);
                (e, t)
            };
            let (mut e, t) = ready();
            let mut says = None;
            let (_, digs) = tick_with(&mut e, t, |ctx| {
                ctx.set_aim(0.0, 90.0);
                says = Some(ctx.press_preview(Button::Left));
                ctx.press(Button::Left);
            });
            let says = says.unwrap();
            assert_eq!(matches!(says, P::Block(_)), !digs.is_empty(), "{what}");
            let digs = !far && m < 2.0;
            assert_eq!(says == P::Nothing, !digs, "{what}: {says:?}");

            let (mut e, t) = ready();
            let mut says = None;
            e.outbound().clear();
            e.note_inbound(t);
            let mut b = Script(|ctx: &mut TickContext<'_>| {
                right(ctx);
                says = Some(ctx.press_preview(Button::Right));
            });
            e.tick(&mut b, t);
            let out = e.outbound();
            let block = |o: &Outbound| matches!(o, Outbound::Place { .. });
            let item = |o: &Outbound| matches!(o, Outbound::UseItem { .. });
            let did = match says.unwrap() {
                // (1.8.9 in adventure mode: the stone cannot go there, so the item use alone is sent)
                P::Block(_) => out.iter().any(|o| block(o) || (m == 2.0 && item(o))),
                P::Item => out.iter().any(item) && !out.iter().any(block),
                P::Nothing => !out.iter().any(|o| block(o) || item(o)),
                P::Entity(_) => false,
            };
            assert!(did, "{what}: {says:?} {:?}", names(out));
            assert_eq!(matches!(says, Some(P::Block(_))), !far, "{what}");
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
                let nothing = ctx.press_preview(crate::hands::Button::Left)
                    == crate::hands::PressOutcome::Nothing;
                assert_eq!(nothing, paddling, "{what}");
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
