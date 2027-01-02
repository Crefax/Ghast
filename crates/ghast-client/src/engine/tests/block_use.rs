//! What a right click on a block does before the held item's own use, on 26.x: the oracle's table
//! (`tests/golden/<version>/block_use.jsonl.gz`, the real `MultiPlayerGameMode.useItemOn`) against
//! `Sim::place_rules`, then whole clicks through the use key.

use super::*;
use crate::sim::predict::PlaceQuery;
use serde_json::Value;
use std::io::BufRead;

/// The held items of a `block` line, in its order.
const HELD: [&str; 14] = [
    "",
    "stone",
    "stick",
    "bone_meal",
    "ink_sac",
    "honeycomb",
    "oak_hanging_sign",
    "iron_axe",
    "flint_and_steel",
    "lava_bucket",
    "glowstone",
    "white_candle",
    "book",
    "dandelion",
];

/// The clicked block: nothing but air around it, the floor is out of reach.
const AT: BlockPos = BlockPos::new(8, 100, 8);

#[derive(Clone, Copy)]
struct Case<'a> {
    held: Option<&'a ghast_inventory::Stack>,
    off: Option<&'a ghast_inventory::Stack>,
    off_hand: bool,
    mode: GameMode,
    food: i32,
}

/// The oracle's letter of a click: what the block answers, `E` / `F` / `P` for a food block item.
fn letter(e: &Engine<Box<dyn Sim>>, c: Case<'_>, hit: [i64; 3]) -> char {
    let face = crate::common::Face::from_id(hit[0] as i8).unwrap();
    let (a, b) = ((hit[1] as f64 + 0.5) / 16.0, (hit[2] as f64 + 0.5) / 16.0);
    let [x, y, z] = match hit[0] {
        0 => [a, 0.0, b],
        1 => [a, 1.0, b],
        2 => [a, b, 0.0],
        3 => [a, b, 1.0],
        4 => [0.0, b, a],
        _ => [1.0, b, a],
    };
    let r = e.sim.place_rules(&PlaceQuery {
        pos: AT,
        face,
        cursor: [x as f32, y as f32, z as f32],
        hit_y: y,
        held: c.held,
        off_hand: c.off_hand,
        off_stack: if c.off_hand { c.held } else { c.off },
        sneaking: false,
        any_item: c.held.is_some() || c.off.is_some(),
        game_mode: c.mode,
        yaw: 0.0,
        food: c.food,
    });
    match (r.by_block, r.used) {
        (true, _) if r.no_swing => 'C',
        (true, _) => 'S',
        _ if r.starts_use => 'E',
        _ if r.ends => 'F',
        (_, Some(false)) => 'P',
        // the item's own use on the block, which the rules leave to the hands
        _ => '?',
    }
}

fn replay(v: GameVersion, label: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden")
        .join(label)
        .join("block_use.jsonl.gz");
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let lines = std::io::BufReader::new(flate2::read::GzDecoder::new(file)).lines();
    let mut e = modern(v);
    let set = |e: &mut Engine<Box<dyn Sim>>, p: BlockPos, s: u16| {
        e.sim.world_packet(&block_update(v, p, s)).unwrap();
    };
    let stack = |name: &str| {
        (!name.is_empty()).then(|| ghast_inventory::Stack::new(modern_item(v, name), 1, 0))
    };
    let held = HELD.map(stack);
    let glowstone = stack("glowstone");
    let (up, down) = (BlockPos::new(8, 101, 8), BlockPos::new(8, 99, 8));
    let (water, stone, farmland) = (state(v, "water"), state(v, "stone"), state(v, "farmland"));
    let main = Case {
        held: None,
        off: None,
        off_hand: false,
        mode: GameMode::Survival,
        food: 20,
    };
    let (mut n, mut bad) = (0, Vec::new());
    let (mut kinds, mut sequence) = ([0; 5], 0);
    let mut replaceable = String::new();
    for line in lines {
        let l: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let results = || l["results"].as_str().unwrap().chars();
        let mut check = |ours: char, vanilla: char, what: String| {
            n += 1;
            // (the client swings neither for the server's swing nor for a consumed click)
            let vanilla = if vanilla == 's' { 'C' } else { vanilla };
            if ours != vanilla {
                bad.push(format!("{what}: ours {ours}, vanilla {vanilla}"));
            }
        };
        // a block line and an item line ask for the block's answer alone
        let block_only = |c: char| if "SC".contains(c) { c } else { 'P' };
        match l["type"].as_str().unwrap() {
            "block" => {
                kinds[0] += 1;
                for (i, s) in l["states"].as_array().unwrap().iter().enumerate() {
                    let id = s.as_u64().unwrap() as u16;
                    set(&mut e, AT, id);
                    let hit = std::array::from_fn(|k| l["hits"][i][k].as_i64().unwrap());
                    for (key, c) in [
                        ("main", main),
                        (
                            "off",
                            Case {
                                off_hand: true,
                                ..main
                            },
                        ),
                        ("hungry", Case { food: 10, ..main }),
                        (
                            "adventure",
                            Case {
                                mode: GameMode::Adventure,
                                ..main
                            },
                        ),
                        (
                            "fuel_in_off_hand",
                            Case {
                                off: glowstone.as_ref(),
                                ..main
                            },
                        ),
                        ("under_water", main),
                    ] {
                        if key == "under_water" {
                            set(&mut e, up, water);
                        }
                        for (k, h) in held.iter().enumerate() {
                            let c = Case {
                                held: h.as_ref(),
                                ..c
                            };
                            let vanilla = l[key][k].as_str().unwrap().as_bytes()[i] as char;
                            check(
                                block_only(letter(&e, c, hit)),
                                vanilla,
                                format!("{} {id} {key} {:?} {hit:?}", l["block"], HELD[k]),
                            );
                        }
                    }
                    set(&mut e, up, 0);
                }
            }
            "items" => {
                kinds[1] += 1;
                let id = l["state"].as_u64().unwrap() as u16;
                set(&mut e, AT, id);
                for (i, vanilla) in results().enumerate() {
                    let h = ghast_inventory::Stack::new(i as i32 + 1, 1, 0);
                    let c = Case {
                        held: Some(&h),
                        ..main
                    };
                    let ours = block_only(letter(&e, c, [2, 8, 8]));
                    check(ours, vanilla, format!("state {id} item {}", i + 1));
                }
            }
            "replaceable" => {
                kinds[2] += 1;
                // every block by its default state: what the food lines read
                replaceable = l["results"].as_str().unwrap().to_owned();
            }
            "food" => {
                kinds[3] += 1;
                let h = stack(l["item"].as_str().unwrap());
                let situation = l["situation"].as_str().unwrap();
                let planted = situation == "planted";
                set(&mut e, up, if planted { stone } else { 0 });
                set(&mut e, down, if planted { farmland } else { 0 });
                let c = Case {
                    held: h.as_ref(),
                    food: if situation == "main" { 20 } else { 10 },
                    ..main
                };
                let hit = [l["face"].as_i64().unwrap(), 8, 8];
                assert_eq!(replaceable.len(), results().count());
                for (b, vanilla) in results().enumerate() {
                    set(&mut e, AT, default_state(v, b as u16));
                    // (placed: vanilla's success, left to the hands by the rules)
                    let ours = match letter(&e, c, hit) {
                        '?' => 'S',
                        o => o,
                    };
                    check(ours, vanilla, format!("block {b} {l:.60}"));
                }
                set(&mut e, up, 0);
                set(&mut e, down, 0);
            }
            "toggle" => {
                kinds[4] += 1;
                let at = [AT, up, down];
                for (p, s) in at.iter().zip(l["before"].as_array().unwrap()) {
                    set(&mut e, *p, s.as_u64().unwrap() as u16);
                }
                sequence += 1;
                let bits = u64::from_str_radix(l["yaw"][1].as_str().unwrap(), 16).unwrap();
                let used = e.sim.place_sent(&crate::sim::predict::PlaceSent {
                    pos: AT,
                    face: crate::common::Face::North,
                    held: None,
                    sneaking: false,
                    any_item: false,
                    game_mode: GameMode::Survival,
                    sequence,
                    player: FEET,
                    cursor: [0.5; 3],
                    yaw: f64::from_bits(bits) as f32,
                    food: 20,
                });
                assert!(!used, "a door uses no item");
                let after: Vec<Option<u32>> = at.iter().map(|&p| block(&e, p)).collect();
                let vanilla: Vec<_> = l["after"].as_array().unwrap().iter().collect();
                n += 1;
                if !vanilla
                    .iter()
                    .map(|s| s.as_u64())
                    .eq(after.iter().map(|s| s.map(u64::from)))
                {
                    bad.push(format!("{l}: ours {after:?}"));
                }
                // the ack alone is a refusal: the server's states are back
                e.sim.world_packet(&ack(v, sequence)).unwrap();
                let back: Vec<Option<u32>> = at.iter().map(|&p| block(&e, p)).collect();
                let before: Vec<_> = l["before"].as_array().unwrap().iter().collect();
                assert!(
                    before
                        .iter()
                        .map(|s| s.as_u64())
                        .eq(back.iter().map(|s| s.map(u64::from))),
                    "{l}: back {back:?}"
                );
                for p in at {
                    set(&mut e, p, 0);
                }
            }
            other => panic!("{other}"),
        }
    }
    for b in bad.iter().take(20) {
        eprintln!("{b}");
    }
    assert!(
        bad.is_empty(),
        "{label}: {} of {n} answers differ",
        bad.len()
    );
    assert!(kinds.iter().all(|&k| k > 1), "{label}: {kinds:?}");
    eprintln!("{label}: {n} answers");
}

fn default_state(v: GameVersion, block: u16) -> u16 {
    match v {
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => ghast_data::v26_2::Block::from_id(block)
            .unwrap()
            .default_state()
            .id(),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => ghast_data::v26_3::Block::from_id(block)
            .unwrap()
            .default_state()
            .id(),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => ghast_data::v26_4::Block::from_id(block)
            .unwrap()
            .default_state()
            .id(),
        _ => ghast_data::v26_1::Block::from_id(block)
            .unwrap()
            .default_state()
            .id(),
    }
}

#[test]
fn block_use_golden_26_1() {
    replay(GameVersion::V26_1, "26.1");
}

#[cfg(feature = "v26_2")]
#[test]
fn block_use_golden_26_2() {
    replay(GameVersion::V26_2, "26.2");
}

#[cfg(feature = "v26_3")]
#[test]
fn block_use_golden_26_3() {
    replay(GameVersion::V26_3, "26.3");
}

#[cfg(feature = "v26_4")]
#[test]
fn block_use_golden_26_4() {
    replay(GameVersion::V26_4, "26.4");
}

/// Looks down at `clicked` with the two hands full as given and presses the right button once:
/// the packets of that tick and whether the client uses an item after it.
fn press(
    v: GameVersion,
    clicked: &str,
    hands: [&str; 2],
    food: i32,
    sneak: bool,
) -> (Vec<Outbound>, bool) {
    // (a sign holds nobody: it stands in the player)
    let y = if clicked.ends_with("sign") { 64 } else { 63 };
    let (out, e) = press_at(
        v,
        &[(BlockPos::new(8, y, 8), clicked)],
        90.0,
        hands,
        food,
        sneak,
    );
    (out, e.core.hands.using_item())
}

/// [`press`] among `blocks`, looking south with `pitch`.
pub(super) fn press_at(
    v: GameVersion,
    blocks: &[(BlockPos, &str)],
    pitch: f32,
    hands: [&str; 2],
    food: i32,
    sneak: bool,
) -> (Vec<Outbound>, Engine<Box<dyn Sim>>) {
    let mut e = modern(v);
    let t = Instant::now();
    for &(pos, name) in blocks {
        e.sim
            .world_packet(&block_update(v, pos, state(v, name)))
            .unwrap();
    }
    e.core.health.food = food;
    for (slot, name) in [(36, hands[0]), (45, hands[1])] {
        let s = (!name.is_empty()).then(|| ghast_inventory::Stack::new(modern_item(v, name), 1, 0));
        e.core.inv.on_set_slot_modern(0, 0, slot, s);
    }
    let mut out = Vec::new();
    for k in 0..30 {
        e.outbound().clear();
        e.note_inbound(t);
        let mut b = Script(|ctx: &mut TickContext<'_>| {
            ctx.set_aim(0.0, pitch);
            ctx.set_controls(crate::common::Controls {
                sneak,
                ..Default::default()
            });
            ctx.set_buttons(Buttons {
                left: false,
                right: k == 29,
            });
        });
        e.tick(&mut b, t);
        out = std::mem::take(e.outbound());
    }
    (out, e)
}

/// (`use_item_on` packets, `use_item` packets, swings)
pub(super) fn counts(out: &[Outbound]) -> [usize; 3] {
    let n = |f: fn(&Outbound) -> bool| out.iter().filter(|o| f(o)).count();
    [
        n(|o| matches!(o, Outbound::Place { .. } | Outbound::PlaceInside { .. })),
        n(|o| matches!(o, Outbound::UseItem { .. })),
        n(|o| matches!(o, Outbound::Swing)),
    ]
}

/// A click on a sign is one packet whatever the hands hold: no off hand, no bite, no shield.
#[test]
fn a_click_on_a_sign_ends_there() {
    for v in modern_versions() {
        for sign in ["oak_sign", "oak_hanging_sign"] {
            for hands in [["", ""], ["bread", ""], ["", "shield"], ["bread", "shield"]] {
                let (out, using) = press(v, sign, hands, 10, false);
                assert_eq!(counts(&out), [1, 0, 0], "{v:?} {sign} {hands:?}");
                assert!(!using, "{v:?} {sign} {hands:?}");
            }
        }
        // a dye swings (26.3+: no packet for it)
        let (out, _) = press(v, "oak_sign", ["red_dye", ""], 10, false);
        assert_eq!(
            counts(&out),
            [1, 0, usize::from(v.caps().sends_swing)],
            "{v:?}"
        );
        // the normal cases beside it: a sneaking player eats, a plain block leaves the click to
        // the food and to the off hand's shield
        let (out, using) = press(v, "oak_sign", ["bread", ""], 10, true);
        assert_eq!((counts(&out), using), ([1, 1, 0], true), "{v:?}");
        let (out, using) = press(v, "stone", ["bread", ""], 10, false);
        assert_eq!((counts(&out), using), ([1, 1, 0], true), "{v:?}");
        let (out, using) = press(v, "stone", ["", "shield"], 10, false);
        assert_eq!((counts(&out), using), ([2, 1, 0], true), "{v:?}");
    }
}

/// Food that is also a block: placed where it grows, eaten anywhere else, nothing when not hungry.
#[test]
fn a_carrot_is_eaten_where_it_does_not_grow() {
    for v in modern_versions() {
        let swing = usize::from(v.caps().sends_swing);
        for (item, soil) in [
            ("carrot", "farmland"),
            ("potato", "farmland"),
            ("sweet_berries", "grass_block"),
        ] {
            let (out, using) = press(v, "stone", [item, ""], 10, false);
            assert_eq!((counts(&out), using), ([1, 0, 0], true), "{v:?} {item}");
            // not hungry: FAIL ends the click, the off hand has no turn
            let (out, using) = press(v, "stone", [item, "shield"], 20, false);
            assert_eq!((counts(&out), using), ([1, 0, 0], false), "{v:?} {item}");
            let (out, using) = press(v, soil, [item, ""], 10, false);
            assert_eq!(
                (counts(&out), using),
                ([1, 0, swing], false),
                "{v:?} {item}"
            );
        }
        // glow berries hang under a block, they do not stand on one
        let (out, using) = press(v, "stone", ["glow_berries", ""], 10, false);
        assert_eq!((counts(&out), using), ([1, 0, 0], true), "{v:?}");
        // a block that is no food is placed as before
        let (out, using) = press(v, "stone", ["oak_sapling", ""], 10, false);
        assert_eq!((counts(&out), using), ([1, 0, swing], false), "{v:?}");
    }
}

/// Items that reach the water by their own ray, over a pool one block deep: the click on its
/// wall passes, `use_item` places the lily pad or fills the bucket with the client's swing, and the
/// off hand has no turn. Beside it a dry floor: nothing happens and the off hand's shield goes up.
#[test]
fn lily_pads_and_buckets_use_the_water_surface() {
    let pool = [
        (BlockPos::new(8, 63, 10), "water"),
        (BlockPos::new(8, 62, 10), "stone"),
    ];
    for v in modern_versions() {
        let swing = usize::from(v.caps().sends_swing);
        for (item, left) in [
            ("lily_pad", None),
            ("frogspawn", None),
            ("bucket", Some("water_bucket")),
            ("glass_bottle", Some("glass_bottle")),
        ] {
            let (out, mut e) = press_at(v, &pool, 39.0, [item, "shield"], 20, false);
            assert_eq!(counts(&out), [1, 1, swing], "{v:?} {item}");
            assert!(!e.core.hands.using_item(), "{v:?} {item}");
            assert_eq!(
                e.inventory_mut().held().map(ghast_inventory::Stack::id),
                left.map(|n| modern_item(v, n)),
                "{v:?} {item}"
            );
            let (out, mut e) = press_at(v, &[], 39.0, [item, "shield"], 20, false);
            assert_eq!(counts(&out), [2, 2, 0], "{v:?} {item}");
            assert!(e.core.hands.using_item(), "{v:?} {item}");
            assert_eq!(
                e.inventory_mut().held().map(ghast_inventory::Stack::id),
                Some(modern_item(v, item)),
                "{v:?} {item}"
            );
        }
        // flowing water is no source: nothing to take, nothing holds a pad
        let flowing = [(pool[0].0, "water[level=1]"), pool[1]];
        for item in ["lily_pad", "bucket"] {
            let (out, _) = press_at(v, &flowing, 39.0, [item, ""], 20, false);
            assert_eq!(counts(&out)[2], 0, "{v:?} {item}");
        }
    }
}
