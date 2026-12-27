//! Static Minecraft Java Edition game data for the ghast client library.
//!
//! One module per supported version, each behind a cargo feature:
//!
//! | module | feature | version | block model |
//! |---|---|---|---|
//! | [`v1_8`] | `v1_8` | 1.8.x (protocol 47) | `id << 4 \| meta` |
//! | [`v1_12`] | `v1_12` | 1.12.x (protocol 335 – 340) | `id << 4 \| meta` |
//! | [`v1_16_5`] | `v1_16_5` | 1.16.5 (protocol 754) | global palette with properties |
//! | [`v26_1`] | `v26_1` | 26.1 (protocol 775) | global palette with properties; movement facts from the jar |
//! | [`v26_2`] | `v26_2` | 26.2 (protocol 776) | global palette with properties; movement facts from the jar |
//! | [`v26_3`] | `v26_3` | 26.3 (protocol 777) | global palette with properties; movement facts from the jar |
//! | `v26_4` | `v26_4` | 26.4 (protocol 778) | global palette with properties; movement facts from the jar |
//!
//! The feature `render` (off by default) adds light, ambient occlusion and face culling facts to every
//! version, for programs that draw the world: the `render` module of the version and of this crate.
//!
//! All tables are generated (`codegen/data`) from PrismarineJS minecraft-data 3.119.0 plus a small
//! hand-maintained file of physics facts, and live in `static` memory: no runtime parsing, no lazy
//! initialisation, lookups by id are array indexing, lookups by name are binary searches.
//!
//! ```
//! # #[cfg(feature = "v1_8")] {
//! use ghast_data::v1_8::{Block, BlockState};
//! let slab = BlockState::new(Block::STONE_SLAB, 0);
//! assert_eq!(slab.shape()[0].max_y, 0.5);
//! assert_eq!(Block::ICE.physics().slipperiness, 0.98);
//! # }
//! ```
//!
//! Collision shapes are vanilla-exact only where the source data is; blocks whose shape depends on
//! neighbours, entities or block entities say so via [`ShapeDependency`] instead of returning a
//! fake static shape. See the crate README for known data discrepancies.

#![forbid(unsafe_code)]
#![warn(missing_docs, unnameable_types)]
// The version table above links every default module; a build with fewer versions has no
// target for some of the links (docs.rs builds with all features).
#![cfg_attr(
    not(all(
        feature = "v1_8",
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2"
    )),
    allow(rustdoc::broken_intra_doc_links)
)]

#[cfg(any(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod attack;
pub mod common;
mod generated;
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
    allow(unused_macros, unused_imports)
)]
mod macros;
pub mod map;
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
mod place;
#[cfg(feature = "render")]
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
    allow(dead_code, unused_macros, unused_imports)
)]
pub mod render;

#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub mod modern;
#[cfg(feature = "v1_12")]
pub mod v1_12;
#[cfg(feature = "v1_16_5")]
pub mod v1_16_5;
#[cfg(feature = "v1_8")]
pub mod v1_8;
#[cfg(feature = "v26_1")]
pub mod v26_1;
#[cfg(feature = "v26_2")]
pub mod v26_2;
#[cfg(feature = "v26_3")]
pub mod v26_3;
#[cfg(feature = "v26_4")]
pub mod v26_4;

#[cfg(any(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub use attack::ItemAttack;
pub use common::{
    Aabb, BiomeInfo, BlockInfo, BlockPhysics, BoundingBox, BreakTime, Collision, DigMaterial, Drop,
    EffectInfo, EnchantCost, EnchantmentInfo, EntityDimensions, EntityInfo, EntityKind, Fluid,
    FluidKind, FoodInfo, ItemInfo, NeighbourShape, PhysicsFlags, SelectionShape, ShapeDependency,
    VanillaEntitySize, WorldCoord, WorldCoords, break_time,
};

/// The README's Rust code blocks, checked by `cargo test --doc` (they use 1.8 and 1.16.5).
#[cfg(all(doctest, feature = "v1_8", feature = "v1_16_5"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
