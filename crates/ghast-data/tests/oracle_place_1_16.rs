//! 1.16.5 right clicks on blocks against the real client (`tests/golden/1.16.5/place.jsonl.gz`,
//! oracle `PlaceDump`): the main hand's part of the click. Every answer
//! `ghast_data::v1_16_5::place::right_click` gives must be the client's: the result (a swing
//! after the block packet: success; nothing after it: consume or fail; the item use: pass), the
//! blocks set and the count for a success. `None` answers are counted, never compared.
#![cfg(feature = "v1_16_5")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};

use ghast_data::v1_16_5::place::{Click, Extra, Held, Mode, Use, right_click_with};
use serde_json::Value;

fn f64v(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

fn varint(b: &[u8], i: &mut usize) -> i32 {
    let mut v = 0i32;
    for s in 0..5 {
        let x = b[*i];
        *i += 1;
        v |= i32::from(x & 0x7f) << (7 * s);
        if x & 0x80 == 0 {
            break;
        }
    }
    v
}

/// The 1.16 wire slot: present, item id, count, NBT (0 = none).
fn held(h: &str) -> Option<Held> {
    let b: Vec<u8> = (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    if b[0] == 0 {
        return None;
    }
    let mut i = 1;
    let id = varint(&b, &mut i) as u16;
    let count = i32::from(b[i] as i8);
    Some(Held {
        id,
        count,
        nbt: b[i + 1] != 0,
    })
}

#[derive(Default, Debug)]
struct Stats {
    cases: usize,
    decided: [usize; 3],
    results: HashMap<String, usize>,
    diffs: Vec<String>,
}

fn replay(path: &std::path::Path) -> Stats {
    let f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut s = Stats::default();
    for line in BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let c: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if c["type"] == "use" {
            let id = c["id"].as_u64().unwrap() as u16;
            if ghast_data::v1_16_5::place::own_use(id) != c["own"].as_bool().unwrap() {
                s.diffs.push(format!("item {id}: own use mismatch"));
            }
            continue;
        }
        if c["type"] == "block_item" {
            const NULLABLE: &[&str] = &[
                "BambooBlock",
                "BellBlock",
                "CocoaBlock",
                "DoorBlock",
                "LadderBlock",
                "DeadCoralWallFanBlock",
                "LanternBlock",
                "TallSeagrassBlock",
                "WallSkullBlock",
                "TripwireHookBlock",
                "WallSignBlock",
                "WallTorchBlock",
                "WallMountedBlock",
                "WallBannerBlock",
            ];
            let id = c["id"].as_u64().unwrap() as u16;
            let mut want = 0u8;
            if c["item_class"] == "BlockItem" {
                want |= 1;
            }
            if c["item_class"] == "CommandBlockItem" {
                want |= 2;
            }
            if c["can_place_at"] == "AbstractBlock" {
                want |= 4;
            }
            if c["placement"] == "Block" {
                want |= 8;
            }
            if !NULLABLE.contains(&c["placement"].as_str().unwrap()) {
                want |= 16;
            }
            if ghast_data::v1_16_5::place::block_item(id) != want {
                s.diffs.push(format!("block item {id}: facts mismatch"));
            }
            continue;
        }
        let t = &c["target"];
        if t.is_null() || t["type"] != "BLOCK" {
            continue;
        }
        s.cases += 1;
        let k = c["case"].as_u64().unwrap();
        let mut world: HashMap<[i32; 3], u16> = HashMap::new();
        for b in c["blocks"].as_array().unwrap() {
            let v: Vec<i32> = (0..4).map(|i| b[i].as_i64().unwrap() as i32).collect();
            world.insert([v[0], v[1], v[2]], v[3] as u16);
        }
        let pos: [i32; 3] = std::array::from_fn(|i| t["pos"][i].as_i64().unwrap() as i32);
        let hit: [f64; 3] = std::array::from_fn(|i| f64v(&t["hit"][i]));
        let cursor: [f32; 3] = std::array::from_fn(|i| (hit[i] - f64::from(pos[i])) as f32);
        let feet: [f64; 3] = std::array::from_fn(|i| f64v(&c["pos"][i]));
        let sneaking = c["sneaking"].as_bool().unwrap();
        let mode = match c["mode"].as_str().unwrap() {
            "survival" => Mode::Survival,
            "creative" => Mode::Creative,
            "adventure" => Mode::Adventure,
            _ => Mode::Spectator,
        };
        let height = if sneaking && mode != Mode::Spectator {
            1.5
        } else {
            1.8
        };
        let player = ghast_data::Aabb {
            min_x: feet[0] - 0.3,
            min_y: feet[1],
            min_z: feet[2] - 0.3,
            max_x: feet[0] + 0.3,
            max_y: feet[1] + height,
            max_z: feet[2] + 0.3,
        };
        let h = held(c["held"].as_str().unwrap());
        let off = held(c["offhand"].as_str().unwrap());
        let click = Click {
            pos,
            face: t["face"].as_u64().unwrap() as u8,
            cursor,
            held: h,
            any_item: h.is_some() || off.is_some(),
            sneaking,
            mode,
            player,
        };
        let inside = |p: [i32; 3]| {
            (-4..=4).contains(&p[0]) && (63..=69).contains(&p[1]) && (-2..=6).contains(&p[2])
        };
        let stone = ghast_data::v1_16_5::Block::from_name("stone")
            .unwrap()
            .default_state()
            .id();
        let lookup = |p: [i32; 3]| {
            if inside(p) {
                world.get(&p).copied().unwrap_or(0)
            } else if p[1] == 63 && (-4..=4).contains(&p[0]) && (-3..=7).contains(&p[2]) {
                stone
            } else {
                0
            }
        };
        // the hunger the hands read: an invulnerable player always eats on 1.16.5 (focused cases
        // carry a food level, the others a full bar)
        let food = if matches!(mode, Mode::Creative | Mode::Spectator) {
            0
        } else {
            c.get("food").map_or(20, |f| f.as_i64().unwrap() as i32)
        };
        let yaw = f32::from_bits(u32::from_str_radix(c["yaw"][1].as_str().unwrap(), 16).unwrap());
        let o = right_click_with(
            &click,
            // the client's own double hit height (the bell's ring height)
            Extra::default()
                .with_food(food)
                .with_yaw(yaw)
                .with_hit_y(hit[1] - f64::from(pos[1])),
            &lookup,
        );
        if std::env::var("GHAST_PLACE_CASE")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            == Some(k)
        {
            eprintln!("case {k}: {click:?} -> {o:?}");
        }
        let packets: Vec<&str> = c["packets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        let at = format!(
            "case {k} held {h:?} clicked {} face {}",
            lookup(pos),
            click.face
        );
        if !packets.first().is_some_and(|p| p.starts_with('p')) {
            s.diffs
                .push(format!("{at}: no block packet first: {packets:?}"));
            continue;
        }
        let next = packets.get(1).copied();
        let client = match next {
            Some("o:HandSwingC2SPacket:00") => "success",
            None => "consume_or_fail",
            Some(_) => "pass",
        };
        if o.result.is_none() && std::env::var_os("GHAST_PLACE_NONE").is_some() {
            let name = |id: u16| {
                ghast_data::v1_16_5::BlockState::from_id(id).map_or("?", |s| s.block().name())
            };
            eprintln!(
                "none: held {} clicked {} target {} client {client}",
                h.and_then(|h| ghast_data::v1_16_5::Item::from_id(h.id))
                    .map_or("none", |i| i.info().name),
                name(lookup(pos)),
                name(lookup(match click.face {
                    0 => [pos[0], pos[1] - 1, pos[2]],
                    1 => [pos[0], pos[1] + 1, pos[2]],
                    2 => [pos[0], pos[1], pos[2] - 1],
                    3 => [pos[0], pos[1], pos[2] + 1],
                    4 => [pos[0] - 1, pos[1], pos[2]],
                    _ => [pos[0] + 1, pos[1], pos[2]],
                }))
            );
        }
        if let Some(r) = o.result {
            s.decided[0] += 1;
            *s.results.entry(format!("{r:?}")).or_default() += 1;
            let ghast = match r {
                Use::Success => "success",
                Use::Consume | Use::Fail => "consume_or_fail",
                // the main hand passes: its item use, or with an empty hand the off hand's click
                Use::Pass => "pass",
            };
            // an empty main hand that passes: the off hand clicks next (its own block packet)
            let pass_empty = r == Use::Pass && h.is_none();
            let ok = ghast == client || (pass_empty && next.is_none_or(|p| p.starts_with('p')));
            if !ok {
                s.diffs
                    .push(format!("{at}: ghast {r:?}, client {packets:?}"));
            }
            if r == Use::Success {
                if let Some(pl) = &o.placed {
                    s.decided[1] += 1;
                    let mut want: Vec<([i32; 3], u16)> = c["changed"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|ch| {
                            let v: Vec<i32> =
                                (0..5).map(|i| ch[i].as_i64().unwrap() as i32).collect();
                            ([v[0], v[1], v[2]], v[4] as u16)
                        })
                        .collect();
                    let mut got = pl.clone();
                    want.sort();
                    got.sort();
                    if got != want {
                        s.diffs
                            .push(format!("{at}: placed ghast {got:?}, client {want:?}"));
                    }
                }
                if let Some(n) = o.count_after {
                    s.decided[2] += 1;
                    let after = held(c["slot_after"].as_str().unwrap()).map_or(0, |h| h.count);
                    if n != after {
                        s.diffs
                            .push(format!("{at}: count ghast {n}, client {after}"));
                    }
                }
            }
        }
    }
    s
}

#[test]
fn place_1_16_5_matches_the_real_client() {
    let path = std::env::var_os("GHAST_PLACE_VECTORS_1_16").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/golden/1.16.5/place.jsonl.gz")
        },
        std::path::PathBuf::from,
    );
    let s = replay(&path);
    eprintln!(
        "1.16.5 place: {} clicks on blocks; decided: result {} {:?}, blocks {}, count {}; {} differences",
        s.cases,
        s.decided[0],
        s.results,
        s.decided[1],
        s.decided[2],
        s.diffs.len()
    );
    let n = std::env::var("GHAST_PLACE_SHOW")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    for d in s.diffs.iter().take(n) {
        eprintln!("  {d}");
    }
    assert!(s.diffs.is_empty(), "{} differences", s.diffs.len());
}
