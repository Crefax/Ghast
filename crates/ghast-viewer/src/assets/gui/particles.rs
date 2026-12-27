//! The pictures of particles. From 1.14 on a file for each and lists that say which particle has which;
//! before, cells of a sheet the code counts through. Names are the later ones in all versions.

use std::collections::BTreeMap;
use std::io::Result;

use serde_json::Value;

use super::super::atlas;
use super::super::jar::Zip;
use super::super::png::Image;
use super::super::versions::{AssetVersion, Family};
use super::data::{ParticleSprite, Particles};
use super::{animation, below, read, shrink};

/// Larger than any particle.
const MAX_SIDE: u32 = 256;

/// The file, its picture (PNG), and what was not as expected.
#[derive(Debug)]
pub struct Sparks {
    pub particles: Particles,
    pub atlas: Vec<u8>,
    pub problems: Vec<String>,
}

/// Runs of cells in the old sheet (16 of 8 texels in a row): a name, its first cell, and how many.
const CELLS: [(&str, u32, u32); 20] = [
    ("generic", 0, 8),
    ("splash", 19, 4),
    ("bubble", 32, 1),
    ("flame", 48, 1),
    ("lava", 49, 1),
    ("note", 64, 1),
    ("critical_hit", 65, 1),
    ("enchanted_hit", 66, 1),
    ("damage", 67, 1),
    ("heart", 80, 1),
    ("angry", 81, 1),
    ("glint", 82, 1),
    ("drip_fall", 112, 1),
    ("drip_hang", 113, 1),
    ("drip_land", 114, 1),
    ("effect", 128, 8),
    ("spell", 144, 8),
    ("spark", 160, 8),
    ("glitter", 176, 8),
    // (rows of the enchanting table's letters, from the second cell on)
    ("sga", 225, 26),
];

/// Particles of the versions before 1.13 in the order of their numbers: the later name and its sprites, `*`
/// for eight that count down with the age.
const OLD: [(&str, &[&str]); 49] = [
    ("poof", &["generic*"]),
    ("explosion", &["explosion"]),
    ("explosion_emitter", &[]),
    ("firework", &["spark*"]),
    ("bubble", &["bubble"]),
    ("splash", &["splash"]),
    ("fishing", &["splash"]),
    ("underwater", &["generic_0"]),
    ("mycelium", &["generic_0"]),
    ("crit", &["critical_hit"]),
    ("enchanted_hit", &["enchanted_hit"]),
    ("smoke", &["generic*"]),
    ("large_smoke", &["generic*"]),
    ("effect", &["effect*"]),
    ("instant_effect", &["spell*"]),
    ("entity_effect", &["effect*"]),
    ("ambient_entity_effect", &["effect*"]),
    ("witch", &["spell*"]),
    ("dripping_water", &["drip_hang"]),
    ("dripping_lava", &["drip_hang"]),
    ("angry_villager", &["angry"]),
    ("happy_villager", &["glint"]),
    ("mycelium", &["generic_0"]),
    ("note", &["note"]),
    ("portal", &["generic"]),
    ("enchant", &["sga"]),
    ("flame", &["flame"]),
    ("lava", &["lava"]),
    ("footstep", &["footprint"]),
    ("cloud", &["generic*"]),
    ("dust", &["generic*"]),
    ("item_snowball", &[]),
    ("snow_shovel", &["generic*"]),
    ("item_slime", &[]),
    ("heart", &["heart"]),
    ("barrier", &[]),
    ("item", &[]),
    ("block", &[]),
    ("block", &[]),
    ("rain", &["splash"]),
    ("take", &[]),
    ("elder_guardian", &[]),
    ("dragon_breath", &["generic_5", "generic_6", "generic_7"]),
    ("end_rod", &["glitter*"]),
    ("damage_indicator", &["damage"]),
    ("sweep_attack", &["sweep"]),
    ("falling_dust", &["generic*"]),
    ("totem_of_undying", &["glitter*"]),
    ("spit", &["generic*"]),
];

/// The particles of a version.
pub fn particles(zip: &mut Zip, v: &AssetVersion) -> Result<Sparks> {
    let mut problems = Vec::new();
    let mut out = Particles::default();
    let mut pictures: Vec<(String, Image, ParticleSprite)> = Vec::new();
    if v.family == Family::Legacy {
        old(zip, v, &mut out, &mut pictures, &mut problems)?;
    } else {
        let folder = "assets/minecraft/particles/";
        let name = |n: &str| Some(n.strip_prefix(folder)?.strip_suffix(".json")?.to_string());
        let names: Vec<String> = zip.names().filter_map(name).collect();
        for name in names {
            let file = zip.read(&format!("{folder}{name}.json"))?;
            let json: Value = file
                .and_then(|f| serde_json::from_slice(&f).ok())
                .unwrap_or_default();
            let list = json["textures"].as_array().into_iter().flatten();
            let short = |t: &Value| {
                let t = t.as_str()?;
                Some(t.strip_prefix("minecraft:").unwrap_or(t).to_string())
            };
            out.particles.insert(name, list.filter_map(short).collect());
        }
        let mut used: Vec<&String> = out.particles.values().flatten().collect();
        used.sort_unstable();
        used.dedup();
        for name in used {
            let whole = read(zip, &format!("particle/{name}"))?.and_then(|(image, meta)| {
                let (h, frames, _) = animation(&image, &meta)?;
                let fits = image.width <= MAX_SIDE && h <= MAX_SIDE;
                let at = [0, 0, image.width, h];
                fits.then_some((image, ParticleSprite { at, frames }))
            });
            match whole {
                Some((image, sprite)) => pictures.push((name.clone(), image, sprite)),
                None => problems.push(format!("particle {name}: no usable picture")),
            }
        }
    }
    let images: Vec<Image> = pictures.iter().map(|p| p.1.clone()).collect();
    let (all, corners) = atlas::pack(&images)?;
    (out.w, out.h) = (all.width, all.height);
    for ((name, _, mut sprite), (x, y)) in pictures.into_iter().zip(corners) {
        (sprite.at[0], sprite.at[1]) = (x, y);
        out.sprites.insert(name, sprite);
    }
    Ok(Sparks {
        particles: out,
        atlas: atlas::png(&all)?,
        problems,
    })
}

/// `generic*` → `generic_7` … `generic_0`, `splash` → all of that run, `flame` → itself.
fn sprites(name: &str, all: &BTreeMap<String, u32>) -> Vec<String> {
    let (run, down) = match name.strip_suffix('*') {
        Some(run) => (run, true),
        None => (name, false),
    };
    let mut names: Vec<String> = match all.get(run) {
        Some(count) if *count > 1 => (0..*count).map(|i| numbered(run, i)).collect(),
        _ => vec![name.to_string()],
    };
    if down {
        names.reverse();
    }
    names
}

/// The name of a picture of a run: `splash_2`, but letters for the letters.
fn numbered(run: &str, i: u32) -> String {
    match run {
        "sga" => format!("sga_{}", char::from(b'a' + (i % 26) as u8)),
        _ => format!("{run}_{i}"),
    }
}

fn old(
    zip: &mut Zip,
    v: &AssetVersion,
    out: &mut Particles,
    pictures: &mut Vec<(String, Image, ParticleSprite)>,
    problems: &mut Vec<String>,
) -> Result<()> {
    // sheet, the width its rectangles are counted in, and name, rectangle
    let mut cuts: Vec<(&str, u32, String, [u32; 4])> = Vec::new();
    let mut runs: BTreeMap<String, u32> = BTreeMap::new();
    for (name, first, count) in CELLS {
        for i in 0..count {
            let cell = first + i;
            let at = [cell % 16 * 8, cell / 16 * 8, 8, 8];
            let name = if count == 1 {
                name.to_string()
            } else {
                numbered(name, i)
            };
            cuts.push(("particle/particles", 128, name, at));
        }
        runs.insert(name.to_string(), count);
    }
    let sheet = "particle/particles";
    cuts.push((sheet, 128, "flash".into(), [32, 16, 32, 32]));
    cuts.push(("particle/footprint", 8, "footprint".into(), [0, 0, 8, 8]));
    let first = v.id == "1.8.9";
    for i in 0..16 {
        let at = [i % 4 * 32, i / 4 * 32, 32, 32];
        cuts.push(("entity/explosion", 128, numbered("explosion", i), at));
    }
    runs.insert("explosion".into(), 16);
    if !first {
        for i in 0..8 {
            let at = [i % 4 * 32, i / 4 * 16, 32, 16];
            cuts.push(("entity/sweep", 128, numbered("sweep", i), at));
        }
        runs.insert("sweep".into(), 8);
    }

    let mut open: BTreeMap<&str, Option<Image>> = BTreeMap::new();
    for (sheet, wide, name, at) in cuts {
        if !open.contains_key(sheet) {
            open.insert(sheet, read(zip, sheet)?.map(|s| s.0));
        }
        let image = open[sheet].as_ref().and_then(|i| {
            let k = (i.width / wide).max(1);
            atlas::cut(i, at.map(|c| c * k)).map(|i| shrink(i, k))
        });
        match image {
            Some(image) => {
                let sprite = ParticleSprite {
                    at: [0, 0, at[2], at[3]],
                    frames: Vec::new(),
                };
                pictures.push((name, image, sprite));
            }
            None => problems.push(format!("particle {name}: not in {sheet}")),
        }
    }
    // (1.8.9 knows the first 42)
    let known = if first { 42 } else { OLD.len() };
    for (id, (name, list)) in OLD[..known].iter().enumerate() {
        let names = list.iter().flat_map(|n| sprites(n, &runs)).collect();
        out.particles.insert((*name).to_string(), names);
        out.ids.push((*name).to_string());
        debug_assert_eq!(out.ids.len(), id + 1);
    }
    // (what others are made of, under the names of 1.16.5)
    for (name, list) in [
        ("falling_water", "drip_fall"),
        ("falling_lava", "drip_fall"),
        ("landing_lava", "drip_land"),
        ("flash", "flash"),
    ] {
        out.particles
            .insert(name.to_string(), vec![list.to_string()]);
    }
    Ok(())
}

/// Particle textures nobody lists (for the test of the real jars).
#[must_use]
pub fn unlisted(zip: &Zip, p: &Particles) -> Vec<String> {
    let mut all = below(zip, "assets/minecraft/textures/particle/");
    all.retain(|n| !p.sprites.contains_key(n));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sprites_of_the_sheet() {
        let runs = BTreeMap::from([("generic".to_string(), 8), ("sga".to_string(), 26)]);
        let down = sprites("generic*", &runs);
        assert_eq!(
            (down[0].as_str(), down[7].as_str()),
            ("generic_7", "generic_0")
        );
        assert_eq!(sprites("generic_0", &runs), ["generic_0"]);
        assert_eq!(sprites("flame", &runs), ["flame"]);
        assert_eq!(sprites("sga", &runs)[25], "sga_z");
        // the cells do not run into each other or out of the sheet
        let mut seen = std::collections::BTreeSet::new();
        for (name, first, count) in CELLS {
            for cell in first..first + count {
                assert!(cell < 256 && seen.insert(cell), "{name}");
            }
        }
        assert_eq!(OLD[41].0, "elder_guardian");
        assert_eq!(OLD[48].0, "spit");
    }
}
