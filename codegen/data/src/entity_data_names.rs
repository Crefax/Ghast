//! What each synched data index of the 26.x entity types is called
//! (`crates/ghast-entity/src/generated/data_names.rs`).
//!
//! Source of truth is the jar: the oracle lists the accessor constants of every type's client
//! instance (`tests/golden/<version>/entity_data_names.jsonl.gz`). The names are minecraft-data's
//! (`metadataKeys`), which are the constants without their `DATA_` / `ID_` / `_ID`; it has them for
//! 26.1, and there every type must agree (else generation fails).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use crate::emit::{header, lit, num_table};
use crate::generate::oracle_lines;
use crate::model::Paths;

type R<T> = Result<T, String>;

/// Where the file goes, from ghast-data's `generated` directory.
pub const FILE: &str = "../../../ghast-entity/src/generated/data_names.rs";

/// `(feature, golden directory)`.
const VERSIONS: [(&str, &str); 4] = [
    ("v26_1", "tests/golden/26.1"),
    ("v26_2", "tests/golden/26.2"),
    ("v26_3", "tests/golden/26.3"),
    ("v26_4", "tests/golden/26.4"),
];

/// Accessor constants whose name in minecraft-data does not follow the rule.
const NAMED: [(&str, &str); 3] = [
    ("DATA_TRUSTED_ID_0", "trusted_0"),
    ("DATA_TRUSTED_ID_1", "trusted_1"),
    ("DATA_VILLAGER_DATA_FINALIZED", "villager_finalized"),
];

fn field_name(constant: &str) -> String {
    if let Some((_, n)) = NAMED.iter().find(|(c, _)| *c == constant) {
        return (*n).to_owned();
    }
    let n = ["DATA_ID_", "DATA_", "ID_"]
        .iter()
        .find_map(|p| constant.strip_prefix(p))
        .unwrap_or(constant);
    n.strip_suffix("_ID").unwrap_or(n).to_ascii_lowercase()
}

/// The field names of every type of one version, by type id.
fn version(path: &Path) -> R<Vec<(String, Vec<String>)>> {
    let mut out = Vec::new();
    for l in oracle_lines(path)? {
        if l["type"] != "entity_data" {
            continue;
        }
        let name = l["name"].as_str().ok_or("name")?;
        let name = name.trim_start_matches("minecraft:").to_owned();
        if l["id"].as_u64() != Some(out.len() as u64) {
            return Err(format!("{name}: ids are not in order"));
        }
        let mut fields = Vec::new();
        for f in l["fields"]
            .as_array()
            .ok_or_else(|| format!("{name}: no fields"))?
        {
            if f[0].as_u64() != Some(fields.len() as u64) {
                return Err(format!("{name}: a gap before index {}", f[0]));
            }
            fields.push(field_name(f[3].as_str().ok_or("constant")?));
        }
        out.push((name, fields));
    }
    Ok(out)
}

/// minecraft-data's names of 26.1 against the jar's.
fn cross_check(md: &Paths, jar: &[(String, Vec<String>)]) -> R<()> {
    let all = md.json("entities")?;
    let all = all.as_array().ok_or("entities")?;
    let mut checked = 0;
    for e in all {
        let name = e["name"].as_str().ok_or("name")?;
        let keys: Vec<&str> = e["metadataKeys"]
            .as_array()
            .ok_or_else(|| format!("{name}: no metadataKeys"))?
            .iter()
            .filter_map(|k| k.as_str())
            .collect();
        let (_, mine) = jar
            .iter()
            .find(|(n, _)| n == name)
            .ok_or_else(|| format!("{name} is not in the jar"))?;
        if *mine != keys {
            return Err(format!(
                "{name}: {mine:?} in the jar, {keys:?} in minecraft-data"
            ));
        }
        checked += 1;
    }
    if checked != jar.len() {
        return Err(format!(
            "{checked} of {} types in minecraft-data",
            jar.len()
        ));
    }
    Ok(())
}

pub fn generate(root: &Path, md_26_1: &Paths) -> R<(String, String)> {
    let mut names: BTreeMap<String, u32> = BTreeMap::new();
    let mut versions = Vec::new();
    for (feature, dir) in VERSIONS {
        let v = version(&root.join(dir).join("entity_data_names.jsonl.gz"))?;
        for n in v.iter().flat_map(|(_, f)| f) {
            names.insert(n.clone(), 0);
        }
        versions.push((feature, v));
    }
    cross_check(md_26_1, &versions[0].1)?;
    let mut text = String::new();
    let mut ends = Vec::new();
    for (i, (n, id)) in names.iter_mut().enumerate() {
        *id = i as u32;
        text.push_str(n);
        ends.push(text.len() as u32);
    }
    // Every distinct list of fields once: types share them, and the versions do.
    let mut lists: Vec<Vec<u32>> = Vec::new();
    let mut tables = Vec::new();
    for (feature, v) in &versions {
        let mut types = Vec::new();
        for (_, fields) in v {
            let l: Vec<u32> = fields.iter().map(|n| names[n]).collect();
            let i = lists.iter().position(|x| *x == l).unwrap_or_else(|| {
                lists.push(l);
                lists.len() - 1
            });
            types.push(i as u32);
        }
        tables.push((feature, types));
    }
    if names.len() > 256 || lists.len() > 256 {
        return Err("more than 256 names or lists: u8 no longer holds them".into());
    }
    let mut list_ends = Vec::new();
    let mut flat = Vec::new();
    for l in &lists {
        flat.extend_from_slice(l);
        list_ends.push(flat.len() as u32);
    }
    let sources = VERSIONS.map(|(_, d)| format!("{d}/entity_data_names.jsonl.gz"));
    let mut s = header("The field names of the 26.x entity data.", &sources);
    s.push_str("/// The names, one after the other.\n");
    let _ = writeln!(s, "pub(crate) const NAMES: &str = {};", lit(&text));
    s.push_str("/// Where each name ends in `NAMES`.\n");
    num_table(&mut s, "pub(crate) static NAME_ENDS", "u16", &ends, 24);
    s.push_str("/// The lists of fields (name numbers, by data index), one after the other.\n");
    num_table(&mut s, "pub(crate) static FIELDS", "u8", &flat, 32);
    s.push_str("/// Where each list ends in `FIELDS`.\n");
    num_table(&mut s, "pub(crate) static LIST_ENDS", "u16", &list_ends, 24);
    for (feature, types) in &tables {
        let _ = writeln!(
            s,
            "/// The list of each entity type id.\n#[cfg(feature = \"{feature}\")]"
        );
        let name = format!("pub(crate) static {}", feature.to_ascii_uppercase());
        num_table(&mut s, &name, "u8", types, 32);
    }
    Ok((FILE.to_owned(), s))
}
