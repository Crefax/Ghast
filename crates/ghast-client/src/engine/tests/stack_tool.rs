//! 26.x: a stack's own `minecraft:tool` component decides its digging (`ItemStack.get(TOOL)` in
//! `Item.getDestroySpeed`, `isCorrectToolForDrops` and `canDestroyBlock`), not its item's default.

use super::tests::{Script, engine, join};
use super::*;
use crate::common::DigStatus;
use ghast_inventory::Stack;
use ghast_protocol::types::slot::v775::ComponentPatch;

const VERSIONS: &[GameVersion] = &[
    GameVersion::V26_1,
    #[cfg(feature = "v26_2")]
    GameVersion::V26_2,
    #[cfg(feature = "v26_3")]
    GameVersion::V26_3,
    #[cfg(feature = "v26_4")]
    GameVersion::V26_4,
];

/// Raw state ids (the same in 26.1 – 26.4).
const STONE: u32 = 1;

/// The blocks of a rule: registry ids or a tag.
#[derive(Clone, Copy)]
enum Blocks<'a> {
    Ids(&'a [u8]),
    Tag(&'a str),
}

/// A `tool` body: rules `(blocks, speed, correct for drops)`, the default speed, 1 damage per
/// block, whether it breaks blocks in creative.
fn tool(
    rules: &[(Blocks<'_>, Option<f32>, Option<bool>)],
    default: f32,
    creative: bool,
) -> Vec<u8> {
    let mut b = vec![rules.len() as u8];
    for (blocks, speed, correct) in rules {
        match blocks {
            Blocks::Ids(ids) => {
                b.push(ids.len() as u8 + 1);
                b.extend_from_slice(ids);
            }
            Blocks::Tag(name) => {
                b.extend_from_slice(&[0, name.len() as u8]);
                b.extend_from_slice(name.as_bytes());
            }
        }
        b.push(u8::from(speed.is_some()));
        b.extend(speed.iter().flat_map(|s| s.to_be_bytes()));
        b.push(u8::from(correct.is_some()));
        b.extend(correct.iter().map(|c| u8::from(*c)));
    }
    b.extend_from_slice(&default.to_be_bytes());
    b.extend_from_slice(&[1, u8::from(creative)]);
    b
}

fn plain(v: GameVersion, name: &str) -> Stack {
    let id = (0..2000)
        .find(|&i| ghast_inventory::modern::item_name(inventory(v), i) == Some(name))
        .unwrap();
    Stack::new(id, 1, 0)
}

fn inventory(v: GameVersion) -> ghast_inventory::Version {
    match v {
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => ghast_inventory::Version::V26_2,
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ghast_inventory::Version::V26_3,
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ghast_inventory::Version::V26_4,
        _ => ghast_inventory::Version::V26_1,
    }
}

/// `name` with `body` as its tool component (`None`: the component removed).
fn with_tool(v: GameVersion, name: &str, body: Option<&[u8]>) -> Stack {
    let ty = ghast_inventory::modern::component_id(inventory(v), "tool").unwrap();
    let added: Vec<(i32, &[u8])> = body.iter().map(|b| (ty, *b)).collect();
    let removed: &[i32] = if body.is_some() { &[] } else { &[ty] };
    let patch = match v {
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => ComponentPatch::from_parts_776(&added, removed),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ComponentPatch::from_parts_777(&added, removed),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ComponentPatch::from_parts_778(&added, removed),
        _ => ComponentPatch::from_parts(&added, removed),
    };
    plain(v, name).with_data(ghast_inventory::ItemData::Components(Box::new(patch)))
}

/// `dig_speed_of_state` of `raw` with each stack, and the same from a snapshot.
fn speeds(v: GameVersion, raw: u32, stacks: &[Option<Stack>]) -> Vec<f32> {
    let mut e = engine(v);
    join(&mut e);
    let now = Instant::now();
    let mut out = Vec::new();
    for _ in 0..3 {
        e.note_inbound(now);
        e.tick(
            &mut Script(|ctx: &mut TickContext<'_>| {
                out.clear();
                let snap = ctx.dig_snapshot().unwrap();
                for s in stacks {
                    let speed = ctx.dig_speed_of_state(raw, s.as_ref()).unwrap();
                    let facts = s.as_ref().and_then(|s| ctx.item_facts(s));
                    assert_eq!(snap.speed(raw, facts.as_ref()), Some(speed));
                    out.push(speed);
                }
            }),
            now,
        );
    }
    out
}

#[test]
fn the_stacks_tool_decides_the_dig_speed() {
    use Blocks::{Ids, Tag};
    let pickaxe = Tag("minecraft:mineable/pickaxe");
    for &v in VERSIONS {
        let own = |name, rules: &[_], default| {
            Some(with_tool(v, name, Some(&tool(rules, default, true))))
        };
        let s = speeds(
            v,
            STONE,
            &[
                None,
                Some(plain(v, "diamond_pickaxe")),
                // removed: digs like the hand
                Some(with_tool(v, "diamond_pickaxe", None)),
                // added, by id (stone is block 1) and by tag
                own("stick", &[(Ids(&[1]), Some(8.0), Some(true))], 1.0),
                own("stick", &[(pickaxe, Some(8.0), Some(true))], 1.0),
                // the first rule with a speed, the first with a verdict: each on its own
                own(
                    "stick",
                    &[
                        (Ids(&[2, 1]), None, Some(true)),
                        (pickaxe, Some(8.0), Some(false)),
                        (Ids(&[1]), Some(2.0), None),
                    ],
                    1.0,
                ),
                // changed: only other blocks, else the default speed and the wrong tool
                own(
                    "diamond_pickaxe",
                    &[(Ids(&[2]), Some(8.0), Some(true))],
                    2.0,
                ),
                // a tag ghast has no data of names no block
                own("stick", &[(Tag("test:none"), Some(8.0), Some(true))], 1.0),
                // does not read: the item's own
                Some(with_tool(v, "diamond_pickaxe", Some(&[3, 0]))),
            ],
        );
        let (hand, diamond) = (s[0], s[1]);
        assert!(diamond > hand * 20.0, "{v}: {s:?}");
        let want = [
            hand,
            diamond,
            hand,
            diamond,
            diamond,
            diamond,
            hand * 2.0,
            hand,
            diamond,
        ];
        assert_eq!(s, want, "{v}");
    }
}

/// The held left button digs with it: a stick that is a diamond pickaxe breaks the stone below
/// as fast as one; in creative a tool that breaks no blocks leaves the block.
#[test]
fn the_left_button_digs_with_the_stacks_tool() {
    let dig = |v: GameVersion, stack: Stack, creative: bool| {
        let mut e = engine(v);
        join(&mut e);
        if creative {
            e.handle(Inbound::GameState {
                reason: 3,
                value: 1.0,
            });
        }
        e.core.inv.on_set_slot_modern(0, 0, 36, Some(stack));
        let now = Instant::now();
        let mut ticks = 0;
        for k in 0..300 {
            e.note_inbound(now);
            e.tick(
                &mut Script(|ctx: &mut TickContext<'_>| {
                    ctx.set_aim(90.0, 90.0);
                    ctx.set_buttons(Buttons {
                        left: k >= 40,
                        right: false,
                    });
                }),
                now,
            );
            ticks += usize::from(k >= 40);
            let done = |o: &Outbound| matches!(o, Outbound::Dig { status, .. } if *status == DigStatus::Finish || creative);
            let done = e.outbound().iter().any(done);
            e.outbound().clear();
            if done {
                let air = e.sim.raw_block(8, 63, 8) == Some(0);
                return (ticks, air);
            }
        }
        panic!("{v}: not broken");
    };
    for &v in VERSIONS {
        let body = tool(&[(Blocks::Ids(&[1]), Some(8.0), Some(true))], 1.0, false);
        let own = || with_tool(v, "stick", Some(&body));
        let want = dig(v, plain(v, "diamond_pickaxe"), false);
        assert!(want.0 < 20 && want.1, "{v}: {want:?}");
        assert_eq!(dig(v, own(), false), want, "{v}");
        assert!(dig(v, plain(v, "stick"), true).1, "{v}: creative");
        assert!(!dig(v, own(), true).1, "{v}: creative, no blocks");
        assert!(!dig(v, plain(v, "diamond_sword"), true).1, "{v}: sword");
        let bare = with_tool(v, "diamond_sword", None);
        assert!(dig(v, bare, true).1, "{v}: a sword without the component");
    }
}
