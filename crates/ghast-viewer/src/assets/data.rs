//! What the page's block files hold. The TypeScript side of this contract, with the meaning of every
//! field, is `web/src/shared/data.ts`; names and defaults here follow it.

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

/// Raised when the layout of a file changes ([`Manifest::format`]).
pub const FORMAT: u32 = 1;

/// Direction names in vanilla's order (the index everywhere a direction is a number).
pub const DIRS: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

/// A number as JavaScript prints it: a whole one without a fraction.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Num(pub f64);

impl Serialize for Num {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0.fract() == 0.0 && self.0.abs() < 9.0e15 {
            s.serialize_i64(self.0 as i64)
        } else {
            s.serialize_f64(self.0)
        }
    }
}

pub type Vec3 = [Num; 3];

fn is_zero(v: &u8) -> bool {
    *v == 0
}
fn is_no_turn(v: &u16) -> bool {
    *v == 0
}
fn is_one(v: &u32) -> bool {
    *v == 1
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_true(v: &bool) -> bool {
    *v
}

/// The manifest of a data set: which file (a name below `v2/`) holds what.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Manifest {
    pub format: u32,
    pub id: &'static str,
    pub family: &'static str,
    /// The version of the jar, when it is not the set's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jar: Option<&'static str>,
    pub files: BTreeMap<&'static str, String>,
}

/// `blocks`: everything about blocks but the per-state numbers ([`StateTable`]) and the pixels.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocks {
    pub textures: Vec<Texture>,
    pub models: Vec<Model>,
    pub refs: Vec<ModelRef>,
    pub visuals: Vec<Visual>,
    pub blocks: Vec<BlockInfo>,
    pub properties: Vec<(String, Vec<String>)>,
    pub sides: Vec<[u16; 16]>,
    /// Indices into `sides`, by direction.
    pub side_sets: Vec<[u8; 6]>,
    pub group_sets: Vec<[u8; 6]>,
    pub shapes: Vec<Vec<Num>>,
    pub fluids: Fluids,
    pub destroy: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy: Option<Legacy>,
}

/// How a texture's alpha is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Alpha {
    #[default]
    Solid = 0,
    Cutout = 1,
    Translucent = 2,
}

impl Alpha {
    fn is_solid(&self) -> bool {
        *self == Alpha::Solid
    }
}

impl Serialize for Alpha {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

/// How a texture's mipmaps are made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mip {
    #[default]
    Mean,
    Cutout,
    StrictCutout,
    DarkCutout,
    /// As the versions before 26.x do.
    Legacy,
}

impl Mip {
    fn is_mean(&self) -> bool {
        *self == Mip::Mean
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Texture {
    pub name: String,
    pub size: u32,
    /// Byte offset in the block pack.
    pub at: usize,
    /// Frames in the pack.
    #[serde(skip_serializing_if = "is_one")]
    pub count: u32,
    /// `(frame, ticks)`; empty: not animated.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<(u32, u32)>,
    #[serde(skip_serializing_if = "is_false")]
    pub interpolate: bool,
    #[serde(skip_serializing_if = "Alpha::is_solid")]
    pub alpha: Alpha,
    #[serde(skip_serializing_if = "Mip::is_mean")]
    pub mip: Mip,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Fluids {
    pub water: FluidTextures,
    pub lava: FluidTextures,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct FluidTextures {
    pub still: usize,
    pub flow: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlay: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Model {
    #[serde(skip_serializing_if = "is_true")]
    pub ao: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub particle: Option<usize>,
    pub elements: Vec<Element>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    pub from: Vec3,
    pub to: Vec3,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rot: Option<ElementRotation>,
    #[serde(skip_serializing_if = "is_true")]
    pub shade: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shade_as: Option<&'static str>,
    #[serde(skip_serializing_if = "is_zero")]
    pub glow: u8,
    pub faces: Faces,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ElementRotation {
    pub origin: Vec3,
    /// Degrees about x, then y, then z.
    pub angles: Vec3,
    #[serde(skip_serializing_if = "is_false")]
    pub rescale: bool,
}

/// The faces of an element by direction index ([`DIRS`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Faces(pub [Option<Face>; 6]);

impl Serialize for Faces {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_map(
            DIRS.iter()
                .zip(&self.0)
                .filter_map(|(d, f)| Some((d, f.as_ref()?))),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Face {
    pub uv: [Num; 4],
    pub tex: usize,
    #[serde(skip_serializing_if = "is_no_turn")]
    pub rot: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cull: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tint: Option<u8>,
    #[serde(skip_serializing_if = "Alpha::is_solid")]
    pub layer: Alpha,
}

/// A model with its turn about the block's middle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub struct ModelRef {
    pub model: usize,
    #[serde(skip_serializing_if = "is_no_turn")]
    pub x: u16,
    #[serde(skip_serializing_if = "is_no_turn")]
    pub y: u16,
    #[serde(skip_serializing_if = "is_no_turn")]
    pub z: u16,
    #[serde(skip_serializing_if = "is_false")]
    pub uvlock: bool,
}

/// All parts are drawn.
pub type Visual = Vec<Part>;

/// One part of a visual.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(untagged)]
pub enum Part {
    One(usize),
    /// `(ref, weight)`, chosen by position.
    Choice(Vec<(usize, u32)>),
}

/// The colour of a tint index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Tint {
    Rule(&'static str),
    Color(u32),
    None(()),
}

/// Drawn in one layer whatever the faces say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Solid = 0,
    Cutout = 1,
    Translucent = 2,
    /// Cut out, without mipmaps.
    CutoutFull = 3,
}

impl Serialize for Layer {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BlockInfo {
    pub name: String,
    pub first: u32,
    pub count: u32,
    /// Indices into [`Blocks::properties`], the slowest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<usize>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tint: Vec<Tint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<[f32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layer: Option<Layer>,
    #[serde(skip_serializing_if = "is_false")]
    pub multipart: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fluid: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<&'static str>,
}

/// Blockstates file → key → visual.
pub type LegacyFiles = BTreeMap<String, BTreeMap<String, usize>>;

/// The blockstates files of 1.8.9 and 1.12.2 with their keys.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Legacy {
    /// File → key → visual.
    pub files: LegacyFiles,
    /// State id → file and key without neighbours.
    pub states: BTreeMap<u32, (String, String)>,
}

/// Bits of [`State::flags`].
pub mod flag {
    pub const AIR: u16 = 1;
    pub const OPAQUE: u16 = 2;
    pub const DARK: u16 = 4;
    pub const PERMEABLE: u16 = 8;
    pub const FULL_COLLISION: u16 = 16;
    pub const SHAPE_LIGHT: u16 = 32;
    pub const EMISSIVE: u16 = 64;
    pub const STOPS_RAIN: u16 = 128;
    pub const NEIGHBOUR_LIGHT: u16 = 256;
    pub const SOLID: u16 = 512;
}

/// One row of the state table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// Into [`Blocks::visuals`].
    pub visual: u16,
    /// Into [`Blocks::side_sets`].
    pub own: u16,
    pub cover: u16,
    /// Into [`Blocks::group_sets`].
    pub groups: u16,
    /// Into [`Blocks::shapes`].
    pub outline: u16,
    /// [`flag`] bits.
    pub flags: u16,
    /// Emitted << 4 | dampening.
    pub light: u8,
    /// Kind (1 water, 2 lava) << 5 | falling << 4 | amount.
    pub fluid: u8,
    /// Into [`Blocks::shapes`].
    pub camera: u16,
}

/// A column of the state table: its name and its value in a row.
pub type Column<T> = (&'static str, fn(&State) -> T);

/// `states`: the binary table, column by column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StateTable(pub Vec<State>);

impl StateTable {
    /// The first word of the file: `GVST`.
    pub const MAGIC: u32 = 0x5453_5647;
    /// Bytes before the first column.
    pub const HEADER: usize = 16;
    /// The columns of 16 bits, then those of 8.
    pub const U16: [Column<u16>; 6] = [
        ("visual", |s| s.visual),
        ("own", |s| s.own),
        ("cover", |s| s.cover),
        ("groups", |s| s.groups),
        ("outline", |s| s.outline),
        ("flags", |s| s.flags),
    ];
    pub const U8: [Column<u8>; 2] = [("light", |s| s.light), ("fluid", |s| s.fluid)];
    /// Columns added later come last: a page that does not know them reads the others.
    pub const U16_MORE: [Column<u16>; 1] = [("camera", |s| s.camera)];

    /// The file.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        // (an odd number of byte columns would leave the last ones on odd addresses)
        const { assert!(Self::U8.len().is_multiple_of(2)) };
        let row = 2 * Self::U16.len() + Self::U8.len() + 2 * Self::U16_MORE.len();
        let mut out = Vec::with_capacity(Self::HEADER + row * self.0.len());
        for v in [Self::MAGIC, FORMAT, self.0.len() as u32, 0] {
            out.extend(v.to_le_bytes());
        }
        for (_, get) in Self::U16 {
            out.extend(self.0.iter().flat_map(|s| get(s).to_le_bytes()));
        }
        for (_, get) in Self::U8 {
            out.extend(self.0.iter().map(get));
        }
        for (_, get) in Self::U16_MORE {
            out.extend(self.0.iter().flat_map(|s| get(s).to_le_bytes()));
        }
        out
    }
}

/// `biomes`.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Biomes {
    pub biomes: Vec<Biome>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Biome {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<u16>,
    pub temperature: Num,
    pub downfall: Num,
    #[serde(skip_serializing_if = "is_true")]
    pub precipitation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grass: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foliage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_foliage: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grass_modifier: Option<&'static str>,
    pub water: u32,
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub visual: serde_json::Map<String, serde_json::Value>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_left_out() {
        let face = Face {
            uv: [Num(0.0), Num(0.5), Num(16.0), Num(16.0)],
            tex: 3,
            rot: 0,
            cull: Some("down"),
            tint: None,
            layer: Alpha::Solid,
        };
        let mut faces = Faces::default();
        faces.0[0] = Some(face);
        let model = Model {
            ao: true,
            particle: None,
            elements: vec![Element {
                from: [Num(0.0); 3],
                to: [Num(16.0); 3],
                rot: None,
                shade: true,
                shade_as: None,
                glow: 0,
                faces,
            }],
        };
        assert_eq!(
            serde_json::to_string(&model).unwrap(),
            r#"{"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"down":{"uv":[0,0.5,16,16],"tex":3,"cull":"down"}}}]}"#
        );
        let visual: Visual = vec![Part::One(4), Part::Choice(vec![(1, 1), (2, 3)])];
        assert_eq!(serde_json::to_string(&visual).unwrap(), "[4,[[1,1],[2,3]]]");
        let tints = [Tint::None(()), Tint::Rule("grass"), Tint::Color(255)];
        assert_eq!(
            serde_json::to_string(&tints).unwrap(),
            r#"[null,"grass",255]"#
        );
    }

    #[test]
    fn the_state_table_is_column_by_column() {
        let state = |n: u8| State {
            visual: 0x100 + u16::from(n),
            own: 2,
            cover: 3,
            groups: 4,
            outline: 5,
            flags: flag::OPAQUE | flag::NEIGHBOUR_LIGHT,
            light: 0xf0 | n,
            fluid: 0x28,
            camera: 0x600 + u16::from(n),
        };
        let b = StateTable(vec![state(1), state(2)]).to_bytes();
        assert_eq!(b.len(), StateTable::HEADER + 2 * 16);
        assert_eq!(b[..4], *b"GVST");
        assert_eq!(b[8..12], [2, 0, 0, 0]);
        assert_eq!(b[16..20], [1, 1, 2, 1], "visual");
        assert_eq!(b[36..40], [2, 1, 2, 1], "flags");
        assert_eq!(b[40..44], [0xf1, 0xf2, 0x28, 0x28], "light, fluid");
        assert_eq!(b[44..], [1, 6, 2, 6], "camera");
    }

    /// The page reads the table by the names and numbers in `data.ts` (not part of the package).
    #[test]
    fn the_page_knows_the_same_table() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/web/src/shared/data.ts");
        let Ok(ts) = std::fs::read_to_string(path) else {
            return;
        };
        let list = |key: &str, names: &[&str]| {
            let names: Vec<String> = names.iter().map(|n| format!("'{n}'")).collect();
            format!("{key}: [{}],", names.join(", "))
        };
        let mut lines = vec![
            format!("magic: {:#x},", StateTable::MAGIC),
            format!("format: {FORMAT},"),
            format!("header: {},", StateTable::HEADER),
            list("u16", &StateTable::U16.map(|c| c.0)),
            list("u8", &StateTable::U8.map(|c| c.0)),
            list("u16More", &StateTable::U16_MORE.map(|c| c.0)),
        ];
        for (name, bit) in [
            ("Air", flag::AIR),
            ("Opaque", flag::OPAQUE),
            ("Dark", flag::DARK),
            ("Permeable", flag::PERMEABLE),
            ("FullCollision", flag::FULL_COLLISION),
            ("ShapeLight", flag::SHAPE_LIGHT),
            ("Emissive", flag::EMISSIVE),
            ("StopsRain", flag::STOPS_RAIN),
            ("NeighbourLight", flag::NEIGHBOUR_LIGHT),
            ("Solid", flag::SOLID),
        ] {
            lines.push(format!("{name}: {bit},"));
        }
        for l in lines {
            assert!(ts.contains(&format!("  {l}")), "data.ts: {l}");
        }
    }
}
