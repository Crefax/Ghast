//! How items look: which models an item draws when, flat ones and boxes, their transforms and textures.
//! `data` has what comes out.

pub mod data;
pub mod facts;
mod models;
mod names;
mod old;
mod space;
mod trees;

use std::collections::HashMap;
use std::io::Result;

use serde_json::Value;

use super::data::Blocks;
use super::jar::Zip;
use super::png::Image;
use super::store::Built;
use super::textures::Textures;
use super::versions::{AssetVersion, Family};
use data::{Items, Named, Swap, num};
use models::{Models, short};
use old::{Old, picture};
use space::Mat;
use trees::Trees;

/// Whether the item files are made from this file of the jar (the block models and textures beside it).
#[must_use]
pub fn wants(name: &str) -> bool {
    let assets = name.strip_prefix("assets/minecraft/");
    assets.is_some_and(|n| n.starts_with("items/") || n == "atlases/items.json")
}

/// The files of the items: the looks and the pack. See [`items`] for the arguments.
pub fn build(
    zip: &mut Zip,
    v: &'static AssetVersion,
    blocks: &Blocks,
    block_textures: &mut Textures,
) -> Result<Vec<Built>> {
    let looks = items(zip, v, blocks, block_textures)?;
    if !looks.problems.is_empty() {
        log::warn!(
            "[viewer] {} assets: {} looks of items are missing",
            v.id,
            looks.problems.len()
        );
        log::debug!("[viewer] {:?}", looks.problems);
    }
    let file = |what, ext, body| Built { what, ext, body };
    Ok(vec![
        file("items", "json", serde_json::to_vec(&looks.items)?),
        file("itemPack", "bin", looks.pack),
    ])
}

/// The items of a version, the pack with their textures, and what was not as expected.
#[derive(Debug)]
pub struct Looks {
    pub items: Items,
    pub pack: Vec<u8>,
    pub problems: Vec<String>,
}

/// Resolves the items of `v` with the jar's files. Block textures that only items use are added to
/// `block_textures`.
pub fn items(
    zip: &mut Zip,
    v: &'static AssetVersion,
    blocks: &Blocks,
    block_textures: &mut Textures,
) -> Result<Looks> {
    let map = picture(zip, "colormap/grass")?;
    let grass = move |temperature: f64, rainfall: f64| grass(map.as_ref(), temperature, rainfall);
    let mut out = Items {
        potions: facts::potion_colors(v),
        effects: facts::effect_colors(v),
        eggs: facts::eggs(v),
        foil: facts::foil(v),
        potion_foil: v.family != Family::Modern,
        ..Items::default()
    };
    let mut names: Vec<String> = match v.family {
        Family::Modern => {
            let name = |n: &str| {
                let name = n.strip_prefix("assets/minecraft/items/")?;
                Some(name.strip_suffix(".json")?.to_string())
            };
            zip.names().filter_map(name).collect()
        }
        _ => {
            if v.family == Family::Legacy {
                (out.ids, out.names) = old::ids(v);
            }
            old::names(v, &out.ids)
        }
    };
    names.sort_unstable();

    let mut models = Models::new(zip, v, blocks, block_textures)?;
    if v.family == Family::Modern {
        repainted(&mut models)?;
        for name in &names {
            let Some(file) = models.read(&format!("items/{name}"))? else {
                models.problems.push(format!("{name}: not an item file"));
                continue;
            };
            settings(&mut out, name, &file);
            let mut trees = Trees {
                models: &mut models,
                grass: &grass,
            };
            let node = trees.modern(name, &file["model"], Mat::ONE)?;
            out.items.insert(name.clone(), node);
        }
    } else {
        let mut old = Old {
            v,
            models: &mut models,
            grass: grass(0.5, 1.0),
        };
        for name in &names {
            let node = old.item(name)?;
            out.items.insert(name.clone(), node);
        }
    }
    for name in &names {
        if let Some((slot, equipment)) = facts::wear(v, name) {
            out.wear.insert(name.clone(), (slot, equipment));
        }
    }
    let by_registry_name = names::keys(v, &names);
    let rare = |n: String| Some((names::rarity(v, &n)?, n));
    let rare = by_registry_name.into_iter().filter_map(rare);
    out.rarity = rare.map(|(rarity, name)| (name, rarity)).collect();
    let mut problems = std::mem::take(&mut models.problems);
    problems.extend(models.missing());
    let (textures, pack) = models.textures().pack();
    out.textures = textures;
    out.models = std::mem::take(&mut models.list);
    out.displays = std::mem::take(&mut models.displays);
    Ok(Looks {
        items: out,
        pack,
        problems,
    })
}

/// What an item file says beside its model.
fn settings(out: &mut Items, name: &str, file: &Value) {
    if file["oversized_in_gui"] == true {
        out.oversized.push(name.to_string());
    }
    let scale = file["swap_animation_scale"].as_f64().filter(|s| *s != 1.0);
    let swap = if file["hand_animation_on_swap"] == false {
        Some(Swap::Off(false))
    } else {
        scale.map(|s| Swap::Scale(num(s)))
    };
    if let Some(swap) = swap {
        out.swap.insert(name.to_string(), swap);
    }
}

/// The colour of grass in a climate, from the colour map.
fn grass(map: Option<&Image>, temperature: f64, rainfall: f64) -> u32 {
    let temperature = temperature.clamp(0.0, 1.0);
    let rainfall = rainfall.clamp(0.0, 1.0) * temperature;
    let at = |v: f64| ((1.0 - v) * 255.0) as u32;
    let map = map.filter(|m| m.width == 256 && m.height == 256);
    map.map_or(0x7c_bd6b, |m| {
        let [r, g, b, _] = m.texel(at(temperature), at(rainfall));
        u32::from_be_bytes([0, r, g, b])
    })
}

/// Makes the textures that are others with a different palette (the trims on armour): their names end in the
/// palette's.
fn repainted(models: &mut Models<'_>) -> Result<()> {
    let atlas = models.read("atlases/items")?.unwrap_or_default();
    for source in atlas["sources"].as_array().into_iter().flatten() {
        let name = |v: &Value| v.as_str().map(|n| short(n).to_string());
        let kind = name(&source["type"]).unwrap_or_default();
        let Some(key) = name(&source["palette_key"]).filter(|_| kind == "paletted_permutations")
        else {
            continue;
        };
        let separator = source["separator"].as_str().unwrap_or("_");
        // (from 26.3 on palettes have a folder of their own)
        let mut colors = |name: &str| -> Result<Vec<[u8; 4]>> {
            let image = match picture(models.zip(), &format!("palettes/{name}"))? {
                Some(image) => Some(image),
                None => picture(models.zip(), name)?,
            };
            let texels =
                image.map(|i| i.rgba.chunks(4).map(|t| [t[0], t[1], t[2], t[3]]).collect());
            Ok(texels.unwrap_or_default())
        };
        let key = colors(&key)?;
        let mut palettes: Named<HashMap<[u8; 3], [u8; 4]>> = Named::new();
        for (suffix, palette) in source["permutations"].as_object().into_iter().flatten() {
            let to = colors(&name(palette).unwrap_or_default())?;
            let visible = key.iter().zip(to).filter(|(k, _)| k[3] != 0);
            let pairs = visible.map(|(k, to)| ([k[0], k[1], k[2]], to));
            palettes.insert(suffix.clone(), pairs.collect());
        }
        for texture in source["textures"].as_array().into_iter().flatten() {
            let texture = name(texture).unwrap_or_default();
            let Some(grey) = picture(models.zip(), &texture)? else {
                models.problems.push(format!("{texture}: not in the jar"));
                continue;
            };
            for (suffix, palette) in &palettes {
                let mut image = grey.clone();
                for t in image.rgba.chunks_mut(4).filter(|t| t[3] != 0) {
                    if let Some(to) = palette.get(&[t[0], t[1], t[2]]) {
                        t[..3].copy_from_slice(&to[..3]);
                        t[3] = (u32::from(t[3]) * u32::from(to[3]) / 255) as u8;
                    }
                }
                let made = format!("{texture}{separator}{suffix}");
                if let Err(e) = models.textures().add(&made, image) {
                    models.problems.push(format!("{made}: {e}"));
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::blocks::Resolver;
    use super::super::jar::tests::{scratch, zip};
    use super::super::png::tests::encode;
    use super::*;

    const CUBE: &str = r##"{"textures": {"all": "block/stone"}, "elements": [{"from": [0, 0, 0],
        "to": [16, 16, 16], "faces": {"up": {"texture": "#all", "tintindex": 0}}}],
        "display": {"gui": {"rotation": [30, 225, 0], "scale": [0.625, 0.625, 0.625]}}}"##;
    const GENERATED: &str = r#"{"parent": "builtin/generated", "gui_light": "front", "display": {
        "thirdperson_righthand": {"translation": [0, 3, 1], "scale": [0.55, 0.55, 0.55]},
        "firstperson_righthand": {"translation": [16, 0, 0]},
        "firstperson_lefthand": {"translation": [32, 0, 0]}}}"#;

    /// The items of a jar with these files and pictures of one colour; `block/stone` is a block.
    fn made(v: &'static AssetVersion, json: &[(&str, &str)], png: &[(&str, [u8; 4])]) -> Looks {
        let mut files: Vec<(String, Vec<u8>)> = json
            .iter()
            .map(|(n, b)| (format!("assets/minecraft/{n}.json"), b.as_bytes().to_vec()))
            .collect();
        for (name, color) in png {
            let file = format!("assets/minecraft/textures/{name}.png");
            files.push((file, encode(16, 16, &color.repeat(256))));
        }
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        let dir = scratch(&format!("items-{}-{}", v.id, json[0].0.replace('/', "-")));
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let mut r = Resolver::new(&mut jar, v);
        let chain = r.chain("block/stone").unwrap();
        let stone = r.flatten("block/stone", &chain).unwrap();
        let mut textures = std::mem::replace(&mut r.textures, Textures::new(v));
        drop(r);
        let mut missing = stone.clone();
        missing.elements.clear();
        let blocks = Blocks {
            models: vec![missing, stone],
            ..Blocks::default()
        };
        let looks = items(&mut jar, v, &blocks, &mut textures).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        looks
    }

    #[test]
    fn items_of_a_jar() {
        let looks = made(
            AssetVersion::ALL[6],
            &[
                (
                    "items/stone",
                    r#"{"model": {"type": "minecraft:model", "model": "minecraft:item/stone"}}"#,
                ),
                (
                    "items/helmet",
                    r#"{"model": {"type": "model", "model": "item/helmet", "tints":
                        [{"type": "minecraft:dye", "default": -6265536}, {"type": "constant", "value": -1}]},
                        "swap_animation_scale": 1.95, "oversized_in_gui": true}"#,
                ),
                (
                    "items/pile",
                    r#"{"model": {"type": "composite", "transformation": {"translation": [1, 0, 0]},
                        "models": [{"type": "model", "model": "block/stone",
                            "transformation": {"scale": [2, 2, 2], "translation": [0, 3, 0]}},
                            {"type": "bundle/selected_item"}, {"type": "minecraft:model", "model": "item/none"}]}}"#,
                ),
                ("models/block/stone", CUBE),
                (
                    "models/item/stone",
                    r#"{"parent": "minecraft:block/stone"}"#,
                ),
                ("models/item/generated", GENERATED),
                (
                    "models/item/helmet",
                    r#"{"parent": "item/generated", "textures": {"layer0": "minecraft:item/helmet",
                        "layer1": "minecraft:trims/items/helmet_trim_gold", "layer3": "item/never"}}"#,
                ),
                (
                    "atlases/items",
                    r#"{"sources": [{"type": "directory", "source": "item", "prefix": "item/"},
                        {"type": "minecraft:paletted_permutations", "palette_key": "minecraft:trim_base",
                        "permutations": {"gold": "minecraft:trim/gold"},
                        "textures": ["minecraft:trims/items/helmet_trim"]}]}"#,
                ),
            ],
            &[
                ("block/stone", [90, 90, 90, 255]),
                ("item/helmet", [200, 200, 200, 255]),
                ("trims/items/helmet_trim", [224, 224, 224, 128]),
                ("palettes/trim_base", [224, 224, 224, 255]),
                ("palettes/trim/gold", [250, 214, 74, 255]),
            ],
        );
        assert_eq!(
            looks.problems,
            ["item/none: no model item/none"],
            "nothing else"
        );
        let out = serde_json::to_value(&looks.items).unwrap();
        let model = |i: &Value| &out["models"][i.as_u64().unwrap() as usize];

        // the same boxes as the block's: a reference, with the transforms the item adds nothing to
        let stone = model(&out["items"]["stone"]);
        assert_eq!(stone["block"], 1);
        assert_eq!((stone.get("boxes"), stone.get("front")), (None, None));
        let display = &out["displays"][stone["display"].as_u64().unwrap() as usize];
        let gui = json!([30, 225, 0, 0, 0, 0, 0.625, 0.625, 0.625]);
        assert_eq!(*display, json!({ "gui": gui }));

        let helmet = &out["items"]["helmet"];
        assert_eq!(
            helmet["tints"],
            json!([{"type": "dye", "default": 0xa0_6540}, 0xff_ffff])
        );
        let flat = model(&helmet["model"]);
        assert_eq!(
            (flat["front"].clone(), flat.get("particle")),
            (json!(true), None)
        );
        let textures: Vec<&str> = flat["flat"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| out["textures"][t.as_u64().unwrap() as usize]["name"].as_str())
            .map(Option::unwrap)
            .collect();
        assert_eq!(
            textures,
            ["item/helmet", "trims/items/helmet_trim_gold"],
            "up to the first gap"
        );
        let trim = looks.items.textures.iter().find(|t| t.name == textures[1]);
        let at = trim.unwrap().at;
        assert_eq!(looks.pack[at..at + 4], [250, 214, 74, 128], "repainted");
        let hands = &out["displays"][flat["display"].as_u64().unwrap() as usize];
        assert_eq!(hands["firstperson_righthand"][3], 1);
        assert_eq!(hands["firstperson_lefthand"][3], 2);
        assert_eq!(hands.get("thirdperson_lefthand"), None, "as the right one");
        assert_eq!(out["swap"], json!({"helmet": 1.95}));
        assert_eq!(out["oversized"], json!(["helmet"]));

        let pile = &out["items"]["pile"]["models"];
        assert_eq!(
            pile[0]["at"],
            json!([2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0, 1, 3, 0, 1])
        );
        assert_eq!(pile[1], json!({"type": "bundle/selected_item"}));
        assert_eq!(pile[2]["model"], 0, "the missing model");
        assert_eq!(out["models"][0], json!({"block": 0}));
    }

    /// A jar may hold anything: it is reported, and nothing breaks.
    #[test]
    fn nonsense_is_survived() {
        let looks = made(
            AssetVersion::ALL[6],
            &[
                ("items/a", r#"{"model": 7}"#),
                ("items/b", r#"[1, 2]"#),
                ("items/c", "{"),
                (
                    "items/d",
                    r#"{"model": {"type": "range_dispatch", "entries": [{"threshold": "x"}, 3],
                        "scale": {}, "fallback": {"type": "model", "model": "item/loop"}}}"#,
                ),
                (
                    "items/e",
                    r#"{"model": {"type": "select", "cases": [{"when": [3, "minecraft:x"], "model": {"type": "empty"}}]}}"#,
                ),
                (
                    "models/item/loop",
                    r##"{"parent": "item/loop", "textures": {"layer0": "#layer1", "layer1": "#layer0"},
                        "display": {"gui": {"rotation": ["x", 1], "scale": [99, -99, 0]}}}"##,
                ),
                ("models/block/stone", CUBE),
                (
                    "atlases/items",
                    r#"{"sources": [{"type": "paletted_permutations"}, 5]}"#,
                ),
            ],
            &[("block/stone", [0; 4])],
        );
        let names: Vec<&str> = looks.items.items.keys().map(String::as_str).collect();
        assert_eq!(names, ["a", "b", "d", "e"]);
        assert!(looks.problems.contains(&"c: not an item file".to_string()));
        let select = serde_json::to_value(&looks.items.items["e"]).unwrap();
        assert_eq!(select["cases"][0]["when"], json!(["3", "x"]));
    }
}
