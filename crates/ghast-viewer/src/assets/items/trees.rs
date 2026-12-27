//! Which model an item draws when. From 26.1 on that is a tree in `items/*.json`, passed on with numbers for
//! the model names; before it is a list of overrides in the model, turned into the same kind of tree.

use std::io::Result;

use serde_json::{Map, Value};

use super::data::{Case, Entry, Node, Special, Tint, Tree, num};
use super::models::{Models, short};
use super::space::Mat;

// ---- 26.x --------------------------------------------------------------------------------------

/// `minecraft:` off every name in a value.
fn plain(v: &Value) -> Value {
    match v {
        Value::String(s) => short(s).into(),
        Value::Array(l) => l.iter().map(plain).collect(),
        Value::Object(m) => {
            let field = |(k, v): (&String, &Value)| (short(k).to_string(), plain(v));
            Value::Object(m.iter().map(field).collect())
        }
        v => v.clone(),
    }
}

/// The fields of a node beside those with these names.
fn arguments(v: &Value, but: &[&str]) -> Map<String, Value> {
    let all = v.as_object().into_iter().flatten();
    all.filter(|(k, _)| !but.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), plain(v)))
        .collect()
}

/// A colour: a number (its alpha does not count), or three parts of 1.
fn color(v: &Value) -> Option<u32> {
    if let Some(parts) = super::space::numbers::<3>(v) {
        let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0) as u32;
        return Some(parts.iter().fold(0, |rgb, c| rgb << 8 | byte(*c)));
    }
    Some(v.as_i64()? as u32 & 0xff_ffff)
}

/// What the trees need to know beside the models.
pub struct Trees<'m, 'a> {
    pub models: &'m mut Models<'a>,
    /// The colour of grass, by temperature and rainfall.
    pub grass: &'m dyn Fn(f64, f64) -> u32,
}

impl Trees<'_, '_> {
    fn problem(&mut self, item: &str, what: &str) {
        self.models.problems.push(format!("{item}: {what}"));
    }

    fn tint(&self, v: &Value) -> Tint {
        let kind = short(v["type"].as_str().unwrap_or_default());
        let default = color(&v["default"]).unwrap_or(0xff_ffff);
        match kind {
            "constant" => Tint::Color(color(&v["value"]).unwrap_or(0xff_ffff)),
            "grass" => {
                let part = |key: &str, or: f64| v[key].as_f64().unwrap_or(or);
                Tint::Color((self.grass)(
                    part("temperature", 0.5),
                    part("downfall", 1.0),
                ))
            }
            _ => Tint::By {
                kind: kind.to_string(),
                default,
                index: v["index"].as_u64().map(|i| i as u32),
            },
        }
    }

    /// A node of an item file; `at`: the transformations of the nodes above it.
    pub fn modern(&mut self, item: &str, v: &Value, at: Mat) -> Result<Node> {
        let at = match v.get("transformation") {
            Some(t) => at.then(Mat::parse(t)),
            None => at,
        };
        let list = |key: &str| v[key].as_array().cloned().unwrap_or_default();
        let name = |v: &Value| short(v.as_str().unwrap_or_default()).to_string();
        let property = name(&v["property"]);
        Ok(match short(v["type"].as_str().unwrap_or_default()) {
            "model" => Tree::Model {
                model: self.models.get(&name(&v["model"]))?,
                tints: list("tints").iter().map(|t| self.tint(t)).collect(),
                at: at.written(),
            },
            "special" => Tree::Special {
                base: self.models.get(&name(&v["base"]))?,
                special: special(&v["model"]),
                at: at.written(),
            },
            "composite" => {
                let models = list("models");
                let models = models.iter().map(|m| self.modern(item, m, at));
                Tree::Composite {
                    models: models.collect::<Result<_>>()?,
                }
            }
            "condition" => Tree::Condition {
                property,
                arguments: arguments(
                    v,
                    &["type", "property", "on_true", "on_false", "transformation"],
                ),
                on_true: self.modern(item, &v["on_true"], at)?,
                on_false: self.modern(item, &v["on_false"], at)?,
            },
            "select" => {
                let mut cases = Vec::new();
                for case in list("cases") {
                    let when = match &case["when"] {
                        Value::Array(l) => l.clone(),
                        one => vec![one.clone()],
                    };
                    let text = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
                    cases.push(Case {
                        when: when.iter().map(|v| short(&text(v)).to_string()).collect(),
                        model: self.modern(item, &case["model"], at)?,
                    });
                }
                Tree::Select {
                    property,
                    arguments: arguments(
                        v,
                        &["type", "property", "cases", "fallback", "transformation"],
                    ),
                    cases,
                    fallback: self.fallback(item, v, at)?,
                }
            }
            "range_dispatch" => {
                let mut entries = Vec::new();
                for entry in list("entries") {
                    entries.push(Entry {
                        threshold: num(entry["threshold"].as_f64().unwrap_or(0.0)),
                        model: self.modern(item, &entry["model"], at)?,
                    });
                }
                entries.sort_by(|a, b| a.threshold.0.total_cmp(&b.threshold.0));
                Tree::RangeDispatch {
                    property,
                    arguments: arguments(
                        v,
                        &[
                            "type",
                            "property",
                            "scale",
                            "entries",
                            "fallback",
                            "transformation",
                        ],
                    ),
                    scale: num(v["scale"].as_f64().unwrap_or(1.0)),
                    entries,
                    fallback: self.fallback(item, v, at)?,
                }
            }
            "bundle/selected_item" => Tree::Selected,
            "empty" => Tree::Empty,
            other => {
                self.problem(item, &format!("a node of the type {other:?}"));
                return Ok(Node::Plain(0));
            }
        }
        .into())
    }

    fn fallback(&mut self, item: &str, v: &Value, at: Mat) -> Result<Option<Node>> {
        let node = v.get("fallback").map(|f| self.modern(item, f, at));
        node.transpose()
    }
}

/// A model of the entity renderer, from the file's words into those of the entity file.
fn special(v: &Value) -> Special {
    let kind = short(v["type"].as_str().unwrap_or_default()).to_string();
    let mut from = arguments(v, &["type"]);
    let mut arguments = Map::new();
    let mut take = |key: &str| from.remove(key).filter(|v| !v.is_null());
    let text = |v: Option<Value>| v.as_ref().and_then(|v| v.as_str().map(str::to_string));
    let mut set = |key: &str, v: Option<Value>| {
        if let Some(v) = v {
            arguments.insert(key.to_string(), v);
        }
    };
    let kind = match kind.as_str() {
        "chest" => {
            set("material", take("texture"));
            set("type", take("chest_type"));
            kind
        }
        "bed" => {
            set("color", take("texture"));
            kind
        }
        "head" => {
            set("type", take("kind"));
            kind
        }
        "player_head" => {
            set("type", Some("player".into()));
            "head".to_string()
        }
        "shulker_box" => {
            // (`shulker` is the one without a colour)
            let texture = text(take("texture")).unwrap_or_default();
            set("color", texture.strip_prefix("shulker_").map(Value::from));
            kind
        }
        "copper_golem_statue" => {
            let texture = text(take("texture")).unwrap_or_default();
            let file = texture.rsplit('/').next().unwrap_or_default();
            let name = file.strip_suffix(".png").unwrap_or(file);
            let weathering = name.strip_prefix("copper_golem_");
            set("weathering", weathering.map(Value::from));
            kind
        }
        _ => kind,
    };
    arguments.append(&mut from);
    Special { kind, arguments }
}

// ---- overrides ---------------------------------------------------------------------------------

/// Nodes one item may have: a jar with hundreds of conditions at once would have too many.
const MAX_NODES: usize = 4096;

/// One line of a model's overrides: it counts when every property is at least its number.
#[derive(Debug, Clone, PartialEq)]
pub struct Override {
    pub when: Vec<(String, f64)>,
    pub model: Node,
}

/// How a property of the older versions is asked for in a tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// 0 or 1.
    Yes,
    Number,
}

fn asked(property: &str) -> Option<Asked> {
    Some(match property {
        "pulling" | "blocking" | "throwing" | "cast" | "broken" | "damaged" | "charged"
        | "firework" | "lefthanded" => Asked::Yes,
        "pull" | "angle" | "time" | "damage" | "cooldown" | "custom_model_data" => Asked::Number,
        _ => return None,
    })
}

fn with(property: &str, arguments: &[(&str, &str)]) -> (String, Map<String, Value>) {
    let field = |(k, v): &(&str, &str)| ((*k).to_string(), Value::from(*v));
    (
        property.to_string(),
        arguments.iter().map(field).collect::<Map<_, _>>(),
    )
}

fn condition(property: &str, arguments: &[(&str, &str)], yes: Node, no: Node) -> Node {
    let (property, arguments) = with(property, arguments);
    Tree::Condition {
        property,
        arguments,
        on_true: yes,
        on_false: no,
    }
    .into()
}

/// A choice with one case.
pub fn select(property: &str, when: &[&str], yes: Node, no: Node) -> Node {
    let (property, arguments) = with(property, &[]);
    Tree::Select {
        property,
        arguments,
        cases: vec![Case {
            when: when.iter().map(|w| (*w).to_string()).collect(),
            model: yes,
        }],
        fallback: Some(no),
    }
    .into()
}

pub fn range(
    property: &str,
    arguments: &[(&str, &str)],
    scale: f64,
    entries: Vec<Entry>,
    fallback: Node,
) -> Node {
    let (property, arguments) = with(property, arguments);
    Tree::RangeDispatch {
        property,
        arguments,
        scale: num(scale),
        entries,
        fallback: Some(fallback),
    }
    .into()
}

/// A clock shows the time in the overworld and anything elsewhere.
pub fn clock(entries: &[Entry], fallback: &Node) -> Node {
    let shows = |source: &str| {
        range(
            "time",
            &[("source", source)],
            1.0,
            entries.to_vec(),
            fallback.clone(),
        )
    };
    select(
        "context_dimension",
        &["overworld"],
        shows("daytime"),
        shows("random"),
    )
}

fn compass(entries: &[Entry], fallback: &Node, target: &str) -> Node {
    range(
        "compass",
        &[("target", target)],
        1.0,
        entries.to_vec(),
        fallback.clone(),
    )
}

/// The tree of a model with overrides. The last line that counts wins; `base` is drawn when none does.
/// `lodestones`: compasses may point to one (from 1.16 on).
pub fn overridden(item: &str, lines: Vec<Override>, base: Node, lodestones: bool) -> Node {
    // (a property the client does not know keeps its line from counting)
    let known = |o: &Override| o.when.iter().all(|w| asked(&w.0).is_some());
    let lines: Vec<Override> = lines.into_iter().filter(known).collect();
    let mut left = MAX_NODES;
    build(item, &lines, base, lodestones, &mut left)
}

fn build(item: &str, lines: &[Override], base: Node, lodestones: bool, left: &mut usize) -> Node {
    // a line without conditions hides those before it
    let (base, lines) = match lines.iter().rposition(|l| l.when.is_empty()) {
        Some(i) => (lines[i].model.clone(), &lines[i + 1..]),
        None => (base, lines),
    };
    let Some(last) = lines.last() else {
        return base;
    };
    if *left == 0 {
        return base;
    }
    *left -= 1;
    let is_yes = |w: &&(String, f64)| asked(&w.0) == Some(Asked::Yes);
    let ask = last.when.iter().find(is_yes).unwrap_or(&last.when[0]);
    let property = ask.0.clone();

    // the lines that can still count when the property has this value
    let given = |value: f64| -> Vec<Override> {
        let still = |l: &Override| l.when.iter().all(|w| w.0 != property || value >= w.1);
        let rest = |l: &Override| Override {
            when: l.when.iter().filter(|w| w.0 != property).cloned().collect(),
            model: l.model.clone(),
        };
        lines.iter().filter(|l| still(l)).map(rest).collect()
    };
    let mut at = |value: f64| build(item, &given(value), base.clone(), lodestones, left);
    if asked(&property) == Some(Asked::Yes) {
        let (yes, no) = (at(1.0), at(0.0));
        return match property.as_str() {
            "pulling" | "blocking" | "throwing" => condition("using_item", &[], yes, no),
            "cast" => condition("fishing_rod/cast", &[], yes, no),
            "charged" => select("charge_type", &["arrow", "rocket"], yes, no),
            "firework" => select("charge_type", &["rocket"], yes, no),
            "lefthanded" => select("main_hand", &["left"], yes, no),
            other => condition(other, &[], yes, no),
        };
    }
    let mut steps: Vec<f64> = lines
        .iter()
        .flat_map(|l| &l.when)
        .filter(|w| w.0 == property)
        .map(|w| w.1)
        .collect();
    steps.sort_by(f64::total_cmp);
    steps.dedup();
    let fallback = at(f64::NEG_INFINITY);
    let mut entries: Vec<Entry> = Vec::with_capacity(steps.len());
    for step in steps {
        let entry = Entry {
            threshold: num(step),
            model: at(step),
        };
        entries.push(entry);
    }
    match property.as_str() {
        "pull" if item == "crossbow" => range("crossbow/pull", &[], 1.0, entries, fallback),
        // (the bow counts in seconds)
        "pull" => range("use_duration", &[], 0.05, entries, fallback),
        "time" => clock(&entries, &fallback),
        "angle" if lodestones => condition(
            "has_component",
            &[("component", "lodestone_tracker")],
            compass(&entries, &fallback, "lodestone"),
            compass(&entries, &fallback, "spawn"),
        ),
        "angle" => compass(&entries, &fallback, "spawn"),
        other => range(other, &[], 1.0, entries, fallback),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn line(when: &[(&str, f64)], model: usize) -> Override {
        Override {
            when: when.iter().map(|(p, v)| ((*p).to_string(), *v)).collect(),
            model: Node::Plain(model),
        }
    }

    fn written(item: &str, lines: &[Override], lodestones: bool) -> Value {
        let tree = overridden(item, lines.to_vec(), Node::Plain(1), lodestones);
        serde_json::to_value(tree).unwrap()
    }

    #[test]
    fn a_bow_is_drawn() {
        let bow = [
            line(&[("pulling", 1.0)], 2),
            line(&[("pull", 0.65), ("pulling", 1.0)], 3),
            line(&[("pull", 0.9), ("pulling", 1.0)], 4),
        ];
        let want = json!({
            "type": "condition", "property": "using_item",
            "on_true": {
                "type": "range_dispatch", "property": "use_duration", "scale": 0.05,
                "entries": [{"threshold": 0.65, "model": 3}, {"threshold": 0.9, "model": 4}],
                "fallback": 2,
            },
            "on_false": 1,
        });
        assert_eq!(written("bow", &bow, false), want);
    }

    /// As 26.x has it in its file.
    #[test]
    fn a_crossbow_is_loaded() {
        let crossbow = [
            line(&[("pulling", 1.0)], 2),
            line(&[("pull", 0.58), ("pulling", 1.0)], 3),
            line(&[("pull", 1.0), ("pulling", 1.0)], 4),
            line(&[("charged", 1.0)], 5),
            line(&[("charged", 1.0), ("firework", 1.0)], 6),
        ];
        let want = json!({
            "type": "select", "property": "charge_type",
            "cases": [{"when": ["arrow", "rocket"], "model": {
                "type": "select", "property": "charge_type",
                "cases": [{"when": ["rocket"], "model": 6}], "fallback": 5,
            }}],
            "fallback": {
                "type": "condition", "property": "using_item",
                "on_true": {
                    "type": "range_dispatch", "property": "crossbow/pull",
                    "entries": [{"threshold": 0.58, "model": 3}, {"threshold": 1, "model": 4}],
                    "fallback": 2,
                },
                "on_false": 1,
            },
        });
        assert_eq!(written("crossbow", &crossbow, true), want);
    }

    #[test]
    fn needles_and_unknown_properties() {
        let compass = [
            line(&[("angle", 0.0)], 2),
            line(&[("angle", 0.5)], 3),
            line(&[("some_mod", 1.0)], 9),
        ];
        let needle = |target: &str| {
            json!({
                "type": "range_dispatch", "property": "compass", "target": target,
                "entries": [{"threshold": 0, "model": 2}, {"threshold": 0.5, "model": 3}],
                "fallback": 1,
            })
        };
        assert_eq!(written("compass", &compass, false), needle("spawn"));
        let both = written("compass", &compass, true);
        assert_eq!(both["on_true"], needle("lodestone"));
        assert_eq!(both["component"], "lodestone_tracker");
        assert_eq!(written("stick", &compass[2..], true), 1);
        // too much to write down: it ends
        let many: Vec<Override> = (0..40)
            .map(|i| {
                line(
                    &[
                        ("damage", f64::from(i)),
                        ("cooldown", f64::from(i % 7)),
                        ("pull", f64::from(i % 5)),
                        ("custom_model_data", f64::from(40 - i)),
                    ],
                    2,
                )
            })
            .collect();
        assert!(serde_json::to_string(&written("stick", &many, true)).is_ok());
    }

    #[test]
    fn special_models_speak_like_the_entity_file() {
        let of = |v: Value| serde_json::to_value(special(&v)).unwrap();
        for (from, to) in [
            (
                json!({"type": "minecraft:chest", "texture": "minecraft:copper_exposed"}),
                json!({"kind": "chest", "material": "copper_exposed"}),
            ),
            (
                json!({"type": "minecraft:bed", "part": "head", "texture": "minecraft:red"}),
                json!({"kind": "bed", "part": "head", "color": "red"}),
            ),
            (
                json!({"type": "minecraft:head", "kind": "creeper"}),
                json!({"kind": "head", "type": "creeper"}),
            ),
            (
                json!({"type": "minecraft:player_head"}),
                json!({"kind": "head", "type": "player"}),
            ),
            (
                json!({"type": "shulker_box", "texture": "minecraft:shulker_light_blue"}),
                json!({"kind": "shulker_box", "color": "light_blue"}),
            ),
            (
                json!({"type": "shulker_box", "texture": "minecraft:shulker"}),
                json!({"kind": "shulker_box"}),
            ),
            (
                json!({"type": "minecraft:copper_golem_statue", "pose": "star",
                    "texture": "minecraft:textures/entity/copper_golem/copper_golem_oxidized.png"}),
                json!({"kind": "copper_golem_statue", "pose": "star", "weathering": "oxidized"}),
            ),
            (
                json!({"type": "minecraft:new", "thing": "minecraft:x", "n": 1}),
                json!({"kind": "new", "thing": "x", "n": 1}),
            ),
        ] {
            assert_eq!(of(from), to);
        }
    }
}
