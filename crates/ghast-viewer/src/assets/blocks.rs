//! Blockstates and block models of a client jar, resolved for the page: which models each state draws,
//! with parents, texture variables, default UVs and the alpha class of every face worked out.
//!
//! The version differences live here, so that the page sees one kind of model: 1.8.9's default UVs, ambient
//! occlusion from the last parent (before 26.x) or the nearest one, rotations about one axis or three.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::Hash;
use std::io::Result;
use std::rc::Rc;

use ghast_data::render::RenderLayer;
use serde_json::Value;

use super::data::*;
use super::jar::Zip;
use super::rules;
use super::states::{BlockStates, StateInfo, States};
use super::textures::Textures;
use super::versions::{AssetVersion, Family};

const PREFIX: &str = "assets/minecraft/";
/// Longer parent chains are loops.
const MAX_PARENTS: usize = 32;
/// More key combinations than any multipart file of 1.12.2 needs (81, redstone).
const MAX_KEYS: usize = 1024;

/// Visual 0 draws nothing, visual 1 is the missing model.
const MISSING: usize = 1;

/// The properties the conditions of each multipart file read.
type PropsRead = HashMap<String, Vec<String>>;

/// What was not as expected in the jar; empty for the jars of the known versions.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Problems {
    /// States no variant matches, or more than one, and blocks without a blockstates file.
    pub states: Vec<String>,
    pub models: Vec<String>,
    pub textures: Vec<String>,
}

impl Problems {
    #[must_use]
    pub fn len(&self) -> usize {
        self.states.len() + self.models.len() + self.textures.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A version's blocks. [`Blocks::textures`] is still empty: see [`Textures::pack`].
#[derive(Debug)]
pub struct Resolved {
    pub blocks: Blocks,
    pub states: StateTable,
    pub textures: Textures,
    pub problems: Problems,
}

/// Distinct values, numbered as they come.
#[derive(Debug)]
struct Interner<T> {
    list: Vec<T>,
    index: HashMap<T, usize>,
}

impl<T: Clone + Eq + Hash> Interner<T> {
    fn new(first: impl IntoIterator<Item = T>) -> Self {
        let mut all = Interner {
            list: Vec::new(),
            index: HashMap::new(),
        };
        for v in first {
            all.list.push(v.clone());
            all.index.entry(v).or_insert(all.list.len() - 1);
        }
        all
    }

    fn id(&mut self, v: T) -> usize {
        if let Some(&i) = self.index.get(&v) {
            return i;
        }
        self.list.push(v.clone());
        self.index.insert(v, self.list.len() - 1);
        self.list.len() - 1
    }
}

fn path(name: &str) -> &str {
    name.strip_prefix("minecraft:").unwrap_or(name)
}

fn numbers<const N: usize>(v: &Value) -> Option<[f64; N]> {
    let list: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    list.try_into().ok()
}

fn direction(name: &str) -> Option<usize> {
    DIRS.iter().position(|d| *d == name)
}

/// Degrees as the page has them: 0, 90, 180 or 270.
fn turn(v: &Value) -> u16 {
    v.as_i64().unwrap_or(0).rem_euclid(360) as u16
}

// ---- blockstates files -------------------------------------------------------------------------

/// A condition of a multipart case.
#[derive(Debug, Clone, PartialEq)]
enum When {
    All(Vec<When>),
    Any(Vec<When>),
    /// The property has one of these values, or with `true` any but this one.
    Is(String, Vec<(String, bool)>),
}

impl When {
    fn parse(v: &Value) -> When {
        let list = |v: &Value| -> Vec<When> {
            v.as_array()
                .into_iter()
                .flatten()
                .map(When::parse)
                .collect()
        };
        let mut all = Vec::new();
        for (key, v) in v.as_object().into_iter().flatten() {
            all.push(match key.as_str() {
                "OR" => When::Any(list(v)),
                "AND" => When::All(list(v)),
                _ => {
                    // (1.12.2 has bare booleans)
                    let text = v.as_str().map_or_else(|| v.to_string(), str::to_string);
                    let term = |t: &str| match t.strip_prefix('!') {
                        Some(t) => (t.to_string(), true),
                        None => (t.to_string(), false),
                    };
                    When::Is(key.clone(), text.split('|').map(term).collect())
                }
            });
        }
        match all.len() {
            1 => all.remove(0),
            _ => When::All(all),
        }
    }

    /// Whether it holds for a state with these property values.
    fn holds<'a>(&self, value: &dyn Fn(&str) -> Option<&'a str>) -> bool {
        match self {
            When::All(l) => l.iter().all(|w| w.holds(value)),
            When::Any(l) => l.iter().any(|w| w.holds(value)),
            When::Is(name, terms) => {
                value(name).is_some_and(|v| terms.iter().any(|(t, not)| (t == v) != *not))
            }
        }
    }

    /// The properties it reads, with the values it names.
    fn names(&self, out: &mut BTreeMap<String, BTreeSet<String>>) {
        match self {
            When::All(l) | When::Any(l) => l.iter().for_each(|w| w.names(out)),
            When::Is(name, terms) => {
                let values = out.entry(name.clone()).or_default();
                values.extend(terms.iter().map(|t| t.0.clone()));
            }
        }
    }
}

/// A blockstates file with its models resolved.
#[derive(Debug)]
enum Definition {
    /// Key and visual.
    Variants(Vec<(String, usize)>),
    Multipart(Vec<(Option<When>, Part)>),
}

/// `a=b,c=d` as pairs (`normal` and the empty key: none).
fn pairs(key: &str) -> impl Iterator<Item = (&str, &str)> {
    key.split(',').filter_map(|p| p.split_once('='))
}

/// Reads and joins the models of a jar. The items have one of their own, with their own textures.
pub(super) struct Resolver<'a> {
    pub(super) zip: &'a mut Zip,
    v: &'static AssetVersion,
    pub(super) textures: Textures,
    json: HashMap<String, Option<Rc<Value>>>,
    models: Vec<Model>,
    model_index: HashMap<String, usize>,
    refs: Interner<ModelRef>,
    visuals: Interner<Visual>,
    pub(super) problems: Problems,
}

/// A texture variable of a model.
#[derive(Debug, Clone)]
pub(super) enum Slot {
    /// What another variable stands for.
    Same(String),
    Texture {
        name: String,
        translucent: bool,
    },
}

/// The texture variables of a model and its parents.
pub(super) type Slots<'m> = HashMap<&'m str, Slot>;

/// Joins the variables of a model with its parents' (nearest first): the nearest one counts.
pub(super) fn slots(chain: &[Rc<Value>]) -> Slots<'_> {
    let mut slots = Slots::new();
    for m in chain.iter().rev() {
        for (k, v) in m["textures"].as_object().into_iter().flatten() {
            if let Some(s) = Slot::parse(v) {
                slots.insert(k, s);
            }
        }
    }
    slots
}

impl Slot {
    fn parse(v: &Value) -> Option<Slot> {
        let (name, translucent) = match v {
            Value::String(s) => (s.as_str(), false),
            _ => (v["sprite"].as_str()?, v["force_translucent"] == true),
        };
        Some(match name.strip_prefix('#') {
            Some(other) => Slot::Same(other.to_string()),
            None => Slot::Texture {
                name: path(name).to_string(),
                translucent,
            },
        })
    }
}

impl<'a> Resolver<'a> {
    /// One that has only the missing texture, model and visuals.
    pub(super) fn new(zip: &'a mut Zip, v: &'static AssetVersion) -> Self {
        let missing = ModelRef {
            model: 0,
            x: 0,
            y: 0,
            z: 0,
            uvlock: false,
        };
        Resolver {
            zip,
            v,
            textures: Textures::new(v),
            json: HashMap::new(),
            models: vec![missing_model()],
            model_index: HashMap::new(),
            refs: Interner::new([missing]),
            visuals: Interner::new([vec![], vec![Part::One(0)]]),
            problems: Problems::default(),
        }
    }
}

impl Resolver<'_> {
    /// A JSON file by its path below `assets/minecraft/`, without the extension.
    pub(super) fn read(&mut self, file: &str) -> Result<Option<Value>> {
        let bytes = self.zip.read(&format!("{PREFIX}{file}.json"))?;
        // (a file that does not parse is one that is not there)
        Ok(bytes.and_then(|b| serde_json::from_slice(&b).ok()))
    }

    /// The file of a model (`block/stone`), read once.
    pub(super) fn model_json(&mut self, name: &str) -> Result<Option<Rc<Value>>> {
        if let Some(m) = self.json.get(name) {
            return Ok(m.clone());
        }
        let m = self.read(&format!("models/{name}"))?.map(Rc::new);
        self.json.insert(name.to_string(), m.clone());
        Ok(m)
    }

    /// The files of a model and its parents, nearest first; empty when there is none of that name.
    pub(super) fn chain(&mut self, name: &str) -> Result<Vec<Rc<Value>>> {
        let mut chain: Vec<Rc<Value>> = Vec::new();
        let mut next = Some(name.to_string());
        while let Some(n) = next.take()
            && chain.len() < MAX_PARENTS
        {
            let Some(m) = self.model_json(&n)? else {
                // (`builtin/…` parents have nothing to read)
                if !n.starts_with("builtin/") {
                    self.problems.models.push(format!("{name}: no model {n}"));
                }
                break;
            };
            next = m["parent"].as_str().map(|p| path(p).to_string());
            chain.push(m);
        }
        Ok(chain)
    }

    /// The index of a model (`block/stone`), 0 when there is none of that name.
    fn model(&mut self, name: &str) -> Result<usize> {
        if let Some(&i) = self.model_index.get(name) {
            return Ok(i);
        }
        let chain = self.chain(name)?;
        let i = if chain.is_empty() {
            0
        } else {
            let model = self.flatten(name, &chain)?;
            self.models.push(model);
            self.models.len() - 1
        };
        self.model_index.insert(name.to_string(), i);
        Ok(i)
    }

    /// Joins a model with its parents (nearest first). `name` is for the list of problems.
    pub(super) fn flatten(&mut self, name: &str, chain: &[Rc<Value>]) -> Result<Model> {
        let slots = slots(chain);
        let modern = self.v.family == Family::Modern;
        let ao = |m: &Rc<Value>| m["ambientocclusion"].as_bool();
        let ao = if modern {
            chain.iter().find_map(ao)
        } else {
            chain.last().and_then(ao)
        };
        let elements = chain.iter().find_map(|m| {
            let list = m["elements"].as_array()?;
            (modern || !list.is_empty()).then_some(list)
        });
        let mut out = Model {
            ao: ao != Some(false),
            particle: None,
            elements: Vec::new(),
        };
        for e in elements.into_iter().flatten() {
            match self.element(name, e, &slots)? {
                Some(e) => out.elements.push(e),
                None => self.problems.models.push(format!("{name}: a bad element")),
            }
        }
        if slots.contains_key("particle") {
            out.particle = Some(self.texture(name, "particle", &slots)?.0);
        }
        Ok(out)
    }

    /// The texture a variable stands for (0: none), and whether it is blended in any case.
    pub(super) fn texture(
        &mut self,
        model: &str,
        variable: &str,
        slots: &Slots<'_>,
    ) -> Result<(usize, bool)> {
        let mut at = variable.strip_prefix('#').unwrap_or(variable);
        for _ in 0..MAX_PARENTS {
            match slots.get(at) {
                Some(Slot::Same(other)) => at = other,
                Some(Slot::Texture { name, translucent }) => {
                    return Ok((self.textures.get(self.zip, name)?, *translucent));
                }
                None => break,
            }
        }
        let text = format!("{model}: #{variable} is no texture");
        self.problems.textures.push(text);
        Ok((0, false))
    }

    /// `None`: not a usable element.
    fn element(&mut self, model: &str, e: &Value, slots: &Slots<'_>) -> Result<Option<Element>> {
        let (Some(from), Some(to)) = (numbers::<3>(&e["from"]), numbers::<3>(&e["to"])) else {
            return Ok(None);
        };
        let rot = e.get("rotation").and_then(|r| {
            let axis = |k: &str| r[k].as_f64().unwrap_or(0.0);
            let angles = match r["axis"].as_str() {
                Some("x") => [axis("angle"), 0.0, 0.0],
                Some("y") => [0.0, axis("angle"), 0.0],
                Some("z") => [0.0, 0.0, axis("angle")],
                _ => [axis("x"), axis("y"), axis("z")],
            };
            (angles != [0.0; 3]).then(|| ElementRotation {
                origin: numbers(&r["origin"]).unwrap_or([8.0; 3]).map(Num),
                angles: angles.map(Num),
                rescale: r["rescale"] == true,
            })
        });
        let shade_as = e["shade_direction_override"].as_str().and_then(direction);
        let mut faces = Faces::default();
        for (name, f) in e["faces"].as_object().into_iter().flatten() {
            let Some(d) = direction(name) else { continue };
            // a flat element has only the two faces that look along its flat side
            let flat = |axis: usize| from[axis] == to[axis];
            let own = [1, 2, 0][d / 2];
            if (0..3).any(|axis| axis != own && flat(axis)) {
                continue;
            }
            let uv = numbers(&f["uv"]).unwrap_or_else(|| self.default_uv(d, from, to));
            let variable = f["texture"].as_str().unwrap_or_default();
            let (tex, translucent) = self.texture(model, variable, slots)?;
            faces.0[d] = Some(Face {
                uv: uv.map(Num),
                tex,
                rot: turn(&f["rotation"]),
                cull: f["cullface"].as_str().and_then(direction).map(|d| DIRS[d]),
                tint: f["tintindex"].as_u64().map(|t| t as u8),
                layer: if translucent {
                    Alpha::Translucent
                } else {
                    self.textures.alpha_of(tex, uv)
                },
            });
        }
        Ok(Some(Element {
            from: from.map(Num),
            to: to.map(Num),
            rot,
            shade: e["shade"] != false,
            shade_as: shade_as.map(|d| DIRS[d]),
            glow: e["light_emission"].as_u64().unwrap_or(0).min(15) as u8,
            faces,
        }))
    }

    /// The part of the texture a face without `uv` shows: where it is in the block.
    fn default_uv(&self, d: usize, from: [f64; 3], to: [f64; 3]) -> [f64; 4] {
        let ([x0, y0, z0], [x1, y1, z1]) = (from, to);
        let (top, bottom) = (16.0 - y1, 16.0 - y0);
        match (DIRS[d], self.v.id) {
            // 1.8.9 does not mirror opposite sides
            ("down", "1.8.9") | ("up", _) => [x0, z0, x1, z1],
            ("down", _) => [x0, 16.0 - z1, x1, 16.0 - z0],
            ("north", "1.8.9") | ("south", _) => [x0, top, x1, bottom],
            ("north", _) => [16.0 - x1, top, 16.0 - x0, bottom],
            ("east", "1.8.9") | ("west", _) => [z0, top, z1, bottom],
            _ => [16.0 - z1, top, 16.0 - z0, bottom],
        }
    }

    /// A model reference, or a weighted list of them.
    fn part(&mut self, v: &Value) -> Result<Part> {
        let mut one = |v: &Value| -> Result<usize> {
            let name = path(v["model"].as_str().unwrap_or_default());
            // (the legacy files leave the folder out)
            let model = match self.v.family {
                Family::Legacy => self.model(&format!("block/{name}"))?,
                _ => self.model(name)?,
            };
            let [x, y, z] = ["x", "y", "z"].map(|k| turn(&v[k]));
            Ok(self.refs.id(ModelRef {
                model,
                x,
                y,
                z,
                uvlock: v["uvlock"] == true && (x, y, z) != (0, 0, 0),
            }))
        };
        Ok(match v.as_array().map(Vec::as_slice) {
            None => Part::One(one(v)?),
            Some([v]) => Part::One(one(v)?),
            Some(list) => {
                let weight = |v: &Value| v["weight"].as_u64().unwrap_or(1) as u32;
                let refs = list.iter().map(|v| Ok((one(v)?, weight(v))));
                Part::Choice(refs.collect::<Result<_>>()?)
            }
        })
    }

    /// A blockstates file; `None`: there is none, or it is none.
    fn definition(&mut self, file: &str) -> Result<Option<Definition>> {
        let Some(json) = self.read(&format!("blockstates/{file}"))? else {
            return Ok(None);
        };
        if let Some(variants) = json["variants"].as_object() {
            let mut out = Vec::with_capacity(variants.len());
            for (key, v) in variants {
                let part = self.part(v)?;
                out.push((key.clone(), self.visuals.id(vec![part])));
            }
            return Ok(Some(Definition::Variants(out)));
        }
        let Some(cases) = json["multipart"].as_array() else {
            return Ok(None);
        };
        let mut out = Vec::with_capacity(cases.len());
        for c in cases {
            out.push((c.get("when").map(When::parse), self.part(&c["apply"])?));
        }
        Ok(Some(Definition::Multipart(out)))
    }

    fn cases(&mut self, cases: &[(Option<When>, Part)], holds: impl Fn(&When) -> bool) -> usize {
        let drawn = |(when, part): &(Option<When>, Part)| {
            when.as_ref().is_none_or(&holds).then(|| part.clone())
        };
        self.visuals.id(cases.iter().filter_map(drawn).collect())
    }

    /// The visuals of a block's states, and whether they come from a multipart file.
    fn block(&mut self, b: &BlockStates) -> Result<(Vec<usize>, bool)> {
        let Some(file) = self.definition(b.name)? else {
            let text = format!("{}: no blockstates file", b.name);
            self.problems.states.push(text);
            return Ok((vec![MISSING; b.count as usize], false));
        };
        // the value of each property (by index) in a state
        let values = |mut i: usize| -> Vec<usize> {
            let mut out = vec![0; b.props.len()];
            for (p, (_, values)) in b.props.iter().enumerate().rev() {
                out[p] = i % values.len();
                i /= values.len();
            }
            out
        };
        let mut out = Vec::with_capacity(b.count as usize);
        match &file {
            Definition::Variants(list) => {
                let mut wanted = Vec::with_capacity(list.len());
                for (key, visual) in list {
                    let known = pairs(key).map(|(name, value)| {
                        let p = b.props.iter().position(|p| p.0 == name)?;
                        Some((p, b.props[p].1.iter().position(|v| *v == value)?))
                    });
                    match known.collect::<Option<Vec<_>>>() {
                        Some(known) => wanted.push((known, *visual)),
                        None => {
                            let text = format!("{}: no state is {key}", b.name);
                            self.problems.states.push(text);
                        }
                    }
                }
                for i in 0..b.count as usize {
                    let state = values(i);
                    let mut fit = wanted
                        .iter()
                        .filter(|(known, _)| known.iter().all(|(p, v)| state[*p] == *v));
                    let first = fit.next().map(|w| w.1);
                    if first.is_none() || fit.next().is_some() {
                        let text = format!("{}: state {i} has no single variant", b.name);
                        self.problems.states.push(text);
                    }
                    out.push(first.unwrap_or(MISSING));
                }
            }
            Definition::Multipart(cases) => {
                for i in 0..b.count as usize {
                    let state = values(i);
                    let value = |name: &str| -> Option<&'static str> {
                        let p = b.props.iter().position(|p| p.0 == name)?;
                        Some(b.props[p].1[state[p]])
                    };
                    out.push(self.cases(cases, |w| w.holds(&value)));
                }
            }
        }
        Ok((out, matches!(file, Definition::Multipart(_))))
    }

    /// Every blockstates file with the visual of every key; the multipart ones with the properties
    /// their conditions read.
    fn legacy_files(&mut self) -> Result<(LegacyFiles, PropsRead)> {
        let folder = format!("{PREFIX}blockstates/");
        let name = |n: &str| Some(n.strip_prefix(&folder)?.strip_suffix(".json")?.to_string());
        let names: BTreeSet<String> = self.zip.names().filter_map(name).collect();
        let (mut files, mut read) = (BTreeMap::new(), HashMap::new());
        for file in names {
            match self.definition(&file)? {
                None => {
                    let text = format!("{file}: not a blockstates file");
                    self.problems.states.push(text);
                }
                Some(Definition::Variants(list)) => {
                    files.insert(file, list.into_iter().collect());
                }
                Some(Definition::Multipart(cases)) => {
                    let mut props = BTreeMap::new();
                    for w in cases.iter().filter_map(|c| c.0.as_ref()) {
                        w.names(&mut props);
                    }
                    let mut keys = vec![Vec::new()];
                    for (name, values) in &mut props {
                        if values.iter().all(|v| v == "true" || v == "false") {
                            values.extend(["true".to_string(), "false".to_string()]);
                        }
                        let with = |k: &Vec<(String, String)>| {
                            let k = k.clone();
                            let pair = |v: &String| (name.clone(), v.clone());
                            values
                                .iter()
                                .map(pair)
                                .map(move |p| k.iter().cloned().chain([p]).collect())
                                .collect::<Vec<Vec<_>>>()
                        };
                        keys = keys.iter().flat_map(with).take(MAX_KEYS).collect();
                    }
                    let mut visuals = BTreeMap::new();
                    for key in keys {
                        let value = |name: &str| Some(key.iter().find(|p| p.0 == name)?.1.as_str());
                        let visual = self.cases(&cases, |w| w.holds(&value));
                        let text: Vec<String> =
                            key.iter().map(|(n, v)| format!("{n}={v}")).collect();
                        visuals.insert(text.join(","), visual);
                    }
                    read.insert(file.clone(), props.into_keys().collect());
                    files.insert(file, visuals);
                }
            }
        }
        Ok((files, read))
    }

    fn draws(&self, visual: usize) -> bool {
        let model = |r: usize| !self.models[self.refs.list[r].model].elements.is_empty();
        self.visuals.list[visual].iter().any(|p| match p {
            Part::One(r) => model(*r),
            Part::Choice(l) => l.iter().any(|(r, _)| model(*r)),
        })
    }
}

/// A full cube of the missing texture.
fn missing_model() -> Model {
    let face = |d: usize| {
        Some(Face {
            uv: [0.0, 0.0, 16.0, 16.0].map(Num),
            tex: 0,
            rot: 0,
            cull: Some(DIRS[d]),
            tint: None,
            layer: Alpha::Solid,
        })
    };
    Model {
        ao: true,
        particle: Some(0),
        elements: vec![Element {
            from: [Num(0.0); 3],
            to: [Num(16.0); 3],
            rot: None,
            shade: true,
            shade_as: None,
            glow: 0,
            faces: Faces([0, 1, 2, 3, 4, 5].map(face)),
        }],
    }
}

fn flags(s: &StateInfo) -> u16 {
    let f = &s.facts;
    [
        (s.air, flag::AIR),
        (f.solid, flag::OPAQUE),
        (f.shade < 1.0, flag::DARK),
        (f.permeable, flag::PERMEABLE),
        (f.full_collision, flag::FULL_COLLISION),
        (f.shape_light, flag::SHAPE_LIGHT),
        (f.emissive, flag::EMISSIVE),
        (s.stops_rain, flag::STOPS_RAIN),
        (f.neighbour_light, flag::NEIGHBOUR_LIGHT),
        (s.solid, flag::SOLID),
    ]
    .iter()
    .fold(0, |all, (on, bit)| if *on { all | bit } else { all })
}

fn layer(l: Option<RenderLayer>) -> Option<Layer> {
    Some(match l? {
        RenderLayer::Solid => Layer::Solid,
        RenderLayer::CutoutMipped => Layer::Cutout,
        RenderLayer::Cutout => Layer::CutoutFull,
        _ => Layer::Translucent,
    })
}

/// Resolves the blocks of `v` with the files in `zip` (its jar, or that of a relative).
pub fn resolve(zip: &mut Zip, v: &'static AssetVersion, states: &dyn States) -> Result<Resolved> {
    let folder = if v.family == Family::Legacy {
        "blocks"
    } else {
        "block"
    };
    let mut r = Resolver::new(zip, v);

    let (mut legacy, mut read) = (None, HashMap::new());
    if v.family == Family::Legacy {
        let (files, props) = r.legacy_files()?;
        read = props;
        legacy = Some(Legacy {
            files,
            states: BTreeMap::new(),
        });
    }

    let count = states.count() as usize;
    let mut table = vec![State::default(); count];
    let mut properties: Interner<(&str, &[&str])> = Interner::new([]);
    let mut shapes: Interner<Vec<u64>> = Interner::new([vec![], bits(&[ghast_data::Aabb::FULL])]);
    let mut groups: Interner<[u8; 6]> = Interner::new([[0; 6]]);
    let mut blocks: Vec<BlockInfo> = Vec::new();
    for b in states.blocks() {
        let (visuals, multipart) = match &mut legacy {
            None => r.block(&b)?,
            Some(l) => (r.legacy_block(&b, states, l, &read), false),
        };
        let props: Vec<usize> = b.props.iter().map(|p| properties.id(*p)).collect();
        let mut info: Vec<BlockInfo> = Vec::new();
        for (i, mut visual) in visuals.into_iter().enumerate() {
            let id = b.first + i as u32;
            let Some(s) = states.get(id) else { continue };
            if !s.facts.model && r.draws(visual) {
                visual = 0; // the client has a model for it, but does not draw it
            }
            table[id as usize] = State {
                visual: narrow(visual)?,
                own: s.facts.own,
                cover: s.facts.cover,
                groups: narrow(groups.id(s.facts.groups))?,
                outline: narrow(shapes.id(bits(s.outline)))?,
                flags: flags(&s),
                light: s.facts.emission << 4 | s.facts.dampening,
                fluid: s.fluid,
                camera: narrow(shapes.id(bits(s.camera)))?,
            };
            let next = BlockInfo {
                name: b.name.to_string(),
                first: id,
                count: 1,
                props: props.clone(),
                tint: rules::tints(v.family, b.name, i as u8),
                offset: b.offset,
                layer: layer(s.facts.layer),
                multipart: multipart || matches!(&legacy, Some(l) if l.is_multipart(id, &read)),
                fluid: rules::fluid(b.name),
                entity: rules::entity(b.name, !r.draws(visual)),
            };
            match info.last_mut() {
                // (what a palette block is does not change with its state)
                Some(last) if v.family != Family::Legacy || last.same_but_run(&next) => {
                    last.count = id + 1 - last.first;
                }
                _ => info.push(next),
            }
        }
        blocks.extend(info);
    }

    let mut texture = |name: &str| r.textures.get(r.zip, &format!("{folder}/{name}"));
    let mut fluids = Fluids {
        water: FluidTextures {
            still: texture("water_still")?,
            flow: texture("water_flow")?,
            overlay: None,
        },
        lava: FluidTextures {
            still: texture("lava_still")?,
            flow: texture("lava_flow")?,
            overlay: None,
        },
    };
    if v.id != "1.8.9" {
        fluids.water.overlay = Some(texture("water_overlay")?);
    }
    let destroy = (0..10).map(|i| texture(&format!("destroy_stage_{i}")));
    let destroy = destroy.collect::<Result<_>>()?;

    let (sides, side_sets) = states.sides();
    r.problems.textures.append(&mut r.textures.missing);
    let text = |s: &&str| (*s).to_string();
    Ok(Resolved {
        blocks: Blocks {
            textures: Vec::new(),
            models: r.models,
            refs: r.refs.list,
            visuals: r.visuals.list,
            blocks,
            properties: properties
                .list
                .iter()
                .map(|(n, values)| ((*n).to_string(), values.iter().map(text).collect()))
                .collect(),
            sides: sides.to_vec(),
            side_sets: side_sets.to_vec(),
            group_sets: groups.list,
            shapes: shapes.list.iter().map(|s| sixteenths(s)).collect(),
            fluids,
            destroy,
            legacy,
        },
        states: StateTable(table),
        textures: r.textures,
        problems: r.problems,
    })
}

fn narrow(i: usize) -> Result<u16> {
    u16::try_from(i)
        .map_err(|_| std::io::Error::other("more entries than the state table can name"))
}

/// Boxes as something to compare and hash.
fn bits(boxes: &[ghast_data::Aabb]) -> Vec<u64> {
    let corners = |b: &ghast_data::Aabb| [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z];
    boxes.iter().flat_map(corners).map(f64::to_bits).collect()
}

fn sixteenths(shape: &[u64]) -> Vec<Num> {
    // (float noise of the older versions: 0.0625F * 7 and the like)
    let round = |v: f64| (v * 16.0 * 1e4).round() / 1e4;
    shape
        .iter()
        .map(|b| Num(round(f64::from_bits(*b))))
        .collect()
}

impl BlockInfo {
    fn same_but_run(&self, other: &BlockInfo) -> bool {
        let same = BlockInfo {
            first: self.first,
            count: self.count,
            ..other.clone()
        };
        self.first + self.count == other.first && *self == same
    }
}

impl Legacy {
    fn is_multipart(&self, id: u32, read: &PropsRead) -> bool {
        self.states
            .get(&id)
            .is_some_and(|s| read.contains_key(&s.0))
    }
}

impl Resolver<'_> {
    /// The visuals of a legacy block's 16 metadata values; notes the file and key of each. `read`: the
    /// properties the multipart files read.
    fn legacy_block(
        &mut self,
        b: &BlockStates,
        states: &dyn States,
        legacy: &mut Legacy,
        read: &PropsRead,
    ) -> Vec<usize> {
        let mut out = Vec::with_capacity(b.count as usize);
        for id in b.first..b.first + b.count {
            let Some((file, variant)) = states.legacy_key(id) else {
                out.push(0); // drawn otherwise, or not at all
                continue;
            };
            let key = match read.get(file) {
                None => variant.to_string(),
                Some(props) => {
                    let used: HashSet<&str> = props.iter().map(String::as_str).collect();
                    let mut key: Vec<(&str, &str)> =
                        pairs(variant).filter(|p| used.contains(p.0)).collect();
                    key.sort_unstable();
                    let text: Vec<String> = key.iter().map(|(n, v)| format!("{n}={v}")).collect();
                    text.join(",")
                }
            };
            match legacy.files.get(file).and_then(|f| f.get(&key)) {
                Some(visual) => out.push(*visual),
                None => {
                    let text = format!("{} ({id}): no {key} in {file}", b.name);
                    self.problems.states.push(text);
                    out.push(MISSING);
                }
            }
            legacy.states.insert(id, (file.to_string(), key));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::jar::tests::{scratch, zip};
    use super::super::png::tests::encode;
    use super::*;

    const V1_8_9: &AssetVersion = AssetVersion::ALL[0];
    const V1_16_5: &AssetVersion = AssetVersion::ALL[2];
    const V26_4: &AssetVersion = AssetVersion::ALL[6];

    /// Three blocks with made-up properties: `a` (x: 0..3, on), `b` (side) and `c` (none).
    struct Three;

    impl States for Three {
        fn blocks(&self) -> Vec<BlockStates> {
            let block = |name, first, count, props| BlockStates {
                name,
                first,
                count,
                props,
                offset: None,
            };
            const X: (&str, &[&str]) = ("x", &["0", "1", "2"]);
            const ON: (&str, &[&str]) = ("on", &["true", "false"]);
            const SIDE: (&str, &[&str]) = ("side", &["none", "low", "tall"]);
            vec![
                block("a", 0, 6, vec![X, ON]),
                block("b", 6, 3, vec![SIDE]),
                block("c", 9, 1, vec![]),
            ]
        }
        fn count(&self) -> u32 {
            10
        }
        fn get(&self, id: u32) -> Option<StateInfo> {
            // (any drawn state will do: stone)
            let s = super::super::states::of(V1_8_9)?;
            (id < 10).then(|| s.get(16))?
        }
        fn sides(&self) -> (&'static [[u16; 16]], &'static [[u8; 6]]) {
            (&[], &[])
        }
    }

    /// Resolves these files (paths below `assets/minecraft/`) for [`Three`]; every texture named in
    /// `png` is there, of one colour.
    fn resolve_files(v: &'static AssetVersion, files: &[(&str, &str)], png: &[&str]) -> Resolved {
        let mut all: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, b)| (format!("{PREFIX}{n}.json"), b.as_bytes().to_vec()))
            .collect();
        for (i, name) in png.iter().enumerate() {
            let alpha = if name.ends_with("glass") { 90 } else { 255 };
            let texels = [i as u8, 0, 0, alpha].repeat(256);
            all.push((
                format!("{PREFIX}textures/{name}.png"),
                encode(16, 16, &texels),
            ));
        }
        let all: Vec<(&str, &[u8])> = all.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        let dir = scratch("blocks");
        std::fs::write(dir.join("x.jar"), zip(&all)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        resolve(&mut jar, v, &Three).unwrap()
    }

    const CUBE: &str = r##"{"elements": [{"from": [0, 0, 0], "to": [16, 16, 16],
        "faces": {"up": {"texture": "#all", "cullface": "up"}}}]}"##;
    const PLAIN: (&str, &str) = (
        "blockstates/c",
        r#"{"variants": {"": {"model": "minecraft:block/c"}}}"#,
    );

    /// The models (by their only texture's name) and turns a state draws.
    fn drawn(r: &Resolved, state: usize) -> Vec<Vec<(String, u16, u32)>> {
        let visual = &r.blocks.visuals[usize::from(r.states.0[state].visual)];
        let (list, _) = r.textures.pack();
        let name = |i: usize, weight: u32| {
            let at = r.blocks.refs[i];
            let model = &r.blocks.models[at.model];
            let face = model.elements[0].faces.0.iter().flatten().next().unwrap();
            (list[face.tex].name.clone(), at.y, weight)
        };
        visual
            .iter()
            .map(|p| match p {
                Part::One(i) => vec![name(*i, 0)],
                Part::Choice(l) => l.iter().map(|(i, w)| name(*i, *w)).collect(),
            })
            .collect()
    }

    fn one(name: &str, y: u16) -> Vec<Vec<(String, u16, u32)>> {
        vec![vec![(format!("block/{name}"), y, 0)]]
    }

    #[test]
    fn states_find_their_models() {
        let textured = |n: &str| {
            format!(r#"{{"parent": "block/cube", "textures": {{"all": "minecraft:block/{n}"}}}}"#)
        };
        let (p, q, c) = (textured("p"), textured("q"), textured("c"));
        let files = [
            (
                "blockstates/a",
                r#"{"variants": {
                    "on=true": {"model": "block/p", "y": 90},
                    "on=false,x=0": [{"model": "block/p"}, {"model": "block/q", "weight": 3}],
                    "on=false,x=1": [{"model": "block/q"}],
                    "x=2,on=false": {"model": "block/q", "y": 450, "uvlock": true}}}"#,
            ),
            (
                "blockstates/b",
                r#"{"multipart": [
                    {"apply": {"model": "block/c"}},
                    {"when": {"side": "low|tall"}, "apply": {"model": "block/p"}},
                    {"when": {"side": "!tall"}, "apply": {"model": "block/q"}},
                    {"when": {"OR": [{"side": "none"}, {"AND": [{"side": "tall"}, {"side": "low"}]}]},
                     "apply": {"model": "block/p", "y": 180}}]}"#,
            ),
            PLAIN,
            ("models/block/cube", CUBE),
            ("models/block/p", &p),
            ("models/block/q", &q),
            ("models/block/c", &c),
        ];
        let r = resolve_files(V26_4, &files, &["block/p", "block/q", "block/c"]);
        assert_eq!(r.problems.states, Vec::<String>::new());
        assert_eq!(r.problems.models, Vec::<String>::new());
        for x in [0, 2, 4] {
            assert_eq!(drawn(&r, x), one("p", 90), "on");
        }
        let both = vec![vec![("block/p".into(), 0, 1), ("block/q".into(), 0, 3)]];
        assert_eq!(drawn(&r, 1), both);
        assert_eq!(drawn(&r, 3), one("q", 0));
        assert_eq!(drawn(&r, 5), one("q", 90));
        let side = |parts: &[(&str, u16)]| -> Vec<_> {
            parts.iter().flat_map(|(n, y)| one(n, *y)).collect()
        };
        assert_eq!(drawn(&r, 6), side(&[("c", 0), ("q", 0), ("p", 180)]));
        assert_eq!(drawn(&r, 7), side(&[("c", 0), ("p", 0), ("q", 0)]));
        assert_eq!(drawn(&r, 8), side(&[("c", 0), ("p", 0)]));
        assert_eq!(drawn(&r, 9), one("c", 0));

        let b = &r.blocks.blocks;
        assert_eq!(b.len(), 3);
        assert_eq!((b[1].first, b[1].count, b[1].multipart), (6, 3, true));
        assert_eq!(b[0].props, [0, 1]);
        assert_eq!(r.blocks.properties[1].1, ["true", "false"]);
    }

    #[test]
    fn what_is_missing_is_drawn_as_missing() {
        let files = [
            (
                "blockstates/a",
                r#"{"variants": {"x=0": {"model": "block/none"}, "x=1": {"model": "block/hole"},
                    "x=1,on=true": {"model": "block/hole"}, "y=1": {"model": "block/hole"}}}"#,
            ),
            PLAIN,
            (
                "models/block/hole",
                r##"{"parent": "block/cube", "textures": {"all": "#other"}}"##,
            ),
            (
                "models/block/c",
                r#"{"parent": "block/cube", "textures": {"all": "block/nowhere"}}"#,
            ),
            ("models/block/cube", CUBE),
        ];
        let r = resolve_files(V26_4, &files, &[]);
        let visual = |s: usize| usize::from(r.states.0[s].visual);
        assert_eq!(visual(0), visual(4), "no model, no variant");
        assert_eq!((visual(4), visual(6)), (MISSING, MISSING), "no file");
        let up = |s: usize| match r.blocks.visuals[visual(s)][0] {
            Part::One(i) => {
                let m = &r.blocks.models[r.blocks.refs[i].model];
                m.elements[0].faces.0[1].as_ref().unwrap().tex
            }
            Part::Choice(_) => unreachable!(),
        };
        assert_eq!((up(2), up(9)), (0, 0), "no texture");
        let p = &r.problems;
        assert_eq!(p.models, ["block/none: no model block/none"]);
        assert!(p.textures.iter().any(|t| t.contains("nowhere")), "{p:?}");
        assert!(
            p.textures.iter().any(|t| t.contains("hole: ##all")),
            "{p:?}"
        );
        assert!(p.states.contains(&"a: no state is y=1".to_string()));
        // x=1,on=true twice; x=2 not at all
        let single = p.states.iter().filter(|s| s.contains("single")).count();
        assert_eq!(single, 3, "{p:?}");
    }

    /// One model `block/c`, resolved.
    fn model(v: &'static AssetVersion, json: &str, parents: &[(&str, &str)]) -> Model {
        let mut files = vec![PLAIN, ("models/block/c", json)];
        files.extend(parents);
        let r = resolve_files(v, &files, &["block/t", "block/glass"]);
        r.blocks.models[1].clone()
    }

    #[test]
    fn elements_of_every_kind() {
        let m = model(
            V26_4,
            r##"{"textures": {"t": "block/t", "g": {"sprite": "minecraft:block/t", "force_translucent": true},
                    "h": "#g", "particle": "#t"}, "elements": [
                {"from": [0, 4, 0], "to": [16, 4, 16], "light_emission": 15, "shade": false,
                 "rotation": {"origin": [8, 8, 8], "axis": "y", "angle": -22.5, "rescale": true},
                 "faces": {"up": {"texture": "#t", "uv": [0, 1.5, 16, 0], "rotation": 270, "tintindex": 1},
                           "down": {"texture": "#h", "cullface": "bottom"},
                           "north": {"texture": "#t"}}},
                {"from": [1, 2, 3], "to": [4, 6, 8], "shade_direction_override": "up",
                 "rotation": {"origin": [0, 0, 0], "x": 10, "z": -5},
                 "faces": {"down": {"texture": "t", "cullface": "down"}, "north": {"texture": "#t"},
                           "west": {"texture": "#t"}, "east": {"texture": "#t"}}},
                {"from": [0, 0, 0], "to": [1, 1, 1],
                 "rotation": {"origin": [8, 8, 8], "axis": "x", "angle": 0}, "faces": {}}]}"##,
            &[],
        );
        assert_eq!(m.particle, Some(1));
        let [flat, turned, still] = &m.elements[..] else {
            panic!()
        };
        assert_eq!((flat.glow, flat.shade, flat.shade_as), (15, false, None));
        let rot = flat.rot.as_ref().unwrap();
        assert_eq!(
            (rot.angles, rot.rescale),
            ([0.0, -22.5, 0.0].map(Num), true)
        );
        let [down, up, north, ..] = &flat.faces.0;
        assert_eq!(*north, None, "a flat element has two faces");
        let up = up.as_ref().unwrap();
        assert_eq!(up.uv, [0.0, 1.5, 16.0, 0.0].map(Num));
        assert_eq!((up.rot, up.tint, up.layer), (270, Some(1), Alpha::Solid));
        let down = down.as_ref().unwrap();
        assert_eq!((down.cull, down.layer), (None, Alpha::Translucent));

        assert_eq!((turned.shade, turned.shade_as), (true, Some("up")));
        let rot = turned.rot.as_ref().unwrap();
        assert_eq!(
            (rot.angles, rot.rescale),
            ([10.0, 0.0, -5.0].map(Num), false)
        );
        let uv = |d: usize| turned.faces.0[d].as_ref().unwrap().uv.map(|n| n.0);
        assert_eq!(uv(0), [1.0, 8.0, 4.0, 13.0]);
        assert_eq!(uv(2), [12.0, 10.0, 15.0, 14.0]);
        assert_eq!(uv(4), [3.0, 10.0, 8.0, 14.0]);
        assert_eq!(uv(5), [8.0, 10.0, 13.0, 14.0]);
        assert_eq!(turned.faces.0[0].as_ref().unwrap().cull, Some("down"));
        assert_eq!(still.rot, None, "turned by nothing");
    }

    #[test]
    fn parents_differ_between_versions() {
        let child = r##"{"parent": "block/mid", "textures": {"t": "block/glass"}}"##;
        let parents = [
            (
                "models/block/mid",
                r##"{"parent": "block/root", "ambientocclusion": false, "textures": {"a": "#t", "t": "block/t"}}"##,
            ),
            (
                "models/block/root",
                r##"{"elements": [{"from": [0, 0, 1], "to": [16, 16, 15], "faces": {"down": {"texture": "#a"}}}]}"##,
            ),
        ];
        let modern = model(V26_4, child, &parents);
        let classic = model(V1_16_5, child, &parents);
        assert!(!modern.ao && classic.ao, "nearest, last parent");
        let down = |m: &Model| m.elements[0].faces.0[0].clone().unwrap();
        assert_eq!(
            down(&modern).layer,
            Alpha::Translucent,
            "the child's texture"
        );
        assert_eq!(down(&modern).uv, down(&classic).uv);
        // (nothing in the legacy family has a key without facts: ask the resolver itself)
        let mut jar = Zip::open(&empty_jar(), |_| true).unwrap();
        let r = Resolver::new(&mut jar, V1_8_9);
        let uv = |d| r.default_uv(d, [1.0, 2.0, 3.0], [4.0, 6.0, 8.0]);
        assert_eq!(uv(0), uv(1), "1.8.9: down as up");
        assert_eq!((uv(2), uv(4)), (uv(3), uv(5)));
    }

    fn empty_jar() -> std::path::PathBuf {
        let path = scratch("blocks-empty").join("x.jar");
        std::fs::write(&path, zip(&[])).unwrap();
        path
    }

    /// The real 1.8.9 names and keys, with files made for two blocks.
    #[test]
    fn legacy_files_list_their_keys() {
        let v = AssetVersion::ALL[1];
        let states = super::super::states::of(v).unwrap();
        let fence = r#"{"multipart": [{"apply": {"model": "post"}},
            {"when": {"north": "true"}, "apply": {"model": "side"}},
            {"when": {"east": true}, "apply": {"model": "side", "y": 90}}]}"#;
        let t = r#"{"textures": {"all": "blocks/t"}, "parent": "block/cube"}"#;
        let body = |n: &str, b: &str| (format!("{PREFIX}{n}.json"), b.as_bytes().to_vec());
        let files = [
            body("blockstates/fence", fence),
            body(
                "blockstates/stone",
                r#"{"variants": {"normal": {"model": "post"}}}"#,
            ),
            body("models/block/post", t),
            body("models/block/side", t),
            body("models/block/cube", CUBE),
        ];
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        let dir = scratch("blocks-legacy");
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let r = resolve(&mut jar, v, states).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let l = r.blocks.legacy.as_ref().unwrap();
        let keys: Vec<&str> = l.files["fence"].keys().map(String::as_str).collect();
        let all = [
            "false,north=false",
            "false,north=true",
            "true,north=false",
            "true,north=true",
        ];
        assert_eq!(keys, all.map(|k| format!("east={k}")));
        let parts = |k: &str| r.blocks.visuals[l.files["fence"][k]].len();
        assert_eq!((parts(keys[0]), parts(keys[2]), parts(keys[3])), (1, 2, 3));
        let id = 85 << 4;
        assert_eq!(l.states[&id], ("fence".into(), keys[0].into()));
        assert_eq!(
            usize::from(r.states.0[id as usize].visual),
            l.files["fence"][keys[0]]
        );
        assert_eq!(l.states[&16], ("stone".into(), "normal".into()));
        let block = |id: u32| {
            let holds = |b: &&BlockInfo| (b.first..b.first + b.count).contains(&id);
            r.blocks.blocks.iter().find(holds).unwrap()
        };
        assert!(block(id).multipart && !block(16).multipart);
        // leaves: a run for each wood
        assert_ne!(block(18 << 4 | 1).tint, block(18 << 4).tint);
        assert_eq!(block(18 << 4 | 1).name, "leaves");
    }
}
