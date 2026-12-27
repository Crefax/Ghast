//! What the page's item file holds. The TypeScript side of this contract, with the meaning of every
//! field, is `web/src/shared/item-data.ts`; names and defaults here follow it.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use super::super::data::{Element, Num, Texture};

fn none<T>(v: &Option<T>) -> bool {
    v.is_none()
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_first(v: &usize) -> bool {
    *v == 0
}
fn is_one(v: &Num) -> bool {
    v.0 == 1.0
}
fn is_identity(m: &Matrix) -> bool {
    *m == Matrix::default()
}

/// A number with six decimals: what a `float` of the client is worth.
#[must_use]
pub fn num(v: f64) -> Num {
    Num((v * 1e6).round() / 1e6)
}

/// Things by the name of an item, effect, potion, ….
pub type Named<T> = BTreeMap<String, T>;

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Items {
    pub textures: Vec<Texture>,
    pub models: Vec<Model>,
    pub displays: Vec<Display>,
    pub items: Named<Node>,
    /// `dye:4`, `351:4`, `bow` or `261` → name in `items` (legacy family).
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub ids: Named<String>,
    /// The English names by the same keys.
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub names: Named<String>,
    /// 1 uncommon, 2 rare, 3 epic.
    pub rarity: Named<u8>,
    pub foil: Vec<String>,
    /// Potions with an effect glitter too.
    #[serde(rename = "potionFoil", skip_serializing_if = "is_false")]
    pub potion_foil: bool,
    /// Slot and equipment.
    pub wear: Named<(&'static str, String)>,
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub swap: Named<Swap>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub oversized: Vec<String>,
    pub potions: Named<u32>,
    pub effects: Named<u32>,
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub eggs: Named<[u32; 2]>,
}

/// How the hand dips when the item is changed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Swap {
    /// Always `false`: not at all.
    Off(bool),
    Scale(Num),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Model {
    /// The same as this block model.
    #[serde(skip_serializing_if = "none")]
    pub block: Option<usize>,
    /// Textures over each other.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flat: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub boxes: Vec<Element>,
    /// The textures are those of the block file.
    #[serde(skip_serializing_if = "is_false")]
    pub block_textures: bool,
    #[serde(skip_serializing_if = "is_first")]
    pub display: usize,
    #[serde(skip_serializing_if = "is_false")]
    pub front: bool,
    #[serde(skip_serializing_if = "none")]
    pub particle: Option<usize>,
}

/// The places a model is seen in, in the order of [`Display`].
pub const CONTEXTS: [&str; 9] = [
    "thirdperson_righthand",
    "thirdperson_lefthand",
    "firstperson_righthand",
    "firstperson_lefthand",
    "head",
    "gui",
    "ground",
    "fixed",
    "on_shelf",
];

/// Angles, translation (blocks) and scale.
pub type Transform = [Num; 9];

/// The transform by place ([`CONTEXTS`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Display(pub [Option<Transform>; CONTEXTS.len()]);

impl Serialize for Display {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(
            CONTEXTS
                .iter()
                .zip(&self.0)
                .filter_map(|(c, t)| Some((c, t.as_ref()?))),
        )
    }
}

/// Column-major.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Matrix(pub [Num; 16]);

impl Default for Matrix {
    /// The identity.
    fn default() -> Self {
        Matrix(std::array::from_fn(|i| Num(f64::from(i % 5 == 0))))
    }
}

/// What an item draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Node {
    /// A model without tints.
    Plain(usize),
    Tree(Box<Tree>),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Tree {
    Model {
        model: usize,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        tints: Vec<Tint>,
        #[serde(skip_serializing_if = "is_identity")]
        at: Matrix,
    },
    Special {
        base: usize,
        special: Special,
        #[serde(skip_serializing_if = "is_identity")]
        at: Matrix,
    },
    Composite {
        models: Vec<Node>,
    },
    Condition {
        property: String,
        #[serde(flatten)]
        arguments: Map<String, Value>,
        on_true: Node,
        on_false: Node,
    },
    Select {
        property: String,
        #[serde(flatten)]
        arguments: Map<String, Value>,
        cases: Vec<Case>,
        #[serde(skip_serializing_if = "none")]
        fallback: Option<Node>,
    },
    RangeDispatch {
        property: String,
        #[serde(flatten)]
        arguments: Map<String, Value>,
        #[serde(skip_serializing_if = "is_one")]
        scale: Num,
        entries: Vec<Entry>,
        #[serde(skip_serializing_if = "none")]
        fallback: Option<Node>,
    },
    #[serde(rename = "bundle/selected_item")]
    Selected,
    Empty,
}

impl From<Tree> for Node {
    fn from(tree: Tree) -> Node {
        match tree {
            Tree::Model { model, tints, at } if tints.is_empty() && is_identity(&at) => {
                Node::Plain(model)
            }
            tree => Node::Tree(Box::new(tree)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Case {
    pub when: Vec<String>,
    pub model: Node,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub threshold: Num,
    pub model: Node,
}

/// The colour of a tint index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Tint {
    Color(u32),
    /// From the stack; `default` when it says nothing.
    By {
        #[serde(rename = "type")]
        kind: String,
        default: u32,
        #[serde(skip_serializing_if = "none")]
        index: Option<u32>,
    },
}

/// A model of the entity renderer: `kind` and what it needs to know, in the words of the entity file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Special {
    pub kind: String,
    #[serde(flatten)]
    pub arguments: Map<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(v: &impl Serialize) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn a_tree_is_written_like_the_clients() {
        let plain: Node = Tree::Model {
            model: 7,
            tints: Vec::new(),
            at: Matrix::default(),
        }
        .into();
        assert_eq!(json(&plain), "7");
        let tinted: Node = Tree::Model {
            model: 7,
            tints: vec![
                Tint::Color(0xff_ffff),
                Tint::By {
                    kind: "dye".into(),
                    default: 1,
                    index: None,
                },
            ],
            at: Matrix::default(),
        }
        .into();
        let pull = Tree::RangeDispatch {
            property: "use_duration".into(),
            arguments: Map::new(),
            scale: num(f64::from(0.05f32)),
            entries: vec![Entry {
                threshold: num(0.65),
                model: tinted,
            }],
            fallback: Some(plain.clone()),
        };
        let bow: Node = Tree::Condition {
            property: "using_item".into(),
            arguments: Map::new(),
            on_true: pull.into(),
            on_false: Tree::Selected.into(),
        }
        .into();
        assert_eq!(
            json(&bow),
            concat!(
                r#"{"type":"condition","property":"using_item","on_true":{"type":"range_dispatch","#,
                r#""property":"use_duration","scale":0.05,"entries":[{"threshold":0.65,"model":"#,
                r#"{"type":"model","model":7,"tints":[16777215,{"type":"dye","default":1}]}}],"#,
                r#""fallback":7},"on_false":{"type":"bundle/selected_item"}}"#
            )
        );
    }

    #[test]
    fn defaults_are_left_out() {
        assert_eq!(json(&Model::default()), "{}");
        let mut display = Display::default();
        assert_eq!(json(&display), "{}");
        display.0[5] = Some([30.0, 225.0, 0.0, 0.0, 0.0, 0.0, 0.625, 0.625, 0.625].map(num));
        assert_eq!(
            json(&display),
            r#"{"gui":[30,225,0,0,0,0,0.625,0.625,0.625]}"#
        );
        let mut arguments = Map::new();
        arguments.insert("material".into(), "ender".into());
        let mut at = Matrix::default();
        at.0[12] = num(0.5);
        let chest: Node = Tree::Special {
            base: 1,
            special: Special {
                kind: "chest".into(),
                arguments,
            },
            at,
        }
        .into();
        assert_eq!(
            json(&chest),
            concat!(
                r#"{"type":"special","base":1,"special":{"kind":"chest","material":"ender"},"#,
                r#""at":[1,0,0,0,0,1,0,0,0,0,1,0,0.5,0,0,1]}"#
            )
        );
        assert_eq!(
            json(&[Swap::Off(false), Swap::Scale(num(1.95))]),
            "[false,1.95]"
        );
    }
}
