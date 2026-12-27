//! 1.8.9, 1.12.2 and 1.16.5: no tables of layers there. The dispatcher's constructor makes all renderers, a
//! renderer holds its models and what is drawn over them, and [`super::parts`] makes trees of the models.
//!
//! What comes out has the shape of 26.x: the same names, a layer for the baby, four layers of armour.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::super::jvm::class::{Member, signature};
use super::super::jvm::run::{Object, Policy, Ref, Run, Value, Vm};
use super::data::*;
use super::kinds;
use super::names::{Core, Layer, Method, Names};
use super::parts::{Held, Models, Pen, SharedPen, hooks};
use super::rules;
use super::stock::{Stock, short};

/// Steps for one renderer.
const STEPS: u64 = 3_000_000;

#[must_use]
pub fn policy(core: &Core, name: &str) -> Policy {
    let left_out = [core.identifier, core.cube, core.stack];
    let runs = !name.contains('/') || name.starts_with("net/minecraft/");
    if core.skip.contains(&name) {
        Policy::Never
    } else if runs && !left_out.contains(&name) {
        Policy::Yes
    } else {
        Policy::No
    }
}

/// A model as the page gets it: grown up, and as a baby when that is another one.
#[derive(Debug, Clone)]
struct Model {
    adult: ModelUse,
    baby: Option<ModelUse>,
}

pub struct Legacy<'v, 'z> {
    vm: &'v mut Vm<'z>,
    stock: &'v mut Stock,
    names: &'v Names,
    pen: SharedPen,
    models: HashMap<Ref, Option<Model>>,
}

impl<'v, 'z> Legacy<'v, 'z> {
    pub fn new(vm: &'v mut Vm<'z>, stock: &'v mut Stock, names: &'v Names) -> Self {
        let pen = Rc::new(RefCell::new(Pen::new()));
        hooks(vm, names, &pen);
        Legacy {
            vm,
            stock,
            names,
            pen,
            models: HashMap::new(),
        }
    }

    /// All of it. What fails is left out and noted in the stock's problems.
    pub fn run(&mut self) {
        match self.renderers() {
            Ok(all) => {
                for (names, renderer) in all {
                    self.vm.steps = STEPS;
                    match self.entity(renderer) {
                        Ok(look) => {
                            for name in names {
                                let look = rules::apply(self.stock, name, look.clone());
                                self.name_layers(name, &look);
                                self.stock.out.entities.insert(name.to_string(), look);
                            }
                        }
                        Err(e) => self.problem(names[0], e),
                    }
                }
            }
            Err(e) => self.problem("renderers", e),
        }
        self.vm.steps = STEPS;
        if let Err(e) = self.blocks() {
            self.problem("blocks", e);
        }
    }

    fn problem(&mut self, what: &str, e: impl std::fmt::Display) {
        self.stock.problems.push(format!("{what}: {e}"));
    }

    fn parts(&mut self) -> Models<'_, 'z> {
        Models {
            vm: self.vm,
            names: self.names,
            pen: &self.pen,
        }
    }

    /// The names of 26.x for the layers of an entity: `cow#main`, `cow_baby#main`, `zombie#helmet`.
    fn name_layers(&mut self, name: &str, look: &EntityLook) {
        let mut put = |layer: String, m: &ModelUse| {
            self.stock.out.layers.entry(layer).or_insert(m.tree);
        };
        let name = super::snake(name);
        for (role, m) in &look.models {
            match role.as_str() {
                "adult" => put(format!("{name}#main"), m),
                role => put(format!("{name}_{role}#main"), m),
            }
        }
        for extra in &look.extras {
            for (role, m) in &extra.models {
                let baby = role.strip_prefix("baby");
                let name = format!("{name}{}", if baby.is_some() { "_baby" } else { "" });
                let role = baby.unwrap_or(role).trim_start_matches('_');
                let layer = match (role, &*extra.kind) {
                    ("adult" | "", kind) => format!("{name}#{kind}"),
                    (piece, "armor") => format!("{name}#{piece}"),
                    (role, kind) => format!("{name}#{kind}_{role}"),
                };
                put(layer, m);
            }
        }
    }

    // ---- renderers

    fn renderers(&mut self) -> Run<Vec<(Vec<&'static str>, Value)>> {
        let core = self.names.core;
        let Some(class) = self.vm.class(core.dispatcher) else {
            self.problem("renderers", "no such class");
            return Ok(Vec::new());
        };
        let make = self.vm.methods(class, |name, _, _| name == "<init>");
        let dispatcher = self.vm.allocate(core.dispatcher)?;
        if let Some(m) = make.first() {
            let args = vec![Value::Unknown; signature(&m.desc).0.len()];
            let made = self
                .vm
                .initialise(dispatcher, core.dispatcher, &m.desc, &args);
            // (what it made before it failed is of use)
            if let Err(e) = made {
                self.problem("renderers", e);
            }
        }
        let mut all: Vec<(Vec<&'static str>, Value)> = Vec::new();
        for field in [core.renderers, core.players] {
            let map = self.vm.field(dispatcher, field);
            let Some(Object::Map(entries)) = map.and_then(|m| self.vm.get(m)) else {
                continue;
            };
            for (key, renderer) in entries {
                let names = match self.vm.get(*key) {
                    Some(Object::Class(name) | Object::Symbol { name, .. }) => {
                        self.names.entities.get(&**name).cloned()
                    }
                    Some(Object::Text(name)) if **name == *"slim" => Some(vec!["player_slim"]),
                    Some(Object::Text(_)) => Some(vec!["player"]),
                    _ => None,
                };
                if let Some(names) = names {
                    all.push((names, *renderer));
                }
            }
        }
        Ok(all)
    }

    /// The name of an object's class in one of the lists, its own or the next superclass's.
    fn named(&self, v: Value, list: &HashMap<&'static str, &'static str>) -> Option<&'static str> {
        let Object::Instance { class, .. } = self.vm.get(v)? else {
            return None;
        };
        let mut line = self.vm.ancestors(*class);
        line.find_map(|id| list.get(&**self.vm.class_name(id)).copied())
    }

    fn entity(&mut self, renderer: Value) -> Run<EntityLook> {
        let core = self.names.core;
        let named = self.named(renderer, &self.names.renderers);
        let mut look = EntityLook {
            renderer: named.unwrap_or("unknown").to_string(),
            models: self.models_in(renderer),
            ..EntityLook::default()
        };
        self.numbers(renderer, &mut look);
        let texture = method(core.texture, core.renderer);
        // (some throw for an entity they do not know)
        let texture = self.vm.call(&texture, vec![renderer, Value::Unknown]);
        let texture = self.vm.str(texture.unwrap_or(Value::Unknown));
        if let Some(tex) = texture.and_then(|t| self.stock.texture(short(&t))) {
            look.rules.push(Rule {
                tex: Some(tex),
                ..Rule::default()
            });
        }
        if !self.is_a(renderer, core.living) {
            return Ok(look);
        }
        let args = signature(core.scale_model.1)
            .0
            .into_iter()
            .map(|p| match p {
                "F" => Value::Float(0.0),
                _ => Value::Unknown,
            });
        let args = std::iter::once(renderer).chain(args).collect();
        self.pen.replace(Pen::new());
        self.vm.call(&method(core.scale_model, core.living), args)?;
        let pen = self.pen.replace(Pen::new());
        let [x, y, z] = pen.now.scale;
        if !pen.lost && x == y && y == z && x != 1.0 {
            look.scale = Some(Real(x));
        }
        let extras = self.vm.field_of(renderer, core.living, core.extras);
        for extra in extras.and_then(|l| self.vm.elements(l)).unwrap_or_default() {
            // (a skeleton of 1.8.9 holds its bow twice)
            if let Some(extra) = self.extra(extra, renderer)?
                && !look.extras.contains(&extra)
            {
                look.extras.push(extra);
            }
        }
        Ok(look)
    }

    fn numbers(&self, renderer: Value, look: &mut EntityLook) {
        let core = self.names.core;
        let shadow = |i: usize| {
            let v = self.vm.field_of(renderer, core.renderer, core.shadow[i]);
            v.and_then(Value::number)
        };
        if let Some(radius) = shadow(0).filter(|r| *r > 0.0) {
            look.shadow.push(Real(radius));
            let strength = shadow(1).unwrap_or(1.0);
            if strength != 1.0 {
                look.shadow.push(Real(strength));
            }
        }
        if ["thrown_item", "fireball"].contains(&&*look.renderer) {
            let (mut scale, mut bright) = (1.0, false);
            for (field, v) in self.vm.fields(renderer) {
                match self.names.fields.get(&(&*field.owner, &*field.name)) {
                    Some(&"scale") => scale = v.number().unwrap_or(1.0),
                    Some(&"bright") => bright = v == Value::Int(1),
                    _ => {}
                }
            }
            let scale = Real(scale);
            look.sprite = Some(Sprite { scale, bright });
        }
    }

    /// The models in the fields of an object, by what they are for.
    fn models_in(&mut self, of: Value) -> Named<ModelUse> {
        let mut models = Named::new();
        for (field, v) in self.vm.fields(of) {
            let named = self.names.fields.get(&(&*field.owner, &*field.name));
            if named.is_some_and(|n| n.starts_with('-')) || !self.is_a(v, self.names.core.model) {
                continue;
            }
            let Some(model) = self.model(v) else { continue };
            let role = named.copied().unwrap_or("adult");
            models.entry(role.to_string()).or_insert(model.adult);
            if let Some(baby) = model.baby {
                let role = match role {
                    "adult" => "baby".to_string(),
                    role => format!("{role}_baby"),
                };
                models.entry(role).or_insert(baby);
            }
        }
        if models.is_empty() {
            // some draw a few parts without a model around them
            let held = self.parts().held(of);
            if let Some(model) = self.loose(&held) {
                models.insert("adult".to_string(), model);
            }
        }
        models
    }

    /// Parts that are drawn as they are.
    fn loose(&mut self, held: &Held) -> Option<ModelUse> {
        let tree = self.parts().build(held, &[], false)?;
        Some(ModelUse {
            tree: self.stock.tree(tree),
            pose: "static".to_string(),
            draw: Draw::Cutout,
        })
    }

    fn extra(&mut self, v: Value, renderer: Value) -> Run<Option<Extra>> {
        let Some(kind) = self.named(v, &self.names.extras) else {
            if let Some(Object::Instance { class, .. }) = self.vm.get(v) {
                let name = self.vm.class_name(*class).to_string();
                self.problem("a layer without a name", name);
            }
            return Ok(None);
        };
        let (kind, slot) = match kind.split_once(':') {
            Some((kind, slot)) => (kind, Some(slot.to_string())),
            None => (kind, None),
        };
        let mut models = self.models_in(v);
        if kind == "armor" {
            models = self.armor(&models);
        }
        if models.is_empty() {
            // a part of the body's model that only this layer draws
            let body = self
                .vm
                .field_of(renderer, self.names.core.living, self.names.core.body);
            let mut held = Held::default();
            for (field, v) in body.map(|b| self.vm.fields(b)).unwrap_or_default() {
                let named = self.names.fields.get(&(&*field.owner, &*field.name));
                if named.and_then(|n| n.strip_prefix(':')) == Some(kind) {
                    self.parts().collect(v, kind, &mut held.parts);
                }
            }
            if let Some(model) = self.loose(&held) {
                models.insert("adult".to_string(), model);
            }
        }
        let rules = match self.vm.get(v) {
            Some(Object::Instance { class, .. }) => {
                let class = *class;
                self.stock
                    .textures_of(self.vm, class, kinds::map_key(kind))?
            }
            _ => Vec::new(),
        };
        Ok(Some(Extra {
            kind: kind.to_string(),
            models,
            rules,
            draw: None,
            slot,
        }))
    }

    /// The four pieces of armour, from the narrow model and the wide one that they are parts of.
    fn armor(&mut self, models: &Named<ModelUse>) -> Named<ModelUse> {
        const PIECES: [(&str, &str, &[&str]); 4] = [
            ("helmet", "outer", &["head"]),
            ("chestplate", "outer", &["body", "right_arm", "left_arm"]),
            ("leggings", "inner", &["body", "right_leg", "left_leg"]),
            ("boots", "outer", &["right_leg", "left_leg"]),
        ];
        let mut pieces = Named::new();
        for (piece, of, keep) in PIECES {
            for (model, name) in [
                (of.to_string(), piece.to_string()),
                (format!("{of}_baby"), format!("baby_{piece}")),
            ] {
                let Some(model) = models.get(&model) else {
                    continue;
                };
                let mut tree = self.stock.out.trees[model.tree].clone();
                keep_parts(&mut tree, keep);
                let tree = self.stock.tree(tree);
                let model = model.clone();
                pieces.insert(name, ModelUse { tree, ..model });
            }
        }
        pieces
    }

    // ---- models

    fn is_a(&mut self, v: Value, class: &str) -> bool {
        match self.vm.get(v) {
            Some(Object::Instance { class: id, .. }) => {
                let id = *id;
                self.vm.is_a(id, class)
            }
            _ => false,
        }
    }

    fn model(&mut self, v: Value) -> Option<Model> {
        let Value::Ref(r) = v else { return None };
        if let Some(model) = self.models.get(&r) {
            return model.clone();
        }
        let model = self.new_model(v);
        self.models.insert(r, model.clone());
        model
    }

    fn new_model(&mut self, v: Value) -> Option<Model> {
        let held = self.parts().held(v);
        let adult = self.parts().tree(v, &held, false)?;
        let baby = self.parts().tree(v, &held, true).filter(|b| *b != adult);
        let (pose, draw) = (self.pose(v), self.draw_of(v));
        let mut made = |tree| ModelUse {
            tree: self.stock.tree(tree),
            pose: pose.clone(),
            draw,
        };
        Some(Model {
            adult: made(adult),
            baby: baby.map(&mut made),
        })
    }

    /// The names of a model's class and of those it extends.
    fn pose(&mut self, v: Value) -> String {
        let Some(Object::Instance { class, .. }) = self.vm.get(v) else {
            return "static".to_string();
        };
        let mut line: Vec<String> = Vec::new();
        for id in self.vm.ancestors(*class) {
            let class = self.vm.class_name(id);
            if let Some(name) = self.names.poses.get(&**class)
                && line.last().is_none_or(|l| l != name)
            {
                line.push((*name).to_string());
            }
        }
        for (i, name) in line.iter().enumerate() {
            let pose = self.stock.out.poses.entry(name.clone()).or_default();
            pose.base = line.get(i + 1).cloned();
        }
        let first = line.into_iter().next();
        first.unwrap_or_else(|| "static".to_string())
    }

    /// 1.16.5 gives a model the function that makes its render type.
    fn draw_of(&self, v: Value) -> Draw {
        let made = |v: &Value| match self.vm.get(*v) {
            Some(Object::Lambda(l)) if *l.target.desc == *"(Lvk;)Leao;" => {
                Some(Rc::clone(&l.target.name))
            }
            _ => None,
        };
        let fields = self.vm.fields(v);
        match fields.iter().find_map(|(_, v)| made(v)).as_deref() {
            Some("b") => Draw::Solid,
            Some("c") => Draw::CutoutCull,
            Some("g") => Draw::TranslucentCull,
            Some("h") => Draw::Translucent,
            Some("m") => Draw::Eyes,
            _ => Draw::Cutout,
        }
    }

    // ---- blocks

    fn blocks(&mut self) -> Run<()> {
        let (class, field, map) = self.names.core.blocks;
        let dispatcher = self.vm.static_field(class, field)?;
        let map = dispatcher.and_then(|d| self.vm.field(d, map));
        let renderers = map.and_then(|m| self.vm.elements(m)).unwrap_or_default();
        for layer in &self.names.layers {
            let mut of = None;
            for r in &renderers {
                if self.is_a(*r, layer.class) {
                    of = Some(*r);
                }
            }
            if of.is_none() && layer.field == "new" {
                // a model that only an item shows
                of = Some(self.vm.construct(layer.class, "()V", &[])?);
            }
            let tree = match of {
                Some(of) => self.layer(of, layer)?,
                None => None,
            };
            match tree {
                Some(mut tree) => {
                    // (a banner's cloth is only hung on the bar when it is drawn)
                    if let Some(flag) = tree.parts.iter_mut().find(|p| p.name == "flag") {
                        flag.at[1] = Real(-32.0);
                    }
                    self.stock.layer(layer.name, tree);
                }
                None => self.problem(layer.name, "no such model"),
            }
        }
        Ok(())
    }

    /// A layer out of the renderer of a block.
    fn layer(&mut self, of: Value, layer: &Layer) -> Run<Option<Tree>> {
        if layer.field == "." {
            let mut held = Held::default();
            for p in &layer.parts {
                let Some((field, name)) = p.split_once('=') else {
                    continue;
                };
                let (field, index) = match field.split_once('.') {
                    Some((field, i)) => (field, i.parse::<usize>().ok()),
                    None => (field, None),
                };
                let mut v = self.vm.field(of, field);
                if let Some(i) = index {
                    let list = v.and_then(|v| self.vm.elements(v));
                    v = list.and_then(|l| l.get(i).copied());
                }
                match v {
                    Some(v) => self.parts().collect(v, name, &mut held.parts),
                    None => {
                        held.renames.insert(field, name);
                    }
                }
            }
            return Ok(self.parts().build(&held, &[], false));
        }
        let mut v = match layer.field {
            "new" => Some(of),
            field => self.vm.field(of, field),
        };
        if v.is_none() {
            v = self.vm.static_field(layer.class, layer.field)?;
        }
        // (heads are in a map by kind, which the first word names)
        if let Some(Object::Map(m)) = v.and_then(|v| self.vm.get(v)) {
            let wanted = layer.parts.first().copied().unwrap_or_default();
            let mut entries = m.iter();
            let found = entries.find(|(k, _)| self.vm.constant_name(*k).as_deref() == Some(wanted));
            v = found.map(|e| e.1);
        }
        let Some(model) = v.and_then(|v| self.model(v)) else {
            return Ok(None);
        };
        let mut tree = self.stock.out.trees[model.adult.tree].clone();
        let known = |k: &&str| tree.parts.iter().any(|p| p.name == *k);
        if layer.parts.iter().any(known) {
            keep_parts(&mut tree, &layer.parts);
        }
        Ok(Some(tree))
    }
}

/// Takes the boxes of all parts but these and what is on them.
fn keep_parts(tree: &mut Tree, keep: &[&str]) {
    for i in 0..tree.parts.len() {
        let (mut at, mut kept) = (Some(i), false);
        while let Some(p) = at {
            kept |= keep.contains(&&*tree.parts[p].name);
            at = tree.parts[p].parent;
        }
        if !kept {
            tree.parts[i].cubes.clear();
        }
    }
}

fn method((name, desc): Method, owner: &str) -> Member {
    Member {
        owner: owner.into(),
        name: name.into(),
        desc: desc.into(),
    }
}
