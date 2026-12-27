//! [`ColumnSnapshot`]: a loaded column as it is now, to be read somewhere else.

use std::sync::Arc;

use crate::column::{BlockEntity, ChunkPos};
use crate::paletted::{Section, block_index};

/// An unchanging copy of a loaded column (`World::column_snapshot` of every version): its blocks,
/// biomes and block entities as they were when it was taken, without light.
///
/// It is `Send + Sync` and tied to nothing: another thread can encode or save the column while
/// the world goes on. Taking one costs about a microsecond, as the blocks stay packed: the 26.x
/// worlds hand out their section array and copy it at the first block change while a snapshot
/// holds it; the older worlds copy their packed sections. Sections of a
/// [`SharedChunks`](crate::SharedChunks) store are never copied, a snapshot is one more holder.
#[derive(Clone, Debug)]
pub struct ColumnSnapshot {
    pos: ChunkPos,
    min_y: i32,
    sections: Arc<[Section]>,
    biomes: SnapshotBiomes,
    /// By `(y - min_y) << 8 | z << 4 | x`.
    block_entities: Box<[(u32, BlockEntity)]>,
}

/// The biomes of a [`ColumnSnapshot`] in the layout of its version, as the server sent them
/// (ids of the server's biome registry; 1.8.9 and 1.12.2 have fixed numbers).
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum SnapshotBiomes {
    /// Not received, or not kept ([`crate::WorldConfig::biomes`]).
    #[default]
    None,
    /// 1.8.9 and 1.12.2: one per (x, z), index `z << 4 | x`.
    Flat(Box<[u8; 256]>),
    /// 1.16.5 to 26.3: one per 4×4×4 cell, 64 for each section, bottom to top: index
    /// `(y - min_y) >> 2 << 4 | (z & 15) >> 2 << 2 | (x & 15) >> 2`. The client of these versions
    /// does not show them as they are: it picks a neighbouring cell for each block with the
    /// biome zoom seed.
    Cells(Box<[u16]>),
    /// 26.4 on: one per block, packed like the blocks: an entry for each section, bottom to top.
    Blocks(Box<[Section]>),
}

#[cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(dead_code)
)]
impl ColumnSnapshot {
    /// From what a world stores: block entities by `(y - min_y) << 8 | z << 4 | x`.
    pub(crate) fn stored(
        pos: ChunkPos,
        min_y: i32,
        sections: Arc<[Section]>,
        biomes: SnapshotBiomes,
        block_entities: impl Iterator<Item = (u32, BlockEntity)>,
    ) -> Self {
        ColumnSnapshot {
            pos,
            min_y,
            sections,
            biomes,
            block_entities: block_entities.collect(),
        }
    }
}

impl ColumnSnapshot {
    /// A snapshot made by hand, for tests and for worlds of one's own; a loaded column's comes
    /// from `World::column_snapshot`.
    ///
    /// `sections` go bottom to top from `min_y` (a multiple of 16) and give the build height;
    /// `biomes` should be of the same height. `block_entities` are at `[x, y, z]` in world
    /// coordinates, each place once; those outside the column are left out.
    ///
    /// ```
    /// use ghast_world::{ChunkPos, ColumnSnapshot, Section, SnapshotBiomes};
    /// let mut ground = Section::Uniform(0);
    /// ground.set(ghast_world::block_index(3, 15, 5), 1);
    /// let sections = vec![Section::Uniform(1), ground];
    /// let s = ColumnSnapshot::new(ChunkPos::new(-1, 2), -16, sections, SnapshotBiomes::None, []);
    /// assert_eq!((s.min_y(), s.height()), (-16, 32));
    /// assert_eq!((s.raw(3, 15, 5), s.raw(3, 14, 5), s.raw(3, 16, 5)), (Some(1), Some(0), None));
    /// ```
    #[must_use]
    pub fn new(
        pos: ChunkPos,
        min_y: i32,
        sections: impl Into<Arc<[Section]>>,
        biomes: SnapshotBiomes,
        block_entities: impl IntoIterator<Item = ([i32; 3], BlockEntity)>,
    ) -> Self {
        let sections = sections.into();
        let stored = block_entities.into_iter().filter_map(|([x, y, z], b)| {
            let ry = y.checked_sub(min_y).filter(|ry| *ry >= 0)?;
            let j = (ry >> 4) as usize;
            let inside = ChunkPos::of_block(x, z) == pos && j < sections.len();
            inside.then_some(((j << 12 | block_index(x, ry, z)) as u32, b))
        });
        let block_entities = stored.collect();
        ColumnSnapshot {
            pos,
            min_y,
            sections,
            biomes,
            block_entities,
        }
    }

    /// The column's position.
    #[must_use]
    pub fn pos(&self) -> ChunkPos {
        self.pos
    }

    /// Lowest block y (a multiple of 16; 0 before 26.x).
    #[must_use]
    pub fn min_y(&self) -> i32 {
        self.min_y
    }

    /// Number of block rows (16 for each section; 256 before 26.x).
    #[must_use]
    pub fn height(&self) -> i32 {
        self.sections.len() as i32 * 16
    }

    /// The sections, bottom to top: `(y - min_y) >> 4`. One without blocks is
    /// [`Section::Uniform`] with state 0, on every version. [`Section::storage`] gives the
    /// packed data.
    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The version's raw state of the block at column-local `x`, `z` (only the low four bits are
    /// used) and world `y`; `None` outside the build height.
    #[inline]
    #[must_use]
    pub fn raw(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let ry = y.wrapping_sub(self.min_y);
        let section = self.sections.get((ry as u32 >> 4) as usize)?;
        Some(section.get_at(x, ry, z))
    }

    /// The biomes.
    #[must_use]
    pub fn biomes(&self) -> &SnapshotBiomes {
        &self.biomes
    }

    /// The block entities as `([x, y, z], data)` in world coordinates, in arrival order. Empty
    /// unless [`crate::WorldConfig::block_entities`] is on.
    pub fn block_entities(&self) -> impl ExactSizeIterator<Item = ([i32; 3], &BlockEntity)> {
        self.block_entities.iter().map(|(k, b)| {
            let (x, z) = ((k & 15) as i32, (k >> 4 & 15) as i32);
            let at = [
                self.pos.x.wrapping_mul(16) | x,
                self.min_y + (k >> 8) as i32,
                self.pos.z.wrapping_mul(16) | z,
            ];
            (at, b)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snapshot made by hand gives its block entities back where they were put; those of
    /// another column or outside the height are left out.
    #[test]
    fn made_by_hand() {
        let sign = |s: &str| BlockEntity::Sign([s, "", "", ""].map(Into::into));
        let inside = [
            ([-33, -64, 47], "low"),
            ([-48, -33, 32], "high"),
            ([-40, -50, 39], "between"),
        ];
        let outside = [
            [-33, -65, 47],
            [-33, -32, 47],
            [-32, -64, 47],
            [-33, -64, 48],
            [-33, i32::MAX, 47],
            [-33, i32::MIN, 47],
        ];
        let all = inside.map(|(p, s)| (p, sign(s)));
        let all = outside.map(|p| (p, sign("outside"))).into_iter().chain(all);
        let sections = vec![Section::Uniform(7), Section::Uniform(9)];
        let pos = ChunkPos::new(-3, 2);
        let s = ColumnSnapshot::new(pos, -64, sections, SnapshotBiomes::None, all);
        assert_eq!((s.pos(), s.min_y(), s.height()), (pos, -64, 32));
        assert_eq!(s.raw(0, -49, 0), Some(7));
        assert_eq!(s.raw(0, -48, 0), Some(9));
        let got: Vec<_> = s.block_entities().map(|(p, b)| (p, b.clone())).collect();
        assert_eq!(got, inside.map(|(p, s)| (p, sign(s))));
    }
}
