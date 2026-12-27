//! What the looks of a version point to: its entity textures, and the part trees as they come.

use std::collections::HashMap;
use std::io::Result;
use std::rc::Rc;

use serde_json::Value as Json;

use super::super::jar::Zip;
use super::super::jvm::run::{ClassId, Object, Run, Value, Vm};
use super::super::png;
use super::data::{Entities, Is, PACKS, Rule, Texture, Tree, When};

pub const TEXTURES: &str = "assets/minecraft/textures/";
/// Larger than any texture of an entity.
const MAX_SIZE: u32 = 4096;

/// The pack a texture goes to, `None` for those no entity is drawn with.
fn pack_of(name: &str) -> Option<usize> {
    let (folder, rest) = name.split_once('/')?;
    let blocks = [
        "banner",
        "beacon",
        "bed",
        "bell",
        "chest",
        "conduit",
        "decorated_pot",
        "enchantment",
        "end_portal",
        "shield",
        "shulker",
        "signs",
        // (before 1.13 these are no folders)
        "banner_base",
        "beacon_beam",
        "enchanting_table_book",
        "end_gateway_beam",
        "shield_base",
        "shield_base_nopattern",
        "sign",
    ];
    match folder {
        "entity" => Some(match rest.split('/').next().unwrap_or(rest) {
            "equipment" | "elytra" => 1,
            first if blocks.contains(&first) => 2,
            _ => 0,
        }),
        "misc" if rest == "shadow" || rest == "forcefield" => Some(0),
        "misc" if rest.starts_with("enchanted_") => Some(1),
        "trims" if rest.starts_with("entity/") => Some(1),
        // (up to 1.21.1 the trims were beside the armour)
        "models" if rest.starts_with("armor/") => Some(1),
        "painting" => Some(3),
        _ => None,
    }
}

/// Whether the entity files are made from this file of the jar.
#[must_use]
pub fn wants(name: &str) -> bool {
    if name.ends_with(".class") {
        return true;
    }
    let Some(assets) = name.strip_prefix("assets/minecraft/") else {
        return name.strip_prefix("data/minecraft/").is_some_and(|n| {
            let folder = n.split('/').next().unwrap_or(n);
            folder.ends_with("_variant") || ["trim_material", "trim_pattern"].contains(&folder)
        });
    };
    assets.starts_with("equipment/")
        || name.strip_prefix(TEXTURES).is_some_and(|n| {
            let n = n.split('.').next().unwrap_or(n);
            pack_of(n).is_some() || n.starts_with("palettes/") || n.starts_with("trims/")
        })
}

/// The entity files as they are made.
#[derive(Debug)]
pub struct Stock {
    pub out: Entities,
    pub packs: [Vec<u8>; PACKS.len()],
    textures: HashMap<String, usize>,
    trees: HashMap<String, usize>,
    /// Textures and models that were looked for in vain, and what failed.
    pub problems: Vec<String>,
}

impl Stock {
    /// Takes in all entity textures of the jar.
    pub fn read(zip: &mut Zip) -> Result<Stock> {
        let mut stock = Stock {
            out: Entities::default(),
            packs: Default::default(),
            textures: HashMap::new(),
            trees: HashMap::new(),
            problems: Vec::new(),
        };
        let mut names: Vec<(usize, String)> = zip
            .names()
            .filter_map(|n| n.strip_prefix(TEXTURES)?.strip_suffix(".png"))
            .filter_map(|n| Some((pack_of(n)?, n.to_string())))
            .collect();
        names.sort_unstable();
        for (pack, name) in names {
            let Some(file) = zip.read(&format!("{TEXTURES}{name}.png"))? else {
                continue;
            };
            let meta = match zip.read(&format!("{TEXTURES}{name}.png.mcmeta"))? {
                Some(m) => serde_json::from_slice(&m).unwrap_or_default(),
                None => Json::Null,
            };
            match describe(&name, &file, &meta) {
                Ok(mut t) => {
                    (t.pack, t.at, t.len) = (pack, stock.packs[pack].len(), file.len());
                    stock.packs[pack].extend(file);
                    stock.textures.insert(name, stock.out.textures.len());
                    stock.out.textures.push(t);
                }
                Err(e) => stock.problems.push(format!("{name}: {e}")),
            }
        }
        Ok(stock)
    }

    /// A texture by its path below `textures/`, or as the client writes it:
    /// `minecraft:textures/entity/bat/bat.png`.
    #[must_use]
    pub fn texture(&self, name: &str) -> Option<usize> {
        self.textures.get(short(name)).copied()
    }

    /// The same for one that has to be there.
    pub fn texture_of(&mut self, who: &str, name: &str) -> Option<usize> {
        let found = self.texture(name);
        if found.is_none() {
            let name = short(name);
            self.problems.push(format!("{who}: no texture {name}"));
        }
        found
    }

    /// Names of textures that start with this, without it.
    pub fn textures_below<'a>(
        &'a self,
        prefix: &'a str,
    ) -> impl Iterator<Item = (&'a str, usize)> + 'a {
        let all = self.out.textures.iter().enumerate();
        all.filter_map(move |(i, t)| Some((t.name.strip_prefix(prefix)?, i)))
    }

    /// The textures in the static fields of a class. Where they are in a map by an enum's constants,
    /// the constant is the condition `key`.
    pub fn textures_of(&self, vm: &mut Vm<'_>, class: ClassId, key: &str) -> Run<Vec<Rule>> {
        let mut found = Vec::new();
        for (_, _, v) in vm.statics(class)? {
            let entries = match vm.get(v) {
                Some(Object::Map(m)) => m.clone(),
                Some(Object::Text(_)) => vec![(Value::Null, v)],
                _ => Vec::new(),
            };
            for (k, v) in entries {
                let path = vm.str(v).filter(|t| t.ends_with(".png"));
                let Some((path, tex)) = path.and_then(|p| Some((Rc::clone(&p), self.texture(&p)?)))
                else {
                    continue;
                };
                let mut when = When::new();
                if let Some(name) = vm.constant_name(k) {
                    when.insert(key.to_string(), Is::Named(name.to_ascii_lowercase()));
                }
                if path.contains("_baby") {
                    when.insert("baby".to_string(), Is::True);
                }
                found.push(Rule {
                    when,
                    tex: Some(tex),
                    model: None,
                });
            }
        }
        found.sort_by_key(|r| std::cmp::Reverse(r.when.len()));
        Ok(found)
    }

    /// The index of a tree; equal ones are kept once.
    pub fn tree(&mut self, tree: Tree) -> usize {
        // (floats cannot be hashed: by what is written of them)
        let key = serde_json::to_string(&tree).unwrap_or_default();
        *self.trees.entry(key).or_insert_with(|| {
            self.out.trees.push(tree);
            self.out.trees.len() - 1
        })
    }

    /// Adds a named layer.
    pub fn layer(&mut self, name: &str, tree: Tree) -> usize {
        let tree = self.tree(tree);
        self.out.layers.insert(name.to_string(), tree);
        tree
    }
}

/// `minecraft:textures/entity/bat/bat.png` → `entity/bat/bat`.
#[must_use]
pub fn short(name: &str) -> &str {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let name = name.strip_prefix("textures/").unwrap_or(name);
    name.strip_suffix(".png").unwrap_or(name)
}

fn describe(name: &str, file: &[u8], meta: &Json) -> std::result::Result<Texture, String> {
    let image = png::decode(file)?;
    let (w, h) = (image.width, image.height);
    if w > MAX_SIZE || h > MAX_SIZE {
        return Err(format!("{w}x{h}"));
    }
    let animation = &meta["animation"];
    let number = |v: &Json| v.as_u64().and_then(|v| u32::try_from(v).ok());
    let mut frames = Vec::new();
    let mut height = h;
    if animation.is_object() {
        let side = |key: &str| number(&animation[key]);
        height = side("height").unwrap_or_else(|| side("width").unwrap_or(w.min(h)));
        let count = h.checked_div(height).unwrap_or(0);
        if count == 0 || height * count != h {
            return Err(format!("{h} rows in frames of {height}"));
        }
        let ticks = side("frametime").unwrap_or(1).max(1);
        frames = match animation["frames"].as_array() {
            Some(list) => list
                .iter()
                .filter_map(|f| match f["index"].as_u64() {
                    Some(_) => Some((number(&f["index"])?, number(&f["time"]).unwrap_or(ticks))),
                    None => Some((number(f)?, ticks)),
                })
                .filter(|(i, _)| *i < count)
                .collect(),
            None => (0..count).map(|i| (i, ticks)).collect(),
        };
    }
    let alpha = image.rgba.iter().skip(3).step_by(4);
    let alpha = alpha.fold(0, |all, a| match a {
        255 => all,
        0 => all.max(1),
        _ => 2,
    });
    let hat = match meta["villager"]["hat"].as_str() {
        Some("full") => Some("full"),
        Some("partial") => Some("partial"),
        _ => None,
    };
    Ok(Texture {
        name: name.to_string(),
        w,
        h: height,
        pack: 0,
        at: 0,
        len: 0,
        alpha,
        interpolate: !frames.is_empty() && animation["interpolate"] == true,
        frames,
        hat,
    })
}
