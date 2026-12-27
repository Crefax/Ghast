//! Chunk columns and the column map.

#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
use std::cell::Cell;

use crate::paletted::Section;
use crate::section::{Counted, block_index};
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
use crate::shared::SharedChunks;
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
use crate::snapshot::{ColumnSnapshot, SnapshotBiomes};

/// Number of sections in a column (both 1.8 and 1.16.5 have a fixed 0..256 build height).
pub const SECTIONS: usize = 16;

/// Lowest block Y (inclusive).
pub const MIN_Y: i32 = 0;
/// Build height: highest block Y + 1.
pub const MAX_Y: i32 = 256;

/// Position of a chunk column (block coordinates `>> 4`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ChunkPos {
    /// Chunk X (`block_x >> 4`).
    pub x: i32,
    /// Chunk Z (`block_z >> 4`).
    pub z: i32,
}

impl ChunkPos {
    /// Creates a chunk position.
    #[must_use]
    pub const fn new(x: i32, z: i32) -> Self {
        ChunkPos { x, z }
    }

    /// The column containing block `(x, z)` (floor division by 16).
    #[must_use]
    pub const fn of_block(x: i32, z: i32) -> Self {
        ChunkPos {
            x: x >> 4,
            z: z >> 4,
        }
    }
}

/// Biome data of a column as the server sent it.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub enum Biomes {
    /// Not received (partial chunk only so far) or not kept ([`crate::WorldConfig::biomes`]).
    #[default]
    None,
    /// 1.8: one biome id per (x, z), index `z << 4 | x`.
    Legacy(Box<[u8; 256]>),
    /// 1.16.5: one biome id per 4×4×4 cell, index `(y >> 2) << 4 | (z >> 2) << 2 | (x >> 2)`
    /// (vanilla `BiomeArray`). Ids that do not fit `u16` are stored as `u16::MAX`.
    Cells(Box<[u16; 1024]>),
}

/// 1.8 light of one section, as sent in the chunk packet (never recomputed locally).
#[derive(Clone, Debug)]
pub struct SectionLight {
    /// Block light nibbles, index [`block_index`] (low nibble = even index).
    pub block: Box<[u8; 2048]>,
    /// Sky light nibbles (`None` in dimensions without sky).
    pub sky: Option<Box<[u8; 2048]>>,
}

impl SectionLight {
    fn nibble(arr: &[u8; 2048], i: usize) -> u8 {
        let b = arr[(i >> 1) & 2047];
        if i & 1 == 0 { b & 15 } else { b >> 4 }
    }
}

/// The store a world shares its sections through (if any) and the world's protocol number.
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
pub(crate) type Store<'a> = Option<(&'a SharedChunks, u16)>;

/// The sections of a column with their non-air counts.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sections {
    /// `None` = all air.
    slots: [Option<Section>; SECTIONS],
    /// Blocks of each section that are not raw state 0 (0 exactly where the slot is `None`).
    non_air: [u16; SECTIONS],
}

#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
    allow(dead_code)
)]
impl Sections {
    /// Stores a decoded section (`None` = all air).
    pub(crate) fn put(&mut self, index: usize, section: Option<Counted>) {
        let (section, non_air) = match section {
            Some((s, n)) => (Some(s), n),
            None => (None, 0),
        };
        self.slots[index] = section;
        self.non_air[index] = non_air;
    }

    /// Moves section `index` of `from` here.
    pub(crate) fn take_from(&mut self, from: &mut Sections, index: usize) {
        self.slots[index] = from.slots[index].take();
        self.non_air[index] = std::mem::take(&mut from.non_air[index]);
    }

    /// The section at `index` (`None` = all air).
    pub(crate) fn get(&self, index: usize) -> Option<&Section> {
        self.slots.get(index)?.as_ref()
    }

    /// Sets block `i` of section `index`; a section whose last block became air is dropped.
    fn set(&mut self, index: usize, i: usize, state: u16) {
        let slot = &mut self.slots[index];
        let old = match slot {
            Some(s) => s.set(i, state),
            None if state == 0 => return,
            None => slot.insert(Section::Uniform(0)).set(i, state),
        };
        let n = &mut self.non_air[index];
        *n = *n + u16::from(state != 0) - u16::from(old != 0);
        if *n == 0 {
            *slot = None;
        }
    }
}

/// A loaded chunk column: 16 sections (`None` = all air), biomes and optional light.
#[derive(Clone, Debug, Default)]
pub struct Column {
    pub(crate) sections: Sections,
    pub(crate) biomes: Biomes,
    pub(crate) light: Option<Box<[Option<SectionLight>; SECTIONS]>>,
    /// Block entities by [`be_key`] (only with [`crate::WorldConfig::block_entities`]).
    pub(crate) block_entities: Vec<(u16, BlockEntity)>,
}

/// A block entity's data as the server sent it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockEntity {
    /// Raw NBT compound (a private copy, never a view into a packet buffer). `action` is the
    /// `tile_entity_data` action (1.8: 1 spawner, 2 command block, 3 beacon, 4 skull, 5 flower
    /// pot, 6 banner; 1.16 adds 7..15, 9 = sign), or 0 for the block entity list of a 1.16 chunk.
    Nbt {
        /// Update action.
        action: u8,
        /// The NBT bytes (`TAG_Compound` root).
        nbt: bytes::Bytes,
    },
    /// 1.8 `update_sign`: the four lines as raw chat JSON.
    Sign([Box<str>; 4]),
}

/// Stores a `tile_entity_data` / chunk block entity NBT payload (both versions): ignored for
/// unloaded columns, `y` outside `0..256` and the "no compound" value.
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
    allow(dead_code)
)]
pub(crate) fn put_nbt(
    columns: &mut ColumnMap,
    l: ghast_protocol::BlockPos,
    action: u8,
    nbt: Option<&ghast_protocol::nbt::RawNbt>,
) -> crate::Applied {
    let Some(nbt) = nbt.filter(|n| !n.is_end()) else {
        return crate::Applied::Ignored;
    };
    if !(MIN_Y..MAX_Y).contains(&l.y) {
        return crate::Applied::Ignored;
    }
    let Some(col) = columns.get_mut(l.x >> 4, l.z >> 4) else {
        return crate::Applied::Ignored;
    };
    col.put_block_entity(
        l.x,
        l.y,
        l.z,
        BlockEntity::Nbt {
            action,
            nbt: bytes::Bytes::copy_from_slice(nbt.as_bytes()),
        },
    );
    crate::Applied::Changed
}

/// Stores many block entities of one column in order: one at a place that already has one replaces
/// it. Keys are below `places` (blocks of the column).
#[cfg_attr(
    not(any(
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(dead_code)
)]
pub(crate) fn store_all<K: Copy + PartialEq + Into<u32>>(
    list: &mut Vec<(K, BlockEntity)>,
    places: usize,
    items: impl Iterator<Item = (K, BlockEntity)>,
) {
    /// So many are searched for in the list one by one; a longer one gets a bit per place.
    const SEARCHED: usize = 32;
    let mut taken: Vec<u64> = Vec::new();
    // Where in the list each place is, from the first one on that comes again (a server sends each
    // place once, so nearly never).
    let mut index: Vec<u32> = Vec::new();
    for (n, (key, be)) in items.enumerate() {
        let bit = |k: K| (k.into() as usize / 64, 1u64 << (k.into() % 64));
        if n == SEARCHED {
            taken = vec![0; places.div_ceil(64)];
            for &(k, _) in list.iter() {
                let (word, mask) = bit(k);
                taken[word] |= mask;
            }
        }
        let place = key.into() as usize;
        let old = if n < SEARCHED {
            list.iter().position(|(k, _)| *k == key)
        } else {
            let (word, mask) = bit(key);
            let there = taken[word] & mask != 0;
            taken[word] |= mask;
            if there && index.is_empty() {
                index = vec![0; places];
                for (i, &(k, _)) in list.iter().enumerate() {
                    index[k.into() as usize] = i as u32;
                }
            }
            there.then(|| index[place] as usize)
        };
        match old {
            Some(i) => list[i].1 = be,
            None => {
                if let Some(i) = index.get_mut(place) {
                    *i = list.len() as u32;
                }
                list.push((key, be));
            }
        }
    }
}

/// Stores a chunk packet's block entity list (1.9.4 to 1.17): each compound goes to the loaded
/// column containing its `x` / `y` / `z` ints; entries without them are skipped.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub(crate) fn put_chunk_nbt(columns: &mut ColumnMap, list: &[ghast_protocol::nbt::RawNbt]) {
    use ghast_protocol::nbt::Tag;
    let mut placed = list
        .iter()
        .filter_map(|nbt| {
            let tree = nbt.parse().ok()??;
            let c = tree.tag.as_compound()?;
            let int = |k: &str| match c.get(k) {
                Some(Tag::Int(v)) => Some(*v),
                _ => None,
            };
            Some((int("x")?, int("y")?, int("z")?, nbt))
        })
        .filter(|(_, y, _, _)| (MIN_Y..MAX_Y).contains(y))
        .peekable();
    // One look-up for the entries of one column (all of them, from a vanilla server).
    while let Some(&(x, _, z, _)) = placed.peek() {
        let at = ChunkPos::of_block(x, z);
        let same = std::iter::from_fn(|| placed.next_if(|b| ChunkPos::of_block(b.0, b.2) == at));
        let entities = same.map(|(x, y, z, nbt)| {
            let nbt = bytes::Bytes::copy_from_slice(nbt.as_bytes());
            (be_key(x, y, z), BlockEntity::Nbt { action: 0, nbt })
        });
        match columns.get_mut(at.x, at.z) {
            Some(col) => store_all(&mut col.block_entities, 1 << 16, entities),
            None => entities.for_each(drop),
        }
    }
}

/// Column-local key of a block position: `y << 8 | z << 4 | x` (`y` in `0..256`).
#[inline]
pub(crate) fn be_key(x: i32, y: i32, z: i32) -> u16 {
    (((y & 0xFF) << 8) | ((z & 15) << 4) | (x & 15)) as u16
}

impl Column {
    /// An all-air column.
    #[must_use]
    pub fn empty() -> Self {
        Column::default()
    }

    /// Raw state at column-local `x`, `z` (only the low four bits are used) and world `y`.
    /// `y` outside `0..256` is air (0), as in vanilla.
    #[inline]
    #[must_use]
    pub fn raw(&self, x: i32, y: i32, z: i32) -> u16 {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return 0;
        }
        match &self.sections.slots[(y >> 4) as usize & (SECTIONS - 1)] {
            Some(s) => s.get_legacy(x, y, z),
            None => 0,
        }
    }

    /// Sets the raw state at column-local `x`, `z` and world `y` (ignored outside `0..256`).
    pub fn set_raw(&mut self, x: i32, y: i32, z: i32, state: u16) {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return;
        }
        let index = (y >> 4) as usize & (SECTIONS - 1);
        self.sections.set(index, block_index(x, y, z), state);
    }

    /// Block entities as `([x, y, z] column-local, data)`, in arrival order. Empty unless
    /// [`crate::WorldConfig::block_entities`] is on.
    pub fn block_entities(&self) -> impl Iterator<Item = ([u8; 3], &BlockEntity)> {
        self.block_entities
            .iter()
            .map(|(k, b)| ([(k & 15) as u8, (k >> 8) as u8, ((k >> 4) & 15) as u8], b))
    }

    /// The block entity at column-local `x`, `z` (low four bits) and world `y`.
    #[must_use]
    pub fn block_entity(&self, x: i32, y: i32, z: i32) -> Option<&BlockEntity> {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return None;
        }
        let k = be_key(x, y, z);
        self.block_entities
            .iter()
            .find(|(key, _)| *key == k)
            .map(|(_, b)| b)
    }

    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
        allow(dead_code)
    )]
    pub(crate) fn put_block_entity(&mut self, x: i32, y: i32, z: i32, be: BlockEntity) {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return;
        }
        let k = be_key(x, y, z);
        match self.block_entities.iter_mut().find(|(key, _)| *key == k) {
            Some(slot) => slot.1 = be,
            None => self.block_entities.push((k, be)),
        }
    }

    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
        allow(dead_code)
    )]
    pub(crate) fn remove_block_entity(&mut self, x: i32, y: i32, z: i32) -> bool {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return false;
        }
        let k = be_key(x, y, z);
        let before = self.block_entities.len();
        self.block_entities.retain(|(key, _)| *key != k);
        before != self.block_entities.len()
    }

    /// Drops the block entities in the sections of `mask` (bit = section index).
    #[cfg_attr(not(feature = "v1_16_5"), allow(dead_code))]
    pub(crate) fn remove_block_entities_in(&mut self, mask: u32) {
        self.block_entities
            .retain(|(k, _)| mask & (1 << (k >> 12)) == 0);
    }

    /// Sets a block like [`Column::set_raw`] and drops the block entity there when the block
    /// type changes (`same_block(old, new)` is the version's block-type comparison), as vanilla
    /// does.
    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
        allow(dead_code)
    )]
    pub(crate) fn set_raw_with(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        state: u16,
        same_block: fn(u16, u16) -> bool,
    ) {
        if !self.block_entities.is_empty() && !same_block(self.raw(x, y, z), state) {
            self.remove_block_entity(x, y, z);
        }
        self.set_raw(x, y, z, state);
    }

    /// The section at index `0..16` (`y >> 4`); `None` when it is all air.
    #[must_use]
    pub fn section(&self, index: usize) -> Option<&Section> {
        self.sections.get(index)
    }

    /// Number of blocks in the section at index `0..16` (`y >> 4`) that are not raw state 0;
    /// 0 when it is all air.
    #[must_use]
    pub fn non_air(&self, index: usize) -> u16 {
        self.sections.non_air.get(index).copied().unwrap_or(0)
    }

    /// Biomes as received.
    #[must_use]
    pub fn biomes(&self) -> &Biomes {
        &self.biomes
    }

    /// 1.8 block light at column-local `x`, `z` and world `y`, when light is kept and the section
    /// was sent. Light is never recomputed after block changes.
    #[must_use]
    pub fn block_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let l = self.light_section(y)?;
        Some(SectionLight::nibble(&l.block, block_index(x, y, z)))
    }

    /// 1.8 sky light (see [`Column::block_light`]); `None` also in dimensions without sky.
    #[must_use]
    pub fn sky_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let l = self.light_section(y)?;
        Some(SectionLight::nibble(
            l.sky.as_deref()?,
            block_index(x, y, z),
        ))
    }

    fn light_section(&self, y: i32) -> Option<&SectionLight> {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return None;
        }
        self.light.as_ref()?[(y >> 4) as usize].as_ref()
    }

    /// Number of non-empty sections.
    #[must_use]
    pub fn section_count(&self) -> usize {
        self.sections.slots.iter().filter(|s| s.is_some()).count()
    }

    /// Heap bytes owned by this column (sections, biomes, light), excluding the map entry.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let sections: usize = self
            .sections
            .slots
            .iter()
            .flatten()
            .map(Section::heap_bytes)
            .sum();
        let biomes = match self.biomes {
            Biomes::None => 0,
            Biomes::Legacy(_) => 256,
            Biomes::Cells(_) => 2048,
        };
        let light = self.light.as_ref().map_or(0, |l| {
            size_of::<[Option<SectionLight>; SECTIONS]>()
                + l.iter()
                    .flatten()
                    .map(|s| 2048 + s.sky.as_ref().map_or(0, |_| 2048))
                    .sum::<usize>()
        });
        let be = self.block_entities.capacity() * size_of::<(u16, BlockEntity)>()
            + self
                .block_entities
                .iter()
                .map(|(_, b)| match b {
                    BlockEntity::Nbt { nbt, .. } => nbt.len(),
                    BlockEntity::Sign(l) => l.iter().map(|s| s.len()).sum(),
                })
                .sum::<usize>();
        sections + biomes + light + be
    }
}

#[inline]
fn key(x: i32, z: i32) -> u64 {
    u64::from(x as u32) | (u64::from(z as u32) << 32)
}

/// The position a [`key`] was made from.
#[inline]
fn pos(key: u64) -> ChunkPos {
    ChunkPos::new(key as u32 as i32, (key >> 32) as u32 as i32)
}

/// The loaded columns. Version-independent; the version worlds wrap it. `C` is the column
/// type (the legacy [`Column`] by default; the modern worlds use their own).
#[derive(Clone, Debug)]
pub struct ColumnMap<C = Column> {
    /// The columns with their packed position ([`key`]), in no particular order.
    slots: Vec<(u64, C)>,
    /// Indices into `slots` by position, [`EMPTY`] where there is none: a grid that repeats every
    /// `x_mask + 1` columns in x. The columns around a player are a square, so nearly all of them
    /// sit at their own place and a lookup is one compare; the others take the next free place.
    /// A power of two long, at least twice `slots`, so a search always ends. Never empty.
    grid: Box<[u32]>,
    x_mask: u32,
    x_bits: u32,
}

/// No column at this place of the grid. No index into `slots` reaches it.
const EMPTY: u32 = u32::MAX;

impl<C> Default for ColumnMap<C> {
    fn default() -> Self {
        ColumnMap {
            slots: Vec::new(),
            grid: Box::new([EMPTY; 2]),
            x_mask: 0,
            x_bits: 0,
        }
    }
}

impl<C> ColumnMap<C> {
    /// Where the column of `key` belongs in the grid; to be masked with the grid's length.
    #[inline]
    fn home(&self, key: u64) -> usize {
        let (x, z) = (key as u32, (key >> 32) as u32);
        ((z << self.x_bits) | (x & self.x_mask)) as usize
    }

    /// The column of `key` and its index in `slots`.
    #[inline]
    fn find(&self, key: u64) -> Option<(usize, &C)> {
        let mask = self.grid.len() - 1;
        let mut at = self.home(key);
        loop {
            let i = self.grid[at & mask] as usize;
            // `EMPTY` is past the end.
            let (k, c) = self.slots.get(i)?;
            if *k == key {
                return Some((i, c));
            }
            at += 1;
        }
    }

    /// The place in the grid that holds index `i`, the slot of `key`.
    fn place(&self, key: u64, i: usize) -> usize {
        let mask = self.grid.len() - 1;
        let mut at = self.home(key) & mask;
        while self.grid[at] as usize != i {
            at = (at + 1) & mask;
        }
        at
    }

    /// Enters slot `i` into the grid, which has room.
    fn enter(&mut self, i: usize) {
        let mask = self.grid.len() - 1;
        let mut at = self.home(self.slots[i].0) & mask;
        while self.grid[at] != EMPTY {
            at = (at + 1) & mask;
        }
        self.grid[at] = i as u32;
    }

    /// Enters every slot into a grid of `len` places.
    fn rebuild(&mut self, len: usize) {
        if self.grid.len() == len {
            self.grid.fill(EMPTY);
        } else {
            self.grid = vec![EMPTY; len].into_boxed_slice();
            self.x_bits = len.trailing_zeros().div_ceil(2);
            self.x_mask = (1 << self.x_bits) - 1;
        }
        for i in 0..self.slots.len() {
            self.enter(i);
        }
    }

    /// The column at `(cx, cz)` if loaded.
    #[inline]
    #[must_use]
    pub fn get(&self, cx: i32, cz: i32) -> Option<&C> {
        self.find(key(cx, cz)).map(|(_, c)| c)
    }

    /// Mutable access to a loaded column.
    #[inline]
    pub fn get_mut(&mut self, cx: i32, cz: i32) -> Option<&mut C> {
        let (i, _) = self.find(key(cx, cz))?;
        Some(&mut self.slots[i].1)
    }

    /// `true` when the column has been received and not unloaded.
    #[inline]
    #[must_use]
    pub fn contains(&self, cx: i32, cz: i32) -> bool {
        self.find(key(cx, cz)).is_some()
    }

    /// Inserts (replaces) a column.
    pub fn insert(&mut self, cx: i32, cz: i32, column: C) {
        self.put(key(cx, cz), column);
    }

    fn put(&mut self, key: u64, column: C) -> Option<C> {
        if let Some((i, _)) = self.find(key) {
            return Some(std::mem::replace(&mut self.slots[i].1, column));
        }
        self.slots.push((key, column));
        if self.slots.len() * 2 > self.grid.len() {
            self.rebuild(self.grid.len() * 2);
        } else {
            self.enter(self.slots.len() - 1);
        }
        None
    }

    fn pull(&mut self, key: u64) -> Option<C> {
        let (i, _) = self.find(key)?;
        let mask = self.grid.len() - 1;
        let mut hole = self.place(key, i);
        let last = self.slots.len() - 1;
        if i != last {
            let moved = self.place(self.slots[last].0, last);
            self.grid[moved] = i as u32;
        }
        let (_, column) = self.slots.swap_remove(i);
        // Close the gap: a later column of the run moves up unless it would pass its home.
        let mut at = hole;
        loop {
            at = (at + 1) & mask;
            let Some((k, _)) = self.slots.get(self.grid[at] as usize) else {
                break;
            };
            let from_home = at.wrapping_sub(self.home(*k)) & mask;
            if from_home >= at.wrapping_sub(hole) & mask {
                self.grid[hole] = self.grid[at];
                hole = at;
            }
        }
        self.grid[hole] = EMPTY;
        Some(column)
    }

    /// Inserts a column and returns the one it replaced.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn replace(&mut self, cx: i32, cz: i32, column: C) -> Option<C> {
        self.put(key(cx, cz), column)
    }

    /// Removes and returns a column.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn take(&mut self, cx: i32, cz: i32) -> Option<C> {
        self.pull(key(cx, cz))
    }

    /// Removes and returns every column.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn drain(&mut self) -> impl Iterator<Item = C> + '_ {
        self.grid.fill(EMPTY);
        self.slots.drain(..).map(|(_, c)| c)
    }

    /// Removes and returns the columns for which `keep` returns `false`.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    pub(crate) fn extract(
        &mut self,
        mut keep: impl FnMut(ChunkPos) -> bool,
    ) -> impl Iterator<Item = C> {
        let gone: Vec<(u64, C)> = self.slots.extract_if(.., |(k, _)| !keep(pos(*k))).collect();
        if !gone.is_empty() {
            self.rebuild(self.grid.len());
        }
        gone.into_iter().map(|(_, c)| c)
    }

    /// Removes a column; `true` if it was loaded.
    pub fn remove(&mut self, cx: i32, cz: i32) -> bool {
        self.pull(key(cx, cz)).is_some()
    }

    /// Unloads everything.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.grid.fill(EMPTY);
    }

    /// Keeps only the columns for which `keep` returns `true`.
    pub fn retain(&mut self, mut keep: impl FnMut(ChunkPos) -> bool) {
        let before = self.slots.len();
        self.slots.retain(|(k, _)| keep(pos(*k)));
        if self.slots.len() != before {
            self.rebuild(self.grid.len());
        }
    }

    /// Number of loaded columns.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// `true` when no column is loaded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Iterates the loaded columns (arbitrary order).
    pub fn iter(&self) -> impl Iterator<Item = (ChunkPos, &C)> {
        self.slots.iter().map(|(k, c)| (pos(*k), c))
    }

    /// Iterates the loaded columns mutably (arbitrary order).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (ChunkPos, &mut C)> {
        self.slots.iter_mut().map(|(k, c)| (pos(*k), c))
    }

    /// Heap bytes of the table itself (entries included, column contents excluded).
    #[must_use]
    pub fn table_bytes(&self) -> usize {
        self.slots.capacity() * size_of::<(u64, C)>() + size_of_val(&*self.grid)
    }
}

impl ColumnMap<Column> {
    /// Raw state at a block position; `None` when the column is not loaded.
    #[inline]
    #[must_use]
    pub fn raw(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        self.get(x >> 4, z >> 4).map(|c| c.raw(x, y, z))
    }

    /// Approximate heap bytes: columns plus the table.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        self.table_bytes()
            + self
                .slots
                .iter()
                .map(|(_, c)| c.heap_bytes())
                .sum::<usize>()
    }
}

#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
impl ColumnMap<Column> {
    /// The snapshot of a loaded column: its packed sections are copied (storage of a
    /// [`SharedChunks`] store is not, it gets one more holder).
    pub(crate) fn snapshot(&self, cx: i32, cz: i32) -> Option<ColumnSnapshot> {
        let col = self.get(cx, cz)?;
        let biomes = match &col.biomes {
            Biomes::None => SnapshotBiomes::None,
            Biomes::Legacy(b) => SnapshotBiomes::Flat(b.clone()),
            Biomes::Cells(b) => SnapshotBiomes::Cells(b.clone()),
        };
        let sections = col.sections.slots.iter();
        Some(ColumnSnapshot::stored(
            ChunkPos::new(cx, cz),
            MIN_Y,
            sections.map(|s| s.clone().unwrap_or_default()).collect(),
            biomes,
            // `be_key` is the snapshot's key (the build height starts at 0).
            col.block_entities
                .iter()
                .map(|(k, b)| (u32::from(*k), b.clone())),
        ))
    }
}

/// Block changes of a world that may share its sections: the same result as
/// [`Column::set_raw_with`] block by block.
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
impl Column {
    /// Sets one block of a world with a store.
    pub(crate) fn change_block(
        &mut self,
        (x, y, z): (i32, i32, i32),
        state: u16,
        same_block: fn(u16, u16) -> bool,
        store: Store<'_>,
    ) {
        if (MIN_Y..MAX_Y).contains(&y) && self.raw(x, y, z) != state {
            let recs = std::iter::once((block_index(x, y, z), state));
            self.change_section((y >> 4) as usize, recs, same_block, store);
        }
    }

    /// Sets the blocks `(x, y, z, state)` in order. With a store the changes to one section are
    /// one step (blocks of different sections do not depend on each other), so the worlds that
    /// receive the same packet share the section again, and it is copied at most once.
    pub(crate) fn change_blocks(
        &mut self,
        blocks: impl Iterator<Item = (i32, i32, i32, u16)> + Clone,
        same_block: fn(u16, u16) -> bool,
        store: Store<'_>,
    ) {
        if store.is_none() {
            for (x, y, z, state) in blocks {
                self.set_raw_with(x, y, z, state, same_block);
            }
            return;
        }
        let blocks = blocks.filter(|b| (MIN_Y..MAX_Y).contains(&b.1));
        let touched = blocks.clone().fold(0u16, |m, b| m | 1 << (b.1 >> 4));
        for j in (0..SECTIONS).filter(|j| touched & (1 << j) != 0) {
            let recs = blocks
                .clone()
                .filter(|b| (b.1 >> 4) as usize == j)
                .map(|(x, y, z, state)| (block_index(x, y, z), state));
            self.change_section(j, recs, same_block, store);
        }
    }

    /// Sets blocks `(index, state)` of section `j` in order.
    fn change_section(
        &mut self,
        j: usize,
        recs: impl Iterator<Item = (usize, u16)> + Clone,
        same_block: fn(u16, u16) -> bool,
        store: Store<'_>,
    ) {
        if let Some((cache, protocol)) = store {
            let block_entities = &mut self.block_entities;
            let has_block_entities = !block_entities.is_empty();
            let mut drop_block_entity = |i: usize, old: u16, new: u16| {
                if !same_block(old, new) {
                    // `be_key` of the block.
                    let k = (j << 12 | i) as u16;
                    block_entities.retain(|(key, _)| *key != k);
                }
            };
            let Sections { slots, non_air } = &mut self.sections;
            if cache.update_slot(
                protocol,
                &mut slots[j],
                &mut non_air[j],
                recs.clone(),
                has_block_entities.then_some(&mut drop_block_entity),
            ) {
                return;
            }
        }
        // Owned storage (from before the world had this store) is changed in place.
        for (i, state) in recs {
            let (x, y, z) = (i & 15, j << 4 | i >> 8, (i >> 4) & 15);
            self.set_raw_with(x as i32, y as i32, z as i32, state, same_block);
        }
    }
}

/// Makes the blocks at `blocks` (in loaded columns, `y` in `0..256`) air in a world with a store:
/// the changes to one section are one step.
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
pub(crate) fn clear_blocks(
    columns: &mut ColumnMap,
    blocks: &[(i32, i32, i32)],
    same_block: fn(u16, u16) -> bool,
    store: Store<'_>,
) {
    let mut at: Vec<(ChunkPos, usize, usize)> = blocks
        .iter()
        .map(|&(x, y, z)| {
            let j = (y >> 4) as usize & (SECTIONS - 1);
            (ChunkPos::of_block(x, z), j, block_index(x, y, z))
        })
        .collect();
    at.sort_unstable();
    at.dedup();
    for section in at.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        let (p, j, _) = section[0];
        if let Some(col) = columns.get_mut(p.x, p.z) {
            col.change_section(j, section.iter().map(|b| (b.2, 0)), same_block, store);
        }
    }
}

/// The four columns around a block (it is at least 8 blocks from their outer edge), each looked
/// up at its first read: further reads near the block do not search the table. What the `View`s of
/// the version worlds are made of.
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
pub(crate) struct Near<'w> {
    map: &'w ColumnMap,
    /// The lower chunk position of the four.
    cx0: i32,
    cz0: i32,
    /// `None` = not looked up yet or not loaded.
    columns: [Cell<Option<&'w Column>>; 4],
}

#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
impl<'w> Near<'w> {
    #[inline]
    pub(crate) fn new(map: &'w ColumnMap, x: i32, z: i32) -> Self {
        Near {
            map,
            cx0: x.wrapping_sub(8) >> 4,
            cz0: z.wrapping_sub(8) >> 4,
            columns: [const { Cell::new(None) }; 4],
        }
    }

    /// The column when it is one of the four and was looked up before.
    #[inline(always)]
    pub(crate) fn seen(&self, cx: i32, cz: i32) -> Option<&'w Column> {
        let (dx, dz) = (
            cx.wrapping_sub(self.cx0) as u32,
            cz.wrapping_sub(self.cz0) as u32,
        );
        if dx < 2 && dz < 2 {
            self.columns[(dz * 2 + dx) as usize].get()
        } else {
            None
        }
    }

    /// Any column of the map.
    #[inline(always)]
    pub(crate) fn column(&self, cx: i32, cz: i32) -> Option<&'w Column> {
        match self.seen(cx, cz) {
            Some(c) => Some(c),
            None => self.look_up(cx, cz),
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn look_up(&self, cx: i32, cz: i32) -> Option<&'w Column> {
        let c = self.map.get(cx, cz);
        let (dx, dz) = (
            cx.wrapping_sub(self.cx0) as u32,
            cz.wrapping_sub(self.cz0) as u32,
        );
        if dx < 2 && dz < 2 {
            self.columns[(dz * 2 + dx) as usize].set(c);
        }
        c
    }
}

/// `View` of a version's `World` and `World::view`. `$read` is the version's block read in a
/// loaded column, `$unloaded` what the physics reads in a column that is not loaded. `$inline` is
/// the physics read's: inlined where a tick reads the world often (1.12.2, 1.16.5), a call on
/// 1.8.9, whose tick reads few blocks in many places (its crosshair reads the world directly).
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
macro_rules! near_view {
    (read: $read:path, unloaded: $unloaded:expr, #[$inline:meta]) => {
        /// A [`World`] seen from one block, for many reads in a small box around it (the
        /// physics): reads up to 8 blocks away look a column up once, others read the world. See
        /// [`World::view`].
        pub struct View<'w> {
            world: &'w World,
            near: crate::column::Near<'w>,
        }

        impl std::fmt::Debug for View<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("View").finish_non_exhaustive()
            }
        }

        impl World {
            /// A view around block `(x, z)` for many reads in a small box (the physics): reads
            /// inside it look a column up once. Valid until the world changes.
            #[inline]
            #[must_use]
            pub fn view(&self, x: i32, z: i32) -> View<'_> {
                View {
                    world: self,
                    near: crate::column::Near::new(&self.columns, x, z),
                }
            }
        }

        impl<'w> View<'w> {
            /// Like [`World::block_state`].
            #[inline(always)]
            #[must_use]
            pub fn block_state(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
                Some($read(self.near.column(x >> 4, z >> 4)?, x, y, z))
            }

            /// Like [`World::is_column_loaded`].
            #[inline]
            #[must_use]
            pub fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
                self.near.column(chunk_x, chunk_z).is_some()
            }

            /// The world the view was taken from.
            #[must_use]
            pub fn world(&self) -> &'w World {
                self.world
            }
        }

        #[cfg(feature = "physics")]
        impl View<'_> {
            /// `block` in a column that was not read before: the last thing `block` does, so its
            /// usual path keeps nothing across a call.
            #[cold]
            #[inline(never)]
            fn first_block(&self, x: i32, y: i32, z: i32) -> BlockState {
                match self.near.look_up(x >> 4, z >> 4) {
                    Some(c) => $read(c, x, y, z),
                    None => $unloaded,
                }
            }
        }

        #[cfg(feature = "physics")]
        impl ghast_physics::BlockView for View<'_> {
            type State = BlockState;

            #[$inline]
            fn block(&self, x: i32, y: i32, z: i32) -> BlockState {
                match self.near.seen(x >> 4, z >> 4) {
                    Some(c) => $read(c, x, y, z),
                    None => self.first_block(x, y, z),
                }
            }

            #[inline]
            fn is_chunk_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
                self.is_column_loaded(chunk_x, chunk_z)
            }

            fn world_border(&self) -> ghast_physics::WorldBorder {
                crate::helpers::physics_border(&self.world.border)
            }
        }
    };
}
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
pub(crate) use near_view;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_drop_sections() {
        let mut c = Column::empty();
        c.set_raw(3, 70, 5, 16);
        assert_eq!(c.raw(3, 70, 5), 16);
        assert_eq!(
            c.raw(3 + 16, 70, 5 - 32),
            16,
            "only low bits of x/z are used"
        );
        assert_eq!(c.section_count(), 1);
        c.set_raw(3, 70, 5, 0);
        assert_eq!(c.section_count(), 0);
        c.set_raw(0, -1, 0, 16);
        c.set_raw(0, 256, 0, 16);
        assert_eq!(c.section_count(), 0);
        assert_eq!(c.raw(0, -1, 0), 0);
    }

    #[test]
    fn map_negative_coords() {
        let mut m = ColumnMap::default();
        let mut c = Column::empty();
        c.set_raw(15, 0, 15, 7);
        m.insert(-1, -1, c);
        assert_eq!(m.raw(-1, 0, -1), Some(7));
        assert_eq!(m.raw(0, 0, 0), None);
        assert!(m.contains(-1, -1));
        assert!(!m.contains(-1, 0));
    }

    /// Everything the table answers, against a `BTreeMap` with the same content.
    fn same(m: &ColumnMap<u32>, model: &std::collections::BTreeMap<(i32, i32), u32>, side: i32) {
        assert_eq!(m.len(), model.len());
        assert!(m.grid.len() >= 2 * m.slots.len());
        assert_eq!(
            m.grid.iter().filter(|&&i| i != EMPTY).count(),
            m.slots.len()
        );
        let mut all: Vec<_> = m.iter().map(|(p, c)| ((p.x, p.z), *c)).collect();
        all.sort_unstable();
        assert!(all.iter().copied().eq(model.iter().map(|(k, v)| (*k, *v))));
        for x in -side..side {
            for z in -side..side {
                assert_eq!(m.get(x, z), model.get(&(x, z)), "({x}, {z})");
            }
        }
    }

    #[test]
    fn the_table_against_a_model() {
        let mut rng = 0x9e37_79b9_7f4a_7c15_u64;
        let mut below = |n: u64| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng >> 8) % n
        };
        // Positions `step` apart: 1 = an area as around a player, the others share grid places.
        for (side, step) in [(3, 1), (12, 1), (6, 16), (6, 32), (5, 1024)] {
            let mut m = ColumnMap::<u32>::default();
            let mut model = std::collections::BTreeMap::<(i32, i32), u32>::new();
            let mut next = 0;
            for round in 0..6000 {
                let mut at = || (below(2 * side as u64) as i32 - side) * step;
                let (x, z) = (at(), at());
                next += 1;
                match below(100) {
                    0 => {
                        let far = below(side as u64) as i32 * step;
                        m.retain(|p| p.x.abs() <= far);
                        model.retain(|k, _| k.0.abs() <= far);
                    }
                    1 if round % 5 == 0 => {
                        m.clear();
                        model.clear();
                    }
                    2..45 => assert_eq!(m.remove(x, z), model.remove(&(x, z)).is_some()),
                    45..50 => {
                        if let Some(c) = m.get_mut(x, z) {
                            *c = next;
                        }
                        model.entry((x, z)).and_modify(|c| *c = next);
                    }
                    _ => {
                        m.insert(x, z, next);
                        model.insert((x, z), next);
                    }
                }
                assert_eq!(m.contains(x, z), model.contains_key(&(x, z)));
                if round % 16 == 0 {
                    let mut near = ColumnMap::<u32>::default();
                    for (p, c) in m.iter() {
                        near.insert(p.x / step, p.z / step, *c);
                    }
                    let scaled = model
                        .iter()
                        .map(|(k, v): (&(i32, i32), &u32)| ((k.0 / step, k.1 / step), *v))
                        .collect();
                    same(&near, &scaled, side + 1);
                    assert!(model.iter().all(|(k, v)| m.get(k.0, k.1) == Some(v)));
                    assert_eq!(m.len(), model.len());
                }
            }
        }
    }

    #[test]
    fn the_table_at_the_ends_of_the_range() {
        let mut m = ColumnMap::<u32>::default();
        let ends = [i32::MIN, i32::MIN + 1, -1, 0, 1, i32::MAX - 1, i32::MAX];
        for (i, &x) in ends.iter().enumerate() {
            for (j, &z) in ends.iter().enumerate() {
                m.insert(x, z, (i * 10 + j) as u32);
            }
        }
        for (i, &x) in ends.iter().enumerate() {
            for (j, &z) in ends.iter().enumerate() {
                assert_eq!(m.get(x, z), Some(&((i * 10 + j) as u32)));
                assert!(m.remove(x, z));
                assert!(!m.contains(x, z));
            }
        }
        assert!(m.is_empty() && m.grid.iter().all(|&i| i == EMPTY));
    }

    /// A column section and a plain array changed the same way, step by step.
    struct Model {
        col: Column,
        /// The section under test.
        j: usize,
        states: Vec<u16>,
        /// States the section held since it was last built or empty.
        seen: std::collections::HashSet<u16>,
        builder: crate::section::SectionBuilder,
        rng: u64,
    }

    impl Model {
        fn below(&mut self, n: usize) -> usize {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            (self.rng >> 20) as usize % n
        }

        fn set(&mut self, i: usize, s: u16) {
            let (x, y, z) = (i & 15, self.j << 4 | i >> 8, (i >> 4) & 15);
            self.col.set_raw(x as i32, y as i32, z as i32, s);
            self.states[i] = s;
            self.seen.insert(s);
            if self.states.iter().all(|&s| s == 0) {
                self.seen = [0].into(); // the next section starts from air
            }
        }

        fn decode(&mut self, states: Vec<u16>) {
            let built = self.builder.build(states.as_slice().try_into().unwrap());
            self.col.sections.put(self.j, built);
            self.states = states;
            self.seen = self.states.iter().copied().collect();
        }

        fn check(&self) {
            let non_air = self.states.iter().filter(|&&s| s != 0).count();
            assert_eq!(usize::from(self.col.non_air(self.j)), non_air);
            assert_eq!(self.col.section_count(), usize::from(non_air != 0));
            for (i, &s) in self.states.iter().enumerate() {
                let (x, y, z) = (i & 15, self.j << 4 | i >> 8, (i >> 4) & 15);
                assert_eq!(self.col.raw(x as i32, y as i32, z as i32), s, "index {i}");
            }
            let Some(section) = self.col.section(self.j) else {
                assert_eq!(non_air, 0);
                return;
            };
            assert_ne!(non_air, 0, "an all-air section is dropped");
            let mut next = 0;
            section.for_each(|i, s| {
                assert_eq!((i, s), (next, self.states[i]));
                next += 1;
            });
            assert_eq!(next, 4096);
            for &s in &self.states {
                assert!(section.any_state(|q| q == s));
            }
            assert!(
                !section.any_state(|q| !self.seen.contains(&q)),
                "only states the section held"
            );
        }
    }

    /// Random block changes, fills, decodes and clearings, with pools of states on both sides
    /// of every palette size.
    #[test]
    fn sections_match_a_plain_array() {
        for (round, pool) in [2, 3, 4, 5, 6, 16, 17, 18, 40, 256, 257, 258, 1000, 4000]
            .into_iter()
            .cycle()
            .take(42)
            .enumerate()
        {
            let mut m = Model {
                col: Column::empty(),
                j: round % 16,
                states: vec![0; 4096],
                seen: [0].into(),
                builder: crate::section::SectionBuilder::new(4096),
                rng: 0x9E37_79B9_7F4A_7C15 ^ (round as u64) << 7,
            };
            for _ in 0..40 {
                match m.below(8) {
                    // one block, also in an empty section
                    0 | 1 => {
                        let (i, s) = (m.below(4096), m.below(pool) as u16);
                        m.set(i, s);
                    }
                    2 | 3 => {
                        for _ in 0..m.below(900) {
                            let (i, s) = (m.below(4096), m.below(pool) as u16);
                            m.set(i, s);
                        }
                    }
                    // many states through one block: stale palette entries
                    4 => {
                        let i = m.below(4096);
                        for _ in 0..m.below(600) {
                            let s = m.below(4096) as u16;
                            m.set(i, s);
                        }
                    }
                    // all blocks one state, air too
                    5 => {
                        let s = if m.below(2) == 0 {
                            0
                        } else {
                            m.below(pool) as u16
                        };
                        let from = m.below(4096);
                        for i in 0..4096 {
                            m.set((i + from) % 4096, s);
                        }
                    }
                    6 => {
                        let states = (0..4096).map(|_| m.below(pool) as u16).collect();
                        m.decode(states);
                    }
                    // a few states over a whole section
                    _ => {
                        let base = m.below(4000);
                        let states = (0..4096).map(|_| (base + m.below(3)) as u16).collect();
                        m.decode(states);
                    }
                }
                m.check();
            }
        }
    }

    /// The width follows the distinct states exactly while a section fills, and a full palette
    /// with an entry no block uses makes room instead of widening.
    #[test]
    fn section_widths_at_the_borders() {
        let mut c = Column::empty();
        for n in 1..=300usize {
            // block n - 1 gets state n; the rest is air: n + 1 distinct states
            let i = n - 1;
            c.set_raw(
                (i & 15) as i32,
                (i >> 8) as i32,
                ((i >> 4) & 15) as i32,
                n as u16,
            );
            let bits = match n + 1 {
                2 => 1,
                3..=4 => 2,
                5..=16 => 4,
                17..=256 => 8,
                _ => 16,
            };
            assert_eq!(c.section(0).unwrap().bits(), bits, "{} states", n + 1);
            assert_eq!(usize::from(c.non_air(0)), n);
        }
        for full in [2usize, 4, 16, 256] {
            let mut b = crate::section::SectionBuilder::new(4096);
            let mut c = Column::empty();
            // the last state is in one block only
            let states: Vec<u16> = (0..4096)
                .map(|i| if i == 77 { full } else { 1 + i % (full - 1) } as u16)
                .collect();
            c.sections
                .put(0, b.build(states.as_slice().try_into().unwrap()));
            let bits = c.section(0).unwrap().bits();
            assert_eq!(1 << bits, full);
            c.set_raw(77 & 15, 0, 77 >> 4, 1);
            assert!(
                c.section(0).unwrap().any_state(|s| s as usize == full),
                "still listed"
            );
            c.set_raw(77 & 15, 0, 77 >> 4, 2000);
            assert_eq!(c.section(0).unwrap().bits(), bits, "{full} states");
            assert!(
                !c.section(0).unwrap().any_state(|s| s as usize == full),
                "dropped"
            );
            for (i, &s) in states.iter().enumerate() {
                let want = if i == 77 { 2000 } else { s };
                assert_eq!(c.section(0).unwrap().get(i), want);
            }
            c.set_raw(0, 0, 0, 3000);
            c.set_raw(0, 0, 0, 1);
            assert!(c.section(0).unwrap().bits() > bits, "{} states", full + 1);
        }
    }

    /// [`store_all`] does what storing one by one does: the order of the first arrivals, the
    /// last data.
    #[test]
    fn many_block_entities_at_once() {
        let mut x = 0x9E37_79B9u32;
        let mut rng = |n: u32| {
            x = x.wrapping_mul(0x0019_660D).wrapping_add(0x3C6E_F35F);
            (x >> 8) % n
        };
        // Few places: many come twice. Many: nearly none does.
        for places in [1, 20, 64, 500, 1 << 16] {
            let (mut all, mut single) = (Vec::new(), Column::empty());
            // Into an empty list, then into one that has some.
            for batch in [0, 1, 31, 32, 33, 700, 40] {
                let items: Vec<(u16, BlockEntity)> = (0..batch)
                    .map(|_| {
                        let nbt = bytes::Bytes::from(rng(1000).to_le_bytes().to_vec());
                        (rng(places) as u16, BlockEntity::Nbt { action: 0, nbt })
                    })
                    .collect();
                for (k, be) in items.iter().cloned() {
                    let [x, y, z] = [k & 15, k >> 8, k >> 4 & 15].map(i32::from);
                    single.put_block_entity(x, y, z, be);
                }
                store_all(&mut all, places as usize, items.into_iter());
                assert_eq!(all, single.block_entities, "{places} places, {batch}");
            }
        }
    }

    /// A list that names the same places again and again is not searched for each of them.
    #[test]
    fn repeated_block_entities_are_not_searched_for() {
        use std::cell::Cell;
        thread_local!(static COMPARED: Cell<usize> = const { Cell::new(0) });
        #[derive(Clone, Copy, Debug)]
        struct Key(u32);
        impl PartialEq for Key {
            fn eq(&self, other: &Self) -> bool {
                COMPARED.set(COMPARED.get() + 1);
                self.0 == other.0
            }
        }
        impl From<Key> for u32 {
            fn from(k: Key) -> u32 {
                k.0
            }
        }
        const PLACES: u32 = 5000;
        let be = |n: u32| BlockEntity::Nbt {
            action: 0,
            nbt: bytes::Bytes::copy_from_slice(&n.to_le_bytes()),
        };
        // Every place, then the last one many times, then all in the other direction.
        let places = (0..PLACES)
            .chain(std::iter::repeat_n(PLACES - 1, 5000))
            .chain((0..PLACES).rev());
        let items = places.enumerate().map(|(n, k)| (Key(k), be(n as u32)));
        let mut list = Vec::new();
        store_all(&mut list, PLACES as usize, items);
        assert!(COMPARED.get() < 1000, "{} compared", COMPARED.get());
        assert_eq!(list.len(), PLACES as usize);
        for (i, (k, data)) in list.iter().enumerate() {
            assert_eq!((k.0, data), (i as u32, &be(3 * PLACES - 1 - i as u32)));
        }
    }

    /// The block entity list of a chunk packet: entries go to the column their position is in,
    /// whatever their order; those of no loaded column or outside the world are dropped.
    #[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
    #[test]
    fn chunk_block_entities_by_position() {
        use ghast_protocol::nbt::RawNbt;
        let nbt = |ints: &[(&str, i32)]| {
            let mut b = vec![10, 0, 0];
            for (k, v) in ints {
                b.extend([3, 0, k.len() as u8]);
                b.extend(k.bytes());
                b.extend(v.to_be_bytes());
            }
            b.push(0);
            RawNbt::from_bytes(b.into()).unwrap()
        };
        let at = |x, y, z, n| nbt(&[("x", x), ("y", y), ("z", z), ("n", n)]);
        let mut list: Vec<RawNbt> = (0..200).map(|i| at(i % 16, i, i % 7, i)).collect();
        list.extend([
            at(-1, 5, 0, 1),
            at(2, 5, 0, 2),
            at(-1, 5, 0, 3),
            at(40, 5, 0, 4),
            at(3, 256, 0, 5),
            at(3, -1, 0, 6),
            nbt(&[("x", 1), ("y", 1)]),
            RawNbt::END,
            at(2, 5, 0, 7),
        ]);
        let mut m = ColumnMap::default();
        m.insert(0, 0, Column::empty());
        m.insert(-1, 0, Column::empty());
        put_chunk_nbt(&mut m, &list);
        let data = |i: usize| BlockEntity::Nbt {
            action: 0,
            nbt: list[i].as_bytes().clone(),
        };
        let own = m.get(0, 0).unwrap();
        assert_eq!(own.block_entities().count(), 201);
        assert_eq!(own.block_entity(7, 39, 4), Some(&data(39)));
        assert_eq!(own.block_entity(2, 5, 0), Some(&data(208)), "the last one");
        let west = m.get(-1, 0).unwrap();
        assert_eq!(west.block_entities().count(), 1);
        assert_eq!(west.block_entity(15, 5, 0), Some(&data(202)));
    }
}
