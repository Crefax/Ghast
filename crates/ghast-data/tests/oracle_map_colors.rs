//! Map colours and icon types against the jar (`tests/golden/<v>/map_data.jsonl.gz`, oracle
//! `MapDump`): the ARGB of every colour byte as the client's map texture gets it (both checker
//! pixels on 1.8.9 / 1.12.2), and the name of every icon type id.
#![allow(dead_code)] // helpers unused with some version features off

use std::io::{BufRead, BufReader};

use ghast_data::map::MapPalette;
use serde_json::Value;

fn golden(version: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../tests/golden/{version}/map_data.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

/// Every colour byte and icon type of `version` against `p`.
fn check(version: &str, p: MapPalette) {
    let lines = golden(version);
    let mut colors = 0;
    let mut types = 0;
    for l in &lines {
        match l["type"].as_str().unwrap() {
            "color" => {
                let b = u8::try_from(l["packed"].as_u64().unwrap()).unwrap();
                match l["argb"].as_u64() {
                    // The real client fails on a base colour past its table; ghast draws nothing.
                    None => {
                        assert_eq!(p.color(b), None, "{version} byte {b}");
                        assert_eq!(p.argb(b, 0), 0, "{version} byte {b}");
                    }
                    Some(argb) => {
                        assert_eq!(u64::from(p.argb(b, 0)), argb, "{version} byte {b}");
                        let odd = l["argb_odd"].as_u64().unwrap_or(argb);
                        assert_eq!(u64::from(p.argb(b, 1)), odd, "{version} byte {b} odd pixel");
                        // The next row starts on the other phase of the checker.
                        assert_eq!(u64::from(p.argb(b, 128)), odd, "{version} byte {b} row 1");
                    }
                }
                colors += 1;
            }
            "decoration" => {
                let id = i32::try_from(l["id"].as_i64().unwrap()).unwrap();
                assert_eq!(
                    p.decoration_name(id),
                    l["name"].as_str(),
                    "{version} icon {id}"
                );
                types += 1;
            }
            _ => {}
        }
    }
    assert_eq!(colors, 256, "{version}");
    assert_eq!(types, p.decoration_types(), "{version}: icon type count");
    assert_eq!(p.decoration_name(-1), None);
    assert_eq!(p.decoration_name(types as i32), None);
}

#[cfg(feature = "v1_8")]
#[test]
fn v1_8_9() {
    check("1.8.9", ghast_data::map::V1_8);
}

#[cfg(feature = "v1_12")]
#[test]
fn v1_12_2() {
    check("1.12.2", ghast_data::map::V1_12);
}

#[cfg(feature = "v1_16_5")]
#[test]
fn v1_16_5() {
    check("1.16.5", ghast_data::map::V1_16_5);
}

#[cfg(feature = "v26_1")]
#[test]
fn v26_1() {
    check("26.1", ghast_data::map::V26_1);
}

#[cfg(feature = "v26_2")]
#[test]
fn v26_2() {
    check("26.2", ghast_data::map::V26_2);
}

#[cfg(feature = "v26_3")]
#[test]
fn v26_3() {
    check("26.3", ghast_data::map::V26_3);
}

#[cfg(feature = "v26_4")]
#[test]
fn v26_4() {
    check("26.4", ghast_data::map::V26_4);
}
