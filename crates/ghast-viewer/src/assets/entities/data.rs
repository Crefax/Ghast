//! What the page's entity files hold. The TypeScript side of this contract, with the meaning of every
//! field, is `web/src/shared/entity-data.ts`; names and defaults here follow it.

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

/// The packs, in the order [`Texture::pack`] counts: keys of the manifest's files.
pub const PACKS: [&str; 4] = [
    "entityPack",
    "equipmentPack",
    "blockEntityPack",
    "paintingPack",
];

/// A `float` of the client, written with as few digits as say it, a whole one without a fraction.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Real(pub f32);

impl Serialize for Real {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 16_777_216.0 {
            s.serialize_i32(self.0 as i32)
        } else {
            s.serialize_f32(self.0)
        }
    }
}

pub type Vec3 = [Real; 3];

#[must_use]
pub fn vec3(v: [f32; 3]) -> Vec3 {
    v.map(Real)
}

fn none<T>(v: &Option<T>) -> bool {
    v.is_none()
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_zero3(v: &Vec3) -> bool {
    v.iter().all(|v| v.0 == 0.0)
}
fn is_one3(v: &Vec3) -> bool {
    v.iter().all(|v| v.0 == 1.0)
}
fn is_one2(v: &[Real; 2]) -> bool {
    v.iter().all(|v| v.0 == 1.0)
}
fn all_sides(v: &u8) -> bool {
    *v == ALL_SIDES
}
fn is_cutout(v: &Draw) -> bool {
    *v == Draw::Cutout
}
fn is_opaque(v: &u8) -> bool {
    *v == 0
}

/// Model layers, poses and the like by name.
pub type Named<T> = BTreeMap<String, T>;

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entities {
    pub textures: Vec<Texture>,
    pub trees: Vec<Tree>,
    pub layers: Named<usize>,
    pub entities: Named<EntityLook>,
    pub blocks: BTreeMap<&'static str, BlockLook>,
    pub poses: Named<Pose>,
    pub clips: Named<Clip>,
    pub equipment: Named<Equipment>,
    #[serde(skip_serializing_if = "none")]
    pub trims: Option<Trims>,
    pub paintings: Named<Painting>,
    pub painting_back: TexturePart,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Texture {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub pack: usize,
    pub at: usize,
    pub len: usize,
    /// 0 opaque, 1 cut out, 2 blended.
    #[serde(skip_serializing_if = "is_opaque")]
    pub alpha: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<(u32, u32)>,
    #[serde(skip_serializing_if = "is_false")]
    pub interpolate: bool,
    #[serde(skip_serializing_if = "none")]
    pub hat: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct TexturePart {
    pub tex: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// A model: parents before their children, the root first.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Tree {
    pub size: [u32; 2],
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    pub name: String,
    #[serde(skip_serializing_if = "none")]
    pub parent: Option<usize>,
    #[serde(skip_serializing_if = "is_zero3")]
    pub at: Vec3,
    #[serde(skip_serializing_if = "is_zero3")]
    pub rot: Vec3,
    #[serde(skip_serializing_if = "is_one3")]
    pub scale: Vec3,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cubes: Vec<Cube>,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
}

impl Part {
    #[must_use]
    pub fn new(name: &str, parent: Option<usize>) -> Part {
        Part {
            name: name.to_string(),
            parent,
            at: Vec3::default(),
            rot: Vec3::default(),
            scale: [Real(1.0); 3],
            cubes: Vec::new(),
            hidden: false,
        }
    }
}

/// [`Cube::sides`] with none left out: bit 0 is -y, then +y, -z, +z, -x, +x.
pub const ALL_SIDES: u8 = 0b11_1111;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Cube {
    pub uv: [Real; 2],
    pub from: Vec3,
    pub size: Vec3,
    #[serde(skip_serializing_if = "is_zero3")]
    pub grow: Vec3,
    #[serde(skip_serializing_if = "is_false")]
    pub mirror: bool,
    #[serde(skip_serializing_if = "is_one2")]
    pub uv_scale: [Real; 2],
    #[serde(skip_serializing_if = "all_sides")]
    pub sides: u8,
}

/// How a texture gets on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Draw {
    Solid,
    #[default]
    Cutout,
    CutoutCull,
    Translucent,
    TranslucentCull,
    Emissive,
    Eyes,
    Swirl,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelUse {
    pub tree: usize,
    pub pose: String,
    #[serde(skip_serializing_if = "is_cutout")]
    pub draw: Draw,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Pose {
    #[serde(skip_serializing_if = "none")]
    pub base: Option<String>,
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub clips: Named<String>,
}

/// The value of a condition.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Is {
    True,
    Named(String),
}

impl Serialize for Is {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Is::True => s.serialize_bool(true),
            Is::Named(name) => s.serialize_str(name),
        }
    }
}

pub type When = Named<Is>;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Rule {
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub when: When,
    #[serde(skip_serializing_if = "none")]
    pub tex: Option<usize>,
    #[serde(skip_serializing_if = "none")]
    pub model: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Sprite {
    pub scale: Real,
    #[serde(skip_serializing_if = "is_false")]
    pub bright: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct EntityLook {
    pub renderer: String,
    /// Radius, and the strength when it is not 1.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadow: Vec<Real>,
    #[serde(skip_serializing_if = "none")]
    pub scale: Option<Real>,
    #[serde(skip_serializing_if = "none")]
    pub flip: Option<Real>,
    #[serde(skip_serializing_if = "none")]
    pub glow: Option<i32>,
    #[serde(skip_serializing_if = "none")]
    pub sprite: Option<Sprite>,
    pub models: Named<ModelUse>,
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extras: Vec<Extra>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Extra {
    pub kind: String,
    #[serde(skip_serializing_if = "Named::is_empty")]
    pub models: Named<ModelUse>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
    #[serde(skip_serializing_if = "none")]
    pub draw: Option<Draw>,
    #[serde(skip_serializing_if = "none")]
    pub slot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct BlockLook {
    pub models: Named<ModelUse>,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clip {
    pub length: Real,
    #[serde(rename = "loop", skip_serializing_if = "is_false")]
    pub looping: bool,
    pub parts: Named<Vec<Channel>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Channel {
    pub of: &'static str,
    pub frames: Vec<Keyframe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Keyframe {
    pub t: Real,
    pub v: Vec3,
    #[serde(skip_serializing_if = "none")]
    pub pre: Option<Vec3>,
    #[serde(skip_serializing_if = "is_false")]
    pub smooth: bool,
}

pub type Equipment = Named<Vec<EquipmentLayer>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EquipmentLayer {
    pub tex: usize,
    /// The colour without a dye, `Some(None)`: not drawn then.
    #[serde(skip_serializing_if = "none")]
    pub dye: Option<Option<u32>>,
    #[serde(skip_serializing_if = "is_false")]
    pub player: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Trims {
    pub patterns: Named<TrimPattern>,
    pub key: Vec<u32>,
    pub palettes: Named<Vec<u32>>,
    pub darker: Named<Named<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct TrimPattern {
    pub tex: Named<usize>,
    #[serde(skip_serializing_if = "is_false")]
    pub decal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Painting {
    #[serde(flatten)]
    pub part: TexturePart,
    /// In blocks.
    pub size: [u32; 2],
}
