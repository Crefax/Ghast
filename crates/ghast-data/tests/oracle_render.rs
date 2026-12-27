//! Render facts against the real clients (`tests/golden/<v>/render_facts.jsonl.gz`,
//! `block_keys.jsonl.gz`; schemas in oracle/README.md): the facts of every state, the client's decision
//! on every face between any two states with different facts, and facts known by hand.
#![cfg(all(
    feature = "render",
    any(
        feature = "v1_8",
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )
))]
#![allow(dead_code)] // helpers unused with some version features off

use std::collections::HashMap;
use std::io::{BufRead, BufReader};

use ghast_data::render::{RenderFacts, RenderLayer, Side};
use serde_json::Value;

/// A version's functions over plain state ids.
struct Api {
    states: usize,
    fact_count: usize,
    facts: fn(u16) -> RenderFacts,
    fact_id: fn(u16) -> u16,
    hidden: fn(u16, u16, usize) -> bool,
    side_sets: &'static [[u8; 6]],
    sides: &'static [Side],
}

macro_rules! api {
    ($v:ident, $states:expr, $state:expr) => {{
        use ghast_data::$v::render;
        Api {
            states: $states,
            fact_count: render::FACT_COUNT,
            facts: |s| render::facts($state(s)),
            fact_id: |s| render::fact_id($state(s)),
            hidden: |a, b, face| render::face_hidden($state(a), $state(b), face),
            side_sets: render::side_sets(),
            sides: render::sides(),
        }
    }};
}

fn golden(version: &str, file: &str) -> Vec<Value> {
    let path = format!(
        "{}/../../tests/golden/{version}/{file}.jsonl.gz",
        env!("CARGO_MANIFEST_DIR")
    );
    let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    BufReader::new(flate2::read::GzDecoder::new(f))
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect()
}

fn list(v: &Value) -> Vec<i64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_i64().unwrap())
        .collect()
}

fn layer(name: Option<&str>) -> Option<RenderLayer> {
    name.map(|n| match n {
        "solid" => RenderLayer::Solid,
        "cutout_mipped" => RenderLayer::CutoutMipped,
        "cutout" => RenderLayer::Cutout,
        "translucent" => RenderLayer::Translucent,
        "tripwire" => RenderLayer::Tripwire,
        _ => panic!("layer {n}"),
    })
}

fn same(api: &Api, sides: &HashMap<u64, Side>, line: &Value, f: &RenderFacts, what: &str) {
    let flag = |n: &str| line["flags"].as_array().unwrap().iter().any(|x| x == n);
    assert_eq!(u64::from(f.emission), line["emission"], "{what}: emission");
    assert_eq!(
        u64::from(f.dampening),
        line["dampening"],
        "{what}: dampening"
    );
    let shade = u32::from_str_radix(line["shade"][1].as_str().unwrap(), 16).unwrap();
    assert_eq!(f.shade.to_bits(), shade, "{what}: shade");
    for (name, value) in [
        ("model", f.model),
        ("solid", f.solid),
        ("full_collision", f.full_collision),
        ("propagates_sky", f.passes_sky()),
        ("shape_light", f.shape_light),
        ("permeable", f.permeable),
        ("emissive", f.emissive),
        ("neighbour_light", f.neighbour_light),
    ] {
        assert_eq!(value, flag(name), "{what}: {name}");
    }
    assert_eq!(f.layer, layer(line["layer"].as_str()), "{what}: layer");
    for (name, set) in [("own", f.own), ("cover", f.cover)] {
        for (face, id) in list(&line[name]).into_iter().enumerate() {
            let ours = api.side_sets[usize::from(set)][face];
            // The first three numbers are the same everywhere.
            if id < 3 {
                assert_eq!(i64::from(ours), id, "{what}: {name} {face}");
            } else {
                assert!(ours >= 3, "{what}: {name} {face}");
                assert_eq!(
                    api.sides[usize::from(ours)],
                    sides[&(id as u64)],
                    "{what}: {name} {face}"
                );
            }
        }
    }
    let groups = match line.get("groups") {
        Some(g) => list(g),
        None => vec![0; 6],
    };
    assert_eq!(f.groups.map(i64::from).to_vec(), groups, "{what}: groups");
}

/// Compares everything; returns (states of the version, distinct facts, faces drawn in the check).
fn check(version: &str, api: &Api) -> (usize, usize, u64) {
    let lines = golden(version, "render_facts");
    let of = |t: &'static str| lines.iter().filter(move |v| v["type"] == t);
    let sides: HashMap<u64, Side> = of("side")
        .map(|v| {
            let hex = v["rows"].as_str().unwrap();
            let rows =
                core::array::from_fn(|y| u16::from_str_radix(&hex[y * 4..y * 4 + 4], 16).unwrap());
            (v["id"].as_u64().unwrap(), rows)
        })
        .collect();
    let facts: Vec<&Value> = of("facts").collect();
    assert_eq!(facts.len(), api.fact_count, "{version}: distinct facts");

    let (mut states, mut last) = (0, 0);
    let air = (api.fact_id)(0);
    for block in of("block") {
        let first = block["first"].as_u64().unwrap() as usize;
        for (i, id) in list(&block["facts"]).into_iter().enumerate() {
            let state = (first + i) as u16;
            let what = format!("{version} {}#{i}", block["name"].as_str().unwrap());
            if id < 0 {
                assert_eq!((api.fact_id)(state), air, "{what}: unused metadata is air");
                continue;
            }
            same(api, &sides, facts[id as usize], &(api.facts)(state), &what);
            states += 1;
            last = last.max(first + i + 1);
        }
    }
    assert!(last <= api.states, "{version}: state ids");
    assert_eq!(states as u64, lines[0]["states"], "{version}: states");

    // The client's answers for one state per distinct facts against each other one.
    let line = of("faces_check").next().unwrap();
    let of_each: Vec<u16> = list(&line["states"]).iter().map(|s| *s as u16).collect();
    let (mut hash, mut drawn, mut pairs) = (0xcbf2_9ce4_8422_2325_u64, 0u64, 0u64);
    for &a in of_each.iter().filter(|a| (api.facts)(**a).model) {
        for &b in &of_each {
            let bits = (0..6).fold(0u64, |bits, face| {
                bits | u64::from(!(api.hidden)(a, b, face)) << face
            });
            hash = (hash ^ bits).wrapping_mul(0x100_0000_01b3);
            drawn += u64::from(bits.count_ones());
            pairs += 1;
        }
    }
    assert_eq!(pairs, line["pairs"], "{version}: pairs");
    assert_eq!(drawn, line["drawn"], "{version}: faces drawn");
    assert_eq!(
        format!("{hash:016x}"),
        line["fnv1a"].as_str().unwrap(),
        "{version}: the client's faces"
    );
    (states, facts.len(), drawn)
}

#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
macro_rules! modern {
    ($test:ident, $v:ident, $label:literal, $counts:expr) => {
        #[test]
        fn $test() {
            use ghast_data::$v::{BlockState, STATE_COUNT, render};
            let api = api!($v, STATE_COUNT, |s| BlockState::from_id(s).unwrap());
            let counts = check($label, &api);
            assert_eq!(counts.0, STATE_COUNT);
            assert_eq!(counts, $counts);

            let st = |s: &str| BlockState::parse(s).unwrap_or_else(|| panic!("{s}"));
            let f = |s: &str| render::facts(st(s));
            let light = |s: &str| (f(s).emission, f(s).dampening);
            assert_eq!(light("torch"), (14, 0));
            assert_eq!(light("glowstone"), (15, 15));
            assert_eq!(light("water"), (0, 1));
            assert_eq!(light("lava"), (15, 1));
            assert_eq!(light("oak_leaves"), (0, 1));
            assert_eq!(light("tinted_glass"), (0, 15));
            assert_eq!(light("glass"), (0, 0));
            assert_eq!(light("furnace[lit=true]"), (13, 15));
            assert_eq!(light("furnace[lit=false]"), (0, 15));
            assert_eq!(light("redstone_lamp[lit=true]"), (15, 15));
            assert_eq!(light("redstone_lamp[lit=false]"), (0, 15));
            for level in 0..16u8 {
                assert_eq!(f(&format!("light[level={level}]")).emission, level);
            }
            for n in 1..5u8 {
                assert_eq!(f(&format!("candle[candles={n},lit=true]")).emission, 3 * n);
                assert_eq!(f(&format!("candle[candles={n},lit=false]")).emission, 0);
                let pickles = |w| f(&format!("sea_pickle[pickles={n},waterlogged={w}]")).emission;
                assert_eq!((pickles(true), pickles(false)), (3 + 3 * n, 0));
            }
            for (bulb, on) in [
                ("copper_bulb", 15),
                ("exposed_copper_bulb", 12),
                ("weathered_copper_bulb", 8),
                ("oxidized_copper_bulb", 4),
            ] {
                assert_eq!(f(&format!("{bulb}[lit=true]")).emission, on);
                assert_eq!(f(&format!("{bulb}[lit=false]")).emission, 0);
            }
            assert!(f("stone").solid && !f("glass").solid && !f("oak_leaves").solid);
            assert!(f("stone[]").shade == 0.2 && f("glass").shade == 1.0);
            assert!(f("soul_sand").shade == 0.2 && f("mud").shade == 0.2);
            assert!(f("snow[layers=8]").shade == 0.2 && f("snow[layers=7]").shade == 1.0);
            assert!(f("magma_block").emissive && !f("glowstone").emissive);
            assert!(!f("water").model && !f("air").model && f("stone").model);
            assert!(f("stone").layer.is_none());

            // Sides: down, up, north, south, west, east.
            let cover = |s: &str| {
                render::side_sets()[usize::from(f(s).cover)]
                    .map(|i| render::sides()[usize::from(i)])
            };
            let (none, full) = ([0u16; 16], [0xffff_u16; 16]);
            let rows = |n: usize| core::array::from_fn(|y| if y < n { 0xffff } else { 0 });
            for (s, height) in [
                ("oak_slab[type=bottom]", 8),
                ("farmland", 15),
                ("dirt_path", 15),
                ("snow[layers=1]", 2),
                ("snow[layers=5]", 10),
            ] {
                assert!(f(s).shape_light, "{s}");
                let side = rows(height);
                assert_eq!(cover(s), [full, none, side, side, side, side], "{s}");
            }
            // A stair facing north: full to the north, half a face below its step to the south.
            let stair = cover("oak_stairs[facing=north,half=bottom,shape=straight]");
            assert_eq!(stair[0], full);
            assert_eq!(stair[2], full);
            assert_eq!(stair[3], rows(8));
            // Up: the step's northern half (rows are z).
            assert_eq!(stair[1], rows(8));
            // West: the lower half, and above it the northern half (columns are z).
            let west = core::array::from_fn(|y| if y < 8 { 0xffff } else { 0x00ff });
            assert_eq!(stair[4], west);

            let hidden = |a: &str, b: &str, face| render::face_hidden(st(a), st(b), face);
            assert!(hidden("glass", "glass", 5) && !hidden("glass", "red_stained_glass", 5));
            assert!(hidden("glass", "stone", 5) && !hidden("stone", "glass", 5));
            assert!(hidden(
                "oak_slab[type=bottom]",
                "stone_slab[type=bottom]",
                2
            ));
            assert!(!hidden("oak_slab[type=bottom]", "stone_slab[type=top]", 2));
            assert!(!hidden("oak_leaves", "oak_leaves", 0));
            assert!(hidden("glass_pane", "glass_pane", 1));
            let bars = |x: &str, y: &str, face| {
                hidden(
                    &format!("iron_bars[{x}]"),
                    &format!("copper_bars[{y}]"),
                    face,
                )
            };
            // Different bars hide the faces where both connect, but not above each other.
            assert!(bars("east=true", "west=true", 5) && !bars("east=true", "west=false", 5));
            assert!(!bars("east=true", "east=true", 1));

            assert_eq!(render::outline(st("farmland"))[0].max_y, 0.9375);
        }
    };
}

#[cfg(feature = "v26_1")]
modern!(render_26_1, v26_1, "26.1", (29873, 1468, 12_015_243));
#[cfg(feature = "v26_2")]
modern!(render_26_2, v26_2, "26.2", (32366, 1468, 12_015_243));
#[cfg(feature = "v26_3")]
modern!(render_26_3, v26_3, "26.3", (35723, 1467, 11_997_958));
#[cfg(feature = "v26_4")]
modern!(render_26_4, v26_4, "26.4", (37840, 1458, 11_843_175));

/// The keys of every registered state against the dump; returns (states with a key, blocks that
/// ask their surroundings).
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
fn keys(
    version: &str,
    key: fn(u16) -> Option<(&'static str, &'static str)>,
    asks: fn(u8) -> bool,
) -> (usize, usize) {
    let lines = golden(version, "block_keys");
    let named: HashMap<i64, (&str, &str)> = lines
        .iter()
        .filter(|v| v["type"] == "key")
        .map(|v| {
            let text = |k: &str| v[k].as_str().unwrap();
            (v["id"].as_i64().unwrap(), (text("file"), text("variant")))
        })
        .collect();
    let (mut with, mut asking) = (0, 0);
    for block in lines.iter().filter(|v| v["type"] == "block") {
        let id = block["id"].as_u64().unwrap() as u8;
        for (meta, k) in list(&block["keys"]).into_iter().enumerate() {
            let ours = key(u16::from(id) << 4 | meta as u16);
            assert_eq!(ours, named.get(&k).copied(), "{version} {id}:{meta}");
            with += usize::from(ours.is_some());
        }
        assert_eq!(asks(id), block["asks"] == true, "{version} {id}");
        asking += usize::from(asks(id));
    }
    (with, asking)
}

#[cfg(feature = "v1_8")]
#[test]
fn render_1_8_9() {
    use ghast_data::v1_8::{BLOCK_COUNT, Block, BlockState, render};
    let state = |s| BlockState::from_raw(s).unwrap();
    let api = api!(v1_8, BLOCK_COUNT * 16, |s| BlockState::from_raw(s).unwrap());
    let counts = check("1.8.9", &api);
    let registered = (0..BLOCK_COUNT as u16 * 16).filter(|&s| state(s).is_registered());
    assert_eq!(counts.0, registered.count());
    assert_eq!(counts, (1394, 95, 47428));

    let st = |name: &str, meta| Block::from_name(name).unwrap().with_meta(meta);
    let light = |name: &str| {
        let f = render::facts(st(name, 0));
        (f.emission, f.dampening)
    };
    // Lit furnaces have no metadata 0 or 1.
    assert_eq!(render::facts(st("lit_furnace", 2)).emission, 13);
    assert_eq!(render::facts(st("furnace", 2)).emission, 0);
    assert_eq!(render::facts(st("torch", 5)).emission, 14);
    assert_eq!(light("glowstone"), (15, 15));
    assert_eq!(light("lit_redstone_lamp"), (15, 15));
    assert_eq!(light("redstone_lamp"), (0, 15));
    assert_eq!(light("water"), (0, 3));
    assert_eq!(light("ice"), (0, 3));
    assert_eq!(light("leaves"), (0, 1));
    assert_eq!(light("glass"), (0, 0));
    // Slabs, stairs and farmland are dark inside and take their neighbours' light.
    for name in ["stone_slab", "oak_stairs", "farmland"] {
        let f = render::facts(st(name, 0));
        assert_eq!((f.dampening, f.neighbour_light, f.solid), (15, true, false));
    }
    let layer = |name: &str| render::facts(st(name, 0)).layer;
    assert_eq!(layer("stone"), Some(RenderLayer::Solid));
    assert_eq!(layer("leaves"), Some(RenderLayer::CutoutMipped));
    assert_eq!(layer("glass"), Some(RenderLayer::Cutout));
    assert_eq!(layer("stained_glass"), Some(RenderLayer::Translucent));

    let hidden = |a, b, face| render::face_hidden(a, b, face);
    let stone = st("stone", 0);
    let glass = st("glass", 0);
    // Glass draws its faces even against stone, and next to glass of another kind.
    assert!(hidden(glass, glass, 0) && !hidden(glass, stone, 0));
    assert!(!hidden(st("stained_glass", 1), st("stained_glass", 2), 4));
    assert!(hidden(stone, stone, 1) && !hidden(stone, glass, 1));
    // The top of a bottom slab, the bottom of a repeater.
    assert!(!hidden(st("stone_slab", 0), stone, 1) && hidden(st("stone_slab", 0), stone, 3));
    assert!(hidden(st("unpowered_repeater", 0), BlockState::AIR, 0));

    let counts = keys(
        "1.8.9",
        |s| render::model_key(BlockState::from_raw(s).unwrap()),
        |b| render::asks_neighbours(Block::from_id(b).unwrap()),
    );
    assert_eq!(counts, (1251, 52));
    assert_eq!(
        render::model_key(st("stone", 3)),
        Some(("diorite", "normal"))
    );
    assert_eq!(
        render::model_key(st("oak_stairs", 0)),
        Some(("oak_stairs", "facing=east,half=bottom,shape=straight"))
    );
    assert_eq!(render::model_key(st("chest", 2)), None);
    assert!(render::asks_neighbours(Block::from_name("fence").unwrap()));
    assert!(!render::asks_neighbours(stone.block()));

    // The outline of a cactus is narrower than what the ray hits.
    let cactus = render::outline(st("cactus", 0))[0];
    assert_eq!(
        (cactus.min_x, cactus.max_x, cactus.max_y),
        (0.0625, 0.9375, 1.0)
    );
    assert_eq!(render::outline(st("stone_slab", 0))[0].max_y, 0.5);
}

#[cfg(feature = "v1_12")]
#[test]
fn render_1_12_2() {
    use ghast_data::v1_12::{Block, BlockState, render};
    // Ids 253 and 254 are not blocks.
    let state = |s: u16| BlockState::from_raw(s).unwrap_or(BlockState::AIR);
    let api = api!(v1_12, 4096, |s| BlockState::from_raw(s)
        .unwrap_or(BlockState::AIR));
    let counts = check("1.12.2", &api);
    let registered =
        (0..4096).filter(|&s| s == 0 || state(s).raw() != 0 && state(s).is_registered());
    assert_eq!(counts.0, registered.count());
    assert_eq!(counts, (1681, 122, 79494));

    let st = |name: &str, meta| Block::from_name(name).unwrap().with_meta(meta);
    let f = |name: &str, meta| render::facts(st(name, meta));
    assert_eq!(f("torch", 5).emission, 14);
    assert_eq!(
        (f("sea_lantern", 0).emission, f("magma", 0).emission),
        (15, 3)
    );
    assert!(f("magma", 0).emissive && !f("sea_lantern", 0).emissive);
    assert_eq!((f("water", 0).dampening, f("leaves", 0).dampening), (3, 1));
    assert_eq!(f("tripwire", 0).layer, Some(RenderLayer::Translucent));
    let hidden = |a, b, face| render::face_hidden(a, b, face);
    let (stone, snow) = (st("stone", 0), |layers: u8| st("snow_layer", layers - 1));
    // Snow hides the sides and the bottom of snow that is not higher, and of nothing else.
    assert!(hidden(snow(3), snow(3), 2) && hidden(snow(3), snow(8), 0));
    assert!(!hidden(snow(4), snow(3), 2) && !hidden(stone, snow(8), 2));
    assert!(hidden(snow(8), stone, 2) && !hidden(snow(8), stone, 1));
    let (plant, flower) = (st("chorus_plant", 0), st("chorus_flower", 0));
    assert!(hidden(plant, plant, 1) && hidden(plant, flower, 1) && !hidden(plant, stone, 2));
    assert!(hidden(st("grass_path", 0), st("farmland", 0), 5));

    let counts = keys(
        "1.12.2",
        |s| render::model_key(BlockState::from_raw(s)?),
        |b| Block::from_id(b).is_some_and(render::asks_neighbours),
    );
    assert_eq!(counts, (1428, 53));
    assert_eq!(
        render::model_key(st("concrete", 14)),
        Some(("red_concrete", "normal"))
    );
    assert_eq!(render::model_key(st("white_shulker_box", 1)), None);
    assert_eq!(render::outline(st("cactus", 0))[0].max_x, 0.9375);
}

#[cfg(feature = "v1_16_5")]
#[test]
fn render_1_16_5() {
    use ghast_data::v1_16_5::{Block, BlockState, Property, STATE_COUNT, render};
    let api = api!(v1_16_5, STATE_COUNT, |s| BlockState::from_id(s).unwrap());
    let counts = check("1.16.5", &api);
    assert_eq!(counts.0, STATE_COUNT);
    assert_eq!(counts, (17112, 1474, 10_534_233));

    let st = |s: &str| {
        let (name, props) = s.split_once('[').unwrap_or((s, "]"));
        let props = props.trim_end_matches(']').split(',');
        let props = props.filter(|p| !p.is_empty()).map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (Property::from_name(k).unwrap(), v)
        });
        let block = Block::from_name(name).unwrap_or_else(|| panic!("{s}"));
        block.state_with(&props.collect::<Vec<_>>()).unwrap()
    };
    let f = |s: &str| render::facts(st(s));
    let light = |s: &str| (f(s).emission, f(s).dampening);
    assert_eq!(light("torch"), (14, 0));
    assert_eq!(light("glowstone"), (15, 15));
    assert_eq!(light("water"), (0, 1));
    assert_eq!(light("lava"), (15, 1));
    assert_eq!(light("oak_leaves"), (0, 1));
    assert_eq!(light("furnace[lit=true]"), (13, 15));
    assert_eq!(light("furnace[lit=false]"), (0, 15));
    assert_eq!(light("redstone_lamp[lit=true]"), (15, 15));
    for n in 1..5u8 {
        let pickles = |w| f(&format!("sea_pickle[pickles={n},waterlogged={w}]")).emission;
        assert_eq!((pickles(true), pickles(false)), (3 + 3 * n, 0));
    }
    for (name, layer) in [
        ("stone", RenderLayer::Solid),
        ("cauldron", RenderLayer::Solid),
        ("respawn_anchor", RenderLayer::Solid),
        ("oak_leaves", RenderLayer::CutoutMipped),
        ("tripwire_hook", RenderLayer::CutoutMipped),
        ("potted_crimson_roots", RenderLayer::Cutout),
        ("glass", RenderLayer::Cutout),
        ("ice", RenderLayer::Translucent),
        ("water", RenderLayer::Translucent),
        ("lava", RenderLayer::Solid),
        ("tripwire", RenderLayer::Tripwire),
    ] {
        assert_eq!(f(name).layer, Some(layer), "{name}");
    }
    let slab = f("oak_slab[type=bottom]");
    assert!(slab.shape_light && !slab.solid);
    let north = render::side_sets()[usize::from(slab.cover)][2];
    let half: Side = core::array::from_fn(|y| if y < 8 { 0xffff } else { 0 });
    assert_eq!(render::sides()[usize::from(north)], half);
    let hidden = |a: &str, b: &str, face| render::face_hidden(st(a), st(b), face);
    assert!(hidden("glass", "glass", 5) && hidden("glass", "stone", 5));
    assert!(!hidden("glass", "ice", 5) && !hidden("stone", "glass", 5));
    assert!(hidden(
        "oak_slab[type=bottom]",
        "stone_slab[type=bottom]",
        2
    ));
    assert_eq!(render::outline(st("farmland"))[0].max_y, 0.9375);
}
