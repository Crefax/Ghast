//! The models items draw: flat ones, boxes, and the ones that only say how the entity renderer's models are
//! placed. What is the same as a block's model only points to it.

use std::collections::HashMap;
use std::io::Result;
use std::rc::Rc;

use serde_json::Value;

use super::super::blocks::{Resolver, Slot, Slots, slots};
use super::super::data::Blocks;
use super::super::jar::Zip;
use super::super::textures::Textures;
use super::super::versions::{AssetVersion, Family};
use super::data::{CONTEXTS, Display, Model, Transform, num};
use super::space::{Mat, Shape, numbers, place_1_8};

/// Layers of a flat item; the client looks for no more.
const LAYERS: usize = 5;
/// Longer chains of texture variables are loops.
const MAX_SAME: usize = 32;

/// The end of a model's parents, `item/…` without its namespace.
fn root(chain: &[Rc<Value>]) -> &str {
    let parent = chain.last().and_then(|m| m["parent"].as_str());
    short(parent.unwrap_or_default())
}

/// A name without `minecraft:`.
#[must_use]
pub fn short(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

/// The texture a variable stands for.
fn follow<'s>(slots: &'s Slots<'_>, variable: &'s str) -> Option<&'s str> {
    let mut at = variable.strip_prefix('#').unwrap_or(variable);
    for _ in 0..MAX_SAME {
        match slots.get(at)? {
            Slot::Same(other) => at = other,
            Slot::Texture { name, .. } => return Some(name),
        }
    }
    None
}

/// Whether a texture belongs to the blocks.
fn is_block(name: &str) -> bool {
    name.starts_with("block/") || name.starts_with("blocks/")
}

/// The models of the items, resolved when first asked for.
pub struct Models<'a> {
    v: &'static AssetVersion,
    /// Its textures are those of the item pack.
    r: Resolver<'a>,
    block_textures: &'a mut Textures,
    /// The boxes of the block models, as written, and which model has them.
    block_models: HashMap<String, usize>,
    pub list: Vec<Model>,
    index: HashMap<String, usize>,
    pub displays: Vec<Display>,
    /// What was not as expected.
    pub problems: Vec<String>,
}

impl<'a> Models<'a> {
    pub fn new(
        zip: &'a mut Zip,
        v: &'static AssetVersion,
        blocks: &Blocks,
        block_textures: &'a mut Textures,
    ) -> Result<Models<'a>> {
        let mut block_models = HashMap::new();
        for (i, m) in blocks.models.iter().enumerate() {
            block_models
                .entry(serde_json::to_string(&m.elements)?)
                .or_insert(i);
        }
        Ok(Models {
            v,
            r: Resolver::new(zip, v),
            block_textures,
            block_models,
            // the missing model is that of the blocks
            list: vec![Model {
                block: Some(0),
                ..Model::default()
            }],
            index: HashMap::new(),
            displays: vec![Display::default()],
            problems: Vec::new(),
        })
    }

    /// A JSON file by its path below `assets/minecraft/`, without the extension.
    pub fn read(&mut self, file: &str) -> Result<Option<Value>> {
        self.r.read(file)
    }

    pub fn zip(&mut self) -> &mut Zip {
        self.r.zip
    }

    /// Models and textures that were looked for in vain.
    pub fn missing(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.r.problems.models);
        out.append(&mut self.r.problems.textures);
        out.append(&mut self.r.textures.missing);
        out
    }

    /// The textures of the item pack.
    pub fn textures(&mut self) -> &mut Textures {
        &mut self.r.textures
    }

    /// The overrides of a model (up to 1.21.3); a model does not inherit them.
    pub fn overrides(&mut self, name: &str) -> Result<Vec<Value>> {
        let json = self.r.model_json(name)?;
        let list = json.as_ref().and_then(|m| m["overrides"].as_array());
        Ok(list.cloned().unwrap_or_default())
    }

    /// Whether the renderer of block entities draws the model.
    pub fn is_special(&mut self, name: &str) -> Result<bool> {
        let chain = self.r.chain(name)?;
        Ok(root(&chain) == "builtin/entity")
    }

    /// The index of a model (`item/apple`), 0 when there is none of that name.
    pub fn get(&mut self, name: &str) -> Result<usize> {
        if let Some(&i) = self.index.get(name) {
            return Ok(i);
        }
        let chain = self.r.chain(name)?;
        let i = if chain.is_empty() {
            0
        } else {
            let model = self.resolve(name, &chain)?;
            self.add(model)
        };
        self.index.insert(name.to_string(), i);
        Ok(i)
    }

    pub fn add(&mut self, model: Model) -> usize {
        self.list.push(model);
        self.list.len() - 1
    }

    fn resolve(&mut self, name: &str, chain: &[Rc<Value>]) -> Result<Model> {
        let slots = slots(chain);
        let elements = chain.iter().find_map(|m| {
            let list = m["elements"].as_array()?;
            (self.v.family == Family::Modern || !list.is_empty()).then_some(list)
        });
        let root = root(chain);
        let flat = elements.is_none()
            && ["builtin/generated", "builtin/compass", "builtin/clock"].contains(&root);
        if elements.is_none() && !flat && root != "builtin/entity" && !root.is_empty() {
            self.problems
                .push(format!("{name}: nothing to draw ({root})"));
        }
        let shape = match name.strip_prefix("item/").unwrap_or(name) {
            _ if flat => Shape::Flat,
            "chest" | "trapped_chest" | "ender_chest" => Shape::Chest,
            "banner" => Shape::Banner,
            n if n.starts_with("skull_") => Shape::Skull,
            _ => Shape::Boxes,
        };
        let front = match chain.iter().find_map(|m| m["gui_light"].as_str()) {
            Some(light) => light == "front",
            None => flat,
        };
        let mut out = Model {
            display: self.display(chain, shape),
            front,
            ..Model::default()
        };

        let layers = (0..LAYERS).map_while(|i| slots.get_key_value(format!("layer{i}").as_str()));
        let layers: Vec<&str> = layers.map(|(k, _)| *k).collect();
        // the block pack has all textures of blocks; one of an item among them, and all go to the items
        let used: Vec<&str> = if flat {
            layers.clone()
        } else if let Some(elements) = elements {
            let faces = elements.iter().filter_map(|e| e["faces"].as_object());
            faces
                .flat_map(|f| f.values())
                .filter_map(|f| f["texture"].as_str())
                .collect()
        } else {
            vec!["particle"]
        };
        let mut names = used.iter().filter_map(|t| follow(&slots, t)).peekable();
        out.block_textures = names.peek().is_some() && names.all(is_block);
        if out.block_textures {
            std::mem::swap(&mut self.r.textures, self.block_textures);
        }
        let done = self.fill(&mut out, name, chain, flat.then_some(&layers), &slots);
        if out.block_textures {
            std::mem::swap(&mut self.r.textures, self.block_textures);
        }
        done?;
        if flat && out.flat.is_empty() {
            self.problems.push(format!("{name}: no layer"));
        }

        if out.block_textures && !out.boxes.is_empty() {
            let boxes = serde_json::to_string(&out.boxes)?;
            if let Some(&block) = self.block_models.get(&boxes) {
                out.block = Some(block);
                out.boxes.clear();
                // (its numbers point into the blocks in any case; the particle is the block's own)
                out.block_textures = false;
                out.particle = None;
            }
        }
        if out.flat.is_empty() && out.boxes.is_empty() && out.particle.is_none() {
            out.block_textures = false;
        }
        Ok(out)
    }

    /// Sets what has textures; they come from `self.r.textures`.
    fn fill(
        &mut self,
        out: &mut Model,
        name: &str,
        chain: &[Rc<Value>],
        layers: Option<&Vec<&str>>,
        slots: &Slots<'_>,
    ) -> Result<()> {
        let Some(layers) = layers else {
            let model = self.r.flatten(name, chain)?;
            out.boxes = model.elements;
            out.particle = model.particle;
            return Ok(());
        };
        for layer in layers {
            out.flat.push(self.r.texture(name, layer, slots)?.0);
        }
        if slots.contains_key("particle") {
            let particle = self.r.texture(name, "particle", slots)?.0;
            out.particle = Some(particle).filter(|p| out.flat.first() != Some(p));
        }
        Ok(())
    }

    /// The index of the transforms of a model.
    fn display(&mut self, chain: &[Rc<Value>], shape: Shape) -> usize {
        let old = self.v.id == "1.8.9";
        let mut out = Display::default();
        for (place, slot) in out.0.iter_mut().enumerate() {
            let context = CONTEXTS[place];
            // a left hand without its own takes that of the right one
            let right = context.replace("left", "right");
            let old_name = context.split('_').next().unwrap_or(context);
            let find = |m: &Rc<Value>| {
                let display = &m["display"];
                let keys = if old {
                    [old_name, old_name]
                } else {
                    [context, right.as_str()]
                };
                keys.into_iter().find_map(|k| display.get(k).map(own))
            };
            let own = chain.iter().find_map(find);
            *slot = if old {
                let own = own.map_or(Mat::ONE, turned_1_8);
                place_1_8(place, own, shape).map(|m| m.transform())
            } else {
                own.map(|t| t.map(num))
            };
        }
        for (left, right) in [(1, 0), (3, 2)] {
            if out.0[left] == out.0[right] {
                out.0[left] = None;
            }
        }
        let nothing: Transform = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0].map(num);
        // (a left hand that is not moved while the right one is has to say so)
        for (place, slot) in out.0.iter_mut().enumerate() {
            if *slot == Some(nothing) && place != 1 && place != 3 {
                *slot = None;
            }
        }
        match self.displays.iter().position(|d| *d == out) {
            Some(i) => i,
            None => {
                self.displays.push(out);
                self.displays.len() - 1
            }
        }
    }
}

/// A transform as its file has it, but the translation in blocks.
fn own(v: &Value) -> [f64; 9] {
    let read = |key: &str, default: f64| numbers::<3>(&v[key]).unwrap_or([default; 3]);
    let [rx, ry, rz] = read("rotation", 0.0);
    let [tx, ty, tz] = read("translation", 0.0).map(|t| (t / 16.0).clamp(-5.0, 5.0));
    let [sx, sy, sz] = read("scale", 1.0).map(|s| s.clamp(-4.0, 4.0));
    [rx, ry, rz, tx, ty, tz, sx, sy, sz]
}

/// 1.8.9 turns about y first and moves by 1.5 blocks at most.
fn turned_1_8([rx, ry, rz, tx, ty, tz, sx, sy, sz]: [f64; 9]) -> Mat {
    let [tx, ty, tz] = [tx, ty, tz].map(|t| t.clamp(-1.5, 1.5));
    Mat::at(tx, ty, tz)
        .then(Mat::turn(1, ry))
        .then(Mat::turn(0, rx))
        .then(Mat::turn(2, rz))
        .then(Mat::scale(sx, sy, sz))
}
