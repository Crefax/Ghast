//! Per-version world and player movement ("simulation"): the chunk store of `ghast-world` and
//! the vanilla-exact movement step of `ghast-physics`, one module per version.
//!
//! The engine is generic over [`Sim`]; the behaviour sees the world through the
//! version-free [`WorldView`].

use ghast_protocol::{BlockPos, DecodeError, RawPacket};
use ghast_world::{WorldConfig, WorldError};

use crate::common::{
    Abilities, Controls, EntityAction, MovePacket, Outbound, Pose, Teleport, Vec3,
};
use crate::hands::{BlockQuery, HeldItem};
use crate::version::DataSet;

#[macro_use]
mod shared;
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod adventure;

#[cfg(test)]
mod boxed;
mod info;
mod items;
#[cfg(feature = "v1_12_2")]
mod place112;
#[cfg(feature = "v1_16_5")]
mod place116;
#[cfg(feature = "v1_8")]
mod place18;
pub(crate) mod predict;
#[cfg(all(test, any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")))]
mod shared_chunks_tests;
#[cfg(any(ghast_modern, feature = "v1_12_2", feature = "v1_16_5"))]
mod teams;
#[cfg(test)]
#[allow(unused_imports, dead_code)] // each helper is used by the tests of its version
pub(crate) mod test_chunks;
#[cfg(all(test, feature = "v1_8"))]
mod tests;
#[cfg(feature = "v1_12_2")]
mod use112;
#[cfg(feature = "v1_16_5")]
mod use116;
#[cfg(feature = "v1_8")]
mod use18;
#[cfg(feature = "v1_12_2")]
mod v1_12;
#[cfg(feature = "v1_16_5")]
mod v1_16_5;
#[cfg(feature = "v1_8")]
mod v1_8;
#[cfg(feature = "v26_1")]
pub(crate) mod v26_1;
#[cfg(feature = "v26_2")]
pub(crate) mod v26_2;
#[cfg(feature = "v26_3")]
pub(crate) mod v26_3;
#[cfg(feature = "v26_4")]
pub(crate) mod v26_4;

#[cfg(feature = "v1_8")]
pub(crate) use v1_8::Sim18;
#[cfg(feature = "v1_12_2")]
pub(crate) use v1_12::Sim12;
#[cfg(feature = "v1_16_5")]
pub(crate) use v1_16_5::Sim16;
#[cfg(feature = "v26_1")]
pub(crate) use v26_1::Sim26;
#[cfg(feature = "v26_2")]
pub(crate) use v26_2::Sim262;
#[cfg(feature = "v26_3")]
pub(crate) use v26_3::Sim263;
#[cfg(feature = "v26_4")]
pub(crate) use v26_4::Sim264;

pub use info::{BiomeEntry, DimensionInfo};
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
use items::ACTIVATED_1_8;
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
pub(crate) use items::held_item_facts;
pub(crate) use items::{food_points, food_points_of, is_vanilla_id, nbt_int, stack_facts};

/// The crosshair pick's inputs besides the world (vanilla `GameRenderer.updateTargetedEntity`).
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
    allow(dead_code)
)]
pub(crate) struct PickQuery<'a> {
    /// The eyes (feet + eye height of the pose judged).
    pub eyes: Vec3,
    /// `(yaw, pitch)` of that pose.
    pub rotation: (f32, f32),
    /// The generic look vector (`hands::look_vector`); versions use their own.
    pub look: Vec3,
    /// The main-hand item id (1.16.5+: a held block changes some interaction shapes).
    pub held: Option<u16>,
    /// Pick from the sim's own current state (this tick's key handling: 26.1 eye lerp and
    /// range attributes) instead of `eyes`.
    pub now: bool,
    /// Creative reach (blocks 5, entities 6, no 3-block entity limit).
    pub creative: bool,
    /// The player's bounding box (the entity search box grows from it).
    pub player_bb: ghast_physics::math::Aabb,
    /// The pickable entities near the eyes, in the tracker's order.
    pub entities: &'a [ghast_physics::pick::PickEntity],
}

/// The crosshair target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Crosshair {
    /// A block, or nothing (a miss, or an entity beyond the 3-block limit).
    Block(Option<crate::BlockHit>),
    /// An entity: index into [`PickQuery::entities`] and the point hit.
    Entity {
        /// Index into the query's entities.
        index: usize,
        /// The point on its (grown) box; the eyes when they are inside it.
        hit: Vec3,
    },
}

/// Why a world packet could not be applied.
#[derive(Debug)]
pub(crate) enum SimError {
    /// The packet itself did not decode.
    Decode(DecodeError),
    /// The chunk data inside it was malformed.
    World(WorldError),
}

impl From<DecodeError> for SimError {
    fn from(e: DecodeError) -> Self {
        SimError::Decode(e)
    }
}

impl From<WorldError> for SimError {
    fn from(e: WorldError) -> Self {
        SimError::World(e)
    }
}

/// Block access for behaviours, independent of the protocol version.
pub trait WorldView {
    /// Whether the chunk column is loaded (sent by the server and not unloaded).
    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool;

    /// The block state at a position as the version's raw id: the 1.8 `id << 4 | meta` or the
    /// 1.16 global palette id (decode it with `ghast-data`). `None` when the column is not
    /// loaded — never treat that as air.
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32>;

    /// Number of loaded columns.
    fn loaded_columns(&self) -> usize;

    /// The build height `(min_y, height)` of the current dimension when the version has
    /// dimension-dependent heights (26.1: the overworld is `(-64, 384)`); `None` for the
    /// fixed `0..256` worlds of 1.8.9 – 1.16.5.
    fn build_height(&self) -> Option<(i32, i32)> {
        None
    }

    /// The tracked entities (`None` unless the behaviour asked for [`crate::Interests::ENTITIES`]).
    fn entities(&self) -> Option<&ghast_entity::Entities>;

    /// Dig / place facts of a block (hardness, tool group, ray box); `None` when the column
    /// is not loaded.
    fn block_query(&self, x: i32, y: i32, z: i32) -> Option<BlockQuery>;

    /// The dig facts of a block state by its raw id (as [`WorldView::raw_block`] gives it)
    /// rather than by position: [`WorldView::block_query`] without the ray box (`selection`
    /// and `stairs` are `None`). `None` when the id is no state of the version or the view
    /// cannot tell.
    fn state_query(&self, raw: u32) -> Option<BlockQuery> {
        let _ = raw;
        None
    }

    /// [`WorldView::state_query`]'s break speeds for the player's `factors` as a snapshot for
    /// use away from the view ([`crate::hands::DigSnapshot`]; the 26.x mining attributes as
    /// they are now). `None` when the view cannot give one.
    fn dig_snapshot(&self, factors: crate::hands::DigFactors) -> Option<crate::hands::DigSnapshot> {
        let _ = factors;
        None
    }

    /// The whole loaded column (sections, light / biomes when kept, see
    /// [`crate::Client::world_config`]) for bulk reads without a call per block. Block states
    /// are the version's raw ids, as in [`WorldView::raw_block`]. `None` when not loaded, and
    /// always on 26.x ([`WorldView::column_snapshot`] works on every version).
    fn column(&self, chunk_x: i32, chunk_z: i32) -> Option<&ghast_world::Column> {
        let _ = (chunk_x, chunk_z);
        None
    }

    /// A loaded column as it is now (blocks, biomes and block entities when kept, see
    /// [`crate::Client::world_config`]; no light), on every version: a copy that takes about a
    /// microsecond and can be read on another thread while the bot goes on. `None` when not
    /// loaded.
    fn column_snapshot(&self, chunk_x: i32, chunk_z: i32) -> Option<ghast_world::ColumnSnapshot> {
        let _ = (chunk_x, chunk_z);
        None
    }

    /// The dimension the player is in: its type's name, build height, light and what the server
    /// sent about it. `None` before the join. Made from the packets on each call (on 1.16.5 the
    /// whole registry is read for the name): ask after a join or a respawn, not on every tick.
    fn dimension_info(&self) -> Option<DimensionInfo> {
        None
    }

    /// The biomes of the session by id, with namespaced names: on 26.x and 1.16.5 the server's
    /// registry with the data it sent, on 1.8.9 and 1.12.2 the vanilla table. Empty before the
    /// join. Made on each call, like [`WorldView::dimension_info`].
    fn biome_registry(&self) -> Vec<BiomeEntry> {
        Vec::new()
    }

    /// The seed with which the client of 1.16.5 to 26.3 picks the biome of a block among the
    /// 4×4×4 cells around it (`ghast_world::climate::zoom_cell`; the hash of the world seed that
    /// the server sends). `None` on the versions that have a biome per column (1.8.9, 1.12.2) or
    /// per block (26.4 on), and before the join.
    fn biome_zoom_seed(&self) -> Option<i64> {
        None
    }

    /// The world border as the client sees it (centre, interpolated size, warnings); `None`
    /// for a view without a world. Every version keeps it, without configuration.
    fn border(&self) -> Option<&ghast_world::Border> {
        None
    }

    /// Whether the block at `pos` is inside the world border as the client has it now, by the
    /// version's own rule: what its clicks ask before a dig or a placement. 26.x: the block's
    /// lower corner is inside; before: any part of the block is. `true` for a view without a
    /// world ([`WorldView::border`] is `None`: nothing is known to be in the way).
    ///
    /// The default is the rule before 26.x on [`WorldView::border`]; the 26.x views have their
    /// own.
    fn in_border(&self, pos: BlockPos) -> bool {
        self.border()
            .is_none_or(|b| predict::border_contains(b, pos))
    }

    /// The biome id at a block position, as the client reads it for that block: 26.x the
    /// `minecraft:worldgen/biome` registry id (before 26.4 after vanilla's seeded zoom, from
    /// 26.4 on the block's own entry), 1.8.9 / 1.12.2 the column's per-(x, z) biome id.
    /// Name it with [`WorldView::biome_name`]. `None` when the column is not loaded, biomes
    /// are not kept (turn them on with [`crate::Client::world_config`]), and always on 1.16.5,
    /// whose seeded zoom is not implemented ([`WorldView::column`] gives its raw 4×4×4 cells).
    fn biome_at(&self, x: i32, y: i32, z: i32) -> Option<u16> {
        let _ = (x, y, z);
        None
    }

    /// The name of a biome id: 26.x the registry key the server sent (`minecraft:plains`);
    /// 1.8.9 / 1.12.2 / 1.16.5 the vanilla table's name without namespace (`plains`, the
    /// names of `ghast-data`; 1.16.5 does not read the server's dimension codec, so a server
    /// with custom biomes can number them differently). `None` for an unknown id.
    fn biome_name(&self, id: u16) -> Option<&str> {
        let _ = id;
        None
    }

    /// The block entity at a block position as the server sent it (raw NBT; 1.8.9 sign lines).
    /// `None` when there is none, the column is not loaded, or block entities are not kept
    /// (turn them on with [`crate::Client::world_config`]).
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&ghast_world::BlockEntity> {
        let _ = (x, y, z);
        None
    }

    /// The block light (0–15) the server sent for a block position, never recomputed after
    /// block changes. Only 1.8.9 and 1.12.2 keep light, and only when configured
    /// ([`crate::Client::world_config`]); `None` otherwise.
    fn block_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let _ = (x, y, z);
        None
    }

    /// The sky light (0–15), as [`WorldView::block_light`]; also `None` in dimensions
    /// without sky.
    fn sky_light(&self, x: i32, y: i32, z: i32) -> Option<u8> {
        let _ = (x, y, z);
        None
    }

    /// The player's last movement step: `(horizontalCollision, verticalCollision)` (`false`
    /// for a view without a player).
    fn collisions(&self) -> (bool, bool) {
        (false, false)
    }

    /// `true` when, in the last tick (its packets and its step), moving blocks ran into a case
    /// the physics model does not cover ([`crate::TickView::piston_uncertain`] lists them). The
    /// simulation goes on with the model's result; the server corrects the rest.
    fn piston_uncertain(&self) -> bool {
        false
    }

    /// The block the crosshair is on from `eyes` with the look `(yaw, pitch)` (`look` is its
    /// unit vector, [`crate::hands::look_vector`]) within `reach`, by the version's ray rules.
    /// `None` when nothing is hit.
    fn crosshair(
        &self,
        eyes: Vec3,
        rotation: (f32, f32),
        look: Vec3,
        reach: f64,
    ) -> Option<crate::BlockHit> {
        let _ = rotation;
        let blocks = |x: i32, y: i32, z: i32| self.block_query(x, y, z);
        crate::hands::pick(&blocks, eyes, look, reach)
    }
}

/// Where a border is now, as the physics reads it.
pub(crate) fn border_now(b: &ghast_world::Border) -> ghast_physics::WorldBorder {
    let (center_x, center_z) = b.center();
    ghast_physics::WorldBorder {
        center_x,
        center_z,
        size: b.size(),
    }
    .within(b.portal_boundary)
}

/// The join / respawn packets of the session (cheap `Bytes` copies).
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    ghast_modern
))]
#[derive(Debug, Default)]
pub(super) struct SessionPackets {
    login: Option<RawPacket>,
    respawn: Option<RawPacket>,
}

#[cfg(any(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    ghast_modern
))]
impl SessionPackets {
    fn note(&mut self, raw: &RawPacket, login: i32, respawn: i32) {
        // Copies: a body shares the receive buffer it arrived in (or the whole inflated
        // packet), which a clone would keep alive for the session.
        let own = || RawPacket::new(raw.id, bytes::Bytes::copy_from_slice(&raw.body));
        if raw.id == login {
            self.login = Some(own());
            self.respawn = None;
        } else if raw.id == respawn {
            self.respawn = Some(own());
        }
    }

    /// Feeds them to a fresh tracker.
    fn replay(&self, mut apply: impl FnMut(&RawPacket)) {
        for r in [&self.login, &self.respawn].into_iter().flatten() {
            apply(r);
        }
    }
}

/// Most block changes kept between two behaviour ticks (a chunk-sized burst is 65536).
pub(super) const MAX_BLOCK_UPDATES: usize = 4096;

/// Block changes buffered for the behaviour.
#[derive(Debug, Default)]
pub(super) struct BlockUpdates {
    on: bool,
    list: Vec<(BlockPos, u32)>,
    dropped: usize,
}

impl BlockUpdates {
    fn push(&mut self, pos: BlockPos, state: u32) {
        if self.on {
            if self.list.len() < MAX_BLOCK_UPDATES {
                self.list.push((pos, state));
            } else {
                self.dropped += 1;
            }
        }
    }
}

/// What [`Sim::pre_tick`] gets each tick.
#[derive(Debug, Clone, Copy)]
// Read by the 26.1 sim only.
#[cfg_attr(not(ghast_modern), allow(dead_code))]
pub(crate) struct PreTick {
    /// The use in progress: (off hand, item id).
    pub(crate) using: Option<(bool, u16)>,
    /// This tick's key handling released a use: (off hand, item id, player ticks it lasted).
    pub(crate) released: Option<(bool, u16, u32)>,
    /// The tick's movement keys.
    pub(crate) controls: Controls,
    /// The tick's look (after the mouse turn): a riptide launches along it.
    pub(crate) look: (f32, f32),
    /// Creative mode (`hasInfiniteMaterials`: a bow finds an arrow without one).
    pub(crate) creative: bool,
}

/// What a tick without the player's own eyes leaves alone ([`Sim::look_away`]): what the last
/// movement packet said, and the flying speed.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)] // 1.8.9 tells no `on_ground` alone, only 26.x the horizontal collision
pub(crate) struct LookedAway {
    pub(crate) fly_speed: f32,
    pub(crate) pos: [f64; 3],
    pub(crate) yaw: f32,
    pub(crate) pitch: f32,
    pub(crate) on_ground: bool,
    pub(crate) horizontal_collision: bool,
    pub(crate) ticks_since_pos: i32,
}

/// World + movement of one version.
pub(crate) trait Sim: WorldView + std::fmt::Debug {
    /// Applies a world packet (chunks, block changes, join / respawn / view changes).
    /// Other packets are ignored.
    fn world_packet(&mut self, raw: &RawPacket) -> Result<(), SimError>;
    /// A new client player (join, respawn).
    fn reset_player(&mut self);
    /// The held stack's use facts from the stack itself (26.1: its components decide whether
    /// it has a use state and whether it is food); other versions keep the table facts.
    #[inline(always)]
    fn item_use_facts(
        &self,
        stack: &ghast_inventory::Stack,
        off_hand: bool,
        held: HeldItem,
    ) -> HeldItem {
        let _ = (stack, off_hand);
        held
    }
    /// The sim reads per-tick inputs from the inventory and keys (26.1); `false` lets the
    /// engine skip [`Sim::held_use_inputs`] and [`Sim::pre_tick`] without evaluating anything.
    #[inline(always)]
    fn modern_inputs(&self) -> bool {
        false
    }
    /// Before the key handling, while the use key is down or a use runs: what the held stacks'
    /// use depends on (26.1: the tridents' riptide strength, from the synced enchantments).
    #[inline(always)]
    fn held_use_inputs(&mut self, inv: &mut ghast_inventory::Inventory) {
        let _ = inv;
    }
    /// [`Sim::pre_tick`] has something to do even without a use, a release or a jump press
    /// (26.1: attached rockets).
    #[inline(always)]
    fn pre_tick_wanted(&self) -> bool {
        false
    }
    /// After [`Sim::pre_tick`] of a tick that released a use: whether the item's `releaseUsing`
    /// answered `true` on the client (26.x: its `use_cooldown` then starts).
    #[inline(always)]
    fn release_succeeded(&self) -> bool {
        false
    }
    /// Once per tick before the movement: the inputs of the modern movement that come from the
    /// inventory and the keys (26.1: the used stack's `use_effects`, the equipped glider when
    /// jump is pressed, the hand that holds rockets). `using` is the use in progress (off hand,
    /// item id). Returns `false` when that hand no longer holds the item (`updatingUsingItem`:
    /// the use stops). New mechanics read their per-tick inputs here too.
    #[inline(always)]
    fn pre_tick(&mut self, inv: &ghast_inventory::Inventory, t: &PreTick) -> bool {
        let _ = (inv, t);
        true
    }
    /// Test hook: puts the 26.1 player (and its extension state) in place, level loaded.
    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_modern(
        &mut self,
        p: ghast_physics::modern::PlayerState,
        x: ghast_physics::modern::PlayerExt,
    ) {
        let _ = (p, x);
    }
    /// Test hook: the 26.1 player's shared flags byte.
    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_shared_flags(&self) -> u8 {
        0
    }
    /// Test hook: our entity id for the own-entity packets.
    #[cfg(all(test, ghast_modern, feature = "v1_8", feature = "v1_16_5"))]
    fn test_set_own_id(&mut self, id: i32) {
        let _ = id;
    }
    /// The player glides (26.1 elytra, shared flag 7).
    #[inline(always)]
    fn gliding(&self) -> bool {
        false
    }
    /// A weather game event: 1 start raining, 2 stop raining, 7 rain level `value`.
    fn weather(&mut self, reason: u8, value: f32) {
        let _ = (reason, value);
    }
    /// A mount's screen facts (26.1): entity type id, `canUseSlot(SADDLE)`, `canUseSlot(BODY)`.
    fn mount_info(&self, entity_id: i32) -> Option<(i32, bool, bool)> {
        let _ = entity_id;
        None
    }
    /// 1.8 – 1.16.5: a mount screen's slot rules read off the tracked entity `entity_id` like
    /// the client's `HorseScreenHandler` does (`None`: not tracked, not a mount, or the rules
    /// need entity data that is not kept).
    fn mount_rules(&self, entity_id: i32) -> Option<ghast_inventory::MountRules> {
        let _ = entity_id;
        None
    }
    /// The answer a world packet asks for at once (26.1 `move_vehicle`), taken after each one.
    #[inline(always)]
    fn take_reply(&mut self) -> Option<Outbound> {
        None
    }
    /// The packets the sim reads changed since the last call (rebuild the packet filter).
    #[inline(always)]
    fn take_filter_dirty(&mut self) -> bool {
        false
    }
    /// The vehicle the player rides, when the version models riding.
    #[inline(always)]
    fn vehicle(&self) -> Option<crate::common::Vehicle> {
        None
    }
    /// The key handling's crosshair turns with the head yaw of the last movement step while
    /// riding (1.16.5 `ClientPlayerEntity.getYaw(1.0F)` of a passenger is the head yaw, which
    /// the last tick's `tickNewAi` set; a boat sets it to every turn, so not in a boat).
    #[inline(always)]
    fn pick_with_head_yaw(&self) -> bool {
        false
    }
    /// The engine keeps the head yaw of the last movement step for the pick: `true` when
    /// [`Sim::pick_with_head_yaw`] can ever be `true` (a constant per version, so the other
    /// versions skip the store and the pick's check).
    #[inline(always)]
    fn keeps_head_yaw(&self) -> bool {
        false
    }
    /// The jump bar while riding a living mount, when the version models riding.
    #[inline(always)]
    fn mount_jump(&self) -> Option<crate::common::MountJump> {
        None
    }
    /// The client's main arm setting (left: `true`) for the parts of movement that read it.
    #[inline(always)]
    fn set_main_arm_left(&mut self, left: bool) {
        let _ = left;
    }
    /// Play → configuration (`start_configuration`): vanilla's `clearClientLevel` drops the
    /// level (chunks, entities) and the player until the next join.
    fn drop_level(&mut self) {
        self.reset_player();
    }
    /// A new client player after a respawn; `keep` is the respawn packet's kept-data bits
    /// (1.20.2+).
    fn respawn_player(&mut self, keep: u8) {
        let _ = keep;
        self.reset_player();
    }
    /// A server teleport: updates the pose like vanilla (the engine sends the reply).
    fn teleport(&mut self, pose: &mut Pose, t: &Teleport);
    /// Server abilities.
    fn abilities(&mut self, a: Abilities);
    /// Food level (sprinting needs more than 6).
    fn food(&mut self, food: i32);
    /// The client ate a food itself (our finished use, entity status 9): `HungerManager.add`
    /// / `FoodData.eat` raise the player's food by `points` (at most 20) before the server's
    /// health update.
    fn eat(&mut self, points: i32);
    /// The hunger points eating `stack` restores when the version reads them from the stack
    /// (26.x: its `food` component); `None` elsewhere (the legacy tables:
    /// [`food_points`]).
    #[inline]
    fn food_nutrition(&self, stack: &ghast_inventory::Stack) -> Option<i32> {
        let _ = stack;
        None
    }
    /// Velocity from the server (entity velocity for our entity, explosion push), in blocks
    /// per tick; `add` adds to the current velocity (explosion) instead of setting it.
    fn velocity(&mut self, v: Vec3, add: bool);
    /// Our movement speed attribute: base and every modifier `(uuid, amount, operation)` in
    /// packet order (the server's list includes the sprint modifier while sprinting; vanilla
    /// replaces the client's set with it).
    fn movement_speed(&mut self, base: f64, modifiers: &[(u128, f64, u8)]);
    /// Our active status effects (id → amplifier).
    fn status_effects(&mut self, effects: &std::collections::BTreeMap<i32, i16>);
    /// Boots enchantments that change movement.
    fn boots(&mut self, depth_strider: u8, soul_speed: u8);
    /// The item id in the feet slot (1.17+ powder snow: leather boots).
    fn feet_item(&mut self, id: Option<i32>) {
        let _ = id;
    }
    /// The inventory before each movement step, for the item ids in the main and the off hand
    /// (1.16.5+: a pig or strider follows a rider holding its stick). Read lazily: the versions
    /// that do not need the hands pay nothing on the plain tick. A version that reads them
    /// does so only when [`ghast_inventory::Inventory::take_player_touched`] says the slots
    /// may have changed (it is the flag's one caller).
    #[inline(always)]
    fn hand_items(&mut self, inv: &mut ghast_inventory::Inventory) {
        let _ = inv;
    }
    /// An inventory packet just changed what the hands may hold (between ticks): a version
    /// whose packet handlers read the hands (1.12.2: a pig we ride is steered by the carrot on
    /// a stick at each move packet) takes them now.
    #[inline(always)]
    fn hands_at_packet(&mut self, inv: &ghast_inventory::Inventory) {
        let _ = inv;
    }
    /// Spectator game mode (no collision).
    fn spectator(&mut self, on: bool);
    /// A tick in which the player looks through another entity begins: what
    /// [`Sim::look_back`] needs after it. `sinks`: the sneak key is held, which does not move a
    /// flying player then (the key itself is told to the server).
    fn look_away(&mut self, sinks: bool) -> LookedAway;
    /// Ends the tick begun with [`Sim::look_away`]: no movement packet went out in it.
    fn look_back(&mut self, before: LookedAway);
    /// 26.1: the client player's movement state (see [`crate::TickContext::modern_player`]).
    #[cfg(ghast_modern)]
    fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
        None
    }
    /// Our air supply as the server last sent it (see [`crate::TickContext::air_supply`]).
    fn air_supply(&self) -> Option<i32> {
        None
    }
    /// Our ticks in powder snow as the server last sent them (see
    /// [`crate::TickContext::frozen_ticks`]).
    fn frozen_ticks(&self) -> i32 {
        0
    }
    /// 1.8.9: the client player's movement state (see [`crate::TickContext::v1_8_player`]).
    #[cfg(feature = "v1_8")]
    fn v1_8_player(&self) -> Option<&ghast_physics::v1_8::PlayerState> {
        None
    }
    /// 1.12.2: the client player's movement state (see [`crate::TickContext::v1_12_player`]).
    #[cfg(feature = "v1_12_2")]
    fn v1_12_player(&self) -> Option<&ghast_physics::v1_12::PlayerState> {
        None
    }
    /// 1.16.5: the client player's movement state (see
    /// [`crate::TickContext::v1_16_5_player`]).
    #[cfg(feature = "v1_16_5")]
    fn v1_16_5_player(&self) -> Option<&ghast_physics::v1_16_5::PlayerState> {
        None
    }
    /// One movement step: physics, then the sprint / sneak / abilities packets and exactly one
    /// movement packet appended to `out`. Updates `pose`.
    fn step(
        &mut self,
        pose: &mut Pose,
        controls: Controls,
        using_item: bool,
        entity_id: i32,
        out: &mut Vec<Outbound>,
    );
    /// Packet ids the entity tracker wants (empty without tracking).
    fn entity_packet_ids(&self) -> Vec<i32>;
    /// Packet ids the world consumes with its configuration.
    fn world_packet_ids(&self) -> Vec<i32>;
    /// The entity tracking configuration (`None`: not tracking).
    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
        allow(dead_code)
    )]
    fn entity_config(&self) -> Option<ghast_entity::Config>;
    /// Starts (empty, our entity id and dimension from the session's join / respawn), stops
    /// (frees the store) or reconfigures entity tracking mid-session.
    fn set_entities(&mut self, config: Option<ghast_entity::Config>);
    /// Client-side flight toggle: sets the physics' flying flag and appends the `abilities`
    /// packet when it changes (starting needs "may fly").
    fn set_flying(&mut self, flying: bool, out: &mut Vec<Outbound>);
    /// Whether block changes are collected for [`Sim::drain_block_updates`].
    fn collect_block_updates(&mut self, on: bool);
    /// Moves the block changes (position, version raw state) received since the last call
    /// into `out`; returns how many were dropped because the buffer was full.
    fn drain_block_updates(&mut self, out: &mut Vec<(BlockPos, u32)>) -> usize;
    /// The block was broken on the client (air until the server says otherwise).
    fn predict_air(&mut self, x: i32, y: i32, z: i32);
    /// A dig action packet of this tick, in packet order, with the player's position when it
    /// was sent (before the tick's movement). `broken`: the client broke the block with it
    /// (`breakBlock` / `destroyBlock`: air until the server says otherwise). `sequence`: the
    /// packet's 1.19+ prediction sequence (26.x remembers the server's state per predicted
    /// block until `block_changed_ack`; 1.16.5 remembers start / abort / finish until
    /// `acknowledge_player_digging`). 1.8.9 and 1.12.2 keep no records (the server sends a
    /// block change).
    #[inline]
    fn dig_sent(
        &mut self,
        pos: BlockPos,
        status: crate::common::DigStatus,
        broken: bool,
        sequence: i32,
        player: Vec3,
    ) {
        let _ = (status, sequence, player);
        if broken {
            self.predict_air(pos.x, pos.y, pos.z);
        }
    }
    /// A `block_place` of this tick that used the held block item, in packet order with the
    /// digs ([`Sim::dig_sent`]): the version places the block on the client when it knows the
    /// result exactly (see [`predict::PlaceSent`]); 26.x keeps the server's state until the ack,
    /// older versions take the server's block updates for the clicked block and its neighbour.
    /// Returns whether the block was placed on the client (the item is then used up there too).
    #[inline]
    fn place_sent(&mut self, p: &predict::PlaceSent<'_>) -> bool {
        let _ = p;
        false
    }
    /// The player's food level as the sim holds it (1.8.9 – 1.16.5: a cake bite in
    /// [`Sim::place_sent`] raises it on the client); `None` where the sim does not change it
    /// itself.
    #[inline]
    fn food_level(&self) -> Option<i32> {
        None
    }
    /// 1.8.9 / 1.12.2: the vanilla client writes no `block_place` for a right click with block
    /// item `held` on `face` of `pos` (`BlockItem.canPlaceItemBlock` fails; see
    /// [`predict::legacy_place_suppressed`]). Always `false` from 1.13 on (no such check).
    #[inline]
    fn place_suppressed(&self, pos: BlockPos, face: crate::common::Face, held: u16) -> bool {
        let _ = (pos, face, held);
        false
    }
    /// 1.12.2+: the player's hands are busy: in the last ride tick a movement key (left, right,
    /// forward, back) paddled the boat it sits in (1.16.5 `ClientPlayerEntity.isRiding`, 26.x
    /// `LocalPlayer.isHandsBusy`: only the boat's driver).
    #[inline]
    fn hands_busy(&self) -> bool {
        false
    }
    /// Whether `held` may dig the block at `pos` in adventure mode (its `CanDestroy` tag, 26.x
    /// its `can_break` component). `true` also where the client cannot decide it.
    fn can_destroy(&self, held: &ghast_inventory::Stack, pos: BlockPos) -> bool;
    /// 1.8.9: the oracle-proven rules of a right click on a block (`ghast_data::v1_8::place`):
    /// whether the packet is written and the click taken, where they decide it.
    #[inline]
    fn place_rules(&self, q: &predict::PlaceQuery<'_>) -> predict::PlaceRules {
        let _ = q;
        predict::PlaceRules::default()
    }
    /// 1.12.2, 1.16.5: the oracle-proven rules of a hand's item use in the air (`interactItem`
    /// after its packet: the stack's `use` on the client); [`predict::AirAnswer::Flags`] where
    /// the held-item flags decide it.
    #[inline]
    fn air_use(&self, q: &predict::AirQuery<'_>) -> predict::AirAnswer {
        let _ = q;
        predict::AirAnswer::Flags
    }
    /// The blocks an item use in the air set on the client ([`Sim::air_use`]; the version's
    /// state ids).
    #[inline]
    fn air_use_sent(&mut self, blocks: &[(BlockPos, u32)]) {
        let _ = blocks;
    }
    /// Test hook: an air-use oracle case's facts of the client world (`AirUseDump`: a dimension
    /// whose water vaporizes).
    #[cfg(test)]
    #[allow(dead_code)] // used by the legacy air-use replays
    fn test_air_case(&mut self, case: &serde_json::Value) {
        let _ = case;
    }
    /// Test hook: the entity tracker counts as started before the join (a replay starts it
    /// after its join packet, with no entity spawned before; 1.8 piston bounds).
    #[cfg(test)]
    #[allow(dead_code)] // used by the legacy combat replays
    fn test_tracker_from_join(&mut self) {}
    /// Test hook: entity `id` loses its place in the 1.16.5 client view's section lists (no
    /// packet does that: the guards for it).
    #[cfg(test)]
    #[allow(dead_code)] // used by the 1.16.5 piston guard test
    fn test_drop_search_order(&mut self, id: i32) {
        let _ = id;
    }
    /// Test hook: moves the sim's player (as a fall between a prediction and its answer would).
    #[cfg(test)]
    #[allow(dead_code)] // used by the all-version prediction tests
    fn set_player_pos(&mut self, p: Vec3) {
        let _ = p;
    }
    /// [`Sim::dig_sent`] wants the dig packets that broke nothing too (1.16.5 records them).
    #[inline(always)]
    fn records_digs(&self) -> bool {
        false
    }
    /// Own digs / places still wait for the server's answer: 26.x block predictions not yet
    /// acknowledged, 1.16.5 dig actions not yet answered. 1.8.9 / 1.12.2 have no answer
    /// packet. Read by behaviours only.
    #[inline(always)]
    fn predictions_pending(&self) -> bool {
        false
    }
    /// A server teleport arrived while `sequence` was the last prediction sequence sent
    /// (26.x `BlockStatePredictionHandler.onTeleport`).
    #[inline(always)]
    fn teleport_sequence(&mut self, sequence: Option<i32>) {
        let _ = sequence;
    }
    /// After a prediction answer (`block_changed_ack`, 1.16.5 `acknowledge_player_digging`):
    /// the position the player was moved back to when a restored block would hold it.
    #[inline(always)]
    fn take_snap(&mut self) -> Option<Vec3> {
        None
    }
    /// A held item's version facts (tool speeds, block item, usable) from its id.
    fn held_item(&self, id: u16, count: u8, efficiency: u8) -> HeldItem;
    /// The crosshair target as vanilla picks it at the start of this tick (before the key
    /// handling) with the player's own eye and ranges; `eyes` / `look` are the generic
    /// approximation (feet + eye height, `hands::look_vector`). `held` is the main-hand item id.
    fn crosshair_now(
        &self,
        eyes: Vec3,
        rotation: (f32, f32),
        look: Vec3,
        held: Option<u16>,
    ) -> Option<crate::BlockHit> {
        let _ = held;
        self.crosshair(eyes, rotation, look, crate::hands::REACH)
    }
    /// Whether the crosshair pick can hit `e` and by how much its box grows (`None`: not
    /// pickable). Default: the engine's 1.8 – 1.16.5 classification.
    fn pick_margin(&self, e: &ghast_entity::Entity) -> Option<f32> {
        crate::engine::legacy_pick_margin(self.entities()?, e)
    }
    /// Where vanilla's entity search meets `e` (the crosshair pick visits entities in this
    /// order): the client view's chunk-section key ([`ghast_entity::Entity::search_order`]).
    fn search_order(&self, e: &ghast_entity::Entity) -> Option<(i32, i32, i32, u32)> {
        e.search_order()
    }
    /// One client tick of the tracked entities (`ClientLevel.tickEntities`), after the tick's
    /// crosshair pick. Versions whose tracker has no client-side motion do nothing.
    fn tick_entities(&mut self, pose: &mut Pose) {
        let _ = pose;
    }
    /// 26.3 `LocalPlayer.sendChanges` after the level's entities and block entities ticked:
    /// the movement packets of a player tick whose packets wait for that phase (among moving
    /// blocks). Earlier versions send them in the step: nothing.
    #[inline(always)]
    fn send_changes(&mut self, entity_id: i32, out: &mut Vec<Outbound>) {
        let _ = (entity_id, out);
    }
    /// An entity event (`entity_status`) of another entity the sim simulates (26.3: the bubble
    /// column events 71 / 72 of the boat the player drives). Default: nothing.
    #[inline(always)]
    fn entity_event(&mut self, entity_id: i32, status: i8) {
        let _ = (entity_id, status);
    }
    /// The entity store, mutable (its clock and event queue); `None` without a tracker.
    fn entities_mut(&mut self) -> Option<&mut ghast_entity::Entities> {
        None
    }
    /// Whether entities push the player (`LivingEntity.pushEntities` and the boat's push on
    /// the client player; default on, as in vanilla). Versions whose client never pushes the
    /// player ignore it.
    fn set_entity_push(&mut self, on: bool) {
        let _ = on;
    }
    /// Whether the tracked non-living entities (projectiles, items, orbs, TNT, falling blocks)
    /// run their client-side physics ([`crate::Interests::ENTITY_PHYSICS`]); versions without
    /// it ignore it.
    fn set_entity_physics(&mut self, on: bool) {
        let _ = on;
    }
    /// Whether the block at `pos` is a sign (any standing, wall or hanging sign); `None` when
    /// its column is not loaded or the version does not need it (only 1.16.5 and 26.x ask:
    /// [`crate::sign::SignRules`]).
    fn sign_at(&self, pos: ghast_protocol::BlockPos) -> Option<bool> {
        let _ = pos;
        None
    }
    /// 1.8 / 1.12: the `bed` packet for our entity (`PlayerEntity.trySleep` on the client): the
    /// player is put on the bed (`pose` follows) and its velocity zeroed.
    fn sleep_at(&mut self, pose: &mut Pose, bed: ghast_protocol::BlockPos) {
        let _ = (pose, bed);
    }
    /// The wake-up animation of our entity (`PlayerEntity.awaken` / `wakeUp`,
    /// `Player.stopSleepInBed` on the client): the box is the standing one again, and no sleep is
    /// left for a respawn to copy.
    fn wake_up(&mut self) {}
    /// 1.16.5+: our sleeping position changed in the entity data since the last call
    /// (`Some(Some(bed))`: asleep, the sim already put the player on the bed and `pose`
    /// follows; `Some(None)`: awake). After a respawn that copies the sleep, the first player
    /// tick's call puts the new player on the bed.
    fn take_sleep(&mut self, pose: &mut Pose) -> Option<Option<ghast_protocol::BlockPos>> {
        let _ = pose;
        None
    }
    /// 26.x: a passenger list put the player on a horse-family mount since the last tick
    /// (`AbstractHorse.addPassenger` turns it to the mount's view): `pose` takes that look,
    /// before the tick's turn. `false` when nothing was boarded.
    #[inline(always)]
    fn take_look_snap(&mut self, pose: &mut Pose) -> bool {
        let _ = pose;
        false
    }
    /// Whether [`Sim::take_news`] may return or change anything this tick (`true`: unknown).
    /// The engine skips `take_news` when it is `false`, so a sim that keeps a flag for its
    /// news costs the plain tick one test.
    #[inline(always)]
    fn has_news(&self) -> bool {
        true
    }
    /// The engine's per-tick call: [`Sim::take_sleep`], then [`Sim::take_look_snap`] (they
    /// touch different parts of `pose`). A sim may answer both with one test.
    #[inline(always)]
    fn take_news(&mut self, pose: &mut Pose) -> Option<Option<ghast_protocol::BlockPos>> {
        let slept = self.take_sleep(pose);
        self.take_look_snap(pose);
        slept
    }
    /// The bot's own fishing bobber (with entity tracking; see [`crate::fishing`]).
    #[inline(always)]
    fn fishing(&self) -> Option<&crate::fishing::Bobber> {
        None
    }
    /// Fishing events are waiting ([`Sim::drain_fishing`]).
    #[inline(always)]
    fn fishing_news(&self) -> bool {
        false
    }
    /// Moves the fishing events since the last call into `out`.
    fn drain_fishing(&mut self, out: &mut Vec<crate::fishing::FishingEvent>) {
        let _ = out;
    }
    /// 26.x: the player's `block_interaction_range` attribute (4.5 by default).
    fn block_interaction_range(&self) -> f64 {
        4.5
    }
    /// 26.x: the player's `entity_interaction_range` attribute (3.0 by default).
    fn entity_interaction_range(&self) -> f64 {
        3.0
    }
    /// 1.21.4+ level-load gate: the server's `game_event` 13 (`LEVEL_CHUNKS_LOAD_START`).
    fn level_load_start(&mut self) {}
    /// 1.21.4+ level-load gate: the player is alive (`set_health` above 0).
    fn player_alive(&mut self, alive: bool) {
        let _ = alive;
    }
    /// 1.21.4+ level-load gate, once per tick before the key handling: `true` on the tick the
    /// client sends `player_loaded`. `section_compiled`: the engine's readiness signal;
    /// `timed_out`: the client's 30 s wait is over.
    fn load_gate_tick(&mut self, section_compiled: bool, timed_out: bool) -> bool {
        let _ = (section_compiled, timed_out);
        false
    }
    /// 1.21.4+: a tick behind the level-load gate (the player does not tick; only its entity
    /// tick counter runs).
    fn tick_unloaded(&mut self) {}
    /// A tick in which the player does not tick at all (its column or level is not loaded): a
    /// moving world border goes on, which [`Sim::step`] advances otherwise (vanilla reads the
    /// wall clock). 26.x: nothing, [`Sim::tick_entities`] advances it in every tick.
    fn tick_border_outside(&mut self) {}
    /// The player's last tick ended in a nether portal and counted there (1.12.2
    /// `changingDimension`, 1.16.5 `inNetherPortal`, 26.x
    /// `PortalProcessor.isInsidePortalThisTick`: no rider, not within the cooldown after a trip).
    /// 1.8.9: never told (its client closes the screen without a packet, which ghast does not).
    fn in_nether_portal(&self) -> bool {
        false
    }
    /// Test hook: 26.x, the portal cooldown of the join or respawn packet.
    #[cfg(test)]
    #[allow(dead_code, reason = "the engine tests need every version feature")]
    fn test_portal_cooldown(&mut self, ticks: i32) {
        let _ = ticks;
    }
    /// The whole crosshair target (vanilla `GameRenderer.updateTargetedEntity`): the block
    /// pick unless one of `q.entities` is hit nearer. Versions without an entity pick yet
    /// pick blocks only.
    fn crosshair_target(&self, q: &PickQuery<'_>) -> Crosshair {
        Crosshair::Block(if q.now {
            self.crosshair_now(q.eyes, q.rotation, q.look, q.held)
        } else {
            self.crosshair(q.eyes, q.rotation, q.look, crate::hands::REACH)
        })
    }
    /// 26.x: the crosshair along an active item's `attack_range` (`reach`: min, max, hitbox
    /// margin; `AttackRange.getClosesetHit`), which vanilla tries before the normal pick
    /// ([`Sim::crosshair_target`], same query); `None` when it falls back to the normal pick.
    /// Versions without attack ranges: `None`.
    fn attack_range_crosshair(
        &self,
        q: &PickQuery<'_>,
        reach: (f32, f32, f32),
    ) -> Option<Crosshair> {
        let _ = (q, reach);
        None
    }
    /// 1.20.5+ movement attributes of our entity, in packet order.
    fn attributes(&mut self, attributes: &[crate::common::AttributeUpdate]) {
        let _ = attributes;
    }
    /// 1.20.5+ movement attributes of another entity (a mount the player may ride).
    fn entity_attributes(&mut self, entity_id: i32, attributes: &[crate::common::AttributeUpdate]) {
        let _ = (entity_id, attributes);
    }
    /// `chunk_batch_start` arrived (1.20.2+), at `now_nanos` from any fixed origin.
    fn chunk_batch_start(&mut self, now_nanos: i64) {
        let _ = now_nanos;
    }
    /// `chunk_batch_finished` arrived: the chunks per tick to answer with (1.20.2+).
    fn chunk_batch_finished(&mut self, batch_size: i32, now_nanos: i64) -> f32 {
        let _ = (batch_size, now_nanos);
        // ChunkBatchSizeCalculator's initial value: 7 ms / 2 ms.
        3.5
    }
    /// A configuration-state `registry_data` packet (1.20.2+).
    fn registry_data(&mut self, raw: &RawPacket) {
        let _ = raw;
    }
    /// The clock of a [`crate::common::TimeUpdate`] that is the current dimension's day
    /// (26.x: its world clock registry id; `None` for a dimension without a day).
    fn day_clock(&self) -> Option<i32> {
        Some(crate::common::ClockUpdate::LEGACY_DAY)
    }
    /// `entity.damage(..)` / `hurtClient` of an attack target on the client returns `true`
    /// (with `isAttackable()` and no `handleAttack` / `skipAttackInteraction`): the attack's
    /// knockback part then runs on the client. Other players, vehicles, end crystals, … — the
    /// version's own list; a living mob is never hurt on the client.
    fn attack_hurts(&self, e: &ghast_entity::Entity) -> bool {
        e.is_player()
    }
    /// The player's eye height as its pose has it now (`getEyeHeight` / `getStandingEyeHeight`),
    /// when it can differ from standing / sneaking (1.12 gliding; 1.16.5 swimming, gliding,
    /// riptide). `None`: the standing / sneaking height.
    fn eye_height(&self) -> Option<f64> {
        None
    }
    /// [`Sim::eye_height`] when the engine knows the player is awake (not asleep: the sleeping
    /// 0.2 cannot apply), so a version whose only other height is the default answers `None`
    /// without reading its sleep state.
    fn awake_eye_height(&self) -> Option<f64> {
        self.eye_height()
    }
    /// `PlayerEntity.attack` after a hit that [`Sim::attack_hurts`]: with knockback
    /// (`knockback` enchantment level, 26.x: the attribute part, plus 1 for a sprint attack;
    /// 1.9+ only at full strength: `sprint_bonus`) the attacker's `velocity x/z *= 0.6` and
    /// `setSprinting(false)`, before this tick's movement. The target `target` takes the
    /// knockback from the attacker's `yaw` (1.8: a boat drifts by it in the client view).
    fn attack_slow(&mut self, target: i32, yaw: f32, knockback: i32, sprint_bonus: bool) {
        let _ = (target, yaw, knockback, sprint_bonus);
    }
    /// The player's sprint flag now (`isSprinting`, what [`Sim::attack_slow`] reads): the last
    /// movement step's, or what the server's entity data (the flags byte) set since.
    fn sprinting(&self) -> bool {
        false
    }
    /// The flags byte (entity data index 0) the server last sent for our entity (`None`
    /// before any).
    fn server_flags(&self) -> Option<u8> {
        None
    }
    /// The absorption amount the server last sent for our entity (player entity data; 0
    /// before any), once after each change (`None` while unchanged).
    fn take_absorption(&mut self) -> Option<f32> {
        None
    }
    /// Our living flags (1.9+ entity data: bit 1 using, bit 2 off hand) when a packet set them
    /// since the last call.
    fn take_living_flags(&mut self) -> Option<u8> {
        None
    }
    /// The player's velocity now (blocks per tick), with server velocity / explosion pushes
    /// applied since the last step.
    fn velocity_now(&self) -> Vec3 {
        Vec3::default()
    }
}

/// The most blocks per tick on one axis, and the most blocks in the box a motion sweeps, that a
/// motion from the server may ask for ([`sane_motion`]). A vanilla server takes about 10 blocks per
/// tick from a player before it sets it back.
const MOTION_LIMIT: f64 = 1.0e3;
const SWEEP_LIMIT: f64 = 4.0e6;

/// Whether a motion the server sets (or the sum with the one it pushes) is one to move by. The
/// collision sweep visits every block of the box around the move, also in vanilla: a hostile or
/// broken server could hold the thread, and with it every bot on it, for hours. The first one
/// refused is logged as a warning.
pub(crate) fn sane_motion(v: [f64; 3]) -> bool {
    static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    // (a NaN is in no range)
    let cells: f64 = v.iter().map(|c| c.abs() + 2.0).product();
    if v.iter().all(|c| c.abs() <= MOTION_LIMIT) && cells <= SWEEP_LIMIT {
        return true;
    }
    if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        log::warn!("ignored a motion of {v:?} blocks per tick from the server (warned once)");
    }
    false
}

/// The fastest flying speed taken from the server (0.05 is normal, speed commands go up to 10): the
/// sprinting flight it ends in, about 22 times that a tick, still sweeps a box a tick can visit
/// ([`sane_motion`]).
const FLYING_SPEED_LIMIT: f32 = 16.0;

/// `a` with its flying speed within [`FLYING_SPEED_LIMIT`] (the normal one for a NaN).
pub(crate) fn sane_abilities(mut a: Abilities) -> Abilities {
    a.flying_speed = if a.flying_speed.is_nan() {
        Abilities::default().flying_speed
    } else {
        a.flying_speed
            .clamp(-FLYING_SPEED_LIMIT, FLYING_SPEED_LIMIT)
    };
    a
}

/// The acceleration power of a fireball within what its flight can be followed with (0.1 is
/// normal): it ends at about 19 times that a tick, and every block on the way is visited.
#[cfg(ghast_modern)]
pub(crate) fn sane_power(power: f64) -> f64 {
    if power.is_nan() {
        0.0
    } else {
        power.clamp(-50.0, 50.0)
    }
}

/// `v`, or no motion when it is not a [`sane_motion`].
#[cfg(ghast_modern)]
pub(crate) fn sane_or_still(v: [f64; 3]) -> [f64; 3] {
    if sane_motion(v) { v } else { [0.0; 3] }
}

/// `velocity *= (0.6, 1, 0.6)` and `setSprinting(false)` when an attack has knockback:
/// `knockback + (sprinting && sprint_bonus ? 1 : 0) > 0`. Returns whether it applied.
#[inline]
pub(super) fn attack_knockback_applies(
    knockback: i32,
    sprinting: bool,
    sprint_bonus: bool,
) -> bool {
    knockback + i32::from(sprinting && sprint_bonus) > 0
}

/// Options of the per-version sim.
#[derive(Debug, Clone, Default)]
pub(crate) struct SimOptions {
    /// Write a movement recording there.
    pub record: Option<std::path::PathBuf>,
    /// Grim compatibility (not vanilla): send the position on ticks whose feet height changed
    /// although the move stayed under the 0.03 resend threshold.
    pub force_step_position: ForceStepPosition,
    /// Track entities (and the tab list).
    pub entities: Option<ghast_entity::Config>,
    /// What the world keeps besides block states (default: nothing, see [`config`]).
    pub world: Option<WorldConfig>,
    /// Share section storage through this store.
    pub shared_chunks: Option<ghast_world::SharedChunks>,
    /// The player's scoreboard name (team membership for entity pushes, 1.12.2, 1.16.5 and
    /// 26.1+).
    #[cfg_attr(
        not(any(ghast_modern, feature = "v1_12_2", feature = "v1_16_5")),
        allow(dead_code)
    )]
    pub profile_name: Option<String>,
}

/// Grim compatibility (**not vanilla**): when to send the position on a tick whose move stayed
/// under vanilla's 0.03-block resend threshold (every version; on 26.x also bounce landings on
/// slime and beds). See `crates/ghast-physics/GRIM_NOTES.md`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ForceStepPosition {
    /// Vanilla: never.
    #[default]
    Off,
    /// Whenever the feet height changed since the last sent position (step-ups and landings).
    Always,
    /// Only step-ups: on ground after the move and the feet went up. Falls, landings and
    /// descents stay vanilla.
    StepUpOnly,
}

/// Grim compatibility: when the tick's movement packet carries no position but the feet height
/// changed since the last sent position (a step-up or landing under the 0.03 threshold),
/// upgrade it to `position` / `position_look` and update the sent bookkeeping.
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
pub(super) fn force_position(
    packets: &mut ghast_physics::Packets,
    cur: [f64; 3],
    sent_pos: &mut [f64; 3],
    ticks_since_pos: &mut i32,
    mode: ForceStepPosition,
) {
    use ghast_physics::Packet as P;
    if mode == ForceStepPosition::Off || cur[1] == sent_pos[1] {
        return;
    }
    let Some(last) = packets.as_slice().last().copied() else {
        return;
    };
    if mode == ForceStepPosition::StepUpOnly {
        let on_ground = matches!(
            last,
            P::Flying { on_ground: true }
                | P::Look {
                    on_ground: true,
                    ..
                }
        );
        if !on_ground || cur[1] <= sent_pos[1] {
            return;
        }
    }
    let new = match last {
        P::Flying { on_ground } => P::Position {
            x: cur[0],
            y: cur[1],
            z: cur[2],
            on_ground,
        },
        P::Look {
            yaw,
            pitch,
            on_ground,
        } => P::PositionLook {
            x: cur[0],
            y: cur[1],
            z: cur[2],
            yaw,
            pitch,
            on_ground,
        },
        _ => return,
    };
    let mut out = ghast_physics::Packets::new();
    let n = packets.len();
    for p in &packets.as_slice()[..n - 1] {
        out.push(*p);
    }
    out.push(new);
    *packets = out;
    *sent_pos = cur;
    *ticks_since_pos = 0;
}

/// Whether `at` holds for a block the box `bb`, smaller by `eps` on every side, touches
/// (`Entity.checkBlockCollision`).
#[cfg(any(feature = "v1_12_2", feature = "v1_16_5", ghast_modern))]
pub(super) fn touches_block(
    bb: &ghast_physics::math::Aabb,
    eps: f64,
    at: impl Fn(i32, i32, i32) -> bool,
) -> bool {
    let cells = |lo: f64, hi: f64| (lo + eps).floor() as i32..=(hi - eps).floor() as i32;
    cells(bb.min_x, bb.max_x)
        .any(|x| cells(bb.min_y, bb.max_y).any(|y| cells(bb.min_z, bb.max_z).any(|z| at(x, y, z))))
}

/// 1.16.5 and 26.x blocks whose `onUse` / `useWithoutItem` / `useItemOn` succeeds for a plain right
/// click whatever the hand holds (GUIs, doors, switches, signs, …). Name-based approximation of vanilla's
/// per-block `use` overrides; the later versions' blocks (the crafter, the copper chests, the
/// decorated pot) are no names of 1.16.5.
#[cfg(any(feature = "v1_16_5", ghast_modern))]
pub(super) fn activates_1_16(name: &str) -> bool {
    const EXACT: &[&str] = &[
        "chest",
        "crafter",
        "decorated_pot",
        "crafting_table",
        "furnace",
        "blast_furnace",
        "smoker",
        "barrel",
        "anvil",
        "chipped_anvil",
        "damaged_anvil",
        "enchanting_table",
        "brewing_stand",
        "hopper",
        "dispenser",
        "dropper",
        "repeater",
        "comparator",
        "note_block",
        "jukebox",
        "cake",
        "loom",
        "stonecutter",
        "grindstone",
        "cartography_table",
        "smithing_table",
        "lectern",
        "bell",
        "beacon",
        "daylight_detector",
        "respawn_anchor",
        "composter",
        "lever",
        "command_block",
        "chain_command_block",
        "repeating_command_block",
        "structure_block",
        "jigsaw",
        "dragon_egg",
        "flower_pot",
        "sweet_berry_bush",
    ];
    EXACT.contains(&name)
        || name.ends_with("_chest")
        || name.ends_with("_shulker_box")
        || name == "shulker_box"
        || name.ends_with("_bed")
        || name.ends_with("_button")
        || name.ends_with("_fence_gate")
        || name.ends_with("_sign")
        || (name.ends_with("_door") && name != "iron_door")
        || (name.ends_with("_trapdoor") && name != "iron_trapdoor")
        || name.starts_with("potted_")
}

/// A legacy (1.8.9 / 1.12.2) crosshair target as the engine takes it.
/// 1.8 / 1.12 `PlayerEntity.trySleep` on the client: where it puts the player on the bed at
/// `bed`. `meta`: the bed block's metadata when the block there is a bed (its facing is
/// `meta & 3`: 0 south, 1 west, 2 north, 3 east); otherwise the block's centre. 1.8 picks the
/// x / z offsets from literals (0.9F / 0.1F), 1.12 computes `0.5F + offset * 0.4F`; both add
/// in float, like the Java code.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
pub(super) fn legacy_bed_position(
    bed: ghast_protocol::BlockPos,
    meta: Option<u8>,
    computed: bool,
) -> [f64; 3] {
    let (dx, dz) = match meta.map(|m| m & 3) {
        Some(0) => (0, 1),
        Some(1) => (-1, 0),
        Some(2) => (0, -1),
        Some(3) => (1, 0),
        _ => (0, 0),
    };
    let off = |d: i32| -> f32 {
        if computed {
            0.5f32 + d as f32 * 0.4f32
        } else {
            match d {
                1 => 0.9f32,
                -1 => 0.1f32,
                _ => 0.5f32,
            }
        }
    };
    [
        f64::from(bed.x as f32 + off(dx)),
        f64::from(bed.y as f32 + 0.6875f32),
        f64::from(bed.z as f32 + off(dz)),
    ]
}

#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
pub(super) fn legacy_crosshair(t: ghast_physics::pick::legacy::Target, eye: [f64; 3]) -> Crosshair {
    use ghast_physics::pick::legacy::Target;
    match t {
        Target::Block(h) => Crosshair::Block(block_hit(&h, eye)),
        Target::Entity(e) => Crosshair::Entity {
            index: e.index,
            hit: Vec3::new(e.location[0], e.location[1], e.location[2]),
        },
        Target::None | Target::TooFar { .. } => Crosshair::Block(None),
    }
}

/// A modern (1.16.5+) crosshair target as the engine takes it.
#[cfg(any(feature = "v1_16_5", ghast_modern))]
pub(super) fn modern_crosshair(t: ghast_physics::pick::Target, eye: [f64; 3]) -> Crosshair {
    use ghast_physics::pick::Target;
    match t {
        Target::Block(h) => Crosshair::Block(block_hit(&h, eye)),
        Target::Entity(e) => Crosshair::Entity {
            index: e.index,
            hit: Vec3::new(e.location[0], e.location[1], e.location[2]),
        },
    }
}

/// A pick result as the hands take it (`None` for a miss).
pub(super) fn block_hit(
    hit: &ghast_physics::pick::BlockHit,
    eye: [f64; 3],
) -> Option<crate::BlockHit> {
    use ghast_physics::pick::Direction;
    if !hit.is_block() {
        return None;
    }
    let face = match hit.face {
        Direction::Down => crate::Face::Down,
        Direction::Up => crate::Face::Up,
        Direction::North => crate::Face::North,
        Direction::South => crate::Face::South,
        Direction::West => crate::Face::West,
        Direction::East => crate::Face::East,
    };
    let [lx, ly, lz] = hit.location;
    let distance = ((lx - eye[0]).powi(2) + (ly - eye[1]).powi(2) + (lz - eye[2]).powi(2)).sqrt();
    Some(crate::BlockHit {
        pos: BlockPos::new(hit.pos[0], hit.pos[1], hit.pos[2]),
        face,
        hit: Vec3::new(lx, ly, lz),
        distance,
        inside: hit.inside,
    })
}

/// Union of the collision boxes as a ray box (`None` when there is none).
#[cfg(any(feature = "v1_12_2", feature = "v1_16_5", ghast_modern))]
pub(super) fn union(boxes: &[ghast_data::Aabb]) -> Option<[f64; 6]> {
    let mut u = [1.0_f64, 1.0, 1.0, 0.0, 0.0, 0.0];
    for b in boxes {
        u[0] = u[0].min(b.min_x);
        u[1] = u[1].min(b.min_y);
        u[2] = u[2].min(b.min_z);
        u[3] = u[3].max(b.max_x.min(1.0));
        u[4] = u[4].max(b.max_y.min(1.0));
        u[5] = u[5].max(b.max_z.min(1.0));
    }
    (!boxes.is_empty()).then_some(u)
}

pub(super) fn config() -> WorldConfig {
    // The bot needs block states only: no biomes, no light.
    WorldConfig::default()
        .with_biomes(false)
        .with_light(false)
        .with_block_entities(false)
}

pub(super) fn abilities_flags(a: &ghast_physics::Abilities) -> i8 {
    let mut f = 0;
    if a.invulnerable {
        f |= 1;
    }
    if a.flying {
        f |= 2;
    }
    if a.allow_flying {
        f |= 4;
    }
    if a.creative {
        f |= 8;
    }
    f
}

/// The physics' packets of a tick, in order, as wire packets.
pub(super) fn push_packets(
    packets: &ghast_physics::Packets,
    entity_id: i32,
    out: &mut Vec<Outbound>,
) {
    for p in packets {
        use ghast_physics::Packet as P;
        let action = |action| Outbound::EntityAction { entity_id, action };
        let wire = match *p {
            P::StartSneaking => action(EntityAction::StartSneaking),
            P::StopSneaking => action(EntityAction::StopSneaking),
            P::StartSprinting => action(EntityAction::StartSprinting),
            P::StopSprinting => action(EntityAction::StopSprinting),
            P::StartFallFlying => action(EntityAction::StartFallFlying),
            P::StartRidingJump { strength } => Outbound::RidingJump {
                entity_id,
                strength,
            },
            P::StopRidingJump => action(EntityAction::StopRidingJump),
            P::Abilities(a) => Outbound::Abilities {
                flags: abilities_flags(&a),
                flying_speed: a.fly_speed,
                walking_speed: a.walk_speed,
            },
            P::Flying { on_ground } => Outbound::Move(MovePacket::Flying {
                horizontal_collision: false,
                on_ground,
            }),
            P::Position { x, y, z, on_ground } => Outbound::Move(MovePacket::Position {
                horizontal_collision: false,
                pos: Vec3::new(x, y, z),
                on_ground,
            }),
            P::Look {
                yaw,
                pitch,
                on_ground,
            } => Outbound::Move(MovePacket::Look {
                horizontal_collision: false,
                yaw,
                pitch,
                on_ground,
            }),
            P::PositionLook {
                x,
                y,
                z,
                yaw,
                pitch,
                on_ground,
            } => Outbound::Move(MovePacket::PositionLook {
                horizontal_collision: false,
                pos: Vec3::new(x, y, z),
                yaw,
                pitch,
                on_ground,
            }),
            // The modern physics (1.21.2+): one move packet with optional parts, held keys.
            P::Move {
                pos,
                look,
                on_ground,
                horizontal_collision,
            } => Outbound::Move(match (pos, look) {
                (Some([x, y, z]), Some((yaw, pitch))) => MovePacket::PositionLook {
                    pos: Vec3::new(x, y, z),
                    yaw,
                    pitch,
                    on_ground,
                    horizontal_collision,
                },
                (Some([x, y, z]), None) => MovePacket::Position {
                    pos: Vec3::new(x, y, z),
                    on_ground,
                    horizontal_collision,
                },
                (None, Some((yaw, pitch))) => MovePacket::Look {
                    yaw,
                    pitch,
                    on_ground,
                    horizontal_collision,
                },
                (None, None) => MovePacket::Flying {
                    on_ground,
                    horizontal_collision,
                },
            }),
            P::MoveVehicle {
                pos,
                yaw,
                pitch,
                on_ground,
            } => Outbound::VehicleMove {
                pos: Vec3::new(pos[0], pos[1], pos[2]),
                yaw,
                pitch,
                on_ground,
            },
            P::PaddleBoat { left, right } => Outbound::SteerBoat { left, right },
            P::SteerVehicle {
                sideways,
                forward,
                jump,
                sneak,
            } => Outbound::SteerVehicle {
                sideways,
                forward,
                jump,
                sneak,
            },
            P::PlayerInput(k) => Outbound::PlayerInput(Controls {
                forward: k.forward,
                back: k.back,
                left: k.left,
                right: k.right,
                jump: k.jump,
                sneak: k.sneak,
                sprint: k.sprint,
            }),
            // A physics packet added later without a wire form here.
            _ => {
                debug_assert!(false, "physics packet without a wire form: {p:?}");
                continue;
            }
        };
        out.push(wire);
    }
}

#[cfg(any(feature = "v1_12_2", feature = "v1_16_5", ghast_modern))]
pub(super) fn physics_abilities(a: Abilities) -> ghast_physics::Abilities {
    ghast_physics::Abilities {
        invulnerable: a.flags & 1 != 0,
        flying: a.flags & 2 != 0,
        allow_flying: a.flags & 4 != 0,
        creative: a.flags & 8 != 0,
        fly_speed: a.flying_speed,
        walk_speed: a.walking_speed,
    }
}

pub(super) fn keys(c: Controls) -> ghast_physics::Keys {
    ghast_physics::Keys {
        forward: c.forward,
        back: c.back,
        left: c.left,
        right: c.right,
        jump: c.jump,
        sneak: c.sneak,
        sprint: c.sprint,
    }
}

#[cfg(any(feature = "v1_12_2", feature = "v1_16_5"))]
pub(super) fn rel_flags(flags: i8) -> [bool; 5] {
    use crate::common::teleport_flags as fl;
    [
        flags & fl::X != 0,
        flags & fl::Y != 0,
        flags & fl::Z != 0,
        flags & fl::YAW != 0,
        flags & fl::PITCH != 0,
    ]
}
