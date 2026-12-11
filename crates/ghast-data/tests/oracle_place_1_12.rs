//! 1.12.2 right clicks on blocks against the real client (`tests/golden/1.12.2/place.jsonl.gz`,
//! oracle `PlaceDump`): the main hand's part of the click. Every answer
//! `ghast_data::v1_12::place::right_click` gives must be the client's: the block packet (the
//! first packet), the swing after it; the blocks set and the count only for a click that
//! succeeded (otherwise the item's use in the air and the off hand follow). `None` answers are
//! counted, never compared.
#![cfg(feature = "v1_12")]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};

use ghast_data::v1_12::place::{Click, Extra, Held, Mode, right_click_with};
use serde_json::Value;

fn f64v(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

/// The 1.8 wire slot: id, count, damage, NBT tag (0 = none).
fn held(h: &str) -> Option<Held> {
    let b: Vec<u8> = (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let id = i16::from_be_bytes([b[0], b[1]]);
    if id < 0 {
        return None;
    }
    Some(Held {
        id: id as u16,
        count: i32::from(b[2] as i8),
        damage: i16::from_be_bytes([b[3], b[4]]),
        nbt: b[5] != 0,
    })
}

#[derive(Default, Debug)]
struct Stats {
    /// Client placements left undecided, by held item.
    undecided: std::collections::BTreeMap<u16, usize>,
    cases: usize,
    items: usize,
    decided: [usize; 4],
    diffs: Vec<String>,
}

fn replay(path: &std::path::Path) -> Stats {
    let f = std::fs::File::open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut s = Stats::default();
    for line in BufReader::new(flate2::read::GzDecoder::new(f)).lines() {
        let c: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if c["type"] == "use" {
            let id = c["id"].as_u64().unwrap() as u16;
            if id >= 256 && ghast_data::v1_12::place::own_use(id) != c["own"].as_bool().unwrap() {
                s.diffs.push(format!("item {id}: own use mismatch"));
            }
            continue;
        }
        if c["type"] == "item" {
            s.items += 1;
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
        let player = ghast_data::Aabb {
            min_x: feet[0] - 0.3,
            min_y: feet[1],
            min_z: feet[2] - 0.3,
            max_x: feet[0] + 0.3,
            max_y: feet[1] + 1.8,
            max_z: feet[2] + 0.3,
        };
        let mode = match c["mode"].as_str().unwrap() {
            "survival" => Mode::Survival,
            "creative" => Mode::Creative,
            "adventure" => Mode::Adventure,
            _ => Mode::Spectator,
        };
        let h = held(c["held"].as_str().unwrap());
        let click = Click {
            pos,
            face: t["face"].as_u64().unwrap() as u8,
            cursor,
            held: h,
            sneaking: c["sneaking"].as_bool().unwrap(),
            mode,
            player,
            yaw: f32::from_bits(u32::from_str_radix(c["yaw"][1].as_str().unwrap(), 16).unwrap()),
        };
        // outside the recorded area: the scenario's stone floor (x -4..=4, z -3..=7 at y 63)
        let inside = |p: [i32; 3]| {
            (-4..=4).contains(&p[0]) && (63..=69).contains(&p[1]) && (-2..=6).contains(&p[2])
        };
        let lookup = |p: [i32; 3]| {
            if inside(p) {
                world.get(&p).copied().unwrap_or(0)
            } else if p[1] == 63 && (-4..=4).contains(&p[0]) && (-3..=7).contains(&p[2]) {
                1 << 4
            } else {
                0
            }
        };
        let off_empty = held(c["offhand"].as_str().unwrap()).is_none();
        // the hunger the hands read: an invulnerable player never eats on 1.12 (focused cases
        // carry a food level, the others a full bar)
        let food = if matches!(mode, Mode::Creative | Mode::Spectator) {
            -1
        } else {
            c.get("food").map_or(20, |f| f.as_i64().unwrap() as i32)
        };
        let o = right_click_with(&click, off_empty, Extra::default().with_food(food), &lookup);
        let packets: Vec<&str> = c["packets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        let block_packet = packets.first().is_some_and(|p| p.starts_with('p'));
        let swing = block_packet && packets.get(1) == Some(&"o:HandSwingC2SPacket:00");
        let at = format!(
            "case {k} held {h:?} clicked {} face {}",
            lookup(pos),
            click.face
        );
        if o.block_packet.is_none() && std::env::var_os("GHAST_PLACE_NONE").is_some() {
            eprintln!(
                "none: held {:?} clicked {} face {} target {} packet {block_packet}",
                h.map(|h| h.id),
                lookup(pos) >> 4,
                click.face,
                lookup(match click.face {
                    0 => [pos[0], pos[1] - 1, pos[2]],
                    1 => [pos[0], pos[1] + 1, pos[2]],
                    2 => [pos[0], pos[1], pos[2] - 1],
                    3 => [pos[0], pos[1], pos[2] + 1],
                    4 => [pos[0] - 1, pos[1], pos[2]],
                    _ => [pos[0] + 1, pos[1], pos[2]],
                }) >> 4
            );
        }
        if let Some(b) = o.block_packet {
            s.decided[0] += 1;
            if b != block_packet {
                s.diffs.push(format!(
                    "{at}: block packet ghast {b}, client {block_packet}"
                ));
            }
        }
        if let Some(u) = o.used {
            s.decided[1] += 1;
            if u != swing {
                s.diffs
                    .push(format!("{at}: used ghast {u}, client swing {swing}"));
            }
        }
        if o.placed.is_none() && !c["changed"].as_array().unwrap().is_empty() {
            *s.undecided.entry(h.map_or(0, |h| h.id)).or_default() += 1;
        }
        let placed_known = if o.used == Some(true) {
            o.placed.clone()
        } else {
            None
        };
        if let Some(pl) = &placed_known {
            s.decided[2] += 1;
            let mut want: Vec<([i32; 3], u16)> = c["changed"]
                .as_array()
                .unwrap()
                .iter()
                .map(|ch| {
                    let v: Vec<i32> = (0..5).map(|i| ch[i].as_i64().unwrap() as i32).collect();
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
        if let Some(n) = o.count_after.filter(|_| o.used == Some(true)) {
            s.decided[3] += 1;
            let after = held(c["slot_after"].as_str().unwrap()).map_or(0, |h| h.count);
            if n != after {
                s.diffs
                    .push(format!("{at}: count ghast {n}, client {after}"));
            }
        }
    }
    s
}

#[test]
fn place_1_12_2_matches_the_real_client() {
    let path = std::env::var_os("GHAST_PLACE_VECTORS_1_12").map_or_else(
        || {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/golden/1.12.2/place.jsonl.gz")
        },
        std::path::PathBuf::from,
    );
    let s = replay(&path);
    eprintln!(
        "1.12.2 place: {} block items, {} clicks on blocks; decided: block packet {}, swing {}, blocks {}, count {}; {} differences",
        s.items,
        s.cases,
        s.decided[0],
        s.decided[1],
        s.decided[2],
        s.decided[3],
        s.diffs.len()
    );
    let mut und: Vec<_> = s.undecided.iter().collect();
    und.sort_by(|a, b| b.1.cmp(a.1));
    eprintln!(
        "  client placements left to the server, by held item: {:?}",
        &und[..und.len().min(30)]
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
