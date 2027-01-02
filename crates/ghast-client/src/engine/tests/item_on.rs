//! What the held item does to the block it is clicked on, on 26.x: the oracle's table
//! (`tests/golden/<version>/item_use.jsonl.gz`, the real `MultiPlayerGameMode.useItemOn`) against
//! `Sim::place_rules` and `Sim::place_sent`, then whole clicks through the use key.

use super::block_use::{counts, press_at};
use super::*;
use crate::common::Face;
use crate::sim::predict::{PlaceQuery, PlaceSent};
use serde_json::Value;
use std::io::BufRead;

/// The clicked block's column; its height is the case's.
const AT: [i32; 2] = [8, 8];

/// `$e` with `$d` the version's data.
macro_rules! data {
    ($v:expr, $d:ident => $e:expr) => {
        match $v {
            #[cfg(feature = "v26_2")]
            GameVersion::V26_2 => {
                use ghast_data::v26_2 as $d;
                $e
            }
            #[cfg(feature = "v26_3")]
            GameVersion::V26_3 => {
                use ghast_data::v26_3 as $d;
                $e
            }
            #[cfg(feature = "v26_4")]
            GameVersion::V26_4 => {
                use ghast_data::v26_4 as $d;
                $e
            }
            _ => {
                use ghast_data::v26_1 as $d;
                $e
            }
        }
    };
}

/// Cell `k` of those up to `r` blocks from the clicked one on every axis.
fn cell(k: i32, r: i32, y: i32) -> BlockPos {
    let n = 2 * r + 1;
    BlockPos::new(
        AT[0] + k % n - r,
        y + k / (n * n) - r,
        AT[1] + k / n % n - r,
    )
}

struct Click<'a> {
    y: i32,
    face: Face,
    yaw: f32,
    sneaking: bool,
    off_hand: bool,
    shield: bool,
    mode: GameMode,
    held: &'a ghast_inventory::Stack,
}

/// What a click is on the client: the oracle's letter, whether the block itself answered.
fn letter(
    e: &Engine<Box<dyn Sim>>,
    c: &Click<'_>,
    shield: &ghast_inventory::Stack,
) -> (char, bool) {
    let hit = middle(c.face);
    let r = e.sim.place_rules(&PlaceQuery {
        pos: BlockPos::new(AT[0], c.y, AT[1]),
        face: c.face,
        cursor: hit,
        hit_y: f64::from(hit[1]),
        held: Some(c.held),
        off_hand: c.off_hand,
        off_stack: if c.off_hand {
            Some(c.held)
        } else {
            c.shield.then_some(shield)
        },
        sneaking: c.sneaking,
        any_item: true,
        game_mode: c.mode,
        yaw: c.yaw,
        food: 20,
    });
    let l = match r.used {
        Some(true) if r.no_swing => 'C',
        Some(true) => 'S',
        _ if r.ends => 'F',
        Some(false) => 'P',
        None => '?',
    };
    (l, r.by_block)
}

fn middle(f: Face) -> [f32; 3] {
    let o = f.offset(BlockPos::new(0, 0, 0));
    [o.x, o.y, o.z].map(|d| 0.5 + 0.5 * d as f32)
}

#[allow(clippy::too_many_lines)]
fn replay(v: GameVersion, label: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/golden")
        .join(label)
        .join("item_use.jsonl.gz");
    let file = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let lines = std::io::BufReader::new(flate2::read::GzDecoder::new(file)).lines();
    let mut e = modern(v);
    let set = |e: &mut Engine<Box<dyn Sim>>, p: BlockPos, s: u16| {
        e.sim.world_packet(&block_update(v, p, s)).unwrap();
    };
    let stack = |name: &str| ghast_inventory::Stack::new(modern_item(v, name), 16, 0);
    let shield = stack("shield");
    let num = |v: &Value| v.as_i64().unwrap() as i32;
    let (mut n, mut bad, mut kinds, mut sequence) = (0, Vec::new(), [0; 3], 0);
    let (mut changed, mut followed, mut states) = (0, 0, Vec::new());
    for line in lines {
        let l: Value = serde_json::from_str(&line.unwrap()).unwrap();
        // the click, its answer and its changes; what it changed is undone
        let mut check = |e: &mut Engine<Box<dyn Sim>>,
                         c: &Click<'_>,
                         vanilla: char,
                         want: Option<(&[(BlockPos, u16)], i32)>,
                         what: &str| {
            n += 1;
            let vanilla = if vanilla == 's' { 'C' } else { vanilla };
            let (ours, by_block) = letter(e, c, &shield);
            if ours != vanilla {
                bad.push(format!("{what}: ours {ours}, vanilla {vanilla}"));
                return;
            }
            let (Some((want, used)), 'S', false) = (want, ours, by_block) else {
                return;
            };
            sequence += 1;
            let r = if what.starts_with("line") { 4 } else { 1 };
            let cells = (2 * r + 1_i32).pow(3);
            let before: Vec<_> = (0..cells).map(|k| block(e, cell(k, r, c.y))).collect();
            let one = e.sim.place_sent(&PlaceSent {
                pos: BlockPos::new(AT[0], c.y, AT[1]),
                face: c.face,
                held: Some(c.held),
                sneaking: c.sneaking,
                any_item: true,
                game_mode: c.mode,
                sequence,
                player: FEET,
                cursor: middle(c.face),
                yaw: c.yaw,
                food: 20,
            });
            let after: Vec<_> = (0..cells).map(|k| block(e, cell(k, r, c.y))).collect();
            let got: Vec<(BlockPos, u16)> = (0..cells)
                .filter(|&k| after[k as usize] != before[k as usize])
                .map(|k| (cell(k, r, c.y), after[k as usize].unwrap() as u16))
                .collect();
            changed += got.len();
            // What vanilla changes beside that are blocks whose state follows their neighbours
            // (stairs and fences sampled in a shape they do not have alone, `snowy`, a plant without
            // its hold): the same block in another state, or gone. Left to the server.
            let same = |to: u16, from: u32| {
                let block =
                    |s: u16| data!(v, d => d::BlockState::from_id(s).unwrap().block().name());
                to == 0
                    || block(to) == block(from as u16).trim_end_matches("_plant")
                    || block(to) == block(from as u16)
            };
            let was =
                |p: &BlockPos| before[(0..cells).position(|k| cell(k, r, c.y) == *p).unwrap()];
            let ours_hold = got.iter().all(|(p, s)| {
                (want.iter()).any(|(q, t)| q == p && (s == t || same(*t, u32::from(*s))))
            });
            let rest_follows = (want.iter())
                .filter(|(p, _)| got.iter().all(|(q, _)| q != p))
                .all(|(p, s)| same(*s, was(p).unwrap()));
            let exact = got == want;
            followed += usize::from(!exact);
            if !(exact || ours_hold && rest_follows) || i32::from(one) != used {
                bad.push(format!(
                    "{what}: ours {got:?} {one}, vanilla {want:?} {used}"
                ));
            }
            e.sim.world_packet(&ack(v, sequence)).unwrap();
            let back: Vec<_> = (0..cells).map(|k| block(e, cell(k, r, c.y))).collect();
            assert!(back == before, "{what}: the ack alone puts the blocks back");
        };
        match l["type"].as_str().unwrap() {
            "facts" => {}
            "states" => {
                states = l["states"].as_array().unwrap().iter().map(num).collect();
            }
            "blocks" => {
                kinds[0] += 1;
                let (item, situation) = (
                    l["item"].as_str().unwrap(),
                    l["situation"].as_str().unwrap(),
                );
                let held = stack(item);
                let c = Click {
                    y: 80,
                    face: match situation {
                        "down" => Face::Down,
                        "east" => Face::East,
                        _ => Face::Up,
                    },
                    yaw: 0.0,
                    sneaking: situation == "shield_sneaking",
                    off_hand: situation == "off",
                    shield: situation.starts_with("shield"),
                    mode: if situation == "adventure" {
                        GameMode::Adventure
                    } else {
                        GameMode::Survival
                    },
                    held: &held,
                };
                let above = if situation == "covered" {
                    state(v, "stone")
                } else {
                    0
                };
                set(&mut e, BlockPos::new(AT[0], 81, AT[1]), above);
                let mut changes: Vec<Vec<(BlockPos, u16)>> = vec![Vec::new(); states.len()];
                for x in l["changes"].as_array().unwrap() {
                    let [i, dx, dy, dz, s] = std::array::from_fn(|k| num(&x[k]));
                    let p = BlockPos::new(AT[0] + dx, 80 + dy, AT[1] + dz);
                    changes[i as usize].push((p, s as u16));
                }
                for (i, r) in l["results"].as_str().unwrap().chars().enumerate() {
                    let used = i32::from(matches!(item, "honeycomb" | "fire_charge"));
                    // (the off hand's turn on a door or a chest comes only when the main hand's
                    // was not taken, which the placement is not told)
                    let want = (situation != "off").then_some((&changes[i][..], used));
                    let name = data!(v, d => d::BlockState::from_id(states[i] as u16).unwrap().to_string());
                    // (glow lichen spreads by rules of its own, which the port leaves out)
                    if item == "bone_meal" && name.contains("glow_lichen") {
                        continue;
                    }
                    set(&mut e, BlockPos::new(AT[0], 80, AT[1]), states[i] as u16);
                    check(&mut e, &c, r, want, &format!("{item} {situation} {name}"));
                }
                for y in [80, 81] {
                    set(&mut e, BlockPos::new(AT[0], y, AT[1]), 0);
                }
            }
            "items" => {
                kinds[1] += 1;
                let s = num(&l["state"]) as u16;
                set(&mut e, BlockPos::new(AT[0], 80, AT[1]), s);
                let name = data!(v, d => d::BlockState::from_id(s).unwrap().to_string());
                let mut one = |held: &ghast_inventory::Stack, r: char, item: &str| {
                    let c = Click {
                        y: 80,
                        face: Face::Up,
                        yaw: 0.0,
                        sneaking: false,
                        off_hand: false,
                        shield: false,
                        mode: GameMode::Survival,
                        held,
                    };
                    check(&mut e, &c, r, None, &format!("{item} on {name}"));
                };
                for (i, r) in l["results"].as_str().unwrap().chars().enumerate() {
                    let id = i as u16 + 1;
                    let (item, is_block) = data!(v, d => {
                        let i = d::Item::from_id(id).unwrap();
                        (i.name(), i.block().is_some())
                    });
                    let entity = matches!(
                        item,
                        "armor_stand" | "painting" | "item_frame" | "glow_item_frame"
                    ) || item.ends_with("cushion");
                    if !is_block && !entity {
                        one(&ghast_inventory::Stack::new(i32::from(id), 1, 0), r, item);
                    }
                }
                let r = l["water_bottle"].as_str().unwrap().chars().next().unwrap();
                one(&water_bottle(v), r, "water bottle");
                set(&mut e, BlockPos::new(AT[0], 80, AT[1]), 0);
            }
            "scene" => {
                kinds[2] += 1;
                let y = num(&l["y"]);
                let cells = |key: &str| -> Vec<(BlockPos, u16)> {
                    let a = l[key].as_array().unwrap();
                    a.chunks(2)
                        .map(|c| (cell(num(&c[0]), 4, y), num(&c[1]) as u16))
                        .collect()
                };
                let blocks = cells("blocks");
                for &(p, s) in &blocks {
                    set(&mut e, p, s);
                }
                let item = l["item"].as_str().unwrap();
                let held = stack(item);
                let bits = u32::from_str_radix(l["yaw"][1].as_str().unwrap(), 16).unwrap();
                let c = Click {
                    y,
                    face: Face::from_id(num(&l["face"]) as i8).unwrap(),
                    yaw: f32::from_bits(bits),
                    sneaking: l["sneaking"].as_bool().unwrap(),
                    off_hand: false,
                    shield: false,
                    mode: GameMode::Survival,
                    held: &held,
                };
                let at = BlockPos::new(AT[0], y, AT[1]);
                let clicked = blocks.iter().find(|b| b.0 == at).map_or(0, |b| b.1);
                let name = data!(v, d => d::BlockState::from_id(clicked).unwrap().to_string());
                if !(item == "bone_meal" && name.contains("glow_lichen")) {
                    let r = l["result"].as_str().unwrap().chars().next().unwrap();
                    let changes = cells("changes");
                    let want = Some((&changes[..], num(&l["used"])));
                    check(
                        &mut e,
                        &c,
                        r,
                        want,
                        &format!("line {} {name} {l:.0}", kinds[2]),
                    );
                }
                for &(p, _) in &blocks {
                    set(&mut e, p, 0);
                }
            }
            other => panic!("{other}"),
        }
    }
    for b in bad.iter().step_by(bad.len() / 40 + 1) {
        eprintln!("{b}");
    }
    assert!(
        bad.is_empty(),
        "{label}: {} of {n} answers differ",
        bad.len()
    );
    assert!(
        kinds.iter().all(|&k| k > 1) && changed > 1000,
        "{label}: {kinds:?} {changed}"
    );
    eprintln!(
        "{label}: {n} answers, {changed} changed blocks, {followed} clicks with followers left out"
    );
}

/// A bottle of water: its potion contents are the first potion of the registry and nothing else.
fn water_bottle(v: GameVersion) -> ghast_inventory::Stack {
    use ghast_protocol::types::slot::v775::ComponentPatch;
    const WATER: &[u8] = &[1, 0, 0, 0, 0];
    macro_rules! patch {
        ($p:ident, $from:ident) => {{
            use ghast_protocol::$p::types::SlotComponentType as T;
            ComponentPatch::$from(&[(T::POTION_CONTENTS.0, WATER)], &[])
        }};
    }
    let patch = match v {
        #[cfg(feature = "v26_2")]
        GameVersion::V26_2 => patch!(v26_2, from_parts_776),
        #[cfg(feature = "v26_3")]
        GameVersion::V26_3 => patch!(v26_3, from_parts_777),
        #[cfg(feature = "v26_4")]
        GameVersion::V26_4 => patch!(v26_4, from_parts_778),
        _ => patch!(v26_1, from_parts),
    };
    ghast_inventory::Stack::new(modern_item(v, "potion"), 1, 0)
        .with_data(ghast_inventory::ItemData::Components(Box::new(patch)))
}

#[test]
fn item_use_golden_26_1() {
    replay(GameVersion::V26_1, "26.1");
}

#[cfg(feature = "v26_2")]
#[test]
fn item_use_golden_26_2() {
    replay(GameVersion::V26_2, "26.2");
}

#[cfg(feature = "v26_3")]
#[test]
fn item_use_golden_26_3() {
    replay(GameVersion::V26_3, "26.3");
}

#[cfg(feature = "v26_4")]
#[test]
fn item_use_golden_26_4() {
    replay(GameVersion::V26_4, "26.4");
}

/// Tools on the ground under the player: one `use_item_on` with the swing where the client takes the
/// click, the block changed at once where it does so; else the use in the air and the off hand follow.
#[test]
fn a_click_with_a_tool_ends_on_its_block() {
    let ground = BlockPos::new(8, 63, 8);
    for v in modern_versions() {
        let swing = usize::from(v.caps().sends_swing);
        let press = |clicked: &str, hands: [&str; 2], sneak: bool| {
            let (out, e) = press_at(v, &[(ground, clicked)], 90.0, hands, 20, sneak);
            (counts(&out), e.core.hands.using_item(), e)
        };
        let is = |e: &Engine<Box<dyn Sim>>, p: BlockPos, name: &str| {
            assert_eq!(block(e, p), Some(u32::from(state(v, name))), "{v:?} {name}");
        };
        let taken = ([1, 0, swing], false);
        // (each version changes the block itself for other tools)
        let axes = v.protocol() < 778;
        let hoes = v.protocol() == 777;
        for (tool, from, to, sets) in [
            ("iron_hoe", "grass_block", "farmland", hoes),
            ("iron_shovel", "grass_block", "dirt_path", hoes),
            ("iron_axe", "oak_log", "stripped_oak_log", axes),
            ("honeycomb", "copper_block", "waxed_copper_block", true),
        ] {
            let (n, using, e) = press(from, [tool, ""], false);
            assert_eq!((n, using), taken, "{v:?} {tool}");
            is(&e, ground, if sets { to } else { from });
        }
        // nothing to do there: the use in the air follows, then the off hand
        let (n, using, _) = press("stone", ["iron_hoe", "shield"], false);
        assert_eq!((n, using), ([2, 2, 0], true), "{v:?}");
        // an axe beside a shield leaves the log alone unless the player sneaks
        let (n, using, e) = press("oak_log", ["iron_axe", "shield"], false);
        assert_eq!((n, using), ([2, 2, 0], true), "{v:?}");
        is(&e, ground, "oak_log");
        let (n, using, _) = press("oak_log", ["iron_axe", "shield"], true);
        assert_eq!((n, using), taken, "{v:?}");
        // fire on the block, or none beside a wall it cannot hold to: the click ends there
        let (n, using, e) = press("stone", ["flint_and_steel", "shield"], false);
        assert_eq!((n, using), taken, "{v:?}");
        is(&e, BlockPos::new(8, 64, 8), "fire");
        let (n, using, _) = press("oak_leaves", ["fire_charge", "shield"], false);
        assert_eq!((n, using), taken, "{v:?}: leaves burn");
        let (n, using, mut e) = press("glass_pane", ["fire_charge", "shield"], false);
        assert_eq!((n, using), ([1, 0, 0], false), "{v:?}");
        assert!(e.inventory_mut().held().is_some(), "{v:?}: kept");
        let (_, _, mut e) = press("stone", ["fire_charge", ""], false);
        assert!(e.inventory_mut().held().is_none(), "{v:?}: used up");
        // brushing starts
        let (n, using, _) = press("suspicious_sand", ["brush", ""], false);
        assert_eq!((n, using), ([1, 0, 0], true), "{v:?}");
        // bone meal: 26.1 does not take the click on the client (both hands have their turn)
        let (n, _, _) = press("grass_block", ["bone_meal", ""], false);
        let want = if v.protocol() == 775 {
            [2, 1, 0]
        } else {
            [1, 0, swing]
        };
        assert_eq!(n, want, "{v:?}");
        // blocks and food beside them as before
        let (n, using, e) = press("grass_block", ["oak_sapling", ""], false);
        assert_eq!((n, using), taken, "{v:?}");
        is(&e, ground, "grass_block");
    }
}
