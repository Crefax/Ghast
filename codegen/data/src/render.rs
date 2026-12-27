//! Render fact tables (`generated/<version>/render.rs`, feature `render`) from the oracle dumps
//! `render_facts.jsonl.gz` and, for the numeric-id versions, `block_keys.jsonl.gz` (schemas:
//! oracle/README.md, "Render facts" and "Block keys").
//!
//! Per block one number: the facts all its states share, or where its states' facts start in a list
//! of patterns that blocks with the same layout share (every slab, every stair, ...).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

use crate::emit::{f64l, lit, num_table};
use crate::generate::oracle_lines;

type R<T> = Result<T, String>;

/// `(module, golden directory, block ids of a numeric-id version)`.
pub const VERSIONS: &[(&str, &str, Option<usize>)] = &[
    ("v1_8", "tests/golden/1.8.9", Some(198)),
    ("v1_12", "tests/golden/1.12.2", Some(256)),
    ("v1_16_5", "tests/golden/1.16.5", None),
    ("v26_1", "tests/golden/26.1", None),
    ("v26_2", "tests/golden/26.2", None),
    ("v26_3", "tests/golden/26.3", None),
    ("v26_4", "tests/golden/26.4", None),
];

/// Appended to the version's `mod.rs`.
pub const MOD: &str = "#[cfg(feature = \"render\")]\n#[rustfmt::skip]\npub(crate) mod render;\n";

/// Bits of `ghast_data::render::Row`'s flags, in the order of `FLAGS` there.
const FLAGS: [&str; 7] = [
    "model",
    "solid",
    "full_collision",
    "shape_light",
    "permeable",
    "emissive",
    "neighbour_light",
];
/// The flag bit of the darker ambient occlusion value (0.2 instead of 1.0).
const DARK: u32 = 1 << FLAGS.len();

const LAYERS: [&str; 5] = [
    "solid",
    "cutout_mipped",
    "cutout",
    "translucent",
    "tripwire",
];

/// Set in a block's number when it is the start of a pattern.
const PATTERN: u32 = 0x8000;

fn num(v: &Value, k: &str) -> R<u32> {
    v[k].as_u64()
        .and_then(|x| u32::try_from(x).ok())
        .ok_or_else(|| format!("{k} missing: {v}"))
}

fn nums(v: &Value, k: &str) -> R<Vec<i64>> {
    v[k].as_array()
        .ok_or_else(|| format!("{k} missing: {v}"))?
        .iter()
        .map(|x| x.as_i64().ok_or_else(|| format!("{k}: {x}")))
        .collect()
}

/// Numbers equal values by first use.
#[derive(Default)]
struct Pool {
    ids: HashMap<Vec<i64>, u32>,
    list: Vec<Vec<i64>>,
}

impl Pool {
    fn id(&mut self, v: Vec<i64>) -> u32 {
        if let Some(&i) = self.ids.get(&v) {
            return i;
        }
        let i = self.list.len() as u32;
        self.ids.insert(v.clone(), i);
        self.list.push(v);
        i
    }

    fn emit(&self, out: &mut String, name: &str) {
        let _ = writeln!(out, "static {name}: [[u8; 6]; {}] = [", self.list.len());
        for chunk in self.list.chunks(6) {
            let row: Vec<String> = chunk.iter().map(|v| format!("{v:?},")).collect();
            let _ = writeln!(out, "    {}", row.join(" "));
        }
        out.push_str("];\n\n");
    }
}

/// `render.rs` of one version.
pub fn generate(root: &Path, dir: &str, numeric: Option<usize>) -> R<String> {
    let rel = format!("{dir}/render_facts.jsonl.gz");
    let lines = oracle_lines(&root.join(&rel))?;
    let mut sides = vec![[0u16; 16], [0xffff; 16], [0xffff; 16]];
    let (mut side_sets, mut group_sets) = (Pool::default(), Pool::default());
    side_sets.id(vec![0; 6]);
    group_sets.id(vec![0; 6]);
    let mut rows = Vec::new();
    let mut blocks: Vec<(u32, Vec<i64>)> = Vec::new();
    let mut outlines = Vec::new();
    for v in &lines {
        match v["type"].as_str() {
            Some("render_facts" | "faces_check") => {}
            Some("side") => {
                if num(v, "id")? as usize != sides.len() {
                    return Err(format!("{rel}: side ids not dense: {v}"));
                }
                let hex = v["rows"].as_str().ok_or("rows")?;
                let mut side = [0u16; 16];
                for (y, row) in side.iter_mut().enumerate() {
                    let digits = hex.get(y * 4..y * 4 + 4).ok_or("rows too short")?;
                    *row = u16::from_str_radix(digits, 16).map_err(|e| e.to_string())?;
                }
                sides.push(side);
            }
            Some("facts") => rows.push(row(v, &mut side_sets, &mut group_sets)?),
            Some("block") => blocks.push((num(v, "first")?, nums(v, "facts")?)),
            Some("outline") => {
                let c = crate::generate::boxes_of(&Value::Array(vec![v["box"].clone()]))?;
                let c: Vec<String> = c[0].iter().map(|&b| f64l(f64::from_bits(b))).collect();
                outlines.push(format!(
                    "({}, Aabb::new({})),",
                    num(v, "state")?,
                    c.join(", ")
                ));
            }
            t => return Err(format!("{rel}: unknown line type {t:?}")),
        }
    }
    if sides.len() > 256 || side_sets.list.len() > 0xffff || group_sets.list.len() > 0xffff {
        return Err(format!("{rel}: the tables need wider indices"));
    }
    let (numbers, patterns) = layout(&rel, &blocks, numeric)?;

    let mut out = format!(
        "//! Render facts.\n//!\n//! @generated by `cargo run -p ghast-codegen-data` from the vanilla oracle's dumps — do not edit.\n//! Sources: {rel}{}.\n\n#![allow(clippy::all, clippy::pedantic, clippy::nursery, missing_docs)]\n\n",
        if numeric.is_some() {
            format!(", {dir}/block_keys.jsonl.gz")
        } else {
            String::new()
        }
    );
    if numeric.is_some() {
        out.push_str("use crate::common::Aabb;\nuse crate::render::{Keys, Row, Side, Tables};\n\n");
    } else {
        out.push_str("use crate::render::{Row, Side, Tables};\n\n");
    }
    out.push_str("pub(crate) static TABLES: Tables = Tables {\n    blocks: &BLOCKS,\n    patterns: &PATTERNS,\n    rows: &ROWS,\n    side_sets: &SIDE_SETS,\n    group_sets: &GROUP_SETS,\n    sides: &SIDES,\n};\n\n");
    num_table(&mut out, "static BLOCKS", "u16", &numbers, 24);
    out.push('\n');
    num_table(&mut out, "static PATTERNS", "u16", &patterns, 24);
    let _ = writeln!(out, "\nstatic ROWS: [Row; {}] = [", rows.len());
    for chunk in rows.chunks(6) {
        let _ = writeln!(out, "    {}", chunk.join(" "));
    }
    out.push_str("];\n\n");
    side_sets.emit(&mut out, "SIDE_SETS");
    group_sets.emit(&mut out, "GROUP_SETS");
    let _ = writeln!(out, "static SIDES: [Side; {}] = [", sides.len());
    for s in &sides {
        let r: Vec<String> = s.iter().map(|x| format!("{x:#x}")).collect();
        let _ = writeln!(out, "    [{}],", r.join(", "));
    }
    out.push_str("];\n");
    if let Some(count) = numeric {
        let _ = writeln!(
            out,
            "\n/// `(state, outline)` where the outline is not the ray's bounds (sorted).\npub(crate) static OUTLINES: [(u16, Aabb); {}] = [",
            outlines.len()
        );
        for o in &outlines {
            let _ = writeln!(out, "    {o}");
        }
        out.push_str("];\n\n");
        keys(&mut out, root, dir, count)?;
    }
    Ok(out)
}

/// A `Row(emission, dampening, flags, own, cover, groups, layer)`.
fn row(v: &Value, side_sets: &mut Pool, group_sets: &mut Pool) -> R<String> {
    let dampening = num(v, "dampening")?;
    let mut flags = match v["shade"][1].as_str() {
        Some("3f800000") => 0,
        Some("3e4ccccd") => DARK,
        s => return Err(format!("ambient occlusion value {s:?}")),
    };
    let mut passes_sky = false;
    for f in v["flags"].as_array().ok_or("flags")? {
        let f = f.as_str().ok_or("flag")?;
        if f == "propagates_sky" {
            passes_sky = true;
        } else {
            let bit = FLAGS.iter().position(|x| *x == f);
            flags |= 1 << bit.ok_or_else(|| format!("unknown flag {f}"))?;
        }
    }
    // `RenderFacts::passes_sky` is computed from the dampening.
    if passes_sky != (dampening == 0) {
        return Err(format!("sky light and dampening disagree: {v}"));
    }
    let own = side_sets.id(nums(v, "own")?);
    let cover = side_sets.id(nums(v, "cover")?);
    let groups = match v.get("groups") {
        Some(_) => group_sets.id(nums(v, "groups")?),
        None => 0,
    };
    let layer = match v.get("layer").and_then(Value::as_str) {
        Some(l) => {
            1 + LAYERS
                .iter()
                .position(|x| *x == l)
                .ok_or_else(|| format!("unknown layer {l}"))?
        }
        None => 0,
    };
    Ok(format!(
        "Row({}, {dampening}, {flags:#x}, {own}, {cover}, {groups}, {layer}),",
        num(v, "emission")?
    ))
}

/// Per block its number, and the shared patterns.
fn layout(
    rel: &str,
    blocks: &[(u32, Vec<i64>)],
    numeric: Option<usize>,
) -> R<(Vec<u32>, Vec<u32>)> {
    // Unused ids and metadata read as air.
    let air = u32::try_from(blocks[0].1[0]).map_err(|e| e.to_string())?;
    let mut numbers = vec![air; numeric.unwrap_or(blocks.len())];
    let mut patterns: Vec<u32> = Vec::new();
    let mut known: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut next = 0;
    for (i, (first, facts)) in blocks.iter().enumerate() {
        let slot = if numeric.is_some() {
            *first as usize >> 4
        } else {
            if *first != next {
                return Err(format!("{rel}: block {i} starts at {first}, not {next}"));
            }
            next = first + facts.len() as u32;
            i
        };
        let facts: Vec<u32> = facts
            .iter()
            .map(|&f| u32::try_from(f).unwrap_or(air))
            .collect();
        let number = if facts.iter().all(|f| *f == facts[0]) {
            facts[0]
        } else {
            *known.entry(facts.clone()).or_insert_with(|| {
                patterns.extend(&facts);
                (patterns.len() - facts.len()) as u32 | PATTERN
            })
        };
        *numbers
            .get_mut(slot)
            .ok_or_else(|| format!("{rel}: block {slot}"))? = number;
    }
    if patterns.len() >= PATTERN as usize {
        return Err(format!("{rel}: {} pattern entries", patterns.len()));
    }
    Ok((numbers, patterns))
}

/// The blockstates file and variant of each state with nothing around it.
fn keys(out: &mut String, root: &Path, dir: &str, count: usize) -> R<()> {
    let rel = format!("{dir}/block_keys.jsonl.gz");
    let mut named: HashMap<i64, String> = HashMap::new();
    let mut used: HashMap<i64, u32> = HashMap::new();
    let (mut text, mut ends) = (String::new(), Vec::new());
    let mut states = vec![0u32; count * 16];
    let mut asks = vec![0u64; count.div_ceil(64)];
    for v in oracle_lines(&root.join(&rel))? {
        match v["type"].as_str() {
            Some("key") => {
                let (file, variant) = (v["file"].as_str(), v["variant"].as_str());
                let key = format!("{}#{}", file.ok_or("file")?, variant.ok_or("variant")?);
                named.insert(i64::from(num(&v, "id")?), key);
            }
            Some("block") => {
                let id = num(&v, "id")? as usize;
                if v["asks"].as_bool().ok_or("asks")? {
                    asks[id / 64] |= 1 << (id % 64);
                }
                for (meta, k) in nums(&v, "keys")?.into_iter().enumerate() {
                    if k < 0 {
                        continue;
                    }
                    let name = named
                        .get(&k)
                        .ok_or_else(|| format!("{rel}: key {k} used before its line"))?;
                    // 0 = no key.
                    states[id << 4 | meta] = *used.entry(k).or_insert_with(|| {
                        text.push_str(name);
                        ends.push(text.len() as u32);
                        ends.len() as u32
                    });
                }
            }
            _ => {}
        }
    }
    out.push_str("pub(crate) static KEYS: Keys = Keys {\n    states: &KEY_STATES,\n    ends: &KEY_ENDS,\n    text: KEY_TEXT,\n    asks: &KEY_ASKS,\n};\n\n");
    num_table(out, "static KEY_STATES", "u16", &states, 24);
    out.push('\n');
    num_table(out, "static KEY_ENDS", "u32", &ends, 20);
    let _ = writeln!(out, "\nconst KEY_TEXT: &str = {};\n", lit(&text));
    let words: Vec<String> = asks.iter().map(|w| format!("{w:#x}")).collect();
    let _ = writeln!(
        out,
        "/// Blocks whose key depends on what is around them (bit per block id).\nstatic KEY_ASKS: [u64; {}] = [{}];",
        words.len(),
        words.join(", ")
    );
    Ok(())
}
