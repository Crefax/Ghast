//! Looks that are data: variants, equipment, trims and paintings of the newer versions are JSON in the
//! jar. What the older versions have in code instead is a small list here, checked against the files.

use std::io::Result;

use serde_json::Value;

use super::super::jar::Zip;
use super::super::png;
use super::data::*;
use super::stock::{Stock, TEXTURES};

/// `minecraft:entity/cow/cow_cold` → `entity/cow/cow_cold`.
fn path(v: &Value) -> Option<&str> {
    let name = v.as_str()?;
    Some(name.strip_prefix("minecraft:").unwrap_or(name))
}

fn json(zip: &mut Zip, name: &str) -> Result<Value> {
    let file = zip.read(name)?;
    Ok(file.map_or(Value::Null, |f| {
        serde_json::from_slice(&f).unwrap_or_default()
    }))
}

/// The JSON files of a folder by name, without the ending.
fn folder(zip: &mut Zip, prefix: &str) -> Result<Vec<(String, Value)>> {
    let names = zip.names().filter_map(|n| {
        let name = n.strip_prefix(prefix)?.strip_suffix(".json")?;
        Some(name.to_string())
    });
    let mut names: Vec<String> = names.collect();
    names.sort_unstable();
    names
        .into_iter()
        .map(|n| Ok((n.clone(), json(zip, &format!("{prefix}{n}.json"))?)))
        .collect()
}

pub fn when<const N: usize>(conditions: [(&str, Is); N]) -> When {
    let conditions = conditions.into_iter();
    conditions.map(|(k, v)| (k.to_string(), v)).collect()
}

fn is(name: &str) -> Is {
    Is::Named(name.to_string())
}

// ---- variants of mobs that the registries of 26.x name

/// The entity types whose variants are files, and the variant a mob has that says none.
const VARIANTS: [(&str, &str); 7] = [
    ("cat", "black"),
    ("chicken", "temperate"),
    ("cow", "temperate"),
    ("frog", "temperate"),
    ("pig", "temperate"),
    ("wolf", "pale"),
    ("zombie_nautilus", "temperate"),
];

pub fn variants(zip: &mut Zip, stock: &mut Stock) -> Result<()> {
    for (kind, usual) in VARIANTS {
        let files = folder(zip, &format!("data/minecraft/{kind}_variant/"))?;
        let Some(models) = stock.out.entities.get(kind).map(|e| e.models.clone()) else {
            continue;
        };
        let mut rules: Vec<(usize, Rule)> = Vec::new();
        for (name, v) in &files {
            let mut assets: Vec<(When, Option<&str>)> = Vec::new();
            let sets = [
                ("assets", "asset_id", false),
                ("baby_assets", "baby_asset_id", true),
            ];
            for (set, one, baby) in sets {
                for key in ["tame", "angry", "wild"] {
                    let mut conditions = when([]);
                    if key != "wild" {
                        conditions.insert(key.to_string(), Is::True);
                    }
                    if baby {
                        conditions.insert("baby".to_string(), Is::True);
                    }
                    let of = if key == "wild" && v[set].is_null() {
                        &v[one]
                    } else {
                        &v[set][key]
                    };
                    assets.push((conditions, path(of)));
                }
            }
            for (conditions, asset) in assets {
                let Some(tex) = asset.and_then(|a| stock.texture_of(kind, a)) else {
                    continue;
                };
                let baby = conditions.contains_key("baby");
                let model = path(&v["model"]).map(|m| match baby {
                    true => format!("{m}_baby"),
                    false => m.to_string(),
                });
                let model = model.filter(|m| models.contains_key(m));
                let rule = |when| Rule {
                    when,
                    tex: Some(tex),
                    model: model.clone(),
                };
                let count = conditions.len();
                if name == usual {
                    rules.push((count, rule(conditions)));
                } else {
                    let mut all = conditions;
                    all.insert("variant".to_string(), is(name));
                    // (before every rule that does not ask for the variant)
                    rules.push((count + 10, rule(all)));
                }
            }
        }
        rules.sort_by_key(|r| std::cmp::Reverse(r.0));
        if let Some(look) = stock
            .out
            .entities
            .get_mut(kind)
            .filter(|_| !rules.is_empty())
        {
            look.rules = rules.into_iter().map(|r| r.1).collect();
        }
    }
    Ok(())
}

/// Clothes of villagers: files by type, profession and level.
pub fn professions(stock: &mut Stock) {
    for kind in ["villager", "zombie_villager"] {
        let mut rules = Vec::new();
        for (key, of) in [
            ("baby", "type"),
            ("type", "type"),
            ("profession", "profession"),
        ] {
            for (name, tex) in stock.textures_below(&format!("entity/{kind}/{key}/")) {
                let mut conditions = when([(of, is(name))]);
                if key == "baby" {
                    conditions.insert("baby".to_string(), Is::True);
                }
                rules.push(Rule {
                    when: conditions,
                    tex: Some(tex),
                    model: None,
                });
            }
        }
        for (i, name) in ["stone", "iron", "gold", "emerald", "diamond"]
            .iter()
            .enumerate()
        {
            let name = format!("entity/{kind}/profession_level/{name}");
            if let Some(tex) = stock.texture(&name) {
                rules.push(Rule {
                    when: when([("level", is(&(i + 1).to_string()))]),
                    tex: Some(tex),
                    model: None,
                });
            }
        }
        if let Some(look) = stock.out.entities.get_mut(kind) {
            for extra in look.extras.iter_mut().filter(|e| e.kind == "profession") {
                extra.rules.clone_from(&rules);
            }
        }
    }
}

// ---- equipment

/// Leather without a dye.
const LEATHER: u32 = 0xA0_6540;

pub fn equipment(zip: &mut Zip, stock: &mut Stock) -> Result<()> {
    let files = folder(zip, "assets/minecraft/equipment/")?;
    if files.is_empty() {
        old_equipment(stock);
    }
    for (asset, v) in files {
        let mut out = Equipment::new();
        for (place, layers) in v["layers"].as_object().into_iter().flatten() {
            let mut list = Vec::new();
            for layer in layers.as_array().into_iter().flatten() {
                let name = path(&layer["texture"]).unwrap_or_default();
                let name = format!("entity/equipment/{place}/{name}");
                let Some(tex) = stock.texture_of(&asset, &name) else {
                    continue;
                };
                let dye = layer.get("dyeable").map(|d| {
                    let color = d["color_when_undyed"].as_i64();
                    color.map(|c| c as u32 & 0xFF_FFFF)
                });
                list.push(EquipmentLayer {
                    tex,
                    dye,
                    player: layer["use_player_texture"] == true,
                });
            }
            out.insert(place.clone(), list);
        }
        stock.out.equipment.insert(asset, out);
    }
    Ok(())
}

/// Before 1.21.2 the code puts the names of the textures together.
fn old_equipment(stock: &mut Stock) {
    let mut add = |asset: &str, place: &str, name: &str, dye: Option<Option<u32>>| {
        if let Some(tex) = stock.texture(name) {
            let of = stock.out.equipment.entry(asset.to_string()).or_default();
            let player = place == "wings";
            let layer = EquipmentLayer { tex, dye, player };
            of.entry(place.to_string()).or_default().push(layer);
        }
    };
    let dyed = |leather: bool| leather.then_some(Some(LEATHER));
    for asset in [
        "leather",
        "chainmail",
        "iron",
        "gold",
        "diamond",
        "turtle",
        "netherite",
    ] {
        let leather = asset == "leather";
        for (place, layer) in [("humanoid", 1), ("humanoid_leggings", 2)] {
            let name = format!("models/armor/{asset}_layer_{layer}");
            add(asset, place, &name, dyed(leather));
            add(asset, place, &format!("{name}_overlay"), None);
        }
        let name = format!("entity/horse/armor/horse_armor_{asset}");
        add(asset, "horse_body", &name, dyed(leather));
    }
    add("elytra", "wings", "entity/elytra", None);
    add("saddle", "pig_saddle", "entity/pig/pig_saddle", None);
    let strider = "entity/strider/strider_saddle";
    add("saddle", "strider_saddle", strider, None);
    let trader = "entity/llama/decor/trader_llama";
    add("trader_llama", "llama_body", trader, None);
    for color in COLORS {
        let carpet = format!("{color}_carpet");
        let old = if color == "light_gray" {
            "silver"
        } else {
            color
        };
        for name in [color.to_string(), format!("decor_{old}")] {
            let name = format!("entity/llama/decor/{name}");
            add(&carpet, "llama_body", &name, None);
        }
    }
}

pub const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// The colours of a palette, one per column.
fn palette(zip: &mut Zip, name: &str) -> Result<Vec<u32>> {
    let file = zip.read(&format!("{TEXTURES}{name}.png"))?;
    let image = file.and_then(|f| png::decode(&f).ok());
    Ok(image.map_or_else(Vec::new, |i| {
        let texel = |x| {
            let [r, g, b, _] = i.texel(x, 0);
            u32::from_be_bytes([0, r, g, b])
        };
        (0..i.width.min(256)).map(texel).collect()
    }))
}

pub fn trims(zip: &mut Zip, stock: &mut Stock) -> Result<()> {
    let patterns = folder(zip, "data/minecraft/trim_pattern/")?;
    if patterns.is_empty() {
        return Ok(());
    }
    let mut trims = Trims::default();
    for (name, v) in patterns {
        let asset = path(&v["asset_id"]).unwrap_or(&name).to_string();
        let mut tex = Named::new();
        for place in ["humanoid", "humanoid_leggings"] {
            let texture = format!("trims/entity/{place}/{asset}");
            if let Some(t) = stock.texture_of("trims", &texture) {
                tex.insert(place.to_string(), t);
            }
        }
        let decal = v["decal"] == true;
        trims.patterns.insert(name, TrimPattern { tex, decal });
    }
    // up to 26.2 in a folder of the trims, then in one of their own
    let old = "trims/color_palettes/";
    let new = "palettes/trim/";
    let mut names: Vec<String> = Vec::new();
    for prefix in [old, new] {
        let prefix = format!("{TEXTURES}{prefix}");
        let in_folder = zip.names().filter_map(|n| n.strip_prefix(&prefix));
        let named = in_folder.filter_map(|n| n.strip_suffix(".png"));
        names.extend(named.map(str::to_string));
    }
    names.sort_unstable();
    for name in names {
        let mut colors = palette(zip, &format!("{new}{name}"))?;
        if colors.is_empty() {
            colors = palette(zip, &format!("{old}{name}"))?;
        }
        if name == "trim_palette" {
            trims.key = colors;
        } else {
            trims.palettes.insert(name, colors);
        }
    }
    if trims.key.is_empty() {
        trims.key = palette(zip, "palettes/trim_base")?;
    }
    // which palette armour of the same material takes: with the material, then with the armour
    let mut darker = |asset: &str, material: &str, palette: &str| {
        let of = trims.darker.entry(asset.to_string()).or_default();
        of.insert(material.to_string(), palette.to_string());
    };
    let last = |v: &Value| Some(path(v)?.rsplit('/').next()?.to_string());
    for (material, v) in folder(zip, "data/minecraft/trim_material/")? {
        for (asset, palette) in v["override_armor_assets"].as_object().into_iter().flatten() {
            let asset = asset.strip_prefix("minecraft:").unwrap_or(asset);
            if let Some(palette) = last(palette) {
                darker(asset, &material, &palette);
            }
        }
    }
    for (asset, v) in folder(zip, "assets/minecraft/equipment/")? {
        for o in v["trim_overrides"].as_array().into_iter().flatten() {
            let both = last(&o["when"]["material"]).zip(last(&o["palette"]));
            if let Some((material, palette)) = both {
                darker(&asset, &material, &palette);
            }
        }
    }
    stock.out.trims = Some(trims);
    Ok(())
}

// ---- paintings

/// Up to 1.13 all paintings are in one picture: name, size and place in it.
const OLD_PAINTINGS: [(&str, [u32; 4]); 26] = [
    ("Kebab", [16, 16, 0, 0]),
    ("Aztec", [16, 16, 16, 0]),
    ("Alban", [16, 16, 32, 0]),
    ("Aztec2", [16, 16, 48, 0]),
    ("Bomb", [16, 16, 64, 0]),
    ("Plant", [16, 16, 80, 0]),
    ("Wasteland", [16, 16, 96, 0]),
    ("Pool", [32, 16, 0, 32]),
    ("Courbet", [32, 16, 32, 32]),
    ("Sea", [32, 16, 64, 32]),
    ("Sunset", [32, 16, 96, 32]),
    ("Creebet", [32, 16, 128, 32]),
    ("Wanderer", [16, 32, 0, 64]),
    ("Graham", [16, 32, 16, 64]),
    ("Match", [32, 32, 0, 128]),
    ("Bust", [32, 32, 32, 128]),
    ("Stage", [32, 32, 64, 128]),
    ("Void", [32, 32, 96, 128]),
    ("SkullAndRoses", [32, 32, 128, 128]),
    ("Wither", [32, 32, 160, 128]),
    ("Fighters", [64, 32, 0, 96]),
    ("Pointer", [64, 64, 0, 192]),
    ("Pigscene", [64, 64, 64, 192]),
    ("BurningSkull", [64, 64, 128, 192]),
    ("Skeleton", [64, 48, 192, 64]),
    ("DonkeyKong", [64, 48, 192, 112]),
];

pub fn paintings(zip: &mut Zip, stock: &mut Stock) -> Result<()> {
    let sheet = "painting/paintings_kristoffer_zetterstrand";
    if let Some(tex) = stock.texture(sheet) {
        for (name, [w, h, x, y]) in OLD_PAINTINGS {
            let part = TexturePart { tex, x, y, w, h };
            let size = [w / 16, h / 16];
            let painting = Painting { part, size };
            stock.out.paintings.insert(name.to_string(), painting);
        }
        stock.out.painting_back = TexturePart {
            tex,
            x: 192,
            y: 0,
            w: 16,
            h: 16,
        };
        return Ok(());
    }
    let whole = |stock: &Stock, tex: usize| {
        let t = &stock.out.textures[tex];
        TexturePart {
            tex,
            x: 0,
            y: 0,
            w: t.w,
            h: t.h,
        }
    };
    let mut found: Vec<(String, usize, [u32; 2])> = Vec::new();
    let files = folder(zip, "data/minecraft/painting_variant/")?;
    if files.is_empty() {
        for (name, tex) in stock.textures_below("painting/") {
            let t = &stock.out.textures[tex];
            found.push((name.to_string(), tex, [t.w / 16, t.h / 16]));
        }
        found.retain(|p| p.0 != "back");
    }
    for (name, v) in files {
        let side = |key: &str| v[key].as_u64().map_or(1, |v| v.clamp(1, 16) as u32);
        let asset = format!("painting/{}", path(&v["asset_id"]).unwrap_or(&name));
        if let Some(tex) = stock.texture_of("paintings", &asset) {
            found.push((name, tex, [side("width"), side("height")]));
        }
    }
    for (name, tex, size) in found {
        let part = whole(stock, tex);
        stock.out.paintings.insert(name, Painting { part, size });
    }
    if let Some(tex) = stock.texture_of("paintings", "painting/back") {
        stock.out.painting_back = whole(stock, tex);
    }
    Ok(())
}
