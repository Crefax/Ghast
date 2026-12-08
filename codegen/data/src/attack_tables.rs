//! Attack attribute tables of the pre-component versions (1.8.9, 1.12.2, 1.16.5) from an oracle
//! `item_attacks.jsonl.gz` dump (`generated/<v>/attack.rs`): the player's base attack damage /
//! attack speed and, per item with main-hand modifiers, the sum of its attack damage and attack
//! speed modifiers. The dump also holds the player's attribute values with each item applied; the
//! generator checks that `base + modifier` gives them bit for bit and that every modifier is an
//! additive one (operation 0) on one of the two attributes, so the table is complete.

use std::fmt::Write as _;
use std::path::Path;

use serde_json::Value;

use crate::emit::{f64l, header};
use crate::generate::oracle_lines;

type R<T> = Result<T, String>;

fn hex64(v: &Value) -> R<f64> {
    let h = v
        .get(1)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("not a [dec, hex] double: {v}"))?;
    Ok(f64::from_bits(
        u64::from_str_radix(h, 16).map_err(|e| e.to_string())?,
    ))
}

/// `attack.rs` for one version. `damage_attr` / `speed_attr` are the version's attribute names
/// (`speed_attr` `None` on 1.8: no attack speed attribute).
pub fn generate(
    what: &str,
    dump: &Path,
    rel: &str,
    damage_attr: &str,
    speed_attr: Option<&str>,
) -> R<String> {
    let lines = oracle_lines(dump)?;
    let mut base: Option<(f64, Option<f64>)> = None;
    let mut rows: Vec<(u16, f64, f64)> = Vec::new();
    for v in &lines {
        match v["type"].as_str() {
            Some("base") => {
                let d = hex64(&v["attack_damage"])?;
                let s = match speed_attr {
                    Some(_) => Some(hex64(&v["attack_speed"])?),
                    None => None,
                };
                base = Some((d, s));
            }
            Some("item") => {
                let (bd, bs) = base.ok_or("item line before the base line")?;
                let id = v["id"].as_u64().ok_or("item id")?;
                let id = u16::try_from(id).map_err(|e| e.to_string())?;
                let (mut dm, mut sm) = (0.0f64, 0.0f64);
                let (mut nd, mut ns) = (0, 0);
                for m in v["modifiers"].as_array().ok_or("modifiers")? {
                    let attr = m["attribute"].as_str().ok_or("attribute")?;
                    if m["op"].as_u64() != Some(0) {
                        return Err(format!("{}: modifier operation {}", v["name"], m["op"]));
                    }
                    let amount = hex64(&m["amount"])?;
                    if attr == damage_attr {
                        dm += amount;
                        nd += 1;
                    } else if Some(attr) == speed_attr {
                        sm += amount;
                        ns += 1;
                    } else {
                        return Err(format!("{}: modifier on {attr}", v["name"]));
                    }
                }
                if nd > 1 || ns > 1 {
                    return Err(format!(
                        "{}: more than one modifier per attribute",
                        v["name"]
                    ));
                }
                let want_d = hex64(&v["attack_damage"])?;
                if (bd + dm).to_bits() != want_d.to_bits() {
                    return Err(format!("{}: base + modifier != {want_d}", v["name"]));
                }
                if let Some(bs) = bs {
                    let want_s = hex64(&v["attack_speed"])?;
                    if (bs + sm).to_bits() != want_s.to_bits() {
                        return Err(format!("{}: base + speed modifier != {want_s}", v["name"]));
                    }
                }
                if nd + ns > 0 {
                    rows.push((id, dm, sm));
                }
            }
            // 26.x: patched stacks (checked by ghast-inventory's tests, not tabled)
            Some("stack") => {}
            t => return Err(format!("unknown item attacks line type {t:?}")),
        }
    }
    let (bd, bs) = base.ok_or("no base line")?;
    rows.sort_by_key(|r| r.0);
    let mut out = header(what, &[rel.to_owned()]);
    out.push_str("/// The player's base attack damage (its `attack_damage` attribute instance).\n");
    let _ = writeln!(
        out,
        "pub(crate) const BASE_ATTACK_DAMAGE: f64 = {};",
        f64l(bd)
    );
    if let Some(bs) = bs {
        out.push_str(
            "/// The player's base attack speed (its `attack_speed` attribute instance).\n",
        );
        let _ = writeln!(
            out,
            "pub(crate) const BASE_ATTACK_SPEED: f64 = {};",
            f64l(bs)
        );
        out.push_str(
            "\n/// `(item id, attack damage modifier, attack speed modifier)` of every item with \
             main-hand\n/// attack modifiers (operation 0), sorted by item id.\n",
        );
        let _ = writeln!(
            out,
            "pub(crate) static ITEM_ATTACK: [(u16, f64, f64); {}] = [",
            rows.len()
        );
        for (id, d, s) in &rows {
            let _ = writeln!(out, "    ({id}, {}, {}),", f64l(*d), f64l(*s));
        }
    } else {
        out.push_str(
            "\n/// `(item id, attack damage modifier)` of every item with attack modifiers \
             (operation 0),\n/// sorted by item id.\n",
        );
        let _ = writeln!(
            out,
            "pub(crate) static ITEM_ATTACK: [(u16, f64); {}] = [",
            rows.len()
        );
        for (id, d, _) in &rows {
            let _ = writeln!(out, "    ({id}, {}),", f64l(*d));
        }
    }
    out.push_str("];\n");
    Ok(out)
}
