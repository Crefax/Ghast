//! 26.x attack facts of held stacks against the jar (`tests/golden/<v>/item_attacks.jsonl.gz`,
//! oracle `ItemAttackDump`): for every item's default stack and for stacks with a component
//! patch (custom `attribute_modifiers` in several slot groups, an empty list, a removed
//! component, patched spear components), `Stack::attack` (the player's attack damage and attack
//! speed bit for bit, and the client's attack strength delay from them) and the attack
//! components the client reads on a left click (`modern::attack_range`,
//! `modern::minimum_attack_charge`, `modern::piercing_weapon`).

#![cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#![allow(dead_code)] // helpers unused with some version features off

use std::io::{BufRead, BufReader};

use bytes::Bytes;
use ghast_inventory::{Stack, Version, modern};
use ghast_protocol::codec::Reader;
use ghast_protocol::types::slot::v775::ItemStack;
use serde_json::Value;

fn golden(version: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../tests/golden/{version}/item_attacks.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

fn unhex(s: &str) -> Bytes {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect::<Vec<u8>>()
        .into()
}

fn f64v(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

fn f32v(v: &Value) -> f32 {
    f32::from_bits(u32::from_str_radix(v[1].as_str().unwrap(), 16).unwrap())
}

/// Whether the vanilla modifiers of a line are outside what `Stack::attack` sums (several on
/// one attack attribute, or a multiplying one).
fn not_summed(v: &Value) -> bool {
    let mods = v["modifiers"].as_array().unwrap();
    let attack = |m: &&Value| {
        matches!(
            m["attribute"].as_str(),
            Some("minecraft:attack_damage" | "minecraft:attack_speed")
        )
    };
    let on = |a: &str| mods.iter().filter(|m| m["attribute"] == a).count();
    mods.iter().filter(attack).any(|m| m["op"] != 0)
        || on("minecraft:attack_damage") > 1
        || on("minecraft:attack_speed") > 1
}

/// Returns (item lines, stack lines, stacks not summed).
fn check(version: &str, v: Version, read: fn(&Bytes) -> Stack) -> (usize, usize, usize) {
    let lines = golden(version);
    assert_eq!(lines[0]["type"], "base");
    let (mut items, mut stacks, mut none) = (0, 0, 0);
    for line in &lines[1..] {
        let name = line["name"].as_str().unwrap();
        let s = match line["type"].as_str().unwrap() {
            "item" => {
                items += 1;
                Stack::new(line["id"].as_i64().unwrap() as i32, 1, 0)
            }
            "stack" => {
                stacks += 1;
                read(&unhex(line["wire"].as_str().unwrap()))
            }
            t => panic!("line type {t}"),
        };
        let what = format!("{version} {} {name}", line["type"]);
        // the attack components
        let range = modern::attack_range(v, &s).map(|r| {
            [
                r.min_reach,
                r.max_reach,
                r.min_creative_reach,
                r.max_creative_reach,
                r.hitbox_margin,
                r.mob_factor,
            ]
        });
        let want_range = line["attack_range"]
            .as_array()
            .map(|a| core::array::from_fn::<f32, 6, _>(|i| f32v(&a[i])));
        assert_eq!(range, want_range, "{what}: attack_range");
        assert_eq!(
            modern::minimum_attack_charge(v, &s).to_bits(),
            f32v(&line["minimum_attack_charge"]).to_bits(),
            "{what}: minimum_attack_charge"
        );
        assert_eq!(
            modern::piercing_weapon(v, &s),
            line["piercing"].as_bool().unwrap(),
            "{what}: piercing_weapon"
        );
        // the attack attributes
        let Some(a) = s.attack(v) else {
            assert!(not_summed(line), "{what}: attack None");
            none += 1;
            continue;
        };
        assert!(!not_summed(line), "{what}: summed {a:?}");
        assert_eq!(
            a.attack_damage().to_bits(),
            f64v(&line["attack_damage"]).to_bits(),
            "{what}: attack damage {}",
            a.attack_damage()
        );
        let speed = a.attack_speed().unwrap();
        assert_eq!(
            speed.to_bits(),
            f64v(&line["attack_speed"]).to_bits(),
            "{what}: attack speed {speed}"
        );
        // Player.getCurrentItemAttackStrengthDelay
        let delay = (1.0 / speed * 20.0) as f32;
        assert_eq!(
            delay.to_bits(),
            f32v(&line["delay"]).to_bits(),
            "{what}: delay"
        );
    }
    (items, stacks, none)
}

#[cfg(feature = "v26_1")]
#[test]
fn attacks_26_1() {
    let read = |b: &Bytes| Stack::from_v775(ItemStack::read(&mut Reader::new(b)).unwrap().unwrap());
    assert_eq!(check("26.1", Version::V26_1, read), (1506, 11, 2));
}

#[cfg(feature = "v26_2")]
#[test]
fn attacks_26_2() {
    let read =
        |b: &Bytes| Stack::from_v775(ItemStack::read_776(&mut Reader::new(b)).unwrap().unwrap());
    assert_eq!(check("26.2", Version::V26_2, read), (1537, 11, 2));
}

#[cfg(feature = "v26_3")]
#[test]
fn attacks_26_3() {
    let read =
        |b: &Bytes| Stack::from_v775(ItemStack::read_777(&mut Reader::new(b)).unwrap().unwrap());
    assert_eq!(check("26.3", Version::V26_3, read), (1658, 11, 2));
}

#[cfg(feature = "v26_4")]
#[test]
fn attacks_26_4() {
    let read =
        |b: &Bytes| Stack::from_v775(ItemStack::read_778(&mut Reader::new(b)).unwrap().unwrap());
    assert_eq!(check("26.4", Version::V26_4, read), (1686, 11, 2));
}
