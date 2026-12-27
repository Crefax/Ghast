//! 1.8.9 to 1.16.5: a model's parts are objects its constructor made. This finds them, has the model pose
//! and draw itself on hooks that note each part and where it went, and makes a [`Tree`] of it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::super::jvm::class::{Member, signature};
use super::super::jvm::run::{Object, Ref, Run, Value, Vm};
use super::data::*;
use super::names::{Core, Method, Names};

/// The distance from a mob's feet to the origin of its model, pixels.
const FEET: f32 = 1.501 * 16.0;
/// More parts than any model has.
const MAX_PARTS: usize = 1024;

/// Where the picture is while something draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    at: [f32; 3],
    pub scale: [f32; 3],
}

pub const HERE: Place = Place {
    at: [0.0; 3],
    scale: [1.0; 3],
};

/// What the hooks note down.
#[derive(Debug)]
pub struct Pen {
    pub now: Place,
    saved: Vec<Place>,
    /// Turned, or moved by something that is not known.
    pub lost: bool,
    parts: Vec<(Ref, Place)>,
    /// Models are to draw, not to pose.
    drawing: bool,
    /// The entity is a baby.
    baby: bool,
}

impl Pen {
    pub fn new() -> Pen {
        Pen {
            now: HERE,
            saved: Vec::new(),
            lost: false,
            parts: Vec::new(),
            drawing: false,
            baby: false,
        }
    }
}

pub type SharedPen = Rc<RefCell<Pen>>;

/// The parts in the fields of an object.
#[derive(Debug, Default)]
pub struct Held {
    /// With their names: `head/hat` is a hat to be put on the head, `saddle?` hidden.
    pub parts: Vec<(String, Ref)>,
    /// Better names for the ones made up here: `head_1` → `right_ear`.
    pub renames: HashMap<&'static str, &'static str>,
}

/// Where a part sits, how it is turned, whether it is shown.
type Pose = [Value; 7];

/// The machine with the names of a version.
pub struct Models<'a, 'z> {
    pub vm: &'a mut Vm<'z>,
    pub names: &'a Names,
    pub pen: &'a SharedPen,
}

impl Models<'_, '_> {
    pub fn is_part(&self, v: Value) -> bool {
        match self.vm.get(v) {
            Some(Object::Instance { class, .. }) => {
                let mut line = self.vm.ancestors(*class);
                line.any(|id| **self.vm.class_name(id) == *self.names.core.part)
            }
            _ => false,
        }
    }

    /// The parts an object has in its fields; of a model without those every model has.
    pub fn held(&self, of: Value) -> Held {
        let mut held = Held::default();
        for (field, v) in self.vm.fields(of) {
            if *field.owner == *self.names.core.model {
                continue;
            }
            match self.names.fields.get(&(&*field.owner, &*field.name)) {
                Some(name) if name.starts_with(['-', ':']) => {}
                Some(name) => self.collect(v, name, &mut held.parts),
                None if field.desc.starts_with('[') || !field.desc.contains('/') => {
                    self.collect(v, &field.name, &mut held.parts);
                }
                // (lists hold the same parts once more)
                None => {}
            }
        }
        if let Some(Object::Instance { class, .. }) = self.vm.get(of) {
            for id in self.vm.ancestors(*class) {
                let class = self.vm.class_name(id);
                for ((owner, field), name) in &self.names.fields {
                    if **owner == **class {
                        held.renames.entry(field).or_insert(name);
                    }
                }
            }
        }
        held
    }

    /// The part a field holds, or an array of them, numbered.
    pub fn collect(&self, v: Value, name: &str, out: &mut Vec<(String, Ref)>) {
        if let Some(list) = self.vm.elements(v) {
            for (i, v) in list.into_iter().enumerate() {
                if out.len() < MAX_PARTS {
                    let name = match name.strip_suffix('?') {
                        Some(name) => format!("{name}{i}?"),
                        None => format!("{name}{i}"),
                    };
                    self.collect(v, &name, out);
                }
            }
        } else if self.is_part(v)
            && let Value::Ref(r) = v
            && !out.iter().any(|p| p.1 == r)
        {
            out.push((name.to_string(), r));
        }
    }

    /// The parts and all below them.
    fn below(&self, parts: &[(String, Ref)]) -> Vec<Ref> {
        let mut open: Vec<Ref> = parts.iter().rev().map(|p| p.1).collect();
        let mut all = Vec::new();
        while let Some(r) = open.pop() {
            if all.contains(&r) || all.len() > MAX_PARTS {
                continue;
            }
            all.push(r);
            open.extend(self.children(r));
        }
        all
    }

    pub fn children(&self, part: Ref) -> Vec<Ref> {
        let children = self.vm.field(Value::Ref(part), self.names.core.children);
        let list = children
            .and_then(|c| self.vm.elements(c))
            .unwrap_or_default();
        let parts = list.into_iter().filter(|v| self.is_part(*v));
        parts
            .filter_map(|v| match v {
                Value::Ref(r) => Some(r),
                _ => None,
            })
            .collect()
    }

    fn pose_fields(&self) -> [&'static str; 7] {
        let Core {
            at, rot, visible, ..
        } = self.names.core;
        [at[0], at[1], at[2], rot[0], rot[1], rot[2], visible]
    }

    pub fn pose_of(&self, part: Ref) -> Pose {
        let field = |name| self.vm.field(Value::Ref(part), name);
        self.pose_fields()
            .map(|f| field(f).unwrap_or(Value::Unknown))
    }

    fn set_poses(&mut self, parts: &[Ref], poses: &[Pose]) {
        for (part, pose) in parts.iter().zip(poses) {
            for (name, v) in self.pose_fields().into_iter().zip(pose) {
                self.vm.set_field(Value::Ref(*part), name, *v);
            }
        }
    }

    /// Calls a method of a model with an unknown entity and these numbers.
    fn call(&mut self, model: Value, (name, desc): Method, numbers: &[f32]) -> Run<Value> {
        let mut numbers = numbers.iter();
        let args = signature(desc).0.into_iter().map(|p| match p {
            "F" => Value::Float(numbers.next().copied().unwrap_or(0.0)),
            "I" => Value::Int(0),
            _ => Value::Unknown,
        });
        let args = std::iter::once(model).chain(args).collect();
        let m = Member {
            owner: self.names.core.model.into(),
            name: name.into(),
            desc: desc.into(),
        };
        self.vm.call(&m, args)
    }

    /// A model grown up or as a baby.
    pub fn tree(&mut self, model: Value, held: &Held, baby: bool) -> Option<Tree> {
        let core = self.names.core;
        let all = self.below(&held.parts);
        let made: Vec<Pose> = all.iter().map(|r| self.pose_of(*r)).collect();
        self.vm
            .set_field(model, core.child, Value::Int(baby.into()));
        self.pen.borrow_mut().baby = baby;
        // what it sets at any time for one that stands still belongs to the model at rest; of what moves then
        // too (the rods of a blaze) the places at the start, the constructor often has none
        self.vm.idle = true;
        let mut poses: Vec<Vec<Pose>> = Vec::new();
        for moves in [
            [1.3, 0.0, 40.2, 0.0, 0.0, 0.0625],
            [2.9, 0.0, 77.7, 0.0, 0.0, 0.0625],
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0625],
        ] {
            for method in [core.animate, core.pose] {
                if let Err(e) = self.call(model, method, &moves) {
                    log::debug!("[viewer] the pose of a model: {e}");
                }
            }
            poses.push(all.iter().map(|r| self.pose_of(*r)).collect());
            self.set_poses(&all, &made);
        }
        let mut rest = made.clone();
        for (i, pose) in rest.iter_mut().enumerate() {
            for (k, v) in pose.iter_mut().enumerate() {
                let [a, b, start] = [0, 1, 2].map(|n: usize| poses[n][i][k]);
                if (a == b || k < 3) && start.number().is_some() {
                    *v = start;
                }
            }
        }
        self.set_poses(&all, &rest);
        *self.pen.borrow_mut() = Pen {
            drawing: true,
            baby,
            ..Pen::new()
        };
        // (its last number is the size of a pixel up to 1.12.2, later all are the colour)
        let numbers = if core.draw.1.contains(";II") {
            [1.0; 6]
        } else {
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0625]
        };
        let drawn = self.call(model, core.draw, &numbers);
        self.vm.idle = false;
        let pen = self.pen.replace(Pen::new());
        // some set a pose while they draw (the fangs of 1.12.2); a dragon's is made of its flight
        if !pen.lost {
            for (r, pose) in all.iter().zip(&mut rest) {
                for (v, drawn) in pose.iter_mut().zip(self.pose_of(*r)) {
                    if drawn.number().is_some() {
                        *v = drawn;
                    }
                }
            }
        }
        self.set_poses(&all, &rest);
        let known = drawn.is_ok() && !pen.lost && !pen.parts.is_empty();
        let tree = self.build(held, if known { &pen.parts } else { &[] }, baby);
        if tree.is_none() {
            log::debug!("[viewer] a model is not known: {:?}, {drawn:?}", held.parts);
        }
        self.set_poses(&all, &made);
        tree.map(one_set_of_legs).map(whole_dragon)
    }

    /// A tree of the parts where they were drawn; all as they are when nothing is known of that.
    pub fn build(&self, held: &Held, places: &[(Ref, Place)], baby: bool) -> Option<Tree> {
        let name_of = |r: Ref| held.parts.iter().find(|n| n.1 == r).map(|n| n.0.as_str());
        let below: Vec<Ref> = held.parts.iter().flat_map(|p| self.children(p.1)).collect();
        let drawn = places.iter().filter(|p| self.is_part(Value::Ref(p.0)));
        let mut all: Vec<(Ref, Place, bool)> =
            drawn.map(|(r, place)| (*r, *place, false)).collect();
        // then those nobody drew: some state of the entity shows them, unless the model has one of its own
        // in the place of that of a superclass (the dragon's skull)
        let last = places.last().map_or(HERE, |p| p.1);
        for (name, r) in &held.parts {
            let replaced = places.iter().any(|p| name_of(p.0) == Some(name));
            if !below.contains(r) && !replaced && !places.iter().any(|p| p.0 == *r) {
                all.push((*r, last, !places.is_empty()));
            }
        }
        if all.is_empty() {
            return None;
        }
        // (a part that is to be put on another one waits for that)
        all.sort_by_key(|(r, ..)| name_of(*r).is_some_and(|n| n.contains('/')));
        let mut tree = Builder {
            models: self,
            held,
            out: vec![Part::new("", None)],
            done: Vec::new(),
        };
        let mut groups: Vec<(Place, usize)> = vec![(HERE, 0)];
        let mut nameless = 0;
        for (r, place, hidden) in &all {
            if tree.done.contains(r) {
                continue;
            }
            let group = groups.iter().find(|g| g.0 == *place).map(|g| g.1);
            let group = group.unwrap_or_else(|| {
                // (a baby's hat is drawn with its body: that is no slip, the game does so)
                let is_head = |n: &str| n.starts_with("head") && !n.contains('/');
                let head = |r: Ref| name_of(r).is_some_and(is_head);
                let has_head = all.iter().any(|p| p.1 == *place && head(p.0));
                let name = match (baby, has_head) {
                    (true, true) => "baby_head",
                    (true, false) => "baby_body",
                    _ => "whole",
                };
                let mut part = Part::new(name, Some(0));
                part.at = vec3(place.at);
                part.scale = vec3(place.scale);
                tree.out.push(part);
                groups.push((*place, tree.out.len() - 1));
                tree.out.len() - 1
            });
            let made_up = format!("part{nameless}");
            let name = name_of(*r).unwrap_or(&made_up);
            nameless += usize::from(name == made_up);
            tree.part(*r, name, group, *hidden, 0)?;
        }
        sized(tree.out)
    }

    /// A box, from what its constructor got (see [`hooks`]); its `uv_scale` is still the texture's size.
    pub fn cube(&self, v: Value) -> Option<Cube> {
        let Object::Opaque { args, .. } = self.vm.get(v)? else {
            return None;
        };
        let numbers: Option<Vec<f32>> = args.iter().map(|a| a.number()).collect();
        let &[u, v, x, y, z, w, h, d, gx, gy, gz, mirror, tw, th] = &numbers?[..] else {
            return None;
        };
        Some(Cube {
            uv: [Real(u), Real(v)],
            from: vec3([x, y, z]),
            size: vec3([w, h, d]),
            grow: vec3([gx, gy, gz]),
            mirror: mirror != 0.0,
            uv_scale: [Real(tw), Real(th)],
            sides: ALL_SIDES,
        })
    }
}

struct Builder<'b, 'a, 'z> {
    models: &'b Models<'a, 'z>,
    held: &'b Held,
    out: Vec<Part>,
    done: Vec<Ref>,
}

impl Builder<'_, '_, '_> {
    fn part(&mut self, r: Ref, name: &str, group: usize, hidden: bool, depth: usize) -> Option<()> {
        if depth > 32 || self.out.len() > MAX_PARTS {
            return None;
        }
        let Models { vm, names, .. } = self.models;
        let core = names.core;
        let v = Value::Ref(r);
        let pose = self.models.pose_of(r);
        let mut numbers = [0.0; 6];
        for (n, v) in numbers.iter_mut().zip(pose) {
            *n = v.number()?;
        }
        let [x, y, z, a, b, c] = numbers;
        let (mut at, mut rot) = ([x, y, z], vec3([a, b, c]));
        for (i, name) in core.offset.iter().flatten().enumerate() {
            at[i] += vm.field(v, name)?.number()? * 16.0;
        }
        let base = name.trim_end_matches('?');
        let better = *self.held.renames.get(base).unwrap_or(&name);
        let unseen = hidden || name.ends_with('?') || better.ends_with('?');
        let name = better.trim_end_matches('?');
        // `head/hat`: a child where the two are at the same spot
        let (on, name) = match name.rsplit_once('/') {
            Some((on, name)) => (Some(on), name),
            None => (None, name),
        };
        let mut parent = group;
        let is_it = |p: &Part| Some(&*p.name) == on && p.parent == Some(group);
        if let Some(p) = self.out.iter().position(is_it) {
            let of = &self.out[p];
            if of.rot == rot {
                at = [0, 1, 2].map(|i| at[i] - of.at[i].0);
                (parent, rot) = (p, Vec3::default());
            }
        }
        let mut part = Part::new(name, Some(parent));
        (part.at, part.rot) = (vec3(at), rot);
        let hide = core.hide.and_then(|h| vm.field(v, h));
        part.hidden = unseen || pose[6] == Value::Int(0) || hide == Some(Value::Int(1));
        for c in vm.elements(vm.field(v, core.cubes)?)? {
            part.cubes.push(self.models.cube(c)?);
        }
        let me = self.out.len();
        self.out.push(part);
        self.done.push(r);
        for (i, child) in self.models.children(r).into_iter().enumerate() {
            if self.done.contains(&child) {
                continue;
            }
            let own = self.held.parts.iter().find(|n| n.1 == child);
            let made_up = format!("{name}_{}", i + 1);
            let name = own.map_or(&*made_up, |n| n.0.rsplit('/').next().unwrap_or(&n.0));
            self.part(child, name, me, false, depth + 1)?;
        }
        Some(())
    }
}

/// Sets the size of a tree's texture: the one most boxes name. The others get their share of it.
fn sized(mut parts: Vec<Part>) -> Option<Tree> {
    let mut sizes: Vec<([u32; 2], usize)> = Vec::new();
    for c in parts.iter().flat_map(|p| &p.cubes) {
        let size = c.uv_scale.map(|v| v.0 as u32);
        match sizes.iter_mut().find(|s| s.0 == size) {
            Some(s) => s.1 += 1,
            None => sizes.push((size, 1)),
        }
    }
    let size = sizes.iter().max_by_key(|s| s.1).map_or([64, 32], |s| s.0);
    if size.contains(&0) {
        return None;
    }
    for c in parts.iter_mut().flat_map(|p| &mut p.cubes) {
        for (v, size) in c.uv_scale.iter_mut().zip(size) {
            v.0 /= size as f32;
        }
    }
    Some(Tree { size, parts })
}

/// The horses of 1.16.5 have legs for the foal beside the others, and hide one set: keeps the other one.
fn one_set_of_legs(tree: Tree) -> Tree {
    const FOAL: &str = "_baby_leg";
    let of_a_foal = |p: &Part| p.name.ends_with(FOAL);
    if !tree.parts.iter().any(of_a_foal) {
        return tree;
    }
    let is_leg = |p: &Part| p.name.ends_with("_leg");
    let mut places: Vec<Option<usize>> = Vec::new();
    let mut parts: Vec<Part> = Vec::new();
    for mut p in tree.parts {
        let parent = p.parent.map(|i| places[i]);
        if p.hidden && is_leg(&p) || parent == Some(None) {
            places.push(None);
            continue;
        }
        places.push(Some(parts.len()));
        p.parent = parent.flatten();
        p.name = p.name.replace(FOAL, "_leg");
        parts.push(p);
    }
    let size = tree.size;
    Tree { size, parts }
}

/// The older dragons draw one piece of the neck again and again, up to 1.12.2 also one side of the body
/// twice: gives each its own part, as in 26.x.
fn whole_dragon(mut tree: Tree) -> Tree {
    let named = |tree: &Tree, name: &str| tree.parts.iter().position(|p| p.name == name);
    let is_one = ["neck", "jaw", "left_wing"]
        .iter()
        .all(|n| named(&tree, n).is_some());
    if !is_one {
        return tree;
    }
    if named(&tree, "right_wing").is_none() {
        let mut copies: HashMap<usize, usize> = HashMap::new();
        for i in 0..tree.parts.len() {
            let mut p = tree.parts[i].clone();
            let Some(name) = p.name.strip_prefix("left_") else {
                continue;
            };
            p.name = format!("right_{name}");
            p.parent = p.parent.map(|o| copies.get(&o).copied().unwrap_or(o));
            let turned = |v: Real| Real(0.0 - v.0);
            p.at[0] = turned(p.at[0]);
            p.rot = [p.rot[0], turned(p.rot[1]), turned(p.rot[2])];
            for c in &mut p.cubes {
                c.from[0] = Real(0.0 - (c.from[0].0 + c.size[0].0));
                c.mirror = !c.mirror;
            }
            copies.insert(i, tree.parts.len());
            tree.parts.push(p);
        }
    }
    if let Some(neck) = named(&tree, "neck") {
        let piece = tree.parts[neck].clone();
        let pieces = (0..5)
            .map(|i| (format!("neck{i}"), [0.0, 20.0, -12.0 - 10.0 * i as f32]))
            .chain((0..12).map(|i| (format!("tail{i}"), [0.0, 10.0, 60.0 + 10.0 * i as f32])));
        for (i, (name, at)) in pieces.enumerate() {
            let at = vec3(at);
            let p = Part {
                name,
                at,
                ..piece.clone()
            };
            match i {
                0 => tree.parts[neck] = p,
                _ => tree.parts.push(p),
            }
        }
    }
    tree
}

/// The same model at another scale, its feet where they were.
#[must_use]
pub fn scaled(tree: &Tree, scale: f32) -> Tree {
    let mut whole = Part::new("whole", Some(0));
    whole.at = vec3([0.0, FEET * (1.0 - scale), 0.0]);
    whole.scale = [Real(scale); 3];
    let mut parts = vec![Part::new("", None), whole];
    for p in tree.parts.iter().skip(1) {
        let mut p = p.clone();
        p.parent = p.parent.map(|p| p + 1);
        parts.push(p);
    }
    let size = tree.size;
    Tree { size, parts }
}

/// Keeps what boxes are made of, and notes what is drawn where.
pub fn hooks(vm: &mut Vm<'_>, names: &Names, pen: &SharedPen) {
    let core = names.core;
    vm.hook_class(core.identifier, |vm, m, args| {
        let (Some(Value::Ref(this)), "<init>") = (args.first().copied(), &*m.name) else {
            return Ok(None);
        };
        let texts: Vec<Rc<str>> = args[1..].iter().filter_map(|v| vm.str(*v)).collect();
        let name = match &texts[..] {
            [path] => path.to_string(),
            [space, path] => format!("{space}:{path}"),
            _ => return Ok(None),
        };
        vm.pay(name.len() / 16)?;
        if let Some(place) = vm.objects.get_mut(this) {
            *place = Object::Text(name.into());
        }
        Ok(Some(Value::Null))
    });
    vm.hook_class(core.cube, move |vm, m, args| {
        let (Some(Value::Ref(this)), "<init>") = (args.first().copied(), &*m.name) else {
            // (one that sets a name and gives the box back)
            let itself = signature(&m.desc).1.contains(core.cube);
            return Ok(args.first().copied().filter(|_| itself));
        };
        // (part, u, v, x, y, z, w, h, d, grow[, mirror]) up to 1.12.2, later with everything
        let args = match args[1..] {
            [part, u, v, x, y, z, w, h, d, grow, ref rest @ ..] if rest.len() < 2 => {
                let of = |name| vm.field(part, name).unwrap_or(Value::Unknown);
                let mirror = rest.first().copied().unwrap_or_else(|| of(core.mirror));
                let [tw, th] = core.size.map(of);
                vec![u, v, x, y, z, w, h, d, grow, grow, grow, mirror, tw, th]
            }
            _ => args[1..].to_vec(),
        };
        vm.pay(args.len())?;
        let class = core.cube.into();
        if let Some(place) = vm.objects.get_mut(this) {
            *place = Object::Opaque { class, args };
        }
        Ok(Some(Value::Null))
    });
    if let Some(class) = core.render_type {
        // what draws with a texture is as good as the texture
        vm.hook_class(class, |vm, _, args| {
            let texture = args.first().copied();
            Ok(texture.filter(|t| vm.str(*t).is_some()))
        });
    }
    let to = Rc::clone(pen);
    vm.hook_class(core.stack, move |_, m, args| {
        let mut pen = to.borrow_mut();
        let is = |list: &[Method]| list.iter().any(|l| l.0 == &*m.name && l.1 == &*m.desc);
        let three = || {
            let last = args.len().checked_sub(3)?;
            let [x, y, z] = args[last..] else { return None };
            Some([double(x)?, double(y)?, double(z)?])
        };
        if is(&[(core.push, "()V")]) {
            let now = pen.now;
            if pen.saved.len() < 256 {
                pen.saved.push(now);
            }
        } else if is(&[(core.pop, "()V")]) {
            pen.now = pen.saved.pop().unwrap_or(HERE);
        } else if is(core.scale) {
            match three() {
                Some(by) => {
                    for (s, by) in pen.now.scale.iter_mut().zip(by) {
                        *s = (f64::from(*s) * by) as f32;
                    }
                }
                None => pen.lost = true,
            }
        } else if is(core.translate) {
            match three() {
                Some(by) => {
                    let Place { at, scale } = &mut pen.now;
                    for i in 0..3 {
                        at[i] += (by[i] * 16.0) as f32 * scale[i];
                    }
                }
                None => pen.lost = true,
            }
        } else if is(core.turn) {
            pen.lost = true;
        }
        Ok(Some(Value::Null))
    });
    let to = Rc::clone(pen);
    vm.hook_class(core.part, move |_, m, args| {
        let draws = |l: &Method| l.0 == &*m.name && l.1 == &*m.desc;
        if !core.draw_part.iter().any(draws) {
            return Ok(None);
        }
        let mut pen = to.borrow_mut();
        if let Some(Value::Ref(r)) = args.first()
            && pen.parts.len() < MAX_PARTS
        {
            let now = pen.now;
            pen.parts.push((*r, now));
        }
        Ok(Some(Value::Null))
    });
    let to = Rc::clone(pen);
    vm.hook(core.pose.0, move |_, m, _| {
        let poses = [core.pose.1, core.animate.1].contains(&&*m.desc);
        Ok((poses && to.borrow().drawing).then_some(Value::Null))
    });
    // questions to the entity that decide how a baby is drawn
    for class in names.answers.iter().map(|a| a.class) {
        let to = Rc::clone(pen);
        let of_class = names.answers.iter().filter(|a| a.class == class);
        let answers: Vec<_> = of_class.map(|a| (a.method, a.adult, a.baby)).collect();
        vm.hook_class(class, move |_, m, _| {
            let is_it = |a: &&(Method, f32, f32)| a.0.0 == &*m.name && a.0.1 == &*m.desc;
            Ok(answers.iter().find(is_it).map(|(_, adult, baby)| {
                let v = if to.borrow().baby { *baby } else { *adult };
                match m.desc.ends_with('F') {
                    true => Value::Float(v),
                    false => Value::Int(v as i32),
                }
            }))
        });
    }
}

fn double(v: Value) -> Option<f64> {
    match v {
        Value::Double(v) => Some(v),
        v => v.number().map(f64::from),
    }
}
