//! The planner's world access: raw block states from any source, cached per block as classes.

use std::collections::HashMap;

use crate::Version;
use crate::class::{Class, Table, flag, table};
use crate::moves::Spot;

/// Read access to raw block states, as the version encodes them on the wire: 1.8
/// `id << 4 | meta`, 1.16.5 and 26.1 the global palette id.
///
/// `None` means **unknown** (column not loaded, or below the world): the planner never walks
/// through unknown blocks. Implemented for ghast-client's `WorldView`, the ghast-world worlds
/// (feature `client`) and the physics crate's `MemoryWorld`s.
///
/// While a call of this crate borrows a source, its answers must stay the same: they are read
/// once and remembered.
pub trait BlockSource {
    /// The raw state at a position; `None` when unknown.
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32>;

    /// Whether the chunk column is loaded (default: probes one block of it).
    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.raw_block(chunk_x << 4, 0, chunk_z << 4).is_some()
    }

    /// The build height `(min_y, height)` when the source knows it (26.1 dimensions differ:
    /// the overworld is `(-64, 384)`, the nether `(0, 256)`, data packs choose freely). `None`
    /// (the default): the version's usual one. Below `min_y` the planner sees unknown blocks,
    /// at `min_y + height` and above air. 1.8.9 – 1.16.5 always use `(0, 256)`.
    fn build_height(&self) -> Option<(i32, i32)> {
        None
    }

    /// The world border when the source knows it (`None`, the default: none). The planner
    /// treats blocks not wholly inside it as unknown (never entered: a goal beyond it gets a
    /// partial path or `NoPath`), and the simulations collide with it like the client. A start
    /// beyond it (it shrank past the player) or in a block it runs through is planned back in:
    /// vanilla's border stops only who is inside. ghast-client's `WorldView` gives the border's
    /// current size (a moving border is taken as it stands; the `Follower` plans again when it
    /// comes over the way ahead).
    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        None
    }
}

impl<T: BlockSource + ?Sized> BlockSource for &T {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        (**self).raw_block(x, y, z)
    }

    #[inline]
    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        (**self).is_column_loaded(chunk_x, chunk_z)
    }

    #[inline]
    fn build_height(&self) -> Option<(i32, i32)> {
        (**self).build_height()
    }

    #[inline]
    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        (**self).world_border()
    }
}

/// A small in-memory world for tests and examples, for any version: every block not set is
/// air (raw state 0 on every version) and every column is loaded. Get raw states by name with
/// [`Version::block_state`].
///
/// ```
/// use ghast_pathfinder::{BlockSource, MemorySource, Version};
///
/// for &v in Version::ALL {
///     let stone = v.block_state("stone").unwrap();
///     let mut world = MemorySource::new();
///     world.fill([-4, 63, -4], [4, 63, 4], stone);
///     assert_eq!(world.raw_block(0, 63, 0), Some(stone));
///     assert_eq!(world.raw_block(0, 64, 0), Some(0));
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct MemorySource {
    blocks: HashMap<[i32; 3], u32>,
}

impl MemorySource {
    /// An empty world (all air).
    #[must_use]
    pub fn new() -> MemorySource {
        MemorySource::default()
    }

    /// Sets one block.
    pub fn set(&mut self, pos: [i32; 3], raw: u32) {
        self.blocks.insert(pos, raw);
    }

    /// Sets every block of the box from `a` to `b` (both corners included, in any order).
    pub fn fill(&mut self, a: [i32; 3], b: [i32; 3], raw: u32) {
        for x in a[0].min(b[0])..=a[0].max(b[0]) {
            for y in a[1].min(b[1])..=a[1].max(b[1]) {
                for z in a[2].min(b[2])..=a[2].max(b[2]) {
                    self.blocks.insert([x, y, z], raw);
                }
            }
        }
    }
}

impl BlockSource for MemorySource {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        Some(self.blocks.get(&[x, y, z]).copied().unwrap_or(0))
    }

    fn is_column_loaded(&self, _: i32, _: i32) -> bool {
        true
    }
}

/// The blocks of a world border, as `[x_lo, x_hi) × [z_lo, z_hi)` each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BorderCells {
    /// The blocks wholly inside.
    inside: [i32; 4],
    /// The blocks at least partly inside.
    touched: [i32; 4],
}

impl BorderCells {
    pub(crate) fn of(b: &ghast_physics::WorldBorder) -> BorderCells {
        let cell = |v: f64| v.clamp(-3.0e7, 3.0e7) as i32;
        let (w, e, n, s) = (b.west(), b.east(), b.north(), b.south());
        BorderCells {
            inside: [
                cell(w.ceil()),
                cell(e.floor()),
                cell(n.ceil()),
                cell(s.floor()),
            ],
            touched: [
                cell(w.floor()),
                cell(e.ceil()),
                cell(n.floor()),
                cell(s.ceil()),
            ],
        }
    }

    /// Whether the column (`x`, `z`) lies wholly inside.
    #[inline]
    pub(crate) fn contains(&self, x: i32, z: i32) -> bool {
        let [x0, x1, z0, z1] = self.inside;
        x0 <= x && x < x1 && z0 <= z && z < z1
    }

    /// How far out the column of block `p` lies on each axis: 0 inside, 1 in the block the border
    /// runs through, 2 beyond it.
    fn out(&self, p: [i32; 3]) -> (u8, u8) {
        let axis = |v: i32, i: usize| {
            if self.inside[i] <= v && v < self.inside[i + 1] {
                0
            } else if self.touched[i] <= v && v < self.touched[i + 1] {
                1
            } else {
                2
            }
        };
        (axis(p[0], 0), axis(p[2], 2))
    }

    /// Whether the border lets a player in block `p` into block `q`. It stops only those inside
    /// it: a player beyond it walks freely, and in; one in the block the border runs through, on
    /// either side of it, only further in.
    fn lets(&self, p: [i32; 3], q: [i32; 3]) -> bool {
        let ((ax, az), (bx, bz)) = (self.out(p), self.out(q));
        (bx, bz) == (0, 0) || ax.max(az) == 2 || bx + bz < ax + az
    }
}

/// A modern dimension's `[lo, hi)` (a source without one: the vanilla overworld).
#[cfg(ghast_modern)]
#[inline]
fn modern_range<S: BlockSource + ?Sized>(src: &S) -> (i32, i32) {
    let (min_y, height) = src.build_height().unwrap_or((-64, 384));
    (min_y, min_y.saturating_add(height.max(0)))
}

/// The build height the planner uses for a version and a source: `[lo, hi)`.
#[inline]
pub(crate) fn y_range<S: BlockSource + ?Sized>(version: Version, src: &S) -> (i32, i32) {
    match version {
        #[cfg(feature = "v26_1")]
        Version::V26_1 => modern_range(src),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => modern_range(src),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => modern_range(src),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => modern_range(src),
        #[allow(unreachable_patterns)]
        _ => {
            let _ = src;
            (0, 256)
        }
    }
}

#[cfg(feature = "v26_1")]
impl BlockSource for ghast_physics::modern::MemoryWorld26 {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        let lo = self.min_y();
        if y < lo || y >= lo + self.height() || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).id()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        Some((self.min_y(), self.height()))
    }
}

#[cfg(feature = "v26_2")]
impl BlockSource for ghast_physics::modern::MemoryWorld262 {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        let lo = self.min_y();
        if y < lo || y >= lo + self.height() || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).id()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        Some((self.min_y(), self.height()))
    }
}

#[cfg(feature = "v26_3")]
impl BlockSource for ghast_physics::modern::MemoryWorld263 {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        let lo = self.min_y();
        if y < lo || y >= lo + self.height() || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).id()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        Some((self.min_y(), self.height()))
    }
}

#[cfg(feature = "v26_4")]
impl BlockSource for ghast_physics::modern::MemoryWorld264 {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        let lo = self.min_y();
        if y < lo || y >= lo + self.height() || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).id()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        Some((self.min_y(), self.height()))
    }
}

#[cfg(feature = "v1_8")]
impl BlockSource for ghast_physics::MemoryWorld<ghast_data::v1_8::BlockState> {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        if !(0..256).contains(&y) || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).raw()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }
}

#[cfg(feature = "v1_12_2")]
impl BlockSource for ghast_physics::MemoryWorld<ghast_data::v1_12::BlockState> {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        if !(0..256).contains(&y) || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).raw()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }
}

#[cfg(feature = "v1_16_5")]
impl BlockSource for ghast_physics::MemoryWorld<ghast_data::v1_16_5::BlockState> {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        use ghast_physics::BlockView;
        if !(0..256).contains(&y) || !self.is_chunk_loaded(x >> 4, z >> 4) {
            return None;
        }
        Some(u32::from(self.block(x, y, z).id()))
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        ghast_physics::BlockView::is_chunk_loaded(self, chunk_x, chunk_z)
    }
}

#[cfg(feature = "client")]
mod client_impls {
    use super::BlockSource;

    /// The planner clamps the height per version and dimension itself; this accepts any
    /// height a 26.1 dimension can have.
    impl BlockSource for dyn ghast_client::WorldView + '_ {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if !(-2048..2048).contains(&y) {
                return None;
            }
            ghast_client::WorldView::raw_block(self, x, y, z)
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::WorldView::is_column_loaded(self, chunk_x, chunk_z)
        }

        fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
            let b = ghast_client::WorldView::border(self)?;
            let (center_x, center_z) = b.center();
            Some(ghast_physics::WorldBorder {
                center_x,
                center_z,
                size: b.size(),
            })
        }
    }

    #[cfg(feature = "v1_8")]
    impl BlockSource for ghast_client::world::v1_8::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if !(0..256).contains(&y) {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.raw()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v1_8::World::is_column_loaded(self, chunk_x, chunk_z)
        }
    }

    #[cfg(feature = "v1_12_2")]
    impl BlockSource for ghast_client::world::v1_12::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if !(0..256).contains(&y) {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.raw()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v1_12::World::is_column_loaded(self, chunk_x, chunk_z)
        }
    }

    #[cfg(feature = "v26_1")]
    impl BlockSource for ghast_client::world::v26_1::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if let Some((lo, h)) = self.build_height()
                && (y < lo || y >= lo + h)
            {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.id()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v26_1::World::is_column_loaded(self, chunk_x, chunk_z)
        }

        fn build_height(&self) -> Option<(i32, i32)> {
            self.dimension().map(|d| (d.kind.min_y, d.kind.height))
        }
    }

    #[cfg(feature = "v26_2")]
    impl BlockSource for ghast_client::world::v26_2::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if let Some((lo, h)) = self.build_height()
                && (y < lo || y >= lo + h)
            {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.id()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v26_2::World::is_column_loaded(self, chunk_x, chunk_z)
        }

        fn build_height(&self) -> Option<(i32, i32)> {
            self.dimension().map(|d| (d.kind.min_y, d.kind.height))
        }
    }

    #[cfg(feature = "v26_3")]
    impl BlockSource for ghast_client::world::v26_3::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if let Some((lo, h)) = self.build_height()
                && (y < lo || y >= lo + h)
            {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.id()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v26_3::World::is_column_loaded(self, chunk_x, chunk_z)
        }

        fn build_height(&self) -> Option<(i32, i32)> {
            self.dimension().map(|d| (d.kind.min_y, d.kind.height))
        }
    }

    #[cfg(feature = "v26_4")]
    impl BlockSource for ghast_client::world::v26_4::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if let Some((lo, h)) = self.build_height()
                && (y < lo || y >= lo + h)
            {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.id()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v26_4::World::is_column_loaded(self, chunk_x, chunk_z)
        }

        fn build_height(&self) -> Option<(i32, i32)> {
            self.dimension().map(|d| (d.kind.min_y, d.kind.height))
        }
    }

    #[cfg(feature = "v1_16_5")]
    impl BlockSource for ghast_client::world::v1_16_5::World {
        #[inline]
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if !(0..256).contains(&y) {
                return None;
            }
            self.block_state(x, y, z).map(|s| u32::from(s.id()))
        }

        fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
            ghast_client::world::v1_16_5::World::is_column_loaded(self, chunk_x, chunk_z)
        }
    }
}

/// Cache sentinel: not looked up yet.
const NOT_CACHED: u16 = u16::MAX;
/// Cache sentinel: unknown (not loaded / outside the world).
const UNKNOWN: u16 = u16::MAX - 1;

/// One 16×16×16 section of cached class indices.
type Section = Box<[u16; 4096]>;

/// The class cache of a planning run, kept between the slices of an incremental search.
#[derive(Clone)]
pub(crate) struct Sections {
    index: HashMap<u64, u32, BuildKeyHasher>,
    secs: Vec<Section>,
    /// The last section looked up (most lookups hit the same section in a row).
    last: (u64, u32),
    /// A door or gate ([`flag::PANEL`] / [`flag::OPENABLE`]) was looked up: moves need the
    /// door checks.
    doors: bool,
    /// Memo of [`crate::moves::spot`] (see [`Grid::spot_memo`]): one direct-mapped slot per
    /// hash of the position, empty until the first lookup.
    spots: Vec<SpotSlot>,
}

/// A [`Sections::spots`] slot: a position and its spot (`None`: empty).
pub(crate) type SpotSlot = ([i32; 3], Option<Option<Spot>>);

/// log2 of the number of [`Sections::spots`] slots (4096: 160 KiB; a node's neighbours and
/// its neighbours' neighbours stay in it).
const SPOT_BITS: u32 = 12;

impl Default for Sections {
    fn default() -> Self {
        Sections {
            index: HashMap::with_capacity_and_hasher(64, BuildKeyHasher),
            secs: Vec::with_capacity(64),
            last: (u64::MAX, u32::MAX),
            doors: false,
            spots: Vec::new(),
        }
    }
}

/// Sections [`Sections::free_part`] frees per call (2 MiB).
const FREE_SECTIONS: usize = 256;

impl Sections {
    /// Frees a share of the cached sections, for a cache no longer used: `true` once all of it
    /// is freed (a large search's cache takes milliseconds to free in one go).
    pub(crate) fn free_part(&mut self) -> bool {
        let keep = self.secs.len().saturating_sub(FREE_SECTIONS);
        self.secs.truncate(keep);
        if keep > 0 {
            return false;
        }
        *self = Sections {
            index: HashMap::default(),
            secs: Vec::new(),
            last: (u64::MAX, u32::MAX),
            doors: false,
            spots: Vec::new(),
        };
        true
    }
}

/// Per-planning-run cache of block classes (1 lookup in the source per block at most).
pub(crate) struct Grid<'w, S: ?Sized> {
    src: &'w S,
    table: &'static Table,
    sections: Sections,
    /// Build height `[lo, hi)`: unknown below, air above.
    y_lo: i32,
    y_hi: i32,
    /// The blocks inside the world border; the others are unknown, unless
    /// [`Grid::beyond`] is set.
    border: Option<BorderCells>,
    /// The player is beyond the border, or in a block it runs through ([`Grid::start_from`]): the
    /// blocks out there are known, and [`Grid::admits`] tells which moves the border allows. The
    /// same for all slices of a search.
    pub(crate) beyond: bool,
}

impl<'w, S: BlockSource + ?Sized> Grid<'w, S> {
    pub(crate) fn new(src: &'w S, version: Version) -> Self {
        Self::with_cache(src, version, Sections::default())
    }

    /// A grid over `src` that continues an earlier run's cache.
    pub(crate) fn with_cache(src: &'w S, version: Version, sections: Sections) -> Self {
        let (y_lo, y_hi) = y_range(version, src);
        Grid {
            src,
            table: table(version),
            sections,
            y_lo,
            y_hi,
            border: src.world_border().map(|b| BorderCells::of(&b)),
            beyond: false,
        }
    }

    /// For moves that start in block `p`: when that is not wholly inside the world border, the
    /// blocks beyond it are known too. Call before any block is looked up. Whether it is so.
    pub(crate) fn start_from(&mut self, p: [i32; 3]) -> bool {
        self.beyond = self.border.is_some_and(|b| !b.contains(p[0], p[2]));
        self.beyond
    }

    /// Whether the world border allows the move `e` from block `p` ([`Grid::beyond`]; without that
    /// the blocks out there are unknown, and no move leads to them): no way out again, and no
    /// digging, placing or clicking out there.
    pub(crate) fn admits(&self, p: [i32; 3], e: &crate::plan::Edge) -> bool {
        let Some(b) = self.border.filter(|_| self.beyond) else {
            return true;
        };
        let inside = |q: [i32; 3]| b.contains(q[0], q[2]);
        let click = match e.kind {
            crate::MoveKind::Door { block } => Some(block),
            _ => None,
        };
        b.lets(p, e.to)
            && e.dig.iter().flatten().chain(&click).all(|&q| inside(q))
            && e.place.is_none_or(|q| inside(q.pos) && inside(q.against))
    }

    /// The block source.
    pub(crate) fn source(&self) -> &'w S {
        self.src
    }

    /// The cache, for the next slice.
    pub(crate) fn into_cache(self) -> Sections {
        self.sections
    }

    /// The build height `[lo, hi)`.
    #[inline]
    pub(crate) fn y_range(&self) -> (i32, i32) {
        (self.y_lo, self.y_hi)
    }

    /// Air's class index (always 0).
    pub(crate) const AIR: u16 = 0;

    /// The section key: 22 bits of the section x and z each, 19 of y. The top bit stays clear,
    /// so no section has the empty cache's sentinel key `u64::MAX`.
    #[inline]
    fn key(x: i32, y: i32, z: i32) -> u64 {
        let sx = (x >> 4) as u32 as u64 & 0x3f_ffff;
        let sz = (z >> 4) as u32 as u64 & 0x3f_ffff;
        let sy = (y >> 4) as u32 as u64 & 0x7_ffff;
        sx << 41 | sz << 19 | sy
    }

    /// Class index at a position (`UNKNOWN` sentinel resolved by [`Grid::class`]).
    #[inline]
    pub(crate) fn index(&mut self, x: i32, y: i32, z: i32) -> u16 {
        if y < self.y_lo || y >= self.y_hi {
            return if y >= self.y_hi { Self::AIR } else { UNKNOWN };
        }
        let key = Self::key(x, y, z);
        let i = (((y & 15) as usize) << 8) | (((z & 15) as usize) << 4) | ((x & 15) as usize);
        let c = &mut self.sections;
        let si = if c.last.0 == key {
            c.last.1
        } else {
            let n = c.secs.len() as u32;
            let si = *c.index.entry(key).or_insert(n);
            if si == n {
                c.secs.push(Box::new([NOT_CACHED; 4096]));
            }
            c.last = (key, si);
            si
        };
        let v = c.secs[si as usize][i];
        if v != NOT_CACHED {
            return v;
        }
        let raw = match self.border {
            Some(b) if !self.beyond && !b.contains(x, z) => None,
            _ => self.src.raw_block(x, y, z),
        };
        let v = match raw {
            Some(raw) => {
                let mut v = self.table.index(raw);
                let f = self.table.classes[v as usize].flags;
                if f & (flag::DOOR_HALF | flag::PANEL | flag::OPENABLE) != 0 {
                    if f & flag::DOOR_HALF != 0
                        && let Some(r) =
                            crate::door::resolve_legacy(self.table, self.src, [x, y, z], raw)
                    {
                        v = r;
                    }
                    self.sections.doors |=
                        self.table.classes[v as usize].has(flag::PANEL | flag::OPENABLE);
                }
                v
            }
            None => UNKNOWN,
        };
        self.sections.secs[si as usize][i] = v;
        v
    }

    /// The memo slot of the spot at `p` (it holds that spot when its position is `p`). The
    /// memo is valid because a spot is a function of the cached classes of its cells alone,
    /// which never change once cached (except by [`Grid::restore`], which empties the memo).
    #[inline]
    pub(crate) fn spot_memo(&mut self, p: [i32; 3]) -> &mut SpotSlot {
        let s = &mut self.sections.spots;
        if s.is_empty() {
            s.resize(1 << SPOT_BITS, ([0; 3], None));
        }
        let key = (p[0] as u32 as u64) << 32 ^ (p[2] as u32 as u64) ^ (p[1] as u32 as u64) << 20;
        let h = (key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SPOT_BITS)) as usize;
        &mut s[h]
    }

    /// Whether a door or gate has been looked up in this search.
    #[inline]
    pub(crate) fn saw_doors(&self) -> bool {
        self.sections.doors
    }

    /// The class at a position ([`Class::UNKNOWN`] when unknown).
    #[inline]
    pub(crate) fn class(&mut self, x: i32, y: i32, z: i32) -> Class {
        let i = self.index(x, y, z);
        if i == UNKNOWN {
            Class::UNKNOWN
        } else {
            self.table.classes[i as usize]
        }
    }

    /// Lets a player starting in a body hazard at (x, y, z) out of it: the cell reads as its
    /// escape class (see `Table::escape`) until [`Grid::restore`]. The class index it had when
    /// it was replaced.
    pub(crate) fn escape(&mut self, x: i32, y: i32, z: i32) -> Option<u16> {
        let i = self.index(x, y, z);
        if i == UNKNOWN || i == Self::AIR || y < self.y_lo || y >= self.y_hi {
            return None;
        }
        let e = self.table.escape[i as usize];
        if e == i {
            return None;
        }
        self.restore(x, y, z, e);
        Some(i)
    }

    /// Sets the cached class index of a loaded cell (one [`Grid::index`] has looked up).
    pub(crate) fn restore(&mut self, x: i32, y: i32, z: i32, v: u16) {
        // Spots were derived from the old class.
        self.sections.spots.clear();
        // `index` leaves the cell's section as the last one looked up.
        let _ = self.index(x, y, z);
        let si = self.sections.last.1 as usize;
        let i = (((y & 15) as usize) << 8) | (((z & 15) as usize) << 4) | ((x & 15) as usize);
        self.sections.secs[si][i] = v;
    }

    /// `true` when the position is unknown.
    #[inline]
    pub(crate) fn unknown(&mut self, x: i32, y: i32, z: i32) -> bool {
        self.index(x, y, z) == UNKNOWN
    }
}

/// A fast hasher for packed section keys (one multiply; keys are well spread already).
#[derive(Clone, Copy, Default)]
pub(crate) struct BuildKeyHasher;

impl std::hash::BuildHasher for BuildKeyHasher {
    type Hasher = KeyHasher;
    fn build_hasher(&self) -> KeyHasher {
        KeyHasher(0)
    }
}

/// See [`BuildKeyHasher`].
#[derive(Clone, Copy, Default)]
pub(crate) struct KeyHasher(u64);

impl std::hash::Hasher for KeyHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0.rotate_left(8) ^ u64::from(b)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    #[inline]
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0 ^ v)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15)
            .rotate_left(29);
    }

    #[inline]
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }

    #[inline]
    fn write_i32(&mut self, v: i32) {
        self.write_u64(u64::from(v as u32));
    }
}

#[cfg(all(test, feature = "v26_4"))]
mod tests {
    use super::*;

    /// The section of blocks (-16..0, -16..0, -16..0) has every key bit set: looked up first,
    /// it must not read as the empty cache's "last section" sentinel.
    #[test]
    fn first_lookup_in_the_all_ones_section() {
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-1, -1, 0, 0);
        let mut g = Grid::new(&w, Version::V26_4);
        assert!(!g.unknown(-1, -1, -1));
        assert!(!g.class(-1, -1, -1).has(flag::SOLID));
        assert!(!g.class(-16, -16, -16).has(flag::SOLID));
    }
}
