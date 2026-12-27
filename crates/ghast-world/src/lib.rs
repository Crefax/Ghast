//! Chunk storage for the ghast Minecraft Java Edition client library.
//!
//! One world type per protocol version ([`v1_8::World`], [`v1_12::World`], [`v1_16_5::World`],
//! [`v26_1::World`], [`v26_2::World`], `v26_3::World`, `v26_4::World`, each behind the feature of its
//! module's name) decodes the version's chunk and block-change packets into a version-independent
//! [`ColumnMap`] of [`Column`]s made of compact [`Section`]s.
//!
//! - **Loaded vs unloaded is explicit.** [`v1_8::World::block_state`] returns `None` for a
//!   column the server has not sent (or has unloaded); it never reports air there. Behaviour code
//!   must treat `None` as "unknown". Only the `ghast_physics::BlockView` implementation (feature
//!   `physics`) maps unloaded columns to air, because that is exactly what the vanilla client's
//!   empty chunk does and what the physics must reproduce.
//! - **Vanilla decoding.** States are stored as vanilla reads them: unknown 1.8 `id << 4 | meta`
//!   values and unregistered metas, unknown 1.16.5 palette ids and out-of-range palette indices
//!   all read as air. Packet handling follows the vanilla client (ground-up chunks replace the
//!   column, partial chunks for unloaded columns are ignored, block changes in unloaded columns
//!   are ignored, respawn into the same dimension keeps the world, ...). See each method.
//! - **Small and cheap to read.** Sections are packed at 1 to 8 bits per block with a palette (see
//!   [`paletted`]); all-air sections are not stored in the older worlds. A block lookup finds
//!   the column in a grid of positions and reads two arrays; a world's `view` finds each column
//!   around one place once.
//! - **Never panics on server data.** Malformed chunk data returns a [`WorldError`]. A 1.8 chunk
//!   shorter than its mask is applied as far as the vanilla client gets before its copy fails
//!   (a ground-up chunk still loads its column, as vanilla does); a malformed 1.16 section
//!   unloads the column.
//!
//! ```
//! # #[cfg(feature = "v1_8")] {
//! use ghast_world::{WorldConfig, v1_8::World};
//! let mut world = World::new(WorldConfig::default());
//! assert_eq!(world.block_state(0, 64, 0), None); // nothing loaded yet: unknown, not air
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs, unnameable_types)]

// `physics` without a version feature: no world implements the block view, the crate is only
// linked (marked used, so cargo does not warn about an unused dependency).
#[cfg(all(
    feature = "physics",
    not(any(
        feature = "v1_8",
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))
))]
use ghast_physics as _;

#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod biomes;
mod border;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub mod climate;
mod column;
mod error;
mod helpers;
pub mod packed;
// The wire containers are the modern worlds'.
#[cfg_attr(
    not(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(dead_code)
)]
pub mod paletted;
mod section;
// Some of it is only for the older worlds, some only for the modern ones.
#[cfg_attr(
    not(all(
        any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"),
        any(
            feature = "v26_1",
            feature = "v26_2",
            feature = "v26_3",
            feature = "v26_4"
        )
    )),
    allow(dead_code)
)]
mod shared;
#[cfg(all(test, any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")))]
mod shared_legacy_tests;
mod snapshot;

#[cfg(feature = "v1_12")]
pub mod v1_12;
#[cfg(feature = "v1_16_5")]
pub mod v1_16_5;
#[cfg(feature = "v1_8")]
pub mod v1_8;
/// The modern world source (`src/v26_1/`) compiled for one protocol: its `data` and `proto`
/// name that protocol's `ghast-data` and `ghast-protocol` modules.
#[cfg(feature = "v26_1")]
#[path = "."]
mod modern_775 {
    pub(crate) use ghast_data::v26_1 as data;
    pub(crate) use ghast_protocol::v26_1 as proto;
    /// Protocol number (keeps the sections of different block-id tables apart in a store).
    pub(crate) const PROTOCOL: u16 = 775;
    /// The spawn info's biome zoom seed (`BiomeManager.biomeZoomSeed`).
    pub(crate) fn zoom_seed(s: &proto::play::clientbound::SpawnInfo) -> i64 {
        s.hashed_seed
    }
    #[path = "v26_1/mod.rs"]
    pub mod world;
}
#[cfg(feature = "v26_1")]
#[doc(inline)]
pub use modern_775::world as v26_1;

/// The same world source for protocol 776 (26.2): nothing in the world changed between 26.1
/// and 26.2 except the block-state ids, which come from `ghast_data::v26_2`.
#[cfg(feature = "v26_2")]
#[path = "."]
mod modern_776 {
    pub(crate) use ghast_data::v26_2 as data;
    pub(crate) use ghast_protocol::v26_2 as proto;
    /// Protocol number (keeps the sections of different block-id tables apart in a store).
    pub(crate) const PROTOCOL: u16 = 776;
    /// The spawn info's biome zoom seed (`BiomeManager.biomeZoomSeed`).
    pub(crate) fn zoom_seed(s: &proto::play::clientbound::SpawnInfo) -> i64 {
        s.hashed_seed
    }
    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod world;
}
#[cfg(feature = "v26_2")]
#[doc(inline)]
pub use modern_776::world as v26_2;

/// The same world source for protocol 777 (26.3). Chunk data, block updates and block
/// entities are byte-for-byte the 26.2 layout; what changed on the wire that the world sees is
/// read by the generated `ghast_protocol::v26_3` types (light masks as byte arrays, which the
/// world skips; the spawn info's game modes as VarInts, which the world does not read). The
/// block-state ids come from `ghast_data::v26_3`.
#[cfg(feature = "v26_3")]
#[path = "."]
mod modern_777 {
    pub(crate) use ghast_data::v26_3 as data;
    pub(crate) use ghast_protocol::v26_3 as proto;
    /// Protocol number (keeps the sections of different block-id tables apart in a store).
    pub(crate) const PROTOCOL: u16 = 777;
    /// The spawn info's biome zoom seed (`BiomeManager.biomeZoomSeed`).
    pub(crate) fn zoom_seed(s: &proto::play::clientbound::SpawnInfo) -> i64 {
        s.hashed_seed
    }
    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod world;
}
#[cfg(feature = "v26_3")]
#[doc(inline)]
pub use modern_777::world as v26_3;

/// The same world source for protocol 778 (26.4). Block containers, block updates and block
/// entities keep the 26.3 layout; the block-state ids (37,840 states, a 16-bit global palette)
/// come from `ghast_data::v26_4`. What changed: sections carry one biome per block instead of
/// one per 4×4×4 cell, and the spawn info lost the hashed seed (the client no longer zooms
/// biomes; `v26_1::BLOCK_BIOMES` picks the layout at compile time). The removed `flowing_*`
/// fluids do not reach the world: it stores block states only, and a block state's fluid is
/// a `ghast-data` fact.
#[cfg(feature = "v26_4")]
#[path = "."]
mod modern_778 {
    pub(crate) use ghast_data::v26_4 as data;
    pub(crate) use ghast_protocol::v26_4 as proto;
    /// Protocol number (keeps the sections of different block-id tables apart in a store).
    pub(crate) const PROTOCOL: u16 = 778;
    /// 26.4 sends no hashed seed: the server resolves the biome zoom and sends a biome per
    /// block (`BLOCK_BIOMES`), so the client has no zoom seed.
    pub(crate) fn zoom_seed(_: &proto::play::clientbound::SpawnInfo) -> i64 {
        0
    }
    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod world;
}
#[cfg(feature = "v26_4")]
#[doc(inline)]
pub use modern_778::world as v26_4;

#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub use biomes::PackedBiomes;
pub use border::Border;
pub use column::{
    Biomes, BlockEntity, ChunkPos, Column, ColumnMap, MAX_Y, MIN_Y, SECTIONS, SectionLight,
};
pub use error::WorldError;
pub use paletted::Section;
pub use section::{SECTION_VOLUME, block_index};
pub use shared::SharedChunks;
pub use snapshot::{ColumnSnapshot, SnapshotBiomes};

/// What a world keeps besides block states.
///
/// `#[non_exhaustive]`: build it from [`WorldConfig::default`] with the `with_*` methods, so new
/// options can be added without breaking callers:
///
/// ```
/// let c = ghast_world::WorldConfig::default().with_biomes(false).with_block_entities(true);
/// assert!(!c.biomes && c.block_entities && !c.light);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct WorldConfig {
    /// Keep biome ids (1.8: 256 bytes, 1.16.5: 2 KiB per column). Default `true`.
    pub biomes: bool,
    /// Keep the 1.8 block / sky light arrays sent with chunks (4 KiB per section, never
    /// recomputed locally). Default `false`: the physics does not need light.
    pub light: bool,
    /// Keep block entities (1.8 `update_sign` / `tile_entity_data`, 1.16.5 chunk block entity
    /// lists and `tile_entity_data`), see [`Column::block_entities`]. Default `false`: off costs
    /// nothing (the packets are not in the world's packet ids, nothing is parsed).
    pub block_entities: bool,
}

impl WorldConfig {
    /// Sets [`WorldConfig::biomes`].
    #[must_use]
    pub const fn with_biomes(mut self, on: bool) -> Self {
        self.biomes = on;
        self
    }

    /// Sets [`WorldConfig::light`].
    #[must_use]
    pub const fn with_light(mut self, on: bool) -> Self {
        self.light = on;
        self
    }

    /// Sets [`WorldConfig::block_entities`].
    #[must_use]
    pub const fn with_block_entities(mut self, on: bool) -> Self {
        self.block_entities = on;
        self
    }
}

impl Default for WorldConfig {
    fn default() -> Self {
        WorldConfig {
            biomes: true,
            light: false,
            block_entities: false,
        }
    }
}

/// What applying a packet did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Applied {
    /// The world changed.
    Changed,
    /// The packet was valid but vanilla ignores it in this situation (e.g. a partial chunk or a
    /// block change for a column that is not loaded).
    Ignored,
    /// The packet is not one the world handles.
    NotWorldPacket,
}

/// The README's Rust code blocks, checked by `cargo test --doc` (they use 1.8).
#[cfg(all(doctest, feature = "v1_8"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
