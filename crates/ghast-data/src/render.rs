//! What a renderer needs to know of a block state besides its model: light, ambient occlusion and
//! which faces neighbours hide (feature `render`, off by default).
//!
//! Every version module has a `render` module with the same functions over its own states:
//!
//! | function | answer |
//! |---|---|
//! | `facts(state)` | the state's [`RenderFacts`] |
//! | `fact_id(state)`, `fact(id)`, `FACT_COUNT` | the same through a small number: many states share their facts |
//! | `face_hidden(state, neighbour, face)` | whether the client leaves out a face the model culls on that side |
//! | `side_sets()`, `sides()` | the shapes behind [`RenderFacts::own`] and [`RenderFacts::cover`] |
//! | `outline(state)` | the boxes drawn around the targeted block |
//! | `model_key(state)`, `asks_neighbours(block)` | 1.8.9 and 1.12.2: blockstates file and variant |
//!
//! Every value comes from the real client through the oracle (`tests/golden/<version>/render_facts.jsonl.gz`),
//! with see-through leaves (fancy graphics). The dump checks [the face rule](RenderFacts#which-faces-are-drawn)
//! against the client's own decision.
//!
//! Faces are numbered like vanilla's directions: 0 down (-Y), 1 up, 2 north (-Z), 3 south, 4 west
//! (-X), 5 east; `face ^ 1` is the opposite one.

/// The outline of one side of a block on the 1/16 grid: 16 rows of 16 bits, bit `u` of row `v`.
/// `v` is z on the down and up faces and y on the others; `u` is x, or z on the west and east faces.
pub type Side = [u16; 16];

/// Number of the side in every version's `sides()` that stands for no shape at all.
pub const SIDE_NONE: u8 = 0;
/// Number of the side that covers any face, also one that has no shape of its own.
pub const SIDE_WHOLE: u8 = 1;
/// Number of the side (in [`RenderFacts::own`] only) of a face that is never drawn: the bottom of
/// repeaters and comparators in 1.8.9 and 1.12.2.
pub const SIDE_NEVER: u8 = 2;

/// The render layer (material) of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RenderLayer {
    /// No transparency.
    Solid,
    /// Holes, with mipmaps.
    CutoutMipped,
    /// Holes, without mipmaps.
    Cutout,
    /// Blended.
    Translucent,
    /// Blended, drawn apart (1.16.5: tripwire).
    Tripwire,
}

/// Render facts of a block state.
///
/// # Which faces are drawn
///
/// A model face with a `cullface` is left out when one of these holds, with `b` the neighbour on that
/// side:
///
/// 1. `groups[face] != 0 && groups[face] == b.groups[face ^ 1]`: glass against glass, ice, panes, bars;
/// 2. the own side is [`SIDE_NEVER`];
/// 3. the neighbour's covering side (`b.cover`, side `face ^ 1`) is [`SIDE_WHOLE`];
/// 4. neither that side nor the own one (`own`, side `face`) is [`SIDE_NONE`], and every cell of the own
///    side is also in the neighbour's.
///
/// The rule is the same in every version: what differs between them is in the numbers.
///
/// # Light
///
/// Light entering the state loses [`dampening`](Self::dampening), at least 1 per block; only sky light
/// of 15 going straight down loses nothing where [`passes_sky`](Self::passes_sky) holds. From 1.14 on,
/// light between two states is also stopped when the side it leaves through and the side it enters
/// through cover the whole face together, or one of them is [`SIDE_WHOLE`]; take the sides from
/// `cover`, and [`SIDE_NONE`] for a state without [`shape_light`](Self::shape_light). In 1.8.9 and
/// 1.12.2 light enters a state with dampening 15 that gives off light itself, and then loses 1.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct RenderFacts {
    /// Block light given off, 0 to 15.
    pub emission: u8,
    /// Light lost on entering, 0 to 15 (15: nothing gets in).
    pub dampening: u8,
    /// Brightness the state gives to ambient occlusion corners: 0.2 or 1.0.
    pub shade: f32,
    /// Drawn from a block model. Otherwise the block is invisible, a fluid or drawn by the renderer of
    /// its block entity.
    pub model: bool,
    /// An opaque full cube.
    pub solid: bool,
    /// The collision shape is a full cube (1.8.9 and 1.12.2: `Block.renderAsNormalBlock`). Ambient
    /// occlusion then samples in front of a face that lies inside the block.
    pub full_collision: bool,
    /// The state's sides stop light, not only its dampening (never before 1.14).
    pub shape_light: bool,
    /// Ambient occlusion looks past the state to the corner behind it.
    pub permeable: bool,
    /// Drawn at full brightness.
    pub emissive: bool,
    /// 1.8.9 and 1.12.2: drawn with the brightest light among the block above and the four beside it
    /// instead of its own (slabs, stairs, farmland and every block that light passes through).
    pub neighbour_light: bool,
    /// The render layer; `None` from 26.1 on, where the client takes it from the texture.
    pub layer: Option<RenderLayer>,
    /// Number (in `side_sets()`) of the six sides that must be covered for the own faces to be hidden
    /// (1.8.9 and 1.12.2: only what the rule needs, not the block's real shape).
    pub own: u16,
    /// Number (in `side_sets()`) of the six sides as they cover the neighbours' faces and stop light.
    pub cover: u16,
    /// Per face 0, or the group of states that hide the faces between them.
    pub groups: [u8; 6],
}

impl RenderFacts {
    /// Sky light of 15 goes straight down through the state undimmed.
    #[must_use]
    pub const fn passes_sky(&self) -> bool {
        self.dampening == 0
    }
}

/// Emission, dampening, flags, own and covering side set, group set, layer + 1.
#[derive(Clone, Copy)]
pub(crate) struct Row(
    pub(crate) u8,
    pub(crate) u8,
    pub(crate) u8,
    pub(crate) u16,
    pub(crate) u16,
    pub(crate) u16,
    pub(crate) u8,
);

/// One version's generated tables.
pub(crate) struct Tables {
    /// Per block its states' common row, or with the top bit set where they start in `patterns`.
    pub(crate) blocks: &'static [u16],
    pub(crate) patterns: &'static [u16],
    pub(crate) rows: &'static [Row],
    pub(crate) side_sets: &'static [[u8; 6]],
    pub(crate) group_sets: &'static [[u8; 6]],
    pub(crate) sides: &'static [Side],
}

impl Tables {
    /// The row number of the block's state `offset`.
    pub(crate) fn id(&self, block: usize, offset: usize) -> u16 {
        let n = self.blocks[block];
        if n & 0x8000 == 0 {
            n
        } else {
            self.patterns[usize::from(n & 0x7fff) + offset]
        }
    }

    pub(crate) fn fact(&self, id: u16) -> Option<RenderFacts> {
        let &Row(emission, dampening, flags, own, cover, groups, layer) =
            self.rows.get(usize::from(id))?;
        // The order of `FLAGS` in codegen/data/src/render.rs.
        let flag = |bit: u8| flags >> bit & 1 != 0;
        Some(RenderFacts {
            emission,
            dampening,
            shade: if flag(7) { 0.2 } else { 1.0 },
            model: flag(0),
            solid: flag(1),
            full_collision: flag(2),
            shape_light: flag(3),
            permeable: flag(4),
            emissive: flag(5),
            neighbour_light: flag(6),
            layer: match layer {
                1 => Some(RenderLayer::Solid),
                2 => Some(RenderLayer::CutoutMipped),
                3 => Some(RenderLayer::Cutout),
                4 => Some(RenderLayer::Translucent),
                5 => Some(RenderLayer::Tripwire),
                _ => None,
            },
            own,
            cover,
            groups: self.group_sets[usize::from(groups)],
        })
    }

    /// The rule in the documentation of [`RenderFacts`], for two row numbers.
    pub(crate) fn hidden(&self, state: u16, neighbour: u16, face: usize) -> bool {
        let (a, b) = (
            &self.rows[usize::from(state)],
            &self.rows[usize::from(neighbour)],
        );
        let behind = face ^ 1;
        let group = self.group_sets[usize::from(a.5)][face];
        if group != 0 && group == self.group_sets[usize::from(b.5)][behind] {
            return true;
        }
        let own = self.side_sets[usize::from(a.3)][face];
        let cover = self.side_sets[usize::from(b.4)][behind];
        if own == SIDE_NEVER || cover == SIDE_WHOLE {
            return true;
        }
        let (o, c) = (
            &self.sides[usize::from(own)],
            &self.sides[usize::from(cover)],
        );
        own != SIDE_NONE && cover != SIDE_NONE && o.iter().zip(c).all(|(o, c)| o & !c == 0)
    }
}

/// Blockstates files and variants of a numeric-id version.
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) struct Keys {
    /// Per `id << 4 | meta` 0, or the key's number + 1.
    pub(crate) states: &'static [u16],
    /// End of each key in `text`.
    pub(crate) ends: &'static [u32],
    /// `file#variant`, concatenated.
    pub(crate) text: &'static str,
    /// Bit per block id.
    pub(crate) asks: &'static [u64],
}

#[cfg(any(feature = "v1_8", feature = "v1_12"))]
impl Keys {
    pub(crate) fn key(&self, raw: u16) -> Option<(&'static str, &'static str)> {
        let i = usize::from(*self.states.get(usize::from(raw))?).checked_sub(1)?;
        let start = i.checked_sub(1).map_or(0, |p| self.ends[p] as usize);
        self.text[start..self.ends[i] as usize].split_once('#')
    }

    pub(crate) fn asks(&self, block: u8) -> bool {
        self.asks[usize::from(block) / 64] >> (block % 64) & 1 != 0
    }
}

/// The functions every version's `render` module has. `$at` gives a state's block id and its number
/// within the block.
macro_rules! version_api {
    ($tables:expr, $state:ty, $at:expr) => {
        pub use crate::render::{
            RenderFacts, RenderLayer, SIDE_NEVER, SIDE_NONE, SIDE_WHOLE, Side,
        };

        /// Number of distinct facts (ids `0..FACT_COUNT`).
        pub const FACT_COUNT: usize = $tables.rows.len();

        /// The state's facts.
        #[must_use]
        pub fn facts(state: $state) -> RenderFacts {
            fact(fact_id(state)).expect("generated ids are in range")
        }

        /// The number of the state's facts: states with equal facts have the same one.
        #[must_use]
        pub fn fact_id(state: $state) -> u16 {
            let (block, offset): (u16, u16) = $at(state);
            $tables.id(usize::from(block), usize::from(offset))
        }

        /// The facts with number `id`.
        #[must_use]
        pub fn fact(id: u16) -> Option<RenderFacts> {
            $tables.fact(id)
        }

        /// The six sides (numbers in [`sides`], down to east) behind [`RenderFacts::own`] and
        /// [`RenderFacts::cover`].
        #[must_use]
        pub fn side_sets() -> &'static [[u8; 6]] {
            $tables.side_sets
        }

        /// The shapes of sides; the first three have a meaning of their own ([`SIDE_NONE`],
        /// [`SIDE_WHOLE`], [`SIDE_NEVER`]).
        #[must_use]
        pub fn sides() -> &'static [Side] {
            $tables.sides
        }

        /// Whether the client leaves out a model face of `state` that is culled on side `face` when
        /// `neighbour` is there ([the rule](RenderFacts#which-faces-are-drawn)).
        ///
        /// # Panics
        ///
        /// When `face` is not 0 to 5.
        #[must_use]
        pub fn face_hidden(state: $state, neighbour: $state, face: usize) -> bool {
            $tables.hidden(fact_id(state), fact_id(neighbour), face)
        }
    };
}
pub(crate) use version_api;

/// All functions of a version with a global palette.
#[cfg(any(
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
macro_rules! palette_api {
    ($g:ident, $state:ident) => {
        crate::render::version_api!($g::render::TABLES, $state, |s: $state| {
            let block = s.block();
            (block.id(), s.id() - block.layout().min_state)
        });

        /// The boxes the client draws around the targeted block (block-local, empty hand; unshifted for
        /// states with `BlockState::outline_offset`).
        #[must_use]
        pub fn outline(state: $state) -> &'static [crate::Aabb] {
            state.outline_shape().boxes
        }
    };
}
#[cfg(any(
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub(crate) use palette_api;

/// All functions of a numeric-id version.
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
macro_rules! numeric_api {
    ($g:ident, $block:ident, $state:ident) => {
        crate::render::version_api!($g::render::TABLES, $state, |s: $state| (
            s.raw() >> 4,
            s.raw() & 15
        ));

        /// The box the client draws around the targeted block, with nothing around it (block-local; one
        /// box in this version). Blocks that connect to neighbours have a larger one there: see
        /// `Selection::dependency`.
        #[must_use]
        pub fn outline(state: $state) -> &'static [crate::Aabb] {
            let own = &$g::render::OUTLINES;
            let i = match own.binary_search_by_key(&state.raw(), |o| o.0) {
                Ok(i) => return core::slice::from_ref(&own[i].1),
                Err(_) => usize::from($g::blocks::STATE_SELECTION[usize::from(state.raw())]),
            };
            core::slice::from_ref(&$g::blocks::SELECTION_BOUNDS[i])
        }

        /// The file in `assets/minecraft/blockstates` and the variant the client draws the state with when
        /// nothing is around it; `None` for blocks without a model. Where [`asks_neighbours`] holds the
        /// variant can be another one in the world (samples: `tests/golden/<version>/block_keys.jsonl.gz`).
        #[must_use]
        pub fn model_key(state: $state) -> Option<(&'static str, &'static str)> {
            $g::render::KEYS.key(state.raw())
        }

        /// Whether the block's variant also depends on the blocks around it or on its block entity (the
        /// plant of a flower pot).
        #[must_use]
        pub fn asks_neighbours(block: $block) -> bool {
            $g::render::KEYS.asks(block.id())
        }
    };
}
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) use numeric_api;
