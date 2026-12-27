//! 26.x: the client's tables of model layers, renderers and animations, by running what makes them.
//!
//! A renderer is made with a context that knows nothing but the names of layers, and then asked to draw:
//! its own `submit` tells which model it draws with which texture, for every state that changes one of
//! the two. So the textures chosen in code, and most of the layers over a body, need no list here.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use super::super::jvm::class::Member;
use super::super::jvm::natives::{enum_constants, vector};
use super::super::jvm::run::{Object, Policy, Run, Value, Vm};
use super::data::*;
use super::kinds;
use super::snake;
use super::stock::Stock;

const CLIENT: &str = "net/minecraft/client/";
const LAYERS: &str = "net/minecraft/client/model/geom/LayerDefinitions";
const CLIPS: &str = "net/minecraft/client/animation/definitions/";
const RENDERERS: &str = "net/minecraft/client/renderer/entity/EntityRenderers";
const PLAYER: &str = "net/minecraft/client/renderer/entity/player/AvatarRenderer";
const RENDER_TYPES: &str = "net/minecraft/client/renderer/rendertype/RenderTypes";
const POSE_STACK: &str = "com/mojang/blaze3d/vertex/PoseStack";
/// The class objects that stand for a baked part have: its layer and its path.
const PART: &str = "part";
/// What stands for a render type: how it draws, and the texture.
const RENDER_TYPE: &str = "render type";

/// Steps for one renderer, all states of it.
const STEPS: u64 = 3_000_000;
/// States looked at for one model, all combinations of the conditions that matter.
const MAX_STATES: usize = 256;

pub fn policy(name: &str) -> Policy {
    let client = name.strip_prefix(CLIENT);
    let runs = client.is_some_and(|n| {
        n != "model/geom/ModelPart"
            && n != "renderer/rendertype/RenderTypes"
            && ["model/", "animation/", "renderer/", "resources/model/"]
                .iter()
                .any(|p| n.starts_with(p))
    });
    let more = [
        "net/minecraft/util/Mth",
        "net/minecraft/util/Util",
        "net/minecraft/util/CommonColors",
        "net/minecraft/world/level/block/state/properties/WoodType",
        "net/minecraft/world/level/block/state/properties/BlockSetType",
        "net/minecraft/world/entity/animal/golem/CopperGolemOxidationLevels",
        "net/minecraft/world/entity/animal/golem/CopperGolemOxidationLevel",
    ];
    if runs || more.contains(&name) {
        Policy::Yes
    } else if name.starts_with("net/minecraft/") {
        Policy::Enum
    } else {
        Policy::No
    }
}

/// One model a renderer drew.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    model: Value,
    /// How, and with which texture, when that is known.
    draw: Option<String>,
    texture: Option<Rc<str>>,
}

/// What the hooks note down.
#[derive(Debug, Default)]
struct Notes {
    drawn: Vec<Drawn>,
    scales: Vec<[f32; 3]>,
    /// The part of an equipment a layer asks for.
    slot: Option<Value>,
    /// Entity types and what makes their renderers.
    renderers: Vec<(String, Value)>,
}

pub struct Modern<'v, 'z> {
    vm: &'v mut Vm<'z>,
    notes: Rc<RefCell<Notes>>,
    stock: &'v mut Stock,
    /// Animation definitions by the object they are.
    clips: BTreeMap<usize, String>,
}

/// The last part of a class name, in snake case and without `end`.
fn class_key(name: &str, end: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or(name);
    let named = |n: &&str| n.ends_with(end) && n.len() > end.len();
    let name = name.rsplit('$').find(named).unwrap_or(name);
    snake(
        name.strip_suffix(end)
            .filter(|n| !n.is_empty())
            .unwrap_or(name),
    )
}

fn member(owner: &str, name: &str, desc: &str) -> Member {
    Member {
        owner: owner.into(),
        name: name.into(),
        desc: desc.into(),
    }
}

impl<'v, 'z> Modern<'v, 'z> {
    pub fn new(vm: &'v mut Vm<'z>, stock: &'v mut Stock) -> Self {
        let notes = Rc::new(RefCell::new(Notes::default()));
        hooks(vm, &notes);
        Modern {
            vm,
            notes,
            stock,
            clips: BTreeMap::new(),
        }
    }

    /// All of it. What fails is left out and noted in the stock's problems.
    pub fn run(&mut self, names: &[String]) {
        if let Err(e) = self.layers() {
            self.problem("model layers", e);
        }
        self.animations(names);
        match self.renderers() {
            Ok(renderers) => {
                for (name, make) in renderers {
                    self.vm.steps = STEPS;
                    match self.entity(&name, make) {
                        Ok(look) => {
                            self.stock.out.entities.insert(name, look);
                        }
                        Err(e) => self.problem(&name, e),
                    }
                }
            }
            Err(e) => self.problem("renderers", e),
        }
    }

    fn problem(&mut self, what: &str, e: impl std::fmt::Display) {
        self.stock.problems.push(format!("{what}: {e}"));
    }

    // ---- layers

    fn layers(&mut self) -> Run<()> {
        let m = member(LAYERS, "createRoots", "()Ljava/util/Map;");
        let roots = self.vm.call_static(&m, Vec::new())?;
        let Some(Object::Map(roots)) = self.vm.get(roots) else {
            self.problem("model layers", "not a map");
            return Ok(());
        };
        for (location, layer) in roots.clone() {
            let name = layer_name(self.vm, location);
            let tree = tree(self.vm, layer);
            match name.zip(tree) {
                Some((name, tree)) => {
                    self.stock.layer(&name, tree);
                }
                None => {
                    let name = layer_name(self.vm, location).unwrap_or_default();
                    self.problem(&name, "a value of the model is not known");
                }
            }
        }
        Ok(())
    }

    // ---- animations

    fn animations(&mut self, names: &[String]) {
        for class in names {
            let Some(short) = class.strip_prefix(CLIPS) else {
                continue;
            };
            let Some(id) = self.vm.class(class) else {
                continue;
            };
            let fields = match self.vm.statics(id) {
                Ok(fields) => fields,
                Err(e) => {
                    self.problem(short, e);
                    continue;
                }
            };
            for (field, desc, v) in fields {
                if !desc.ends_with("/AnimationDefinition;") {
                    continue;
                }
                let of = class_key(short, "Animation");
                let name = format!("{of}.{}", field.to_ascii_lowercase());
                match clip(self.vm, v) {
                    Some(clip) => {
                        if let Value::Ref(r) = v {
                            self.clips.insert(r, name.clone());
                        }
                        self.stock.out.clips.insert(name, clip);
                    }
                    None => self.problem(&name, "a value of the animation is not known"),
                }
            }
        }
    }

    // ---- renderers

    /// The makers of the renderers by entity type.
    fn renderers(&mut self) -> Run<Vec<(String, Value)>> {
        let Some(id) = self.vm.class(RENDERERS) else {
            self.problem("renderers", "no such class");
            return Ok(Vec::new());
        };
        // up to 26.3 the static initialiser registers them, then a method
        let makers = self.vm.methods(id, |name, _, _| name == "bootstrap");
        match makers.first() {
            Some(m) => {
                let args = m.desc.matches(';').count();
                self.vm.call_static(m, vec![Value::Unknown; args])?;
            }
            None => self.vm.start(id)?,
        }
        let mut all = std::mem::take(&mut self.notes.borrow_mut().renderers);
        for (name, slim) in [("player", 0), ("player_slim", 1)] {
            let desc = "(Lnet/minecraft/client/renderer/entity/EntityRendererProvider$Context;Z)V";
            let v = self
                .vm
                .construct(PLAYER, desc, &[Value::Unknown, Value::Int(slim)]);
            match v {
                Ok(v) => all.push((name.to_string(), v)),
                Err(e) => self.problem(name, e),
            }
        }
        Ok(all)
    }

    fn entity(&mut self, name: &str, make: Value) -> Run<EntityLook> {
        let renderer = match self.vm.get(make) {
            Some(Object::Lambda(_)) => self.vm.apply(make, &[Value::Unknown])?,
            _ => make,
        };
        let Some(Object::Instance { class, .. }) = self.vm.get(renderer) else {
            self.problem(name, "its renderer is not known");
            return Ok(EntityLook::default());
        };
        let class = *class;
        let class_name = self.vm.class_name(class).to_string();
        let mut look = EntityLook {
            renderer: class_key(&class_name, "Renderer"),
            ..EntityLook::default()
        };
        self.numbers(renderer, &mut look)?;
        let Some(state) = self.state_of(renderer)? else {
            return Ok(look);
        };
        let layers = self.vm.field(renderer, "layers");
        let empty = self.vm.add(Object::List(Vec::new()))?;
        self.vm.set_field(renderer, "layers", empty);

        // the body, then what the renderer draws with it
        let submit = self.vm.methods(class, |name, desc, flags| {
            name == "submit" && desc.starts_with("(L") && flags & BRIDGE == 0
        });
        if let Some(submit) = submit
            .into_iter()
            .find(|m| m.desc.matches(';').count() == 4)
        {
            let args = [
                renderer,
                state,
                Value::Unknown,
                Value::Unknown,
                Value::Unknown,
            ];
            let bodies = self.probe(&submit, &args, state)?;
            for (i, body) in bodies.into_iter().enumerate() {
                if i == 0 {
                    look.rules = self.rules(&body, &mut look.models);
                    continue;
                }
                let first = body.first().map(|l| l.1.clone());
                let draw = first.and_then(|d| d.draw.or_else(|| self.own_draw(d.model)));
                let mut extra = Extra {
                    kind: kinds::of_draw(draw.as_deref()).into(),
                    ..Extra::default()
                };
                extra.rules = self.rules(&body, &mut extra.models);
                look.extras.push(extra);
            }
        }
        if look.models.is_empty() {
            self.models_of_fields(renderer, &mut look.models);
        }
        if look.rules.is_empty() {
            look.rules = self.stock.textures_of(self.vm, class, "variant")?;
            look.rules.truncate(1);
        }
        self.note_scale(renderer, state, class, &mut look)?;
        for layer in layers.and_then(|l| self.vm.elements(l)).unwrap_or_default() {
            match self.extra(layer, state) {
                Ok(Some(extra)) => look.extras.push(extra),
                Ok(None) => {}
                Err(e) => self.problem(name, e),
            }
        }
        Ok(look)
    }

    /// Shadow, light and the like: fields of the renderer and methods that give a constant.
    fn numbers(&mut self, renderer: Value, look: &mut EntityLook) -> Run<()> {
        let field = |vm: &Vm<'_>, name| vm.field(renderer, name).and_then(Value::number);
        let radius = field(self.vm, "shadowRadius").filter(|r| *r > 0.0);
        if let Some(radius) = radius {
            look.shadow.push(Real(radius));
            let strength = field(self.vm, "shadowStrength").unwrap_or(1.0);
            if strength != 1.0 {
                look.shadow.push(Real(strength));
            }
        }
        if look.renderer == "thrown_item" {
            look.sprite = Some(Sprite {
                scale: Real(field(self.vm, "scale").unwrap_or(1.0)),
                bright: self.vm.field(renderer, "fullBright") == Some(Value::Int(1)),
            });
        }
        let class = match self.vm.get(renderer) {
            Some(Object::Instance { class, .. }) => *class,
            _ => return Ok(()),
        };
        let mut constant = |name: &str| -> Run<Option<f32>> {
            let own = self
                .vm
                .methods(class, |n, _, flags| n == name && flags & BRIDGE == 0);
            let Some(m) = own.first() else {
                return Ok(None);
            };
            let args = m.desc.matches(';').count();
            let args = [&[renderer][..], &vec![Value::Unknown; args]].concat();
            Ok(self.vm.call(m, args)?.number())
        };
        look.flip = constant("getFlipDegrees")?.filter(|v| *v != 90.0).map(Real);
        look.glow = constant("getBlockLightLevel")?.map(|v| v as i32);
        Ok(())
    }

    /// The render state a renderer makes.
    fn state_of(&mut self, renderer: Value) -> Run<Option<Value>> {
        let Some(Object::Instance { class, .. }) = self.vm.get(renderer) else {
            return Ok(None);
        };
        let make = self.vm.methods(*class, |name, desc, flags| {
            name == "createRenderState" && desc.starts_with("()") && flags & BRIDGE == 0
        });
        let Some(make) = make.first() else {
            return Ok(None);
        };
        let state = self.vm.call(make, vec![renderer])?;
        Ok(match self.vm.get(state) {
            Some(Object::Instance { .. }) => Some(state),
            _ => None,
        })
    }

    /// Runs `m` with the state as it is and changed one condition at a time, then with all
    /// combinations of the conditions that change what is drawn: for each thing drawn its looks.
    fn probe(&mut self, m: &Member, args: &[Value], state: Value) -> Run<Vec<Vec<(When, Drawn)>>> {
        let fields = self.vm.fields(state);
        // an enum that is still null is the first one of its kind
        let mut conditions = Vec::new();
        for (field, v) in &fields {
            if let Some(c) = self.condition(field, *v)? {
                if *v == Value::Null {
                    self.vm.set_field(state, &c.field, c.values[0].1);
                }
                conditions.push(c);
            }
        }
        let usual = self.drawn(m, args)?;
        let mut matter: Vec<Condition> = Vec::new();
        for c in conditions {
            let mut changes = Vec::new();
            for (name, v) in &c.values[1..] {
                self.vm.set_field(state, &c.field, *v);
                let now = self.drawn(m, args)?;
                let differs = now
                    .iter()
                    .enumerate()
                    .any(|(i, d)| usual.get(i).is_none_or(|u| !self.same(u, d)));
                if differs {
                    changes.push((name.clone(), *v));
                }
            }
            self.vm.set_field(state, &c.field, c.values[0].1);
            if !changes.is_empty() {
                let values = [vec![c.values[0].clone()], changes].concat();
                matter.push(Condition { values, ..c });
            }
        }
        // all combinations, those with the fewest conditions first
        let mut states: Vec<Vec<usize>> = vec![Vec::new()];
        for c in &matter {
            let add = |s: &Vec<usize>| {
                let s = s.clone();
                (0..c.values.len()).map(move |i| [&s[..], &[i]].concat())
            };
            if states.len() * c.values.len() > MAX_STATES {
                break;
            }
            states = states.iter().flat_map(add).collect();
        }
        states.sort_by_key(|s| s.iter().filter(|i| **i != 0).count());
        let mut looks: Vec<Vec<(When, Drawn)>> = Vec::new();
        for s in states {
            let mut when = When::new();
            for (c, i) in matter.iter().zip(&s) {
                self.vm.set_field(state, &c.field, c.values[*i].1);
                if *i != 0 {
                    when.insert(c.name.clone(), c.values[*i].0.clone());
                }
            }
            for (i, d) in self.drawn(m, args)?.into_iter().enumerate() {
                if looks.len() <= i {
                    looks.resize(i + 1, Vec::new());
                }
                looks[i].push((when.clone(), d));
            }
        }
        for c in &matter {
            self.vm.set_field(state, &c.field, c.values[0].1);
        }
        Ok(looks)
    }

    /// The values worth trying for a field of a state: the one it has first.
    fn condition(&mut self, field: &Member, v: Value) -> Run<Option<Condition>> {
        let name = kinds::condition(&field.name);
        let Some(name) = name else {
            return Ok(None);
        };
        let values: Vec<(Is, Value)> = match (&*field.desc, v) {
            ("Z", Value::Int(v)) => vec![
                (Is::True, Value::Int(v)),
                (Is::True, Value::Int((v == 0).into())),
            ],
            ("F", v) if name == "invulnerable" => {
                vec![(Is::True, v), (Is::True, Value::Float(100.0))]
            }
            ("I", Value::Int(v)) => kinds::numbers(&field.name)
                .iter()
                .enumerate()
                .map(|(i, name)| (Is::Named((*name).to_string()), Value::Int(v + i as i32)))
                .collect(),
            (desc, v) => {
                let class = desc.strip_prefix('L').and_then(|d| d.strip_suffix(';'));
                let Some(class) = class.filter(|c| c.starts_with("net/minecraft/")) else {
                    return Ok(None);
                };
                let all = enum_constants(self.vm, class)?.unwrap_or_default();
                let mut all: Vec<(Is, Value)> = all
                    .into_iter()
                    .filter_map(|c| {
                        let name = self.vm.constant_name(c)?.to_ascii_lowercase();
                        Some((Is::Named(name), c))
                    })
                    .collect();
                if let Some(at) = all.iter().position(|c| c.1 == v) {
                    let own = all.remove(at);
                    all.insert(0, own);
                } else if *field.name == *"color" {
                    // (without a dye it has a look of its own)
                    all.insert(0, (Is::True, v));
                }
                all
            }
        };
        let field = field.name.to_string();
        Ok((values.len() > 1).then_some(Condition {
            field,
            name,
            values,
        }))
    }

    fn drawn(&mut self, m: &Member, args: &[Value]) -> Run<Vec<Drawn>> {
        self.notes.borrow_mut().drawn.clear();
        self.vm.call(m, args.to_vec())?;
        Ok(std::mem::take(&mut self.notes.borrow_mut().drawn))
    }

    fn same(&self, a: &Drawn, b: &Drawn) -> bool {
        a.texture == b.texture
            && a.draw == b.draw
            && (a.model == b.model || self.root_of(a.model) == self.root_of(b.model))
    }

    // ---- models

    /// The layer a model's parts are of.
    fn root_of(&self, model: Value) -> Option<Rc<str>> {
        let root = match self.vm.get(model)? {
            Object::Opaque { .. } => model,
            _ => self.vm.field(model, "root")?,
        };
        match self.vm.get(root)? {
            Object::Opaque { class, args } if **class == *PART => self.vm.str(*args.first()?),
            _ => None,
        }
    }

    /// A model as the page gets it, its class with it.
    fn model(&mut self, model: Value, draw: Option<&str>) -> Option<ModelUse> {
        let layer = self.root_of(model)?;
        let Some(&tree) = self.stock.out.layers.get(&*layer) else {
            self.problem(&layer, "no such model layer");
            return None;
        };
        let mut pose = "static".to_string();
        if let Some(Object::Instance { class, .. }) = self.vm.get(model) {
            pose = self.pose(*class, model);
        }
        let draw = draw.map(str::to_string).or_else(|| self.own_draw(model));
        let draw = kinds::draw(draw.as_deref().unwrap_or_default()).unwrap_or_default();
        Some(ModelUse { tree, pose, draw })
    }

    /// The name of the render type a model has when nobody says otherwise.
    fn own_draw(&mut self, model: Value) -> Option<String> {
        let make = self.vm.field(model, "renderType")?;
        draw_of(self.vm, make).or_else(|| {
            let texture = self.vm.text("").ok()?;
            let made = self.vm.apply(make, &[texture]).ok()?;
            draw_of(self.vm, made)
        })
    }

    /// Notes a model's class, its superclasses and the animations it holds.
    fn pose(&mut self, class: usize, model: Value) -> String {
        let mut line: Vec<String> = Vec::new();
        for id in self.vm.ancestors(class) {
            let name = self.vm.class_name(id);
            let base = ["/Model", "/EntityModel", "/Model$Simple"];
            if base.iter().any(|b| name.ends_with(b)) {
                break;
            }
            line.push(class_key(name, "Model"));
        }
        let Some(first) = line.first().cloned() else {
            return "static".to_string();
        };
        let mut clips = Named::new();
        for (field, v) in self.vm.fields(model) {
            let clip = self.vm.field(v, "definition");
            if let Some(Value::Ref(r)) = clip
                && let Some(name) = self.clips.get(&r)
            {
                clips.insert(snake(&field.name), name.clone());
            }
        }
        for (i, name) in line.iter().enumerate() {
            let pose = self.stock.out.poses.entry(name.clone()).or_default();
            pose.base = line.get(i + 1).cloned();
        }
        if let Some(pose) = self.stock.out.poses.get_mut(&first) {
            pose.clips.append(&mut clips);
        }
        first
    }

    /// Rules from the looks of all states; the models they need go to `models`.
    fn rules(&mut self, looks: &[(When, Drawn)], models: &mut Named<ModelUse>) -> Vec<Rule> {
        // what all have in common says when it is drawn, not how
        let mut common = looks.first().map(|l| l.0.clone()).unwrap_or_default();
        common.retain(|k, v| looks.iter().all(|(when, _)| when.get(k) == Some(v)));
        let mut rules: Vec<Rule> = Vec::new();
        for (when, d) in looks {
            let mut when = when.clone();
            when.retain(|k, _| !common.contains_key(k));
            let texture = d.texture.as_deref().filter(|t| t.contains('/'));
            let tex = texture.and_then(|t| self.stock.texture_of("a renderer", t));
            let model = self.model(d.model, d.draw.as_deref());
            let role = model.as_ref().map(|m| role(models, &when, m));
            let model = role.filter(|r| *r != usual_role(&when, models));
            // what the rules so far say of this state
            let holds = |r: &&Rule| r.when.iter().all(|(k, v)| when.get(k) == Some(v));
            let known = rules.iter().find(holds).is_some_and(|r| {
                let usual = usual_role(&when, models);
                r.tex == tex
                    && r.model.as_ref().unwrap_or(&usual) == model.as_ref().unwrap_or(&usual)
            });
            if !known {
                rules.insert(0, Rule { when, tex, model });
            }
        }
        if let Some((first, rest)) = rules.split_first()
            && rest
                .iter()
                .all(|r| r.tex == first.tex && r.model == first.model)
            && !rules.iter().any(|r| r.when.contains_key("baby"))
        {
            rules.truncate(1);
            rules[0].when.clear();
        }
        rules.retain(|r| !r.when.is_empty() || r.tex.is_some() || r.model.is_some());
        rules
    }

    /// The models a renderer has in its fields, for those that do not show them.
    fn models_of_fields(&mut self, of: Value, models: &mut Named<ModelUse>) {
        for (field, v) in self.vm.fields(of) {
            let held: Vec<(String, Value)> = match self.vm.get(v) {
                Some(Object::Map(m)) => m
                    .iter()
                    .filter_map(|(k, v)| {
                        let name = self.vm.constant_name(*k)?.to_ascii_lowercase();
                        Some((kinds::role(&name), *v))
                    })
                    .collect(),
                _ => vec![(kinds::role(&field.name), v)],
            };
            for (name, v) in held {
                self.models_in(&name, v, models);
            }
        }
    }

    /// A model, or a record of several ones: by age, or for the four pieces of armour.
    fn models_in(&mut self, name: &str, v: Value, models: &mut Named<ModelUse>) {
        if let Some(model) = self.model(v, None) {
            models.entry(name.to_string()).or_insert(model);
            return;
        }
        let is_set = match self.vm.get(v) {
            Some(Object::Instance { class, .. }) => {
                let name = self.vm.class_name(*class);
                name.ends_with("/ArmorModelSet") || name.ends_with("ModelPair")
            }
            _ => false,
        };
        if !is_set {
            return;
        }
        for (field, v) in self.vm.fields(v) {
            let inner = kinds::role(&field.name);
            let name = match (name, &*inner) {
                ("adult" | "", inner) => inner.to_string(),
                (name, "adult") => name.to_string(),
                (name, inner) => format!("{name}_{inner}"),
            };
            if let Some(model) = self.model(v, None) {
                models.entry(name).or_insert(model);
            }
        }
    }

    /// The scale a renderer always gives its model.
    fn note_scale(
        &mut self,
        renderer: Value,
        state: Value,
        class: usize,
        look: &mut EntityLook,
    ) -> Run<()> {
        let scale = self.vm.methods(class, |name, _, flags| {
            name == "scale" && flags & BRIDGE == 0
        });
        let Some(scale) = scale.first() else {
            return Ok(());
        };
        self.notes.borrow_mut().scales.clear();
        self.vm.call(scale, vec![renderer, state, Value::Unknown])?;
        let scales = std::mem::take(&mut self.notes.borrow_mut().scales);
        let all = scales
            .iter()
            .fold([1.0; 3], |a, s| [a[0] * s[0], a[1] * s[1], a[2] * s[2]]);
        if all[0] == all[1] && all[1] == all[2] && all[0] != 1.0 && all[0].is_finite() {
            look.scale = Some(Real(all[0]));
        }
        Ok(())
    }

    // ---- what is drawn over a body

    fn extra(&mut self, layer: Value, state: Value) -> Run<Option<Extra>> {
        let Some(Object::Instance { class, .. }) = self.vm.get(layer) else {
            return Ok(None);
        };
        let class = *class;
        // (a class without a name of its own: what it extends)
        let named = |id: &usize| self.vm.class_name(*id).ends_with("Layer");
        let named = self.vm.ancestors(class).find(named).unwrap_or(class);
        let name = class_key(self.vm.class_name(named), "Layer");
        let mut extra = Extra {
            kind: kinds::extra(&name).to_string(),
            ..Extra::default()
        };
        self.notes.borrow_mut().slot = None;
        let submit = self.vm.methods(class, |name, desc, flags| {
            name == "submit" && desc.contains("PoseStack;") && flags & BRIDGE == 0
        });
        let mut looks = Vec::new();
        if name == "living_entity_emissive" {
            looks = self.emissive(layer, state)?;
        } else if let Some(submit) = submit.first() {
            let unknown = Value::Unknown;
            let zero = Value::Float(0.0);
            let args = [layer, unknown, unknown, unknown, state, zero, zero];
            looks = self.probe(submit, &args, state)?;
        }
        let parent = self.parent_of(layer);
        for passes in looks {
            let own: Vec<bool> = passes
                .iter()
                .map(|(_, d)| self.root_of(d.model) != parent)
                .collect();
            let mut models = Named::new();
            let mut rules = self.rules(&passes, &mut models);
            if own.contains(&true) {
                extra.models.append(&mut models);
            } else {
                extra.draw = models.values().next().map(|m| m.draw).or(extra.draw);
                rules.iter_mut().for_each(|r| r.model = None);
            }
            // (some draw the same twice: a parrot on each shoulder)
            rules.retain(|r| r.tex.is_some() && !extra.rules.contains(r));
            extra.rules.append(&mut rules);
        }
        let slot = self.notes.borrow_mut().slot.take();
        let slot = slot.or_else(|| self.vm.field(layer, "layer"));
        let slot = slot.and_then(|v| self.vm.constant_name(v));
        extra.slot = slot.map(|s| s.to_ascii_lowercase());
        if extra.models.is_empty() {
            self.models_of_fields(layer, &mut extra.models);
        }
        if extra.rules.is_empty() {
            let key = kinds::map_key(&extra.kind);
            extra.rules = self.stock.textures_of(self.vm, class, key)?;
        }
        if extra.slot.is_some() || ["armor", "wings"].contains(&&*extra.kind) {
            // (worn things are cut out, whatever their model says)
            extra
                .models
                .values_mut()
                .for_each(|m| m.draw = Draw::Cutout);
        }
        Ok(Some(extra))
    }

    /// The layer of the renderer's own model.
    fn parent_of(&self, layer: Value) -> Option<Rc<str>> {
        let renderer = self.vm.field(layer, "renderer")?;
        self.root_of(self.vm.field(renderer, "model")?)
    }

    /// An emissive layer may be dark at the moment: what it would draw.
    fn emissive(&mut self, layer: Value, state: Value) -> Run<Vec<Vec<(When, Drawn)>>> {
        let field = |vm: &Vm<'_>, name| vm.field(layer, name).unwrap_or(Value::Null);
        let provider = field(self.vm, "textureProvider");
        let model = field(self.vm, "model");
        let kind = field(self.vm, "bufferProvider");
        let mut looks = Vec::new();
        let fields = self.vm.fields(state);
        let mut conditions = Vec::new();
        for (f, v) in fields {
            conditions.extend(self.condition(&f, v)?);
        }
        let usual = self.vm.apply(provider, &[state])?;
        let usual = self.vm.str(usual);
        let mut push = |vm: &Vm<'_>, when, texture: Option<Rc<str>>| {
            let draw = draw_of(vm, kind);
            looks.push((
                when,
                Drawn {
                    model,
                    draw,
                    texture,
                },
            ));
        };
        push(self.vm, When::new(), usual.clone());
        for c in conditions {
            for (name, v) in &c.values[1..] {
                self.vm.set_field(state, &c.field, *v);
                let texture = self.vm.apply(provider, &[state])?;
                let texture = self.vm.str(texture);
                if texture.is_some() && texture != usual {
                    let when = When::from([(c.name.clone(), name.clone())]);
                    push(self.vm, when, texture);
                }
            }
            self.vm.set_field(state, &c.field, c.values[0].1);
        }
        Ok(vec![looks])
    }
}

/// Bridge or synthetic: what the compiler added.
const BRIDGE: u16 = 0x1040;

/// A field of a render state that may change what is drawn.
#[derive(Debug, Clone)]
struct Condition {
    field: String,
    /// The page's name for it.
    name: String,
    /// The usual value first.
    values: Vec<(Is, Value)>,
}

/// What a rule without `model` means.
fn usual_role(when: &When, models: &Named<ModelUse>) -> String {
    let baby = when.contains_key("baby") && models.contains_key("baby");
    if baby { "baby" } else { "adult" }.to_string()
}

/// The name of a model among `models`, which gets it when it is new.
fn role(models: &mut Named<ModelUse>, when: &When, model: &ModelUse) -> String {
    let usual = usual_role(when, models);
    if models.get(&usual) == Some(model) {
        return usual;
    }
    if let Some((name, _)) = models.iter().find(|(_, m)| *m == model) {
        return name.clone();
    }
    let mut parts: Vec<&str> = Vec::new();
    let size = model.pose.rsplit('_').next();
    if let Some(size @ ("small" | "large")) = size {
        // (tropical fish: many patterns, two models)
        parts.push(size);
    }
    let nameless = parts.is_empty() && !models.is_empty();
    for (key, v) in when.iter().filter(|_| nameless) {
        if key != "baby" {
            parts.push(match v {
                Is::True => key,
                Is::Named(name) => name,
            });
        }
    }
    if when.contains_key("baby") {
        parts.push("baby");
    }
    let name = match parts.is_empty() {
        true => "adult".to_string(),
        false => parts.join("_"),
    };
    models.insert(name.clone(), model.clone());
    name
}

/// The name of the render type a function makes from a texture.
fn draw_of(vm: &Vm<'_>, v: Value) -> Option<String> {
    match vm.get(v)? {
        Object::Lambda(l) if *l.target.owner == *RENDER_TYPES => Some(l.target.name.to_string()),
        Object::Opaque { class, args } if **class == *RENDER_TYPE => {
            vm.str(*args.first()?).map(|t| t.to_string())
        }
        _ => None,
    }
}

/// The texture of a render type, an identifier or a sprite.
fn texture_of(vm: &Vm<'_>, v: Value) -> Option<Rc<str>> {
    match vm.get(v)? {
        Object::Text(t) => Some(Rc::clone(t)),
        Object::Opaque { class, args } if **class == *RENDER_TYPE => vm.str(*args.get(1)?),
        Object::Instance { .. } => vm.str(vm.field(v, "texture")?),
        _ => None,
    }
}

/// Puts the names of layers in the place of baked models, and notes what is drawn.
fn hooks(vm: &mut Vm<'_>, notes: &Rc<RefCell<Notes>>) {
    vm.hook("bakeLayer", |vm, _, args| {
        let name = args.last().and_then(|l| layer_name(vm, *l));
        let Some(name) = name else { return Ok(None) };
        let (layer, path) = (vm.text(&name)?, vm.text("")?);
        let part = vm.add(Object::Opaque {
            class: PART.into(),
            args: vec![layer, path],
        })?;
        Ok(Some(part))
    });
    vm.hook_class(
        "net/minecraft/client/model/geom/ModelPart",
        |vm, m, args| {
            let layer = args.first().and_then(|p| match vm.get(*p)? {
                Object::Opaque { class, args } if **class == *PART => args.first().copied(),
                _ => None,
            });
            Ok(match (&*m.name, layer, args.get(1)) {
                ("getChild", Some(layer), Some(name)) => Some(vm.add(Object::Opaque {
                    class: PART.into(),
                    args: vec![layer, *name],
                })?),
                ("hasChild", ..) => Some(Value::Int(1)),
                ("getAllParts", ..) => Some(vm.add(Object::List(Vec::new()))?),
                _ => None,
            })
        },
    );
    // (only the pose of a moment)
    vm.hook("setupAnim", |_, _, _| Ok(Some(Value::Null)));
    vm.hook_class(RENDER_TYPES, |vm, m, args| {
        let name = vm.text(&m.name)?;
        let texture = args.first().copied().unwrap_or(Value::Null);
        let args = vec![name, texture];
        let class = RENDER_TYPE.into();
        vm.add(Object::Opaque { class, args }).map(Some)
    });
    let note = Rc::clone(notes);
    vm.hook_class(POSE_STACK, move |_, m, args| {
        if *m.name == *"scale"
            && let [_, x, y, z] = args
            && let (Some(x), Some(y), Some(z)) = (x.number(), y.number(), z.number())
        {
            note.borrow_mut().scales.push([x, y, z]);
        }
        Ok(None)
    });
    for name in ["submitModel", "submitModelPart"] {
        let note = Rc::clone(notes);
        vm.hook(name, move |vm, _, args| {
            let Some(&model) = args.get(1) else {
                return Ok(None);
            };
            // its render type, or a texture for the model's own one, or a sprite (the state, which
            // comes before the pose, may hold textures as well)
            let rest = args.iter().skip(3);
            let kind = rest.clone().find(|v| draw_of(vm, **v).is_some());
            let texture = rest.clone().find_map(|v| texture_of(vm, *v));
            note.borrow_mut().drawn.push(Drawn {
                model,
                draw: kind.and_then(|v| draw_of(vm, *v)),
                texture,
            });
            Ok(Some(Value::Null))
        });
    }
    let note = Rc::clone(notes);
    vm.hook("renderLayers", move |_, _, args| {
        note.borrow_mut().slot = args.get(1).copied();
        Ok(Some(Value::Int(0)))
    });
    let note = Rc::clone(notes);
    vm.hook("register", move |vm, m, args| {
        if *m.owner != *RENDERERS {
            return Ok(None);
        }
        let name = args.iter().find_map(|v| match vm.get(*v)? {
            Object::Symbol { name, .. } => Some(name.to_ascii_lowercase()),
            _ => None,
        });
        if let (Some(name), Some(make)) = (name, args.last()) {
            note.borrow_mut().renderers.push((name, *make));
        }
        Ok(Some(Value::Null))
    });
}

/// `cow#main` from a ModelLayerLocation.
fn layer_name(vm: &Vm<'_>, location: Value) -> Option<String> {
    let model = vm.str(vm.field(location, "model")?)?;
    let layer = vm.str(vm.field(location, "layer")?)?;
    let model = model.strip_prefix("minecraft:").unwrap_or(&model);
    Some(format!("{model}#{layer}"))
}

// ---- tables

fn reals<const N: usize>(vm: &Vm<'_>, v: Value, names: [&str; N]) -> Option<[Real; N]> {
    let mut out = [Real(0.0); N];
    for (place, name) in out.iter_mut().zip(names) {
        *place = Real(vm.field(v, name)?.number()?);
    }
    Some(out)
}

/// A LayerDefinition; `None` when a number of it is not known.
fn tree(vm: &Vm<'_>, layer: Value) -> Option<Tree> {
    let material = vm.field(layer, "material")?;
    let [w, h] = reals(vm, material, ["xTexSize", "yTexSize"])?;
    let mut tree = Tree {
        size: [w.0 as u32, h.0 as u32],
        parts: Vec::new(),
    };
    let root = vm.field(vm.field(layer, "mesh")?, "root")?;
    part(vm, root, "", None, &mut tree.parts, 0)?;
    Some(tree)
}

fn part(
    vm: &Vm<'_>,
    v: Value,
    name: &str,
    parent: Option<usize>,
    out: &mut Vec<Part>,
    depth: usize,
) -> Option<()> {
    if depth > 32 || out.len() > 4096 {
        return None;
    }
    let pose = vm.field(v, "partPose")?;
    let mut part = Part::new(name, parent);
    part.at = reals(vm, pose, ["x", "y", "z"])?;
    part.rot = reals(vm, pose, ["xRot", "yRot", "zRot"])?;
    part.scale = reals(vm, pose, ["xScale", "yScale", "zScale"])?;
    for c in vm.elements(vm.field(v, "cubes")?)? {
        part.cubes.push(cube(vm, c)?);
    }
    let me = out.len();
    out.push(part);
    let Object::Map(children) = vm.get(vm.field(v, "children")?)? else {
        return None;
    };
    let mut children: Vec<(Rc<str>, Value)> = children
        .iter()
        .map(|(k, v)| Some((vm.str(*k)?, *v)))
        .collect::<Option<_>>()?;
    children.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, child) in children {
        self::part(vm, child, &name, Some(me), out, depth + 1)?;
    }
    Some(())
}

fn cube(vm: &Vm<'_>, v: Value) -> Option<Cube> {
    let grow = vm.field(v, "grow")?;
    let mut sides = 0;
    for side in vm.elements(vm.field(v, "visibleFaces")?)? {
        let Object::Instance { constant, .. } = vm.get(side)? else {
            return None;
        };
        sides |= 1u8.checked_shl(constant.as_ref()?.1.try_into().ok()?)?;
    }
    Some(Cube {
        uv: reals(vm, vm.field(v, "texCoord")?, ["u", "v"])?,
        from: vec3(vector(vm, vm.field(v, "origin")?)?),
        size: vec3(vector(vm, vm.field(v, "dimensions")?)?),
        grow: reals(vm, grow, ["growX", "growY", "growZ"])?,
        mirror: vm.field(v, "mirror")?.int()? != 0,
        uv_scale: reals(vm, vm.field(v, "texScale")?, ["u", "v"])?,
        sides,
    })
}

/// An AnimationDefinition; `None` when something of it is not known.
fn clip(vm: &Vm<'_>, v: Value) -> Option<Clip> {
    let mut parts = Named::new();
    let Object::Map(bones) = vm.get(vm.field(v, "boneAnimations")?)? else {
        return None;
    };
    for (name, channels) in bones {
        let mut list = Vec::new();
        for c in vm.elements(*channels)? {
            list.push(channel(vm, c)?);
        }
        parts.insert(vm.str(*name)?.to_string(), list);
    }
    Some(Clip {
        length: Real(vm.field(v, "lengthInSeconds")?.number()?),
        looping: vm.field(v, "looping")?.int()? != 0,
        parts,
    })
}

fn channel(vm: &Vm<'_>, v: Value) -> Option<Channel> {
    // the method of ModelPart it calls, and the one that interpolates, are lambdas: by their names
    let Object::Lambda(target) = vm.get(vm.field(v, "target")?)? else {
        return None;
    };
    let of = match &*target.target.name {
        "offsetPos" => "at",
        "offsetRotation" => "rot",
        "offsetScale" => "scale",
        _ => return None,
    };
    let mut frames = Vec::new();
    for k in vm.elements(vm.field(v, "keyframes")?)? {
        let value = |name| Some(vec3(vector(vm, vm.field(k, name)?)?));
        let (pre, v) = (value("preTarget"), value("postTarget"));
        let v = v.or_else(|| value("target"))?;
        frames.push(Keyframe {
            t: Real(vm.field(k, "timestamp")?.number()?),
            v,
            pre: pre.filter(|p| *p != v),
            smooth: smooth(vm, vm.field(k, "interpolation")?)?,
        });
    }
    Some(Channel { of, frames })
}

/// Whether an interpolation is the smooth one: the two are static lambdas of one class, made in order.
fn smooth(vm: &Vm<'_>, v: Value) -> Option<bool> {
    let Object::Lambda(l) = vm.get(v)? else {
        return None;
    };
    let id = vm
        .classes
        .iter()
        .position(|c| c.file.name == l.target.owner)?;
    let fields = vm.started_statics(id);
    let field = fields.iter().find(|(_, _, field)| *field == v)?;
    match &*field.0 {
        "LINEAR" => Some(false),
        "CATMULLROM" => Some(true),
        _ => None,
    }
}
