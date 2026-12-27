//! Entity tracking for the ghast Minecraft Java Edition client library (1.8.9, 1.12.2, 1.16.5
//! 26.1, 26.2 and 26.3).
//!
//! [`v1_8::Tracker`] / [`v1_12::Tracker`] / [`v1_16_5::Tracker`] / `v26_1::Tracker` take raw
//! clientbound play packets
//! ([`ghast_protocol::RawPacket`]) and keep every entity the server announced, keyed by id:
//! type, UUID, **server position** (exactly as the vanilla client tracks it from the packets,
//! with each version's fixed-point rules), rotation, last velocity, on-ground, riding / leash
//! links, and optionally metadata, equipment, effects and the tab list.
//!
//! - **Cheap.** Packets are parsed by hand straight from the packet body; movement, look,
//!   teleport, velocity, head-rotation and destroy packets do not allocate. Lookups are one hash
//!   of the id. Parts nobody needs are switched off in [`Config`], and `Tracker::wants(id)` /
//!   `packet_ids()` tell the client which packets it can drop before decoding.
//! - **Vanilla semantics.** Spawns replace an existing id, unknown types spawn nothing, moves
//!   for unknown ids are ignored, `login` and world changes clear everything, pickups remove
//!   the item (1.16: when its stack runs out), riding follows each version's rules.
//! - **Never panics on server data**: malformed bodies return a [`ghast_protocol::DecodeError`].
//!
//! ```
//! use ghast_entity::{Config, v1_8::Tracker};
//! let tracker = Tracker::new(Config::default());
//! assert!(tracker.get(42).is_none());
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs, unnameable_types)]
// A build with only some versions leaves helpers of the others unused.
#![cfg_attr(
    not(all(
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
// A build with no version at all keeps only the shared store.
#![cfg_attr(
    not(any(
        feature = "v1_8",
        feature = "v1_12",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )),
    allow(unused_imports, unused_variables)
)]

#[cfg(feature = "v1_16_5")]
mod client16;
mod common;
mod drawn;
mod entity;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod generated {
    #[rustfmt::skip]
    pub(crate) mod data_names;
}
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
mod hanging;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod modern_boxes;
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod modern_state;
mod named;
mod store;
#[cfg(feature = "v1_12")]
pub mod v1_12;
#[cfg(feature = "v1_16_5")]
pub mod v1_16_5;
#[cfg(feature = "v1_8")]
pub mod v1_8;

/// The modern tracker source (`src/v26_1/`) compiled for protocol 775: `data` and `proto`
/// name that protocol's `ghast-data` and `ghast-protocol` modules.
#[cfg(feature = "v26_1")]
#[path = "."]
mod modern_775 {
    pub(crate) use ghast_data::v26_1 as data;
    use ghast_protocol::types::slot::v775::ItemStack;
    pub(crate) use ghast_protocol::v26_1 as proto;

    /// The entity era this instance stamps.
    pub(crate) const ERA: crate::entity::Era = crate::entity::Era::V26;
    /// Registry id of `minecraft:scale` in 26.1.
    pub(crate) const SCALE_ATTRIBUTE_ID: i32 = 25;
    /// 26.3's movement model (see `modern_777`): off.
    pub(crate) const PATHS: bool = false;
    /// 26.4's movement model (see `modern_778`): off.
    pub(crate) const WEIGHTS: bool = false;
    /// `add_entity_motion` (26.4): no such packet; `entity_velocity`'s id, whose match arm
    /// comes first.
    pub(crate) const ADD_ENTITY_MOTION: i32 = proto::play::clientbound::id::ENTITY_VELOCITY;

    /// A slot with 26.1's component codec.
    #[inline]
    pub(crate) fn read_stack(
        r: &mut ghast_protocol::Reader<'_>,
    ) -> crate::common::R<Option<ItemStack>> {
        ItemStack::read(r)
    }

    #[path = "v26_1/mod.rs"]
    pub mod tracker;
}
#[cfg(feature = "v26_1")]
#[doc(inline)]
pub use modern_775::tracker as v26_1;

/// The same tracker source for protocol 776 (26.2): ids, sizes and the slot codec come from
/// `ghast_data::v26_2` / `ghast_protocol::v26_2`; the entity data serializers are unchanged.
#[cfg(feature = "v26_2")]
#[path = "."]
mod modern_776 {
    pub(crate) use ghast_data::v26_2 as data;
    use ghast_protocol::types::slot::v775::ItemStack;
    pub(crate) use ghast_protocol::v26_2 as proto;

    /// The entity era this instance stamps.
    pub(crate) const ERA: crate::entity::Era = crate::entity::Era::V26_2;
    /// Registry id of `minecraft:scale` in 26.2 (`minecraft:attribute` gained entries before it).
    pub(crate) const SCALE_ATTRIBUTE_ID: i32 = 30;
    /// 26.3's movement model (see `modern_777`): off.
    pub(crate) const PATHS: bool = false;
    /// 26.4's movement model (see `modern_778`): off.
    pub(crate) const WEIGHTS: bool = false;
    /// `add_entity_motion` (26.4): no such packet; `entity_velocity`'s id, whose match arm
    /// comes first.
    pub(crate) const ADD_ENTITY_MOTION: i32 = proto::play::clientbound::id::ENTITY_VELOCITY;

    /// A slot with 26.2's component codec.
    #[inline]
    pub(crate) fn read_stack(
        r: &mut ghast_protocol::Reader<'_>,
    ) -> crate::common::R<Option<ItemStack>> {
        ItemStack::read_776(r)
    }

    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod tracker;
}
#[cfg(feature = "v26_2")]
#[doc(inline)]
pub use modern_776::tracker as v26_2;

/// The same tracker source for protocol 777 (26.3), with 26.3's movement model switched on
/// ([`PATHS`](modern_777::PATHS)): relative moves and position syncs carry position paths,
/// living entities interpolate along a queue of steps (`SteppedInterpolationHandler`), and the
/// interpolation handlers compare rotations with `==`. Entity data gains the `dye_color`
/// serializer (id 43).
#[cfg(feature = "v26_3")]
#[path = "."]
mod modern_777 {
    pub(crate) use ghast_data::v26_3 as data;
    use ghast_protocol::types::slot::v775::ItemStack;
    pub(crate) use ghast_protocol::v26_3 as proto;

    /// The entity era this instance stamps.
    pub(crate) const ERA: crate::entity::Era = crate::entity::Era::V26_3;
    /// Registry id of `minecraft:scale` in 26.3.
    pub(crate) const SCALE_ATTRIBUTE_ID: i32 = 30;
    /// 26.3's movement model: `VecDelta` / `PositionPath` packets, `SteppedInterpolationHandler`
    /// for living entities, `LinearInterpolationHandler` for the rest, `dye_color` metadata.
    pub(crate) const PATHS: bool = true;
    /// 26.4's movement model (see `modern_778`): off.
    pub(crate) const WEIGHTS: bool = false;
    /// `add_entity_motion` (26.4): no such packet; `entity_velocity`'s id, whose match arm
    /// comes first.
    pub(crate) const ADD_ENTITY_MOTION: i32 = proto::play::clientbound::id::ENTITY_VELOCITY;

    /// A slot with 26.3's component codec.
    #[inline]
    pub(crate) fn read_stack(
        r: &mut ghast_protocol::Reader<'_>,
    ) -> crate::common::R<Option<ItemStack>> {
        ItemStack::read_777(r)
    }

    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod tracker;
}
#[cfg(feature = "v26_3")]
#[doc(inline)]
pub use modern_777::tracker as v26_3;

/// The same tracker source for protocol 778 (26.4): 26.3's movement model plus 26.4's
/// ([`WEIGHTS`](modern_778::WEIGHTS)): stepped paths carry `start_immediately` (which cancels
/// the interpolation in progress), position syncs carry the head rotation, the stepped
/// interpolation spreads each tick over the queued steps by weight, and `add_entity_motion`
/// adds to an entity's motion. New entity types: frostbite, ice ball.
#[cfg(feature = "v26_4")]
#[path = "."]
mod modern_778 {
    pub(crate) use ghast_data::v26_4 as data;
    use ghast_protocol::types::slot::v775::ItemStack;
    pub(crate) use ghast_protocol::v26_4 as proto;

    /// The entity era this instance stamps.
    pub(crate) const ERA: crate::entity::Era = crate::entity::Era::V26_4;
    /// Registry id of `minecraft:scale` in 26.4.
    pub(crate) const SCALE_ATTRIBUTE_ID: i32 = 30;
    /// 26.3's movement model: on (see `modern_777`).
    pub(crate) const PATHS: bool = true;
    /// 26.4's movement model: `PositionPath.Stepped.startImmediately`, the position sync's
    /// `yHeadRot` (`lerpHeadTo`), the weighted `SteppedInterpolationHandler` (each step weighs
    /// its tick count, a linear one the type's update interval; `remainingTicks` restarts at
    /// the handler's steps on every packet), and `add_entity_motion`.
    pub(crate) const WEIGHTS: bool = true;
    /// `add_entity_motion` (`ClientPacketListener.handleAddEntityMotion`).
    pub(crate) const ADD_ENTITY_MOTION: i32 = proto::play::clientbound::id::ADD_ENTITY_MOTION;

    /// A slot with 26.4's component codec.
    #[inline]
    pub(crate) fn read_stack(
        r: &mut ghast_protocol::Reader<'_>,
    ) -> crate::common::R<Option<ItemStack>> {
        ItemStack::read_778(r)
    }

    #[allow(clippy::duplicate_mod)]
    #[path = "v26_1/mod.rs"]
    pub mod tracker;
}
#[cfg(feature = "v26_4")]
#[doc(inline)]
pub use modern_778::tracker as v26_4;

pub use entity::{
    EQUIPMENT_SLOTS, Effect, Entity, EntityClass, EntityType, EquipmentSlot, Item, MetaValue,
    Metadata,
};
pub use named::DataValue;
pub use store::{Config, Entities, Event, Pickup, PlayerInfo};

/// What applying a packet did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Applied {
    /// Tracked state changed.
    Changed,
    /// Valid, but nothing changed (unknown entity id, unknown type, the bot's own position, ...).
    Ignored,
    /// Not a packet this tracker handles (or one its configuration does not want).
    NotEntityPacket,
}

/// The README's Rust code blocks, checked by `cargo test --doc` (they use 1.8).
#[cfg(all(doctest, feature = "v1_8"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
