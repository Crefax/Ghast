//! The 26.1 (protocol 775, 26.1 – 26.1.2) world: dimension heights from the configuration-phase
//! registries, compact paletted sections ([`crate::paletted`]), `level_chunk_with_light`
//! without its light data, `forget_level_chunk`, block and section updates, biomes, block
//! entities, chunk batches, the world border and the client's chunk window.
//!
//! ## Dimensions
//!
//! The build height is never assumed: the `login` / `respawn` packets name a `dimension_type`
//! registry entry by index, and [`World::apply_registry_data`] (fed with every configuration
//! `registry_data` packet) keeps that registry's `min_y` / `height`. A server sends an entry's
//! data only for packs the client did not declare as known; entries of the vanilla pack without
//! data use vanilla's values ([`DimensionType::vanilla`]). The biome registry's size gives the
//! width of global biome ids.
//!
//! ## Chunk format (vanilla `LevelChunkSection.read` / `PalettedContainer.read`)
//!
//! One section per 16 rows of the dimension, bottom to top: `i16` non-empty count, `i16` fluid
//! count (both ignored), the block container, the biome container. A container is a signed byte
//! `bits`, the palette, then exactly as many longs as the in-memory storage has:
//!
//! - blocks: `0` single value; `1..=4` linear palette (at most 16 ids) with 4-bit storage;
//!   `5..=8` hash palette with `bits`-bit storage; anything else global ids with
//!   `ceil(log2(state count))` bits (15), whatever the sent value;
//! - biomes before 26.4: 4×4×4 cells; `0` single value; `1..=3` linear palette with
//!   `bits`-bit storage; anything else global ids with `ceil(log2(biome count))` bits;
//! - biomes from 26.4 on ([`BLOCK_BIOMES`]): one per block; `0` single value; `1..=4` linear
//!   palette (at most `2^bits` ids) and `5..=8` hash palette, both with `bits`-bit storage;
//!   anything else global ids with `ceil(log2(biome count))` bits.
//!
//! Palette ids that are not registry entries are an error (vanilla's `byIdOrThrow`), as are
//! stored indices past the palette (vanilla throws when such a block is read). An error unloads
//! the column. Trailing bytes are ignored. Heightmaps and light are not stored.
//!
//! ## Reads
//!
//! [`World::block_state`] looks the column up. Hot loops (the physics) should take a
//! [`View`] around the player once per tick: a 3×3 column snapshot with O(1) reads and no
//! lookup inside it.
//!
//! Layout: this file holds the types ([`World`], [`Column`], [`View`], the registries and
//! dimensions); `access.rs` the world's accessors and reads, `apply.rs` the packets,
//! `decode.rs` chunk section decoding, `physics.rs` the physics world traits.

mod access;
mod apply;
mod decode;
#[cfg(feature = "physics")]
mod physics;
#[cfg(test)]
mod tests;

use decode::*;

// Row item (the per-version module this source is compiled in) the topic files name as
// `super::PROTOCOL`.
use super::{PROTOCOL, zoom_seed};

use super::data::{Block, BlockState, STATE_COUNT};
use super::proto::configuration::clientbound::RegistryData;
use super::proto::play::clientbound::{
    self as cb, BlockChange, ChunkBiomes, ClientboundPlayPacket, InitializeWorldBorder, Login,
    MapChunk, MultiBlockChange, Respawn, TileEntityData, UnloadChunk, UpdateViewDistance,
    UpdateViewPosition,
};
use bytes::Bytes;
use ghast_protocol::RawPacket;
use ghast_protocol::codec::Reader;
use ghast_protocol::nbt::{AnonNbt, Tag};

use crate::biomes::PackedBiomes;
use crate::border::{Border, BorderPacket, LerpMath};
use crate::column::{BlockEntity, ColumnMap};
use crate::helpers::{changed, raw_state_or_air};
use std::sync::Arc;

use crate::paletted::{Builder, Ident, Section, WireBlocks, all_below, block_index};
use crate::{
    Applied, ChunkPos, ColumnSnapshot, SharedChunks, SnapshotBiomes, WorldConfig, WorldError,
};

/// Bits per block of the global palette: `ceil(log2(STATE_COUNT))` (15 for 26.1 and 26.2, 16
/// for 26.3). Vanilla's client reads a global-palette section with this many bits per entry
/// whatever bit count the server wrote (`Strategy.getConfigurationForBitCount` →
/// `Configuration.Global(globalPaletteBitsInMemory, …)`).
pub const GLOBAL_BITS: u32 = ceil_log2(STATE_COUNT);

/// Whether chunk sections carry one biome per block (26.4 on) instead of one per 4×4×4 noise
/// cell. 26.4 resolves the biome zoom on the server: a section's biome container is a
/// 16×16×16 paletted container (`Strategy.createForBiomes`: linear palettes for 1 – 4 bits,
/// hash palettes for 5 – 8, each with exactly the sent bit count), the client reads
/// `LevelChunkSection.getBiome` at the block directly and the spawn info lost the hashed
/// seed. Earlier versions send 4×4×4 cells (`createForNoiseBiomes`: linear palettes for
/// 1 – 3 bits) that the client zooms with `BiomeManager`.
pub const BLOCK_BIOMES: bool = super::PROTOCOL >= 778;

/// Biome entries of one section: 4096 (one per block) with [`BLOCK_BIOMES`], else 64 (one per
/// 4×4×4 cell).
pub const BIOME_CELLS: usize = if BLOCK_BIOMES { 4096 } else { 64 };

/// Vanilla `Mth.ceillog2`.
const fn ceil_log2(n: usize) -> u32 {
    if n <= 1 {
        0
    } else {
        usize::BITS - (n - 1).leading_zeros()
    }
}

/// Clientbound play packet ids this world consumes (for a `PacketFilter`).
pub const PACKET_IDS: &[i32] = &[
    cb::id::LOGIN,
    cb::id::RESPAWN,
    cb::id::MAP_CHUNK,
    cb::id::UNLOAD_CHUNK,
    cb::id::BLOCK_CHANGE,
    cb::id::MULTI_BLOCK_CHANGE,
    cb::id::CHUNK_BIOMES,
    cb::id::CHUNK_BATCH_START,
    cb::id::CHUNK_BATCH_FINISHED,
    cb::id::UPDATE_VIEW_POSITION,
    cb::id::UPDATE_VIEW_DISTANCE,
    cb::id::INITIALIZE_WORLD_BORDER,
    cb::id::WORLD_BORDER_CENTER,
    cb::id::WORLD_BORDER_LERP_SIZE,
    cb::id::WORLD_BORDER_SIZE,
    cb::id::WORLD_BORDER_WARNING_DELAY,
    cb::id::WORLD_BORDER_WARNING_REACH,
];

/// Extra packet ids with [`WorldConfig::block_entities`] (chunk block entities come with
/// `map_chunk`).
pub const BLOCK_ENTITY_IDS: &[i32] = &[cb::id::TILE_ENTITY_DATA];

/// One `dimension_type` registry entry (the fields a client uses).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DimensionType {
    /// Registry key, e.g. `minecraft:overworld`.
    pub name: String,
    /// Lowest block Y (a multiple of 16).
    pub min_y: i32,
    /// Number of block rows (a multiple of 16, at least 16).
    pub height: i32,
    /// `logical_height`.
    pub logical_height: i32,
    /// `has_skylight`.
    pub has_skylight: bool,
    /// `has_ceiling`.
    pub has_ceiling: bool,
    /// `ambient_light`: how bright a block without light looks (0 to 1; the nether 0.1).
    pub ambient_light: f32,
    /// Environment attribute `minecraft:gameplay/fast_lava` (the nether).
    pub fast_lava: bool,
    /// `default_clock`: the `minecraft:world_clock` entry that is this dimension's time of
    /// day (`None`: the dimension has no day, like the nether).
    pub default_clock: Option<String>,
    /// The entry's data as sent (`None` for a known-pack entry without data).
    pub nbt: Option<AnonNbt>,
}

impl DimensionType {
    /// Vanilla's built-in dimension types (the values the vanilla data pack defines), used for
    /// registry entries the server sent without data.
    #[must_use]
    pub fn vanilla(name: &str) -> Option<DimensionType> {
        let (min_y, height, logical, sky, ceiling, fast_lava, clock) = match name {
            "minecraft:overworld" => (-64, 384, 384, true, false, false, Some("overworld")),
            "minecraft:overworld_caves" => (-64, 384, 384, true, true, false, Some("overworld")),
            "minecraft:the_nether" => (0, 256, 128, false, true, true, None),
            "minecraft:the_end" => (0, 256, 256, true, false, false, Some("the_end")),
            _ => return None,
        };
        Some(DimensionType {
            name: name.to_string(),
            min_y,
            height,
            logical_height: logical,
            has_skylight: sky,
            has_ceiling: ceiling,
            ambient_light: match name {
                "minecraft:the_nether" => 0.1,
                "minecraft:the_end" => 0.25,
                _ => 0.0,
            },
            fast_lava,
            default_clock: clock.map(|c| format!("minecraft:{c}")),
            nbt: None,
        })
    }

    /// Reads an entry's NBT (vanilla `DimensionType` network codec); `None` when required
    /// fields are missing or invalid (vanilla rejects such a registry).
    #[must_use]
    pub fn from_nbt(name: &str, nbt: &AnonNbt) -> Option<DimensionType> {
        let tag = nbt.parse().ok()??;
        let c = tag.as_compound()?;
        let int = |k: &str| match c.get(k) {
            Some(Tag::Int(v)) => Some(*v),
            Some(Tag::Short(v)) => Some(i32::from(*v)),
            Some(Tag::Byte(v)) => Some(i32::from(*v)),
            _ => None,
        };
        let flag = |k: &str| matches!(c.get(k), Some(Tag::Byte(v)) if *v != 0);
        let min_y = int("min_y")?;
        let height = int("height")?;
        let logical_height = int("logical_height").unwrap_or(height);
        // Vanilla's checks (DimensionType constructor).
        if height < 16
            || height % 16 != 0
            || min_y % 16 != 0
            || i64::from(min_y) + i64::from(height) > 2032
            || min_y < -2032
        {
            return None;
        }
        let fast_lava = match c.get("attributes") {
            Some(Tag::Compound(a)) => {
                matches!(a.get("minecraft:gameplay/fast_lava"), Some(Tag::Byte(v)) if *v != 0)
            }
            _ => false,
        };
        Some(DimensionType {
            name: name.to_string(),
            min_y,
            height,
            logical_height,
            has_skylight: flag("has_skylight"),
            has_ceiling: flag("has_ceiling"),
            ambient_light: match c.get("ambient_light") {
                Some(Tag::Float(v)) => *v,
                Some(Tag::Double(v)) => *v as f32,
                _ => int("ambient_light").unwrap_or(0) as f32,
            },
            fast_lava,
            default_clock: match c.get("default_clock") {
                Some(Tag::String(k)) if k.contains(':') => Some(k.to_string()),
                Some(Tag::String(k)) => Some(format!("minecraft:{k}")),
                _ => None,
            },
            nbt: Some(nbt.clone()),
        })
    }
}

/// A biome registry entry's climate (`has_precipitation`, `temperature`,
/// `temperature_modifier`); `None` when the data is malformed.
fn climate_from_nbt(nbt: &AnonNbt) -> Option<crate::climate::Climate> {
    let tag = nbt.parse().ok()??;
    let c = tag.as_compound()?;
    let has_precipitation = match c.get("has_precipitation")? {
        Tag::Byte(v) => *v != 0,
        _ => return None,
    };
    let temperature = match c.get("temperature")? {
        Tag::Float(v) => *v,
        Tag::Double(v) => *v as f32,
        _ => return None,
    };
    let frozen = match c.get("temperature_modifier") {
        None => false,
        Some(Tag::String(s)) => match &**s {
            "none" | "minecraft:none" => false,
            "frozen" | "minecraft:frozen" => true,
            _ => return None,
        },
        Some(_) => return None,
    };
    Some(crate::climate::Climate::new(
        has_precipitation,
        temperature,
        frozen,
    ))
}

/// What the world keeps from the configuration-phase registries.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Registries {
    /// `minecraft:dimension_type` in registry order (`None` = an entry without data that is
    /// not a vanilla dimension type, or invalid data).
    pub dimension_types: Vec<Option<DimensionType>>,
    /// Number of `minecraft:worldgen/biome` entries (0 until received).
    pub biome_count: usize,
    /// The climate of each `minecraft:worldgen/biome` entry in registry order (from its data,
    /// or vanilla's for an entry sent without data; `None` when neither is known).
    pub biome_climates: Vec<Option<crate::climate::Climate>>,
    /// The key of each `minecraft:worldgen/biome` entry in registry order (a biome's network
    /// id is its index), e.g. `minecraft:plains`. Worlds in one process that receive the same
    /// keys share one list.
    pub biome_names: std::sync::Arc<[Box<str>]>,
    /// The data of each `minecraft:worldgen/biome` entry in registry order as the server sent
    /// it: `None` for an entry without (one of a pack the client said it knows, which is every
    /// vanilla biome on a vanilla server). Empty unless [`WorldConfig::biomes`] was on when the
    /// registry arrived.
    pub biome_data: Vec<Option<AnonNbt>>,
    /// `minecraft:world_clock` entry keys in registry order (a clock's network id is its
    /// index).
    pub world_clocks: Vec<String>,
}

/// The dimension the player is in.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Dimension {
    /// World name from `login` / `respawn` (e.g. `minecraft:overworld`).
    pub name: String,
    /// Index into the `dimension_type` registry.
    pub type_index: i32,
    /// The dimension type.
    pub kind: DimensionType,
}

/// A loaded 26.1 chunk column.
#[derive(Clone, Debug, Default)]
pub struct Column {
    /// The sections, behind the one pointer a read follows. With a [`SharedChunks`] store the
    /// array is shared with the other worlds that hold the same sections (it is never written
    /// while another handle exists; a [`ColumnSnapshot`] is one).
    sections: Arc<[Section]>,
    /// What most columns of a bot do not have (kept out of the column table's slots).
    cold: Option<Box<Cold>>,
}

/// The rarely present parts of a [`Column`].
#[derive(Clone, Debug, Default)]
struct Cold {
    biomes: Option<Box<[BiomeSection]>>,
    /// Block entities keyed by [`be_key`] (only with [`WorldConfig::block_entities`]).
    block_entities: Vec<(u32, BlockEntity)>,
}

/// Exclusive access to a column's section array: the array itself when this is its only
/// handle (always, for a world that never had a store and a column without a snapshot), else a
/// copy of it first.
fn sections_mut(sections: &mut Arc<[Section]>) -> &mut [Section] {
    Arc::make_mut(sections)
}

/// Biomes of one section as sent (registry ids of `minecraft:worldgen/biome`):
/// [`BIOME_CELLS`] of them, before 26.4 one per 4×4×4 cell, index `y << 4 | z << 2 | x` (cell
/// coordinates); from 26.4 on ([`BLOCK_BIOMES`]) one per block, index `y << 8 | z << 4 | x`
/// (section-relative block coordinates). [`BiomeSection::get`] reads every variant.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BiomeSection {
    /// One biome for the whole section.
    Single(u16),
    /// Several biomes: before 26.4, and from 26.4 on more than 4 in one section (the captured
    /// vanilla terrain has none of those).
    Cells(Box<[u16; BIOME_CELLS]>),
    /// 2 to 4 biomes, from 26.4 on.
    Packed(PackedBiomes),
}

impl BiomeSection {
    /// The biome of cell `index` (`0..BIOME_CELLS`).
    #[inline]
    #[must_use]
    pub fn get(&self, index: usize) -> u16 {
        match self {
            BiomeSection::Single(b) => *b,
            BiomeSection::Cells(c) => c[index & (BIOME_CELLS - 1)],
            BiomeSection::Packed(p) => p.get(index),
        }
    }

    /// The biomes as a paletted section (one biome per block: [`BLOCK_BIOMES`]).
    fn to_section(&self) -> Section {
        match self {
            BiomeSection::Single(b) => Section::Uniform(*b),
            BiomeSection::Packed(p) => p.to_section(),
            BiomeSection::Cells(c) => {
                let mut s = Section::Uniform(c[0]);
                for (i, &b) in c.iter().enumerate() {
                    s.set(i, b);
                }
                s
            }
        }
    }
}

/// Column-local key of a block: `(y - min_y) << 8 | z << 4 | x`.
#[inline]
fn be_key(x: i32, ry: i32, z: i32) -> u32 {
    ((ry as u32) << 8) | (((z & 15) as u32) << 4) | ((x & 15) as u32)
}

impl Column {
    /// The sections, bottom to top (`(y - min_y) >> 4`).
    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// Raw state at column-local `x`, `z` (low four bits) and `ry = y - min_y`; air outside
    /// the column's height.
    #[inline]
    #[must_use]
    pub fn raw_rel(&self, x: i32, ry: i32, z: i32) -> u16 {
        match self.sections.get((ry >> 4) as usize) {
            Some(s) if ry >= 0 => s.get_at(x, ry, z),
            _ => 0,
        }
    }

    /// Biomes per section (only with [`WorldConfig::biomes`]).
    #[must_use]
    pub fn biomes(&self) -> Option<&[BiomeSection]> {
        self.cold.as_ref()?.biomes.as_deref()
    }

    fn stored_block_entities(&self) -> &[(u32, BlockEntity)] {
        self.cold.as_ref().map_or(&[], |c| &c.block_entities)
    }

    fn has_block_entities(&self) -> bool {
        self.cold
            .as_ref()
            .is_some_and(|c| !c.block_entities.is_empty())
    }

    fn set_stored_biomes(&mut self, biomes: Option<Box<[BiomeSection]>>) {
        match (&mut self.cold, biomes) {
            (Some(c), b) => c.biomes = b,
            (None, None) => {}
            (cold @ None, b) => {
                *cold = Some(Box::new(Cold {
                    biomes: b,
                    block_entities: Vec::new(),
                }));
            }
        }
    }

    /// Block entities as `([x, ry, z], data)` with `ry = y - min_y`, in arrival order. Empty
    /// unless [`WorldConfig::block_entities`] is on. [`BlockEntity::Nbt`]'s `action` is the
    /// block entity type's registry id (`u8::MAX` if it does not fit).
    pub fn block_entities(&self) -> impl Iterator<Item = ([i32; 3], &BlockEntity)> {
        self.stored_block_entities().iter().map(|(k, b)| {
            (
                [(k & 15) as i32, (k >> 8) as i32, ((k >> 4) & 15) as i32],
                b,
            )
        })
    }

    fn put_block_entity(&mut self, key: u32, be: BlockEntity) {
        let list = &mut self.cold.get_or_insert_default().block_entities;
        match list.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = be,
            None => list.push((key, be)),
        }
    }

    /// Heap bytes owned by this column. A section array shared through a [`SharedChunks`]
    /// store counts 0 here, like shared section storage (the store counts both once).
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        let sections = if Arc::weak_count(&self.sections) == 0 {
            self.sections.len() * size_of::<Section>()
                + self.sections.iter().map(Section::heap_bytes).sum::<usize>()
        } else {
            0
        };
        let cold = self.cold.as_ref().map_or(0, |_| size_of::<Cold>());
        let biomes = self.biomes().map_or(0, |b| {
            size_of_val(b)
                + b.iter()
                    .map(|s| match s {
                        BiomeSection::Single(_) => 0,
                        BiomeSection::Cells(_) => 2 * BIOME_CELLS,
                        BiomeSection::Packed(s) => s.heap_bytes(),
                    })
                    .sum::<usize>()
        });
        let be = self
            .cold
            .as_ref()
            .map_or(0, |c| c.block_entities.capacity())
            * size_of::<(u32, BlockEntity)>()
            + self
                .stored_block_entities()
                .iter()
                .map(|(_, b)| match b {
                    BlockEntity::Nbt { nbt, .. } => nbt.len(),
                    BlockEntity::Sign(l) => l.iter().map(|s| s.len()).sum(),
                })
                .sum::<usize>();
        sections + cold + biomes + be
    }
}

/// The client's chunk window (vanilla `ClientChunkCache.Storage`): chunks more than
/// `max(2, view distance) + 3` columns from the centre are not stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewWindow {
    radius: i32,
    center: (i32, i32),
}

impl ViewWindow {
    fn new(view_distance: i32) -> Self {
        ViewWindow {
            radius: view_distance.max(2).saturating_add(3),
            center: (0, 0),
        }
    }

    fn contains(self, cx: i32, cz: i32) -> bool {
        let r = i64::from(self.radius);
        (i64::from(cx) - i64::from(self.center.0)).abs() <= r
            && (i64::from(cz) - i64::from(self.center.1)).abs() <= r
    }
}

/// Vanilla's `ChunkBatchSizeCalculator`: how many chunks per tick the client asks for after
/// each chunk batch. Time is passed in (nanoseconds from any fixed origin), so it stays pure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChunkBatchSize {
    aggregated_nanos_per_chunk: f64,
    old_samples_weight: i32,
    batch_start_nanos: i64,
}

impl Default for ChunkBatchSize {
    fn default() -> Self {
        ChunkBatchSize {
            aggregated_nanos_per_chunk: 2_000_000.0,
            old_samples_weight: 1,
            batch_start_nanos: 0,
        }
    }
}

impl ChunkBatchSize {
    /// `chunk_batch_start` arrived at `now_nanos`.
    pub fn on_batch_start(&mut self, now_nanos: i64) {
        self.batch_start_nanos = now_nanos;
    }

    /// `chunk_batch_finished` with `batch_size` chunks arrived at `now_nanos`; returns the
    /// `chunks_per_tick` value of the `chunk_batch_received` answer the client must send.
    pub fn on_batch_finished(&mut self, batch_size: i32, now_nanos: i64) -> f32 {
        if batch_size > 0 {
            let duration = now_nanos.wrapping_sub(self.batch_start_nanos) as f64;
            let per = duration / f64::from(batch_size);
            let lo = self.aggregated_nanos_per_chunk / 3.0;
            let hi = self.aggregated_nanos_per_chunk * 3.0;
            // Mth.clamp(double): lower bound first, as Java's `value < min ? min : Math.min(value, max)`.
            let clamped = if per < lo { lo } else { per.min(hi) };
            let w = f64::from(self.old_samples_weight);
            self.aggregated_nanos_per_chunk =
                (self.aggregated_nanos_per_chunk * w + clamped) / (w + 1.0);
            self.old_samples_weight = (self.old_samples_weight + 1).min(49);
        }
        self.desired_chunks_per_tick()
    }

    /// `getDesiredChunksPerTick`.
    #[must_use]
    pub fn desired_chunks_per_tick(&self) -> f32 {
        (7_000_000.0 / self.aggregated_nanos_per_chunk) as f32
    }
}

/// The client-side world of a 26.1 connection.
pub struct World {
    columns: ColumnMap<Column>,
    config: WorldConfig,
    registries: Registries,
    dim: Option<Dimension>,
    view: ViewWindow,
    builder: Builder,
    border: Border,
    /// The border as the 26.1 client's collision reads it (tick-based lerp, one tick behind).
    #[cfg(feature = "physics")]
    collision_border: ghast_physics::modern::BorderState,
    batch: ChunkBatchSize,
    /// `BiomeManager.biomeZoomSeed` (the login / respawn hashed seed).
    biome_zoom_seed: i64,
    /// `Level.getSeaLevel()` (login / respawn).
    sea_level: i32,
    /// Where non-uniform sections are shared with other worlds ([`World::set_shared_chunks`]).
    shared: Option<SharedChunks>,
    /// Lowest block Y of the current dimension (0 without one), for the read path.
    min_y: i32,
}

impl std::fmt::Debug for World {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("World")
            .field("dimension", &self.dim.as_ref().map(|d| &d.name))
            .field("view", &self.view)
            .field("columns", &self.columns.len())
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

#[inline]
fn void_air() -> BlockState {
    Block::VOID_AIR.default_state()
}

#[inline]
fn state(raw: u16) -> BlockState {
    BlockState::from_id(raw).unwrap_or(BlockState::AIR)
}

/// `Block.BLOCK_STATE_REGISTRY.byId` with unknown ids as air (block updates; vanilla reads
/// `byIdOrThrow` there too, but a bad block update must not unload anything).
#[inline]
fn raw_from_wire(v: i64) -> u16 {
    raw_state_or_air::<STATE_COUNT>(v)
}

/// Same block type (the condition under which vanilla keeps a block entity).
fn same_block(a: u16, b: u16) -> bool {
    match (BlockState::from_id(a), BlockState::from_id(b)) {
        (Some(a), Some(b)) => a.block() == b.block(),
        _ => a == b,
    }
}

/// A 3×3-column snapshot of a [`World`] for fast reads in a small box (see [`World::view`]).
/// Reads outside the snapshot fall back to the world's column table.
#[derive(Clone, Copy)]
pub struct View<'w> {
    world: &'w World,
    cx0: i32,
    cz0: i32,
    min_y: i32,
    cols: [Option<&'w Column>; 9],
}

impl std::fmt::Debug for View<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("View")
            .field("chunk", &(self.cx0 + 1, self.cz0 + 1))
            .finish_non_exhaustive()
    }
}

impl<'w> View<'w> {
    #[inline(always)]
    fn column(&self, cx: i32, cz: i32) -> Option<&'w Column> {
        let dx = cx.wrapping_sub(self.cx0) as u32;
        let dz = cz.wrapping_sub(self.cz0) as u32;
        if dx < 3 && dz < 3 {
            self.cols[(dz * 3 + dx) as usize]
        } else {
            self.world.columns.get(cx, cz)
        }
    }

    /// Like [`World::block_state`].
    #[inline(always)]
    #[must_use]
    pub fn block_state(&self, x: i32, y: i32, z: i32) -> Option<BlockState> {
        let c = self.column(x >> 4, z >> 4)?;
        Some(read(&c.sections, x, y.wrapping_sub(self.min_y), z))
    }

    /// Like [`World::is_column_loaded`].
    #[inline]
    #[must_use]
    pub fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.column(cx, cz).is_some()
    }

    /// The world the view was taken from.
    #[must_use]
    pub fn world(&self) -> &'w World {
        self.world
    }
}
