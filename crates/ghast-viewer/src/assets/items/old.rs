//! Items before 26.x: which model a numeric id and its metadata have (1.8.9, 1.12.2), what 1.8.9 decides
//! in code, and which items the renderer of block entities draws, and where it puts them.

use std::io::Result;

use serde_json::{Map, Value};

use super::super::data::Num;
use super::super::jar::Zip;
use super::super::png::{self, Image};
use super::super::versions::{AssetVersion, Family};
use super::data::{Entry, Model, Named, Node, Special, Tint, Tree, num};
use super::facts::{self, COLORS};
use super::models::{Models, short};
use super::names;
use super::space::Mat;
use super::trees::{self, Override};

/// The names of the models by metadata.
#[derive(Debug, Clone, Copy)]
enum Names {
    /// Whatever the metadata.
    Is(&'static str),
    By(&'static [&'static str]),
    /// `<colour>_<this>`, in the order of wool.
    Dyed(&'static str),
}

/// The items whose models are not named like the item.
const NAMES: &[(u16, Names)] = {
    use Names::{By, Dyed, Is};
    const WOODS: &[&str] = &[
        "oak_planks",
        "spruce_planks",
        "birch_planks",
        "jungle_planks",
        "acacia_planks",
        "dark_oak_planks",
    ];
    &[
        (
            1,
            By(&[
                "stone",
                "granite",
                "granite_smooth",
                "diorite",
                "diorite_smooth",
                "andesite",
                "andesite_smooth",
            ]),
        ),
        (3, By(&["dirt", "coarse_dirt", "podzol"])),
        (5, By(WOODS)),
        (
            6,
            By(&[
                "oak_sapling",
                "spruce_sapling",
                "birch_sapling",
                "jungle_sapling",
                "acacia_sapling",
                "dark_oak_sapling",
            ]),
        ),
        (12, By(&["sand", "red_sand"])),
        (
            17,
            By(&["oak_log", "spruce_log", "birch_log", "jungle_log"]),
        ),
        (
            18,
            By(&[
                "oak_leaves",
                "spruce_leaves",
                "birch_leaves",
                "jungle_leaves",
            ]),
        ),
        (19, By(&["sponge", "sponge_wet"])),
        (
            24,
            By(&["sandstone", "chiseled_sandstone", "smooth_sandstone"]),
        ),
        (31, By(&["dead_bush", "tall_grass", "fern"])),
        (32, Is("dead_bush")),
        (35, Dyed("wool")),
        (37, Is("dandelion")),
        (
            38,
            By(&[
                "poppy",
                "blue_orchid",
                "allium",
                "houstonia",
                "red_tulip",
                "orange_tulip",
                "white_tulip",
                "pink_tulip",
                "oxeye_daisy",
            ]),
        ),
        (
            44,
            By(&[
                "stone_slab",
                "sandstone_slab",
                "old_wood_slab",
                "cobblestone_slab",
                "brick_slab",
                "stone_brick_slab",
                "nether_brick_slab",
                "quartz_slab",
            ]),
        ),
        (85, Is("oak_fence")),
        (95, Dyed("stained_glass")),
        (
            97,
            By(&[
                "stone_monster_egg",
                "cobblestone_monster_egg",
                "stone_brick_monster_egg",
                "mossy_brick_monster_egg",
                "cracked_brick_monster_egg",
                "chiseled_brick_monster_egg",
            ]),
        ),
        (
            98,
            By(&[
                "stonebrick",
                "mossy_stonebrick",
                "cracked_stonebrick",
                "chiseled_stonebrick",
            ]),
        ),
        (107, Is("oak_fence_gate")),
        (
            126,
            By(&[
                "oak_slab",
                "spruce_slab",
                "birch_slab",
                "jungle_slab",
                "acacia_slab",
                "dark_oak_slab",
            ]),
        ),
        (139, By(&["cobblestone_wall", "mossy_cobblestone_wall"])),
        (
            145,
            By(&[
                "anvil_intact",
                "anvil_slightly_damaged",
                "anvil_very_damaged",
            ]),
        ),
        (
            155,
            By(&["quartz_block", "chiseled_quartz_block", "quartz_column"]),
        ),
        (159, Dyed("stained_hardened_clay")),
        (160, Dyed("stained_glass_pane")),
        (161, By(&["acacia_leaves", "dark_oak_leaves"])),
        (162, By(&["acacia_log", "dark_oak_log"])),
        (
            168,
            By(&["prismarine", "prismarine_bricks", "dark_prismarine"]),
        ),
        (171, Dyed("carpet")),
        (
            175,
            By(&[
                "sunflower",
                "syringa",
                "double_grass",
                "double_fern",
                "double_rose",
                "paeonia",
            ]),
        ),
        (
            179,
            By(&[
                "red_sandstone",
                "chiseled_red_sandstone",
                "smooth_red_sandstone",
            ]),
        ),
        (182, Is("red_sandstone_slab")),
        (251, Dyed("concrete")),
        (252, Dyed("concrete_powder")),
        (263, By(&["coal", "charcoal"])),
        (324, Is("oak_door")),
        (349, By(&["cod", "salmon", "clownfish", "pufferfish"])),
        (350, By(&["cooked_cod", "cooked_salmon"])),
        (
            351,
            By(&[
                "dye_black",
                "dye_red",
                "dye_green",
                "dye_brown",
                "dye_blue",
                "dye_purple",
                "dye_cyan",
                "dye_silver",
                "dye_gray",
                "dye_pink",
                "dye_lime",
                "dye_yellow",
                "dye_light_blue",
                "dye_magenta",
                "dye_orange",
                "dye_white",
            ]),
        ),
        (438, Is("bottle_splash")),
        (441, Is("bottle_lingering")),
        (449, Is("totem")),
    ]
};

const SKULLS: [&str; 6] = [
    "skull_skeleton",
    "skull_wither",
    "skull_zombie",
    "skull_char",
    "skull_creeper",
    "skull_dragon",
];

/// Blocks 1.8.9 has as items, but no model for.
const WITHOUT_MODEL: [&str; 2] = ["farmland", "lit_furnace"];

/// The models of a legacy version's items and their English names, each by the registry name and, for old
/// recordings, by the number: `dye:4` and `351:4`, or `bow` and `261` where the metadata is wear.
#[must_use]
pub fn ids(v: &AssetVersion) -> (Named<String>, Named<String>) {
    let items = names::items(v);
    let first = names::items(AssetVersion::ALL[0]);
    let (mut ids, mut texts) = (Named::new(), Named::new());
    for item in &items {
        let old = first.iter().find(|r| r.0 == item.0);
        for (meta, model) in models_of(v, item.0, item.1) {
            let text = names::name(v, item, old, meta.unwrap_or(0));
            for key in [item.1.to_string(), item.0.to_string()] {
                let key = meta.map_or(key.clone(), |m| format!("{key}:{m}"));
                ids.insert(key.clone(), model.clone());
                texts.insert(key, text.clone());
            }
        }
    }
    (ids, texts)
}

/// The names of an item's models by metadata; no metadata: whatever it is.
fn models_of(v: &AssetVersion, id: u16, name: &str) -> Vec<(Option<u8>, String)> {
    let first = v.id == "1.8.9";
    let mut out = Vec::new();
    {
        let mut by = |names: &mut dyn Iterator<Item = String>| {
            out.extend((0u8..).zip(names).map(|(meta, n)| (Some(meta), n)));
        };
        let owned = |n: &&str| (*n).to_string();
        // (the models say silver)
        let wool = |c: &str| if c == "light_gray" { "silver" } else { c }.to_string();
        let own = NAMES.iter().find(|n| n.0 == id).map(|n| n.1);
        match (name, own) {
            _ if first && WITHOUT_MODEL.contains(&name) => return Vec::new(),
            // the colour is in the metadata: an item for each here
            ("bed", _) if !first => by(&mut COLORS.iter().map(|c| format!("{c}_bed"))),
            ("banner", _) => by(&mut COLORS.iter().rev().map(|c| format!("{c}_banner"))),
            ("skull", _) => by(&mut SKULLS[..if first { 5 } else { 6 }].iter().map(owned)),
            (_, Some(Names::By(names))) => by(&mut names.iter().map(owned)),
            (_, Some(Names::Dyed(what))) => {
                by(&mut COLORS.iter().map(|c| format!("{}_{what}", wool(c))));
            }
            (_, Some(Names::Is(model))) => out.push((None, model.to_string())),
            ("potion", _) if !first => out.push((None, "bottle_drinkable".to_string())),
            ("boat", _) if !first => out.push((None, "oak_boat".to_string())),
            _ => out.push((None, name.to_string())),
        }
    }
    out
}

/// The items of a version, by the names the page asks for.
#[must_use]
pub fn names(v: &AssetVersion, ids: &Named<String>) -> Vec<String> {
    if v.family == Family::Legacy {
        let mut names: Vec<String> = ids.values().cloned().collect();
        names.sort_unstable();
        names.dedup();
        return names;
    }
    let all = ghast_data::v1_16_5::Item::all();
    let name = |i: ghast_data::v1_16_5::Item| i.info().name.to_string();
    all.map(name).filter(|n| n != "air").collect()
}

// ---- drawn by the renderer of block entities ---------------------------------------------------

/// The base model of an item that has none of its own name.
fn base_model(v: &AssetVersion, name: &str) -> String {
    let kind = ["bed", "banner"].into_iter().find(|k| {
        v.family == Family::Legacy && name.strip_suffix(k).is_some_and(|n| n.ends_with('_'))
    });
    format!("item/{}", kind.unwrap_or(name))
}

/// The models of an item and where their trees go.
fn special(v: &AssetVersion, name: &str) -> Vec<(Special, Mat)> {
    let one = |kind: &str, arguments: &[(&str, &str)], at: Mat| {
        let field = |(k, v): &(&str, &str)| ((*k).to_string(), Value::from(*v));
        let special = Special {
            kind: kind.to_string(),
            arguments: arguments.iter().map(field).collect::<Map<_, _>>(),
        };
        (special, at)
    };
    let color = |kind: &str| {
        let c = name.strip_suffix(kind)?.strip_suffix('_')?;
        Some(if c == "silver" { "light_gray" } else { c })
    };
    let upright = Mat::scale(1.0, -1.0, -1.0);
    let old = v.id == "1.8.9";
    let list = if let "chest" | "trapped_chest" | "ender_chest" = name {
        let material = match name {
            "chest" => "normal",
            "trapped_chest" => "trapped",
            _ => "ender",
        };
        // (upside down until 1.14)
        let at = match v.family {
            Family::Legacy => Mat::at(0.0, 1.0, 1.0).then(upright),
            _ => Mat::ONE,
        };
        vec![one("chest", &[("material", material)], at)]
    } else if let Some(color) = color("bed") {
        let half = |part: &str, z: f64| {
            let at = Mat::at(1.0, 0.5625, z)
                .then(Mat::turn(0, 90.0))
                .then(Mat::turn(2, 180.0));
            one("bed", &[("part", part), ("color", color)], at)
        };
        vec![half("head", 1.0), half("foot", 0.0)]
    } else if let Some(color) = color("banner") {
        let size = f64::from(0.666_666_7_f32);
        let at = Mat::at(0.5, 0.5, 0.5).then(Mat::scale(size, -size, -size));
        vec![one("banner", &[("color", color)], at)]
    } else if name == "shulker_box" || color("shulker_box").is_some() {
        let size = f64::from(0.9995_f32);
        let at = Mat::at(0.5, 0.5, 0.5)
            .then(Mat::scale(size, -size, -size))
            .then(Mat::at(0.0, -1.0, 0.0));
        let color = color("shulker_box").map(|c| ("color", c));
        vec![one("shulker_box", color.as_slice(), at)]
    } else if let Some(kind) = skull(name) {
        // in 1.8.9 twice as large (its transforms are half of those later), and looking the other way
        let at = if old {
            Mat::at(-0.5, 0.0, -0.5)
                .then(Mat::scale(2.0, 2.0, 2.0))
                .then(Mat::at(0.5, 0.0, 0.5))
                .then(Mat::scale(-1.0, -1.0, 1.0))
        } else {
            Mat::at(0.5, 0.0, 0.5).then(upright)
        };
        vec![one("head", &[("type", kind)], at)]
    } else if name == "conduit" {
        vec![one("conduit", &[], Mat::at(0.5, 0.5, 0.5))]
    } else if name == "shield" || name == "trident" {
        vec![one(name, &[], upright)]
    } else {
        Vec::new()
    };
    if !old {
        return list;
    }
    // 1.8.9 turns all of them round first
    let round = Mat::at(0.5, 0.5, 0.5)
        .then(Mat::turn(1, 180.0))
        .then(Mat::at(-0.5, -0.5, -0.5));
    list.into_iter()
        .map(|(s, at)| (s, round.then(at)))
        .collect()
}

fn skull(name: &str) -> Option<&'static str> {
    Some(match name {
        "skull_skeleton" | "skeleton_skull" => "skeleton",
        "skull_wither" | "wither_skeleton_skull" => "wither_skeleton",
        "skull_zombie" | "zombie_head" => "zombie",
        "skull_char" | "player_head" => "player",
        "skull_creeper" | "creeper_head" => "creeper",
        "skull_dragon" | "dragon_head" => "dragon",
        _ => return None,
    })
}

// ---- trees -------------------------------------------------------------------------------------

/// Makes the trees of the versions before 26.x.
pub struct Old<'m, 'a> {
    pub v: &'static AssetVersion,
    pub models: &'m mut Models<'a>,
    /// The colour of grass items.
    pub grass: u32,
}

impl Old<'_, '_> {
    /// The node of one model of an item, without its overrides.
    fn leaf(&mut self, item: &str, model: &str, tints: &[Tint]) -> Result<Node> {
        let base = self.models.get(model)?;
        if base == 0 || !self.models.is_special(model)? {
            return Ok(Tree::Model {
                model: base,
                tints: tints.to_vec(),
                at: Mat::ONE.written(),
            }
            .into());
        }
        let part = |(special, at): (Special, Mat)| {
            Node::from(Tree::Special {
                base,
                special,
                at: at.written(),
            })
        };
        let mut parts: Vec<Node> = special(self.v, item).into_iter().map(part).collect();
        if parts.is_empty() {
            let text = format!("{item}: no known model of the entity renderer");
            self.models.problems.push(text);
        }
        Ok(match parts.len() {
            0 => Node::Plain(0),
            1 => parts.remove(0),
            _ => Tree::Composite { models: parts }.into(),
        })
    }

    /// A model with its overrides.
    fn tree(&mut self, item: &str, model: &str, tints: &[Tint]) -> Result<Node> {
        let base = self.leaf(item, model, tints)?;
        let mut lines = Vec::new();
        for o in self.models.overrides(model)? {
            let Some(name) = o["model"].as_str() else {
                continue;
            };
            let when = o["predicate"].as_object().into_iter().flatten();
            let number = |(k, v): (&String, &Value)| Some((short(k).to_string(), v.as_f64()?));
            lines.push(Override {
                when: when.filter_map(number).collect(),
                model: self.leaf(item, short(name), tints)?,
            });
        }
        let lodestones = self.v.family == Family::Classic;
        Ok(trees::overridden(item, lines, base, lodestones))
    }

    /// What the item of this name draws.
    pub fn item(&mut self, name: &str) -> Result<Node> {
        let tints = facts::tints(self.v, name, self.grass);
        let model = base_model(self.v, name);
        match (self.v.id, name) {
            ("1.8.9", "bow") => {
                let mut pulled = |ticks: f64, i: usize| -> Result<Entry> {
                    let model = format!("item/bow_pulling_{i}");
                    Ok(Entry {
                        threshold: num(ticks),
                        model: self.leaf(name, &model, &tints)?,
                    })
                };
                let entries = vec![pulled(1.0, 0)?, pulled(14.0, 1)?, pulled(18.0, 2)?];
                let bow = self.leaf(name, &model, &tints)?;
                // (0 while the bow is not in use)
                Ok(trees::range("use_duration", &[], 1.0, entries, bow))
            }
            ("1.8.9", "fishing_rod") => {
                let cast = self.leaf(name, "item/fishing_rod_cast", &tints)?;
                let rod = self.leaf(name, &model, &tints)?;
                Ok(Tree::Condition {
                    property: "fishing_rod/cast".to_string(),
                    arguments: Map::new(),
                    on_true: cast,
                    on_false: rod,
                }
                .into())
            }
            ("1.8.9", "potion") => {
                let tints = facts::tints(self.v, "bottle_drinkable", self.grass);
                Ok(Tree::Condition {
                    property: "splash".to_string(),
                    arguments: Map::new(),
                    on_true: self.leaf(name, "item/bottle_splash", &tints)?,
                    on_false: self.leaf(name, "item/bottle_drinkable", &tints)?,
                }
                .into())
            }
            ("1.8.9", "compass" | "clock") => self.needle(name, &model),
            // (from 1.13 to 1.21.3: flat where one looks at it, a model in the hand)
            ("1.16.5", "trident") => {
                let flat = self.leaf(name, &model, &tints)?;
                let held = self.tree(name, "item/trident_in_hand", &tints)?;
                let places = ["gui", "ground", "fixed"];
                Ok(trees::select("display_context", &places, flat, held))
            }
            _ => self.tree(name, &model, &tints),
        }
    }

    /// The compass and the clock of 1.8.9 are pictures in a strip, which the client goes through as the
    /// needle turns. They become a model for each here, as in 1.12.2.
    fn needle(&mut self, name: &str, model: &str) -> Result<Node> {
        let like = self.models.get(model)?;
        let still = Node::Plain(like);
        let texture = format!("items/{name}");
        let Some(strip) = picture(self.models.zip(), &texture)? else {
            return Ok(still);
        };
        let side = strip.width as usize;
        let mut frames = Vec::new();
        for (i, rgba) in strip.rgba.chunks_exact(4 * side * side).enumerate() {
            let image = Image {
                width: strip.width,
                height: strip.width,
                rgba: rgba.to_vec(),
            };
            let made = self
                .models
                .textures()
                .add(&format!("{texture}_{i:02}"), image);
            match made {
                Ok(texture) => {
                    let model = Model {
                        flat: vec![texture],
                        ..self.models.list[like].clone()
                    };
                    frames.push(self.models.add(model));
                }
                Err(e) => {
                    self.models.problems.push(format!("{name}: {e}"));
                    return Ok(still);
                }
            }
        }
        let count = frames.len();
        let entry = |i: usize| {
            // the picture of a compass that points up is the 17th of 32: its value counts from there
            let picture = if name == "compass" { i + count / 2 } else { i };
            Entry {
                threshold: Num(i as f64 / count as f64),
                model: Node::Plain(frames[picture % count]),
            }
        };
        let entries: Vec<Entry> = (0..count).map(entry).collect();
        Ok(if name == "clock" {
            trees::clock(&entries, &still)
        } else {
            trees::range("compass", &[("target", "spawn")], 1.0, entries, still)
        })
    }
}

/// A picture of the jar by its path below `textures/`.
pub fn picture(zip: &mut Zip, name: &str) -> Result<Option<Image>> {
    let file = zip.read(&format!("assets/minecraft/textures/{name}.png"))?;
    Ok(file.and_then(|f| png::decode(&f).ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1_8_9: &AssetVersion = AssetVersion::ALL[0];
    const V1_12_2: &AssetVersion = AssetVersion::ALL[1];

    #[test]
    fn names_by_id_and_metadata() {
        let ((old, texts), (new, _)) = (ids(V1_8_9), ids(V1_12_2));
        assert_eq!(texts["dye:4"], "Lapis Lazuli");
        assert_eq!(
            (&texts["351:4"], &texts["diamond_sword"]),
            (&texts["dye:4"], &texts["276"])
        );
        for (key, in_1_8, in_1_12) in [
            ("stone:5", Some("andesite"), Some("andesite")),
            ("stone", None, None),
            ("bow", Some("bow"), Some("bow")),
            ("banner:15", Some("white_banner"), Some("white_banner")),
            ("1:5", Some("andesite"), Some("andesite")),
            ("1", None, None),
            ("1:7", None, None),
            ("261", Some("bow"), Some("bow")),
            ("35:8", Some("silver_wool"), Some("silver_wool")),
            ("60", None, Some("farmland")),
            ("333", Some("boat"), Some("oak_boat")),
            ("355", Some("bed"), None),
            ("355:14", None, Some("red_bed")),
            ("373", Some("potion"), Some("bottle_drinkable")),
            ("397:5", None, Some("skull_dragon")),
            ("425:0", Some("black_banner"), Some("black_banner")),
            ("425:15", Some("white_banner"), Some("white_banner")),
            ("251:14", None, Some("red_concrete")),
        ] {
            assert_eq!(old.get(key).map(String::as_str), in_1_8, "1.8.9 {key}");
            assert_eq!(new.get(key).map(String::as_str), in_1_12, "1.12.2 {key}");
        }
    }

    /// The matrices of 26.x, which has them in its files, where the trees are the same.
    #[test]
    fn special_models_are_where_the_files_put_them() {
        let v = AssetVersion::ALL[2];
        let near = |name: &str, part: usize, want: Mat| {
            let (_, at) = &special(v, name)[part];
            let far = at.0.iter().zip(want.0).map(|(a, b)| (a - b).abs());
            assert!(far.fold(0.0, f64::max) < 1e-6, "{name}: {at:?} {want:?}");
        };
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let bed = |z: f64| {
            Mat::parse(&serde_json::json!({
                "left_rotation": [0.0, -half, half, 0.0],
                "translation": [1.0, 0.5625, z],
            }))
        };
        near("red_bed", 0, bed(1.0));
        near("red_bed", 1, bed(0.0));
        let head = serde_json::json!({
            "left_rotation": [1, 0, 0, 0], "translation": [0.5, 0, 0.5],
        });
        near("creeper_head", 0, Mat::parse(&head));
        let shulker = serde_json::json!({
            "left_rotation": [1, 0, 0, 0], "translation": [0.5, 1.4995, 0.5],
            "scale": [0.9995, 0.9995, 0.9995],
        });
        near("shulker_box", 0, Mat::parse(&shulker));
        near("chest", 0, Mat::ONE);
        assert!(special(v, "stone").is_empty());
        let (color, _) = &special(v, "light_blue_shulker_box")[0];
        assert_eq!(color.arguments["color"], "light_blue");
        assert!(special(v, "shulker_box")[0].0.arguments.is_empty());
    }
}
