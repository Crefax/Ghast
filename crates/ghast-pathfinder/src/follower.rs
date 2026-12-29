//! Following a path from a `ghast_client::Behavior`: plan, follow, replan.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use ghast_client::{BlockPos, Buttons, Controls, Face, TickContext};
use ghast_physics::Keys;

use crate::Version;
use crate::class::{Class, Table, flag, table};
use crate::control::{Controller, ControllerConfig, Progress};
use crate::goal::Goal;
use crate::moves::MoveKind;
use crate::physics::{Live, Observation};
use crate::plan::{Budget, DigTicks, Path, Pathfinder, PlanError, Search, move_holds};
use crate::sim::{SimOutcome, Simulation};
use crate::world::BlockSource;

/// What the follower reads and does in one tick. Implemented for ghast-client's
/// [`TickContext`]; the tests drive the same follower with a simulated player.
pub(crate) trait Io {
    /// The world type.
    type World<'w>: BlockSource + ?Sized
    where
        Self: 'w;
    /// The world as the client knows it.
    fn world(&self) -> &Self::World<'_>;
    /// The planner's version (`None`: not supported by the planner, e.g. 26.1).
    fn version(&self) -> Option<Version>;
    /// The player.
    fn observation(&self) -> Observation;
    /// The server moved the player this tick (teleport, respawn).
    fn moved_by_server(&self) -> bool;
    /// The live eye height above the feet (a standing player's 1.62 unless sneaking).
    fn eye_height(&self) -> f64 {
        crate::sight::EYE_HEIGHT
    }
    /// The player respawned or changed dimension this tick (a server move that is no
    /// correction of the follower's movement).
    fn respawned(&self) -> bool {
        false
    }
    /// The player was hurt since the last tick (any damage: a fall, fire, an attack).
    fn hurt(&self) -> bool {
        false
    }
    /// The server pushed the player since the last tick (knockback, an explosion).
    fn pushed(&self) -> bool {
        false
    }
    /// Dead.
    fn is_dead(&self) -> bool;
    /// Aim target.
    fn set_aim(&mut self, yaw: f32, pitch: f32);
    /// The look this tick's movement uses (after turning toward the aim).
    fn planned_look(&self) -> (f32, f32);
    /// Movement keys from now on.
    fn set_keys(&mut self, keys: Keys);
    /// The left button is held.
    fn left_button(&self) -> bool;
    /// Holds or releases the left button (and the right one).
    fn set_left_button(&mut self, on: bool);
    /// The crosshair is on this block (as the server judges it).
    fn targets(&self, block: [i32; 3]) -> bool;
    /// Blocks the left button broke so far (`TickContext::broken`).
    fn broken(&self) -> u64 {
        0
    }
    /// Ticks a held left button still waits before it digs on (`TickContext::hit_delay`).
    fn hit_delay(&self) -> u32 {
        0
    }
    /// Creative mode (every dig breaks the block at once and sets the hit delay).
    fn creative(&self) -> bool {
        false
    }
    /// Right-clicks the face of `against` toward `dir` (a unit offset) with the held item if
    /// the crosshair is on it; `true` when the place was sent.
    fn place_against(&mut self, against: [i32; 3], dir: [i32; 3]) -> bool;
    /// Right-clicks `block` (opens a door or gate) if the crosshair is on it; `true` when the
    /// click was sent.
    fn activate(&mut self, block: [i32; 3]) -> bool;
    /// The client still shows some of its own block predictions (a dig or place the server
    /// has not answered yet: 26.x `block_changed_ack`, 1.16.5 `acknowledge_player_digging`).
    /// `false` when the client cannot tell.
    fn predictions_pending(&self) -> bool {
        false
    }
    /// 26.1: the live client player (attributes, effects, abilities, level).
    #[cfg(ghast_modern)]
    fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
        None
    }
    /// 1.8 – 1.16: stores the live client player (its effects, movement speed modifiers and
    /// boots enchantments) in `live`; nothing when the caller cannot tell.
    fn legacy_live(&self, live: &mut Live) {
        let _ = live;
    }
    /// The player's air supply (ticks, at most 300); `None`: not known (full).
    fn air_supply(&self) -> Option<i32> {
        None
    }
    /// The player breathes under water (water breathing or conduit power).
    fn breathes_under_water(&self) -> bool {
        false
    }
    /// What keeps the player from walking now, if anything.
    fn busy(&self) -> Option<Busy> {
        None
    }
    /// The selected hotbar slot.
    fn held_slot(&self) -> u8 {
        0
    }
    /// Selects a hotbar slot (sent before this tick's movement packet).
    fn select_slot(&mut self, slot: u8) {
        let _ = slot;
    }
    /// The break ticks per raw block state of the hotbar's best tool, for the planner (blocks
    /// of the version's classes that are diggable and at most `max_hardness` hard); `cache`
    /// keeps the last table while the hotbar is unchanged. `None`: the linear estimate.
    fn dig_ticks(
        &self,
        version: Version,
        max_hardness: f64,
        cache: &mut ToolCache,
    ) -> Option<DigTicks> {
        let _ = (version, max_hardness, cache);
        None
    }
    /// The hotbar slot that digs `block` fastest now (the held one when none is faster);
    /// `None`: no choice to make (creative, unknown).
    fn dig_slot(&self, block: [i32; 3]) -> Option<u8> {
        let _ = block;
        None
    }
    /// Whether the client may dig `block` with the held item (`any`: with any hotbar slot):
    /// adventure mode and the world border forbid digs.
    fn may_dig(&self, block: [i32; 3], any: bool) -> bool {
        let _ = (block, any);
        true
    }
    /// Per hotbar slot, the blocks it holds that the follower may build with (the held slot
    /// if it holds a plain full cube, the others only with a `throwaway` name); `None`: not
    /// known (the caller keeps blocks in hand, no limit).
    fn build_slots(&self, version: Version, throwaway: &[String]) -> Option<[u32; 9]> {
        let _ = (version, throwaway);
        None
    }
    /// The build height `(min_y, height)` of the player's dimension, when known.
    fn build_height(&self) -> Option<(i32, i32)> {
        #[cfg(ghast_modern)]
        if let Some(p) = self.modern_player() {
            return Some((p.level.min_y, p.level.height));
        }
        None
    }
    /// Called at the end of every [`Follower::step`] with what it returned: the simulated
    /// client of the tests records what the follower reports.
    #[cfg(test)]
    fn stepped(&mut self, follower: &Follower, status: FollowStatus) {
        let _ = (follower, status);
    }
}

/// What keeps the player from walking ([`Io::busy`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Busy {
    /// Riding an entity (a boat, a minecart, a horse, ...).
    Vehicle,
    /// Asleep in a bed.
    Sleeping,
    /// A container window is open.
    Window,
}

/// What the hotbar's break-time table was built from ([`Io::dig_ticks`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ToolKey {
    version: Version,
    max_hardness: u64,
    creative: bool,
    /// Item id and efficiency level per hotbar slot (`(0, 0)`: empty).
    slots: [(i32, u8); 9],
    /// The live factors (haste, mining fatigue, aqua affinity, 26.x mining attributes).
    snap: Option<ghast_client::hands::DigSnapshot>,
}

/// The hotbar's break ticks per raw block state, filled when the search first asks for a
/// state (most plans meet a few dozen states of the thousands a version has): the fewest
/// ticks over the hand and each distinct hotbar item, from a snapshot of the item facts and
/// the live factors taken at the plan's start.
struct LazyTicks {
    snap: ghast_client::hands::DigSnapshot,
    /// The hand (`None`) and each distinct hotbar item.
    tools: Vec<Option<ghast_client::hands::HeldItem>>,
    creative: bool,
    max_hardness: f64,
    version: Version,
    /// Per raw state: 0 = not asked yet, else the `f32` bits of the ticks (infinite: never
    /// dug). Atomic only so the table can be shared; one search reads it at a time.
    cells: Box<[AtomicU32]>,
}

impl LazyTicks {
    fn get(&self, raw: u32) -> Option<f64> {
        let cell = self.cells.get(raw as usize)?;
        let bits = cell.load(Ordering::Relaxed);
        let ticks = if bits != 0 {
            f32::from_bits(bits)
        } else {
            let t = self.compute(raw);
            cell.store(t.to_bits(), Ordering::Relaxed);
            t
        };
        ticks.is_finite().then_some(f64::from(ticks))
    }

    #[cold]
    fn compute(&self, raw: u32) -> f32 {
        let t = table(self.version);
        let c = t.classes[t.index(raw) as usize];
        if !c.has(flag::DIGGABLE) || f64::from(c.hardness) > self.max_hardness {
            return f32::INFINITY;
        }
        if self.creative {
            return 1.0;
        }
        self.tools
            .iter()
            .map(|h| break_ticks(self.snap.speed(raw, h.as_ref())))
            .fold(f32::INFINITY, f32::min)
    }
}

/// The last break-time table and what it was built from.
#[derive(Clone, Debug, Default)]
pub(crate) struct ToolCache {
    last: Option<(ToolKey, DigTicks)>,
}

/// Ticks until a block breaks at `speed` progress per tick (vanilla adds the `f32` progress
/// each tick until it reaches 1); infinite when it never breaks.
fn break_ticks(speed: Option<f32>) -> f32 {
    let Some(speed) = speed.filter(|s| *s > 0.0) else {
        return f32::INFINITY;
    };
    let (mut p, mut n) = (0.0f32, 0u32);
    while p < 1.0 && n < 100_000 {
        p += speed;
        n += 1;
    }
    n as f32
}

/// What a plan may use from the hotbar, read when it starts.
#[derive(Clone, Debug, Default)]
struct Kit {
    /// Break ticks per state of the best tools ([`FollowConfig::tools`]).
    dig: Option<DigTicks>,
    /// Blocks to build with ([`FollowConfig::throwaway`]); `None`: not known.
    blocks: Option<u32>,
}

/// The client's world with the dimension's build height (unknown below it).
struct Height<'a, W: ?Sized> {
    world: &'a W,
    height: Option<(i32, i32)>,
}

impl<W: BlockSource + ?Sized> BlockSource for Height<'_, W> {
    #[inline]
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        if let Some((lo, h)) = self.height
            && (y < lo || y >= lo + h)
        {
            return None;
        }
        self.world.raw_block(x, y, z)
    }

    #[inline]
    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.world.is_column_loaded(chunk_x, chunk_z)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        self.height.or_else(|| self.world.build_height())
    }

    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        self.world.world_border()
    }
}

/// [`Height`] over an [`Io`]'s world.
fn world_of<I: Io + ?Sized>(ctx: &I) -> Height<'_, I::World<'_>> {
    Height {
        world: ctx.world(),
        height: ctx.build_height(),
    }
}

impl Io for TickContext<'_> {
    type World<'w>
        = dyn ghast_client::WorldView + 'w
    where
        Self: 'w;

    fn world(&self) -> &Self::World<'_> {
        TickContext::world(self)
    }

    fn version(&self) -> Option<Version> {
        Version::from_game(TickContext::version(self))
    }

    fn observation(&self) -> Observation {
        let pose = *self.pose();
        Observation {
            pos: [pose.pos.x, pose.pos.y, pose.pos.z],
            vel: [pose.motion.x, pose.motion.y, pose.motion.z],
            on_ground: pose.on_ground,
            yaw: pose.yaw,
            pitch: pose.pitch,
            sprinting: pose.sprinting,
            food: self.health().food,
        }
    }

    fn eye_height(&self) -> f64 {
        // the version's standing or sneaking eyes (the client knows no swimming / crawling
        // pose: those read as standing)
        let pose = self.pose();
        self.eyes(pose).y - pose.pos.y
    }

    fn moved_by_server(&self) -> bool {
        !self.events().teleports.is_empty() || self.events().respawned
    }

    fn respawned(&self) -> bool {
        self.events().respawned
    }

    fn hurt(&self) -> bool {
        !self.events().hurt().is_empty()
    }

    fn pushed(&self) -> bool {
        !self.events().knockback().is_empty()
    }

    fn is_dead(&self) -> bool {
        TickContext::is_dead(self)
    }

    fn predictions_pending(&self) -> bool {
        TickContext::predictions_pending(self)
    }

    fn set_aim(&mut self, yaw: f32, pitch: f32) {
        TickContext::set_aim(self, yaw, pitch);
    }

    fn planned_look(&self) -> (f32, f32) {
        TickContext::planned_look(self)
    }

    fn set_keys(&mut self, k: Keys) {
        self.set_controls(Controls {
            forward: k.forward,
            back: k.back,
            left: k.left,
            right: k.right,
            jump: k.jump,
            sneak: k.sneak,
            sprint: k.sprint,
        });
    }

    fn left_button(&self) -> bool {
        self.buttons().left
    }

    fn set_left_button(&mut self, on: bool) {
        self.set_buttons(Buttons {
            left: on,
            right: false,
        });
    }

    fn targets(&self, block: [i32; 3]) -> bool {
        let pos = BlockPos::new(block[0], block[1], block[2]);
        self.target().is_some_and(|t| t.pos == pos)
    }

    fn place_against(&mut self, against: [i32; 3], dir: [i32; 3]) -> bool {
        let face = match dir {
            [0, -1, 0] => Face::Down,
            [0, 0, -1] => Face::North,
            [0, 0, 1] => Face::South,
            [-1, 0, 0] => Face::West,
            [1, 0, 0] => Face::East,
            _ => Face::Up,
        };
        let against = BlockPos::new(against[0], against[1], against[2]);
        match self.target().filter(|t| t.pos == against && t.face == face) {
            Some(hit) => self.place(against, face, hit.hit),
            None => false,
        }
    }

    fn activate(&mut self, block: [i32; 3]) -> bool {
        let pos = BlockPos::new(block[0], block[1], block[2]);
        match self.target().filter(|t| t.pos == pos) {
            Some(hit) => self.place(pos, hit.face, hit.hit),
            None => false,
        }
    }

    fn held_slot(&self) -> u8 {
        TickContext::held_slot(self)
    }

    fn broken(&self) -> u64 {
        TickContext::broken(self)
    }

    fn hit_delay(&self) -> u32 {
        TickContext::hit_delay(self)
    }

    fn creative(&self) -> bool {
        self.game_mode() == ghast_client::GameMode::Creative
    }

    fn select_slot(&mut self, slot: u8) {
        TickContext::select_slot(self, slot);
    }

    fn dig_ticks(
        &self,
        version: Version,
        max_hardness: f64,
        cache: &mut ToolCache,
    ) -> Option<DigTicks> {
        let creative = self.game_mode() == ghast_client::GameMode::Creative;
        let snap = self.dig_snapshot()?;
        let inv = self.inventory();
        let mut key = ToolKey {
            version,
            max_hardness: max_hardness.to_bits(),
            creative,
            slots: [(0, 0); 9],
            snap: Some(snap),
        };
        for (k, slot) in key.slots.iter_mut().enumerate() {
            if let Some(s) = inv.hotbar(k).filter(|s| s.count() > 0) {
                let eff = self.item_facts(s).map_or(0, |f| f.efficiency);
                *slot = (s.id(), eff);
            }
        }
        if let Some((k, t)) = &cache.last
            && *k == key
        {
            return Some(t.clone());
        }
        // The hand (any slot digs at least like it) and each distinct hotbar tool.
        let mut tools = vec![None];
        let mut seen: Vec<(i32, u8)> = Vec::new();
        for (k, &id) in key.slots.iter().enumerate() {
            if id.0 != 0 && !seen.contains(&id) {
                seen.push(id);
                tools.push(inv.hotbar(k).and_then(|s| self.item_facts(s)));
            }
        }
        let lazy = LazyTicks {
            snap,
            tools,
            creative,
            max_hardness,
            version,
            cells: (0..crate::class::state_count(version))
                .map(|_| AtomicU32::new(0))
                .collect(),
        };
        let table = DigTicks(std::sync::Arc::new(move |raw: u32| lazy.get(raw)));
        cache.last = Some((key, table.clone()));
        Some(table)
    }

    fn dig_slot(&self, block: [i32; 3]) -> Option<u8> {
        if self.game_mode() == ghast_client::GameMode::Creative {
            return None;
        }
        let pos = BlockPos::new(block[0], block[1], block[2]);
        let inv = self.inventory();
        let speed = |k: u8| {
            let stack = inv.hotbar(usize::from(k));
            self.dig_speed(pos, stack)
                .filter(|_| self.can_dig(pos, stack))
                .unwrap_or(0.0)
        };
        let held = TickContext::held_slot(self);
        let mut best = (held, speed(held));
        for k in 0..9u8 {
            let s = speed(k);
            if s > best.1 {
                best = (k, s);
            }
        }
        Some(best.0)
    }

    fn may_dig(&self, block: [i32; 3], any: bool) -> bool {
        let pos = BlockPos::new(block[0], block[1], block[2]);
        let inv = self.inventory();
        if any {
            (0..9).any(|k| self.can_dig(pos, inv.hotbar(k)))
        } else {
            self.can_dig(pos, inv.held())
        }
    }

    fn build_slots(&self, version: Version, throwaway: &[String]) -> Option<[u32; 9]> {
        let inv = self.inventory();
        let held = usize::from(TickContext::held_slot(self));
        let mut out = [0u32; 9];
        for (k, n) in out.iter_mut().enumerate() {
            let Some(s) = inv.hotbar(k).filter(|s| s.count() > 0) else {
                continue;
            };
            let Ok(id) = u16::try_from(s.id()) else {
                continue;
            };
            let Some(name) = crate::class::item_name(version, id) else {
                continue;
            };
            if k != held && !throwaway.iter().any(|t| t == name) {
                continue;
            }
            let places = self.item_facts(s).is_some_and(|f| f.places_block);
            let cube = crate::class::block_named(version, name).is_some_and(|raw| {
                crate::class::building_cube(version, raw)
                    && self.world().state_query(raw).is_some_and(|q| !q.activates)
            });
            if places && cube {
                *n = u32::try_from(s.count()).unwrap_or(0);
            }
        }
        Some(out)
    }

    #[cfg(ghast_modern)]
    fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
        TickContext::modern_player(self)
    }

    fn air_supply(&self) -> Option<i32> {
        TickContext::air_supply(self)
    }

    fn breathes_under_water(&self) -> bool {
        // Water breathing (13), conduit power (29) in the classic numbering.
        self.effects().iter().any(|e| matches!(e.id, 13 | 29))
    }

    fn busy(&self) -> Option<Busy> {
        if self.vehicle().is_some() {
            Some(Busy::Vehicle)
        } else if self.sleeping().is_some() {
            Some(Busy::Sleeping)
        } else if self.open_window().is_some() {
            Some(Busy::Window)
        } else {
            None
        }
    }

    fn legacy_live(&self, live: &mut Live) {
        let _ = &live;
        #[cfg(feature = "v1_8")]
        if let Some(p) = self.v1_8_player() {
            crate::physics::store(&mut live.v18, p);
        }
        #[cfg(feature = "v1_12_2")]
        if let Some(p) = self.v1_12_player() {
            crate::physics::store(&mut live.v12, p);
        }
        #[cfg(feature = "v1_16_5")]
        if let Some(p) = self.v1_16_5_player() {
            crate::physics::store(&mut live.v16, p);
        }
    }
}

/// Options of the [`Follower`]. Build with [`FollowConfig::default`] and the `with_*`
/// methods.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FollowConfig {
    /// The controller's options.
    pub controller: ControllerConfig,
    /// Replans after a stuck / off-path move or a blocked partial path before giving up.
    /// Default 8. A teleport replans without counting, unless the server sets the player back
    /// on the same move a second time (the move is then avoided and the replan counts; see
    /// [`FollowStats::setbacks`]).
    pub max_replans: u32,
    /// Simulate each plan in `ghast-physics` before moving and plan around moves the
    /// simulation fails (see [`Pathfinder::plan_verified`]). Default on.
    pub verify: bool,
    /// Planning work per game tick: the search expands at most `budget.nodes` nodes and
    /// planning plus verification stop after `budget.time`. Default 2000 nodes and 5 ms
    /// (about 4 ms of A* on a desktop core), so a long plan spreads over several ticks
    /// while the player stands still.
    pub budget: Budget,
    /// Most simulated ticks of the verification per game tick (also bounded by
    /// `budget.time`). Default 400.
    pub verify_ticks: u32,
    /// Movement only: the follower leaves the aim to the behaviour (a fight keeps looking at
    /// its target) and steers with the keys relative to the look the behaviour's aim gives
    /// this tick. Default off. See [`FollowConfig::with_movement_only`].
    pub movement_only: bool,
    /// Walk while planning: a plan that takes more than a tick or two does not keep the player
    /// standing. Default on (needs [`FollowConfig::verify`]). See
    /// [`FollowConfig::with_walk_while_planning`].
    pub walk_while_planning: bool,
    /// With digging on ([`crate::Config::dig`]): price each dig at the break time of the
    /// hotbar's best tool for the block and select that slot before the dig. Default on; off
    /// digs with the held item at the linear [`crate::DigCost`] estimate. See
    /// [`FollowConfig::with_tools`].
    pub tools: bool,
    /// With placing on ([`crate::Config::place`]): the blocks the follower may take from the
    /// hotbar to build with (registry names; names a version does not have are ignored).
    /// Default [`FollowConfig::THROWAWAY`]. See [`FollowConfig::with_throwaway`].
    pub throwaway: Vec<String>,
    /// While the player is busy (in a vehicle, asleep, or with a container window open) the
    /// follower stands with the keys released and goes on once that ends; after this many
    /// ticks busy in a row it fails with [`FollowError::Busy`] (`None`: it waits forever).
    /// Default 600 (30 s).
    pub max_busy_ticks: Option<u32>,
}

/// See [`FollowConfig::THROWAWAY`].
const THROWAWAY_BLOCKS: &[&str] = &[
    "cobblestone",
    "dirt",
    "netherrack",
    "stone",
    "cobbled_deepslate",
    "deepslate",
    "andesite",
    "diorite",
    "granite",
    "tuff",
    "blackstone",
    "end_stone",
    "planks",
    "oak_planks",
    "spruce_planks",
    "birch_planks",
    "jungle_planks",
    "acacia_planks",
    "dark_oak_planks",
    "mangrove_planks",
    "cherry_planks",
    "pale_oak_planks",
    "bamboo_planks",
    "crimson_planks",
    "warped_planks",
];

impl Default for FollowConfig {
    fn default() -> Self {
        FollowConfig {
            controller: ControllerConfig::default(),
            max_replans: 8,
            verify: true,
            budget: Budget::nodes(2000).with_time(Duration::from_millis(5)),
            verify_ticks: 400,
            movement_only: false,
            walk_while_planning: true,
            tools: true,
            throwaway: THROWAWAY_BLOCKS.iter().map(|s| (*s).to_owned()).collect(),
            max_busy_ticks: Some(600),
        }
    }
}

impl FollowConfig {
    /// The default [`FollowConfig::throwaway`] blocks: common full cubes that neither fall,
    /// nor open, nor are worth much (a version uses the names it has).
    pub const THROWAWAY: &'static [&'static str] = THROWAWAY_BLOCKS;

    /// The controller's options.
    #[must_use]
    pub fn with_controller(mut self, c: ControllerConfig) -> Self {
        self.controller = c;
        self
    }

    /// Replan budget.
    #[must_use]
    pub fn with_max_replans(mut self, n: u32) -> Self {
        self.max_replans = n;
        self
    }

    /// How long the follower waits while the player is busy before it fails
    /// ([`FollowConfig::max_busy_ticks`]).
    ///
    /// ```
    /// # use ghast_pathfinder::FollowConfig;
    /// // Wait up to a minute in a boat or a chest screen; `None` waits forever.
    /// let cfg = FollowConfig::default().with_max_busy_ticks(Some(1200));
    /// # assert_eq!(cfg.max_busy_ticks, Some(1200));
    /// ```
    #[must_use]
    pub fn with_max_busy_ticks(mut self, ticks: Option<u32>) -> Self {
        self.max_busy_ticks = ticks;
        self
    }

    /// Movement only (strafe-relative steering): the follower never sets the aim on plain moves
    /// (walks, diagonals, step-ups, drops, swims); it plans the keys for the look it wants and
    /// presses the one of the eight key directions (forward / back × left / right) closest to
    /// that move for the look the behaviour's aim gives this tick
    /// ([`TickContext::planned_look`], so tick the follower after `set_aim`): the direction
    /// whose next ticks, simulated, end closest to where the planned keys would go and keep
    /// to the floor. The sprint key stays down only with forward. Moves that need the look — digging, placing, doors, gap
    /// jumps, ladders, pillars — still aim while they last ([`Follower::aiming`] tells). Eight
    /// directions are coarser than a turned look (up to 22.5° off), so corners and ledges are
    /// walked less exactly than with the aim; [`Follower::waypoint`] gives the point to steer
    /// to for a behaviour that drives the keys itself.
    #[must_use]
    pub fn with_movement_only(mut self, on: bool) -> Self {
        self.movement_only = on;
        self
    }

    /// Simulated verification of plans on or off.
    #[must_use]
    pub fn with_verify(mut self, on: bool) -> Self {
        self.verify = on;
        self
    }

    /// Planning work per game tick ([`Budget::UNLIMITED`]: plan in one tick).
    #[must_use]
    pub fn with_budget(mut self, budget: Budget) -> Self {
        self.budget = budget;
        self
    }

    /// Simulated verification ticks per game tick.
    #[must_use]
    pub fn with_verify_ticks(mut self, ticks: u32) -> Self {
        self.verify_ticks = ticks.max(1);
        self
    }

    /// Walking while planning on or off. On, a plan spread over several ticks does not keep
    /// the player standing: while the search goes on, the follower walks the first moves of
    /// the way the search expects (plain walks, steps up and small drops the search has kept
    /// for two slices in a row), each such leg checked in the simulation from the live player
    /// first like any plan, and joins the finished path where it passes the player's way. The
    /// next leg of a partial path, a replan after a block changed further ahead and
    /// [`Follower::retarget`] are planned the same way while the player walks on. Only with
    /// [`FollowConfig::verify`]; default on.
    #[must_use]
    pub fn with_walk_while_planning(mut self, on: bool) -> Self {
        self.walk_while_planning = on;
        self
    }

    /// Tool choice for digs on or off (default on). On, each plan prices a dig at the break
    /// ticks of the fastest hotbar slot for that block (vanilla's destroy progress from
    /// `ghast_client::TickContext::dig_speed_of_state`, assuming the player stands on the
    /// ground out of water, with the mining effects and attributes it had at the plan's start;
    /// each block state is priced when the search first meets it, the prices are kept while
    /// the hotbar's tools, the effects and the attributes stay the same), and the follower
    /// selects that slot (a `held_item_slot` packet, sent before the movement packet) on the
    /// tick before it starts the dig, never in the middle of one. The slot stays selected
    /// afterwards: the follower does not switch back. Off, it digs with whatever is held.
    /// Only the hotbar is used: tools in the main inventory need window clicks and are not
    /// moved.
    ///
    /// ```
    /// use ghast_pathfinder::FollowConfig;
    /// let keep_held_item = FollowConfig::default().with_tools(false);
    /// # let _ = keep_held_item;
    /// ```
    #[must_use]
    pub fn with_tools(mut self, on: bool) -> Self {
        self.tools = on;
        self
    }

    /// The blocks the follower may build with from the hotbar (registry names, such as
    /// `"cobblestone"`). A held block that is a plain full cube is used first whatever its
    /// name; then hotbar stacks named here, in slot order. Each plan may place at most as
    /// many blocks as these stacks hold. Only the hotbar is used (the main inventory needs
    /// window clicks).
    ///
    /// ```
    /// use ghast_pathfinder::FollowConfig;
    /// let cfg = FollowConfig::default().with_throwaway(["dirt", "cobblestone"]);
    /// # let _ = cfg;
    /// ```
    #[must_use]
    pub fn with_throwaway<S: Into<String>>(mut self, names: impl IntoIterator<Item = S>) -> Self {
        self.throwaway = names.into_iter().map(Into::into).collect();
        self
    }
}

/// Why following failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FollowError {
    /// Planning failed.
    Plan(PlanError),
    /// The replan budget ([`FollowConfig::max_replans`]) is used up.
    GaveUp,
    /// The planner does not support this game version (26.1) or its feature is off.
    UnsupportedVersion,
    /// The player died, respawned or changed dimension: the goal's coordinates may mean
    /// another place now. Set the goal again ([`Follower::goto`]) to go on.
    Interrupted,
    /// The player stayed busy (in a vehicle, asleep, or with a container window open) longer
    /// than [`FollowConfig::max_busy_ticks`].
    Busy,
    /// At the end of the path, but the player cannot be stood precisely enough there to
    /// satisfy the goal, and no other end does: the end block's centre satisfies it, the key
    /// taps that centre the player on it (one tick of keys, then a coast to rest) do not get
    /// near enough, and the plan made from where the player stands finds no other way. Seen
    /// with a [`crate::Goal::Reach`] (or several in a [`crate::Goal::AllOf`]) whose blocks are
    /// in reach only from a band of feet positions narrower than one tap moves the player
    /// (on ice, blue ice). Before this variant, the same outcome was
    /// `Plan(PlanError::NoPath)`.
    CannotCentre,
}

impl std::fmt::Display for FollowError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FollowError::Plan(e) => write!(f, "planning failed: {e}"),
            FollowError::GaveUp => f.write_str("gave up after too many replans"),
            FollowError::UnsupportedVersion => {
                f.write_str("the path finder does not support this game version")
            }
            FollowError::Interrupted => {
                f.write_str("interrupted by a death, a respawn or a dimension change")
            }
            FollowError::Busy => {
                f.write_str("busy too long (in a vehicle, asleep or in a container window)")
            }
            FollowError::CannotCentre => f.write_str(
                "at the end of the path but cannot stand precisely enough to satisfy the goal",
            ),
        }
    }
}

impl std::error::Error for FollowError {}

/// What the [`Follower`] did for its current (or last) goal: [`Follower::stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct FollowStats {
    /// Plans made (1: the first plan held to the end).
    pub plans: u32,
    /// Plans after a stuck or off-path move or the end of a partial path that came no closer
    /// (counted against [`FollowConfig::max_replans`]).
    pub replans: u32,
    /// Plans because a block on the path ahead changed.
    pub world_replans: u32,
    /// Partial paths followed (the goal beyond the loaded terrain, or unreachable).
    pub partial_paths: u32,
    /// Nodes the searches expanded, verification repairs included.
    pub expanded: u64,
    /// Ticks spent planning and verifying (standing still, or walking a checked part of the
    /// way meanwhile: see [`FollowConfig::with_walk_while_planning`]).
    pub planning_ticks: u32,
    /// Ticks the player stood still waiting for a plan.
    pub standing_ticks: u32,
    /// Small searches for the way from the leg walked while planning onto the finished path,
    /// when that went another way (not counted in [`FollowStats::plans`]).
    pub joins: u32,
    /// Steps of the paths followed (each path's start included).
    pub steps: u32,
    /// Server moves (teleports, anticheat setbacks; respawns not counted) while following.
    /// A move the server sets the player back on twice is avoided from then on and counts as
    /// a replan, so a setback loop ends in [`FollowError::GaveUp`].
    pub setbacks: u32,
    /// Legs ended by the safety guard: the player touched lava or a hazard block (fire, a
    /// cobweb, a berry bush, ...), or fell further than [`crate::Config::max_fall`] where no
    /// water breaks the fall. The move is avoided from then on and the leg counts as a
    /// replan. A leg in which the player was hurt (an attack, say) also ends with a fresh
    /// plan instead of [`FollowStatus::Arrived`] (not counted here).
    pub hazards: u32,
    /// Replans after a stuck or off-path move within two seconds of a push or a hurt
    /// (knockback, an explosion): the move is avoided only if it fails again, and the first
    /// 16 such replans per goal do not count against [`FollowConfig::max_replans`].
    pub pushed_replans: u32,
    /// Digs and places given up as refused: a block dug twice that came back, a cell placed
    /// into twice that stayed empty (a protected region). The move is avoided from then on
    /// and the plan counts as a replan.
    pub refused: u32,
}

/// What the [`Follower`] is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FollowStatus {
    /// No goal.
    Idle,
    /// Walking (or digging / placing) toward the goal.
    Moving,
    /// The goal is reached; keys released.
    Arrived,
    /// Following failed; keys released.
    Failed(FollowError),
}

/// Plans and follows a path from a behaviour's tick: call [`Follower::tick`] once per tick from
/// `Behavior::tick`. It sets the aim, the movement keys and (for digs) the left button
/// through the [`TickContext`], so the client's rules hold: rotation in whole mouse counts,
/// actions before the tick's single movement packet, digs / places only with the sent
/// crosshair on the block.
///
/// It replans after a teleport, when the controller gets stuck or leaves the path (that move
/// is avoided from then on), and at the end of a partial path (goal beyond loaded terrain).
/// Digging and placing follow [`crate::Config::dig`] / [`crate::Config::place`]; for places
/// the behaviour keeps a block in the hand.
///
/// ```no_run
/// use ghast_client::{Behavior, TickContext};
/// use ghast_pathfinder::{Config, FollowConfig, FollowStatus, Follower, Goal, Pathfinder};
///
/// struct GoThere(Follower);
///
/// impl Behavior for GoThere {
///     fn tick(&mut self, ctx: &mut TickContext<'_>) {
///         match self.0.tick(ctx) {
///             FollowStatus::Arrived => ctx.disconnect("arrived"),
///             FollowStatus::Failed(e) => ctx.disconnect(format!("failed: {e}")),
///             _ => {}
///         }
///     }
/// }
///
/// let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
/// f.goto(Goal::Block([20, 64, 5]));
/// let mut behaviour = GoThere(f);
/// ```
#[derive(Clone, Debug)]
pub struct Follower {
    pf: Pathfinder,
    cfg: FollowConfig,
    goal: Option<Goal>,
    ctrl: Option<Controller>,
    status: FollowStatus,
    replans: u32,
    banned: HashSet<([i32; 3], [i32; 3])>,
    /// Closest a partial path has come to the goal so far (no progress beyond it = blocked).
    partial_best: f64,
    /// The path being followed is partial and final: no path to the goal exists through the
    /// loaded terrain (the search was exhausted), it ends as close to the goal as possible.
    unreachable: bool,
    /// Ticks to wait after a place was sent.
    place_wait: u32,
    digging: bool,
    /// The block the left button was last held on (a dig under way: no slot change).
    dig_at: Option<[i32; 3]>,
    /// Per block, for the current goal: digs that broke it, places sent into its cell (see
    /// [`MAX_WORK_TRIES`]).
    undone: HashMap<[i32; 3], u32>,
    /// The moves banned because the server kept refusing their dig / place (kept by
    /// [`Follower::retarget`], unlike the other bans).
    refused_moves: HashSet<([i32; 3], [i32; 3])>,
    /// The client's broken-block count and hit delay as the last tick saw them.
    broken_seen: u64,
    hit_seen: u32,
    /// Ticks before a fresh press of the left button may start the next dig: a player
    /// holding the button waits out vanilla's hit delay after a block broke, a fresh press
    /// would not ([`HIT_DELAY`]).
    dig_rest: u32,
    /// The block above the one being dug falls (sand, gravel): a break of it that comes
    /// back is the column falling in, not the server refusing it.
    dig_under_falling: bool,
    /// What the plans may use from the hotbar (read at each plan's start).
    kit: Kit,
    /// The last break-time table of the hotbar's tools.
    tools: ToolCache,
    /// The follower dug, placed or clicked a block for the current goal (the client may
    /// still show its prediction of it).
    worked: bool,
    /// Ticks the end of the path has waited for the server's answer to the predictions.
    confirm_wait: u32,
    /// Ticks the end of the current path has pressed a centring tap for a `Reach` goal the
    /// planner judged at the end block's centre.
    settle: u32,
    /// Ticks the end of the current path has waited, since the last centring tap (or since it
    /// arrived), for the player to come to rest before the next tap.
    settle_wait: u32,
    /// The end of the current path braked a slide that would have carried the player out of
    /// the goal: from then on every goal is judged where the player stands.
    slid: bool,
    /// The last replan came from a centring that gave up where the end's centre satisfies the
    /// goal; until a final path is adopted, a `NoPath` is [`FollowError::CannotCentre`].
    centre_missed: bool,
    plans: u64,
    /// [`Follower::path_changes`].
    path_changes: u64,
    /// A plan in progress (spread over ticks).
    planning: Option<Planning>,
    /// Ticks the current (or last) plan took.
    plan_ticks: u32,
    /// Whether the goal lay in loaded terrain when the current plan started.
    goal_loaded: Option<bool>,
    /// The last tick set the aim.
    aimed: bool,
    /// Class indices of the floor, feet and head blocks of each step of the path being
    /// followed, as last seen (three per step; [`NO_BLOCK`] when unloaded).
    watch: Vec<u16>,
    /// Replans because a block on the path changed, for the current goal.
    world_replans: u32,
    /// Work for the current goal.
    stats: FollowStats,
    /// Server moves per move (`from`, `to`) for the current goal.
    setbacks: HashMap<([i32; 3], [i32; 3]), u32>,
    /// Server moves while no move was followed (planning, standing), since the last one that
    /// counted as a replan.
    loose_setbacks: u32,
    /// Highest feet height since the player last stood on the ground or was in water or on a
    /// ladder (the fall so far is this minus the feet height).
    top: f64,
    /// The player was hurt during the leg being followed.
    leg_hurt: bool,
    /// The leg started with the player inside a hazard (planned its way out): hazards are not
    /// counted by [`Follower::in_hazard`] until the first tick out of every hazard.
    leg_escaping: bool,
    /// The player stood on the ground or was in water or on a ladder this tick.
    held: bool,
    /// Ticks a new plan has waited for the player to land.
    air_wait: u32,
    /// Ticks in a row the player has been busy ([`Io::busy`]).
    busy_ticks: u32,
    /// Check the moves ahead once against the world as it is now (the plan took more than
    /// one tick, see [`Follower::path_broken`]).
    recheck: bool,
    /// [`Follower::step`] calls (wrapping).
    ticks: u32,
    /// [`Follower::ticks`] of the last push or hurt.
    last_push: Option<u32>,
    /// Stuck / off-path failures per move for the current goal.
    fails: HashMap<([i32; 3], [i32; 3]), u32>,
    /// A large finished search, freed on the next tick that walks (not in a planning tick).
    spent: Option<Box<Search>>,
    /// The leg being followed is not (the start of) a finished plan of the goal: a part of the
    /// way a running search expects, or a leg cut short to plan on from its end. Its end is
    /// not the goal; the player waits there for the plan.
    provisional: bool,
    /// The feet blocks of the way the running search expected after its last slice
    /// ([`Search::provisional`]): to the node it expands next, and to the node closest to the
    /// goal.
    expected: Vec<[i32; 3]>,
    expected_closest: Vec<[i32; 3]>,
    /// The check of a leg to walk while the search goes on (see [`Follower::propose`]).
    trial: Option<Box<Simulation>>,
    /// Moves a trial failed in the simulation for the running search (not offered again).
    trial_bans: HashSet<([i32; 3], [i32; 3])>,
    /// A checked path waiting for the player to stand, swim or climb to replace the leg being
    /// walked, and whether it is the plan's final path (else a trial leg).
    pending: Option<(Path, bool)>,
    /// The player stood still this tick because of a plan in progress.
    standing: bool,
    /// Time the controller took on the last tick that drove it (kept off the planning budget).
    ctrl_cost: Duration,
    /// This tick's planning time (the budget less the controller's share).
    tick_budget: Option<Duration>,
    /// Plan on from this step of the leg being walked (on the next tick).
    anchor: Option<usize>,
    /// The plan failed while the player was on a move it has to finish
    /// ([`Follower::committed`]): the failure is reported once that move is done.
    fail_after: Option<FollowError>,
    /// [`Follower::pause`]d: ticks touch no control until [`Follower::resume`].
    paused: bool,
    /// [`Follower::set_braking`]: stop on the ground at the next moment it is allowed.
    braking: bool,
    /// The brake held the player this goal (the controller fell behind: plan again after it).
    braked: bool,
}

/// A plan in progress: the search, then the simulated check.
#[derive(Clone, Debug)]
enum Planning {
    Search {
        search: Box<Search>,
        /// Moves the verification failed (on top of [`Follower::banned`]).
        bans: HashSet<([i32; 3], [i32; 3])>,
        attempt: u32,
        /// The previous attempt's path (followed if a later search fails) and whether its
        /// search was exhausted.
        last: Option<(Path, bool)>,
        /// A search for the way from the leg's end onto this finished path (and whether its
        /// search was exhausted), which went another way than the leg.
        join: Option<Box<(Path, bool)>>,
    },
    /// The search's path, to be joined onto the leg being walked and checked.
    Found {
        path: Path,
        bans: HashSet<([i32; 3], [i32; 3])>,
        attempt: u32,
        exhausted: bool,
    },
    Verify {
        sim: Box<Simulation>,
        bans: HashSet<([i32; 3], [i32; 3])>,
        attempt: u32,
        /// The search of the path was exhausted.
        exhausted: bool,
    },
}

/// What [`Follower::work`] got done this tick.
enum Work {
    /// Still planning.
    Busy,
    /// The path to follow (joined onto the leg being walked, checked).
    Ready(Path),
    /// The finished path (and whether its search was exhausted) does not pass the leg being
    /// walked (from the player's step on).
    Diverged(Path, bool),
}

/// A search with the live player's movement limits: no sprinting when hungry, and on 26.x the
/// live attributes and effects.
fn with_player<I: Io + ?Sized>(ctx: &I, search: Search, kit: &Kit) -> Search {
    let search = search
        .with_dig_table(kit.dig.clone())
        .with_place_budget(kit.blocks);
    // Sprinting needs food above 6; a sprinting gap jump needs more (the controller's
    // `SPRINT_JUMP_FOOD`): offering one the controller refuses costs a replan at its edge.
    let food = ctx.observation().food;
    let search = if food <= 6 {
        search.without_sprint()
    } else if food <= crate::control::SPRINT_JUMP_FOOD {
        search.without_sprint_jumps()
    } else {
        search
    };
    // Stretches under water as long as the live air lasts.
    let air = (!ctx.breathes_under_water()).then(|| {
        let max = crate::plan::MAX_AIR;
        (ctx.air_supply().unwrap_or(max).min(max), max)
    });
    let search = search.with_air_supply(air);
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        return search.with_modern_player(p);
    }
    match legacy_limits(ctx) {
        Some(l) => search.with_limits(l),
        None => search,
    }
}

/// 1.8 – 1.16: the planner's limits of the live player (jump boost, speed, levitation, slow
/// falling); `None` when the caller cannot tell.
fn legacy_limits<I: Io + ?Sized>(ctx: &I) -> Option<crate::plan::Limits> {
    let mut live = Live::default();
    ctx.legacy_live(&mut live);
    live.legacy_limits()
}

/// The verification of `path` from the live player: its pose, velocity, sprint and food (and
/// its movement state: 26.x all of it, 1.8 – 1.16 effects and movement speed), so the check
/// runs what the follower will run.
fn new_sim<I: Io + ?Sized>(ctx: &I, path: &Path, cfg: &ControllerConfig) -> Simulation {
    let mut live = Live::default();
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        live.set_modern(p);
    }
    ctx.legacy_live(&mut live);
    Simulation::from_player(path, cfg, &ctx.observation(), &live)
}

/// Steps ahead of the player whose blocks the follower watches for changes.
const WATCH_STEPS: usize = 12;
/// Replans after a block on the path changed, per goal; beyond them the follower stops
/// watching (a block that keeps changing) and relies on noticing it is stuck.
const MAX_WORLD_REPLANS: u32 = 32;
/// Most ticks the end of a path waits for the server's answer to the follower's own block
/// predictions before it reports [`FollowStatus::Arrived`] (two seconds: a lost answer or a
/// client that never ends its predictions does not hold the follower forever).
const MAX_CONFIRM_TICKS: u32 = 40;
/// Most ticks with a centring tap pressed at the end of a path, centring the player on its
/// end block for a [`Goal::Reach`] the planner judged at that block's centre (one-tick key
/// taps from rest), before the follower plans again from where the player stands. Ticks spent
/// waiting for rest between the taps do not count ([`MAX_REST_TICKS`]).
const MAX_SETTLE_TICKS: u32 = 40;
/// Most ticks the end of a path waits for the player to come to rest before the next
/// centring tap (five seconds; the taps have their own budget, [`MAX_SETTLE_TICKS`]): blue
/// ice takes about 40 ticks from walking speed, and a slide that never ends (a current, a
/// push) is not waited for forever; the follower plans again from where the player is.
const MAX_REST_TICKS: u32 = 100;

/// Digs of one block that broke it, or places sent into one cell, per goal before a further
/// one is given up as refused (the server keeps putting the block back or keeps the cell
/// empty: a protected region): the move is avoided and the path planned again.
const MAX_WORK_TRIES: u32 = 2;

/// Vanilla's hit delay (`blockHitDelay` / `destroyDelay`): after a block broke under the held
/// left button (and after every creative dig) the held button waits this many ticks, so the
/// next block's dig starts on the sixth tick after the finish. A fresh press would start it
/// at once (vanilla's click does not wait); anticheats flag starts that come sooner than a
/// held button allows, so the follower waits for it before each new press.
const HIT_DELAY: u32 = 5;
/// Server moves on one move before the follower avoids the move (an anticheat that sets the
/// player back on it every time would otherwise make it replan the same path forever).
const MAX_SETBACKS: u32 = 2;
/// Server moves while no move is followed (planning, or standing at a path's start) that count
/// as one replan.
const MAX_LOOSE_SETBACKS: u32 = 4;
/// [`Follower::watch`] entry of an unloaded block.
const NO_BLOCK: u16 = u16::MAX;

/// Blocks watched per step at most ([`watched`]).
/// (A diagonal gap jump's modes sweep up to 24 cells at feet and head height.)
const WATCH_CELLS: usize = 32;

/// Most blocks of a drop's column watched above the landing's head.
const WATCH_DROP: i32 = 4;

/// The blocks the move from `prev` into `s` needs as they were planned: the floor, feet and
/// head blocks of `s`, and by kind the side columns of a diagonal, the room above the head
/// at the take-off of a jump-up or a gap jump, the column a drop falls through and the cells
/// a gap jump flies over (of a diagonal one, those its measured modes sweep at the take-off's
/// feet and head height first). Returns them and how many there are.
fn watched(
    version: Version,
    prev: Option<&crate::Step>,
    s: &crate::Step,
) -> ([[i32; 3]; WATCH_CELLS], usize) {
    let [x, y, z] = s.pos;
    let mut out = [[x, y, z]; WATCH_CELLS];
    out[0] = [x, y - 1, z];
    out[2] = [x, y + 1, z];
    let mut n = 3;
    let mut push = |p: [i32; 3]| {
        if n < WATCH_CELLS && !out[..n].contains(&p) {
            out[n] = p;
            n += 1;
        }
    };
    let Some(prev) = prev else {
        return (out, n);
    };
    let a = prev.pos;
    match s.kind {
        MoveKind::Diagonal => {
            for (sx, sz) in [(a[0], z), (x, a[2])] {
                push([sx, y, sz]);
                push([sx, y + 1, sz]);
            }
        }
        MoveKind::Ascend => push([a[0], a[1] + 2, a[2]]),
        MoveKind::Descend => {
            for cy in (y + 2..=a[1] + 1).take(WATCH_DROP as usize) {
                push([x, cy, z]);
            }
        }
        MoveKind::Parkour { gap } => {
            push([a[0], a[1] + 2, a[2]]);
            match crate::jump::Frame::of((x - a[0], z - a[2])) {
                Some((frame, along, side)) if side != 0 => {
                    // A diagonal jump: the cells its modes sweep (relative to the start
                    // block), at the take-off's feet and head height first, then the rest
                    // while there is room.
                    let key = crate::jump::Key {
                        gap,
                        dy: (s.feet_y - prev.feet_y).round() as i8,
                        run: u8::try_from(along - i32::from(gap) - 1).unwrap_or(0),
                        side: u8::try_from(side).unwrap_or(0),
                    };
                    let modes = crate::jump::Jumps::of(version).modes(key);
                    for low in [true, false] {
                        for c in modes.iter().flat_map(|m| m.cells) {
                            if c.speed || (0..=1).contains(&c.up) != low {
                                continue;
                            }
                            push(frame.at(a, c.along, c.side, c.up));
                        }
                    }
                }
                _ => {
                    let (dx, dz) = ((x - a[0]).signum(), (z - a[2]).signum());
                    for i in 1..=i32::from(gap) {
                        let (cx, cz) = (a[0] + dx * i, a[2] + dz * i);
                        push([cx, a[1], cz]);
                        push([cx, a[1] + 1, cz]);
                    }
                }
            }
        }
        _ => {}
    }
    (out, n)
}

/// The class index of the block at `p` ([`NO_BLOCK`] when unloaded).
fn index_at<W: BlockSource + ?Sized>(t: &Table, w: &W, p: [i32; 3]) -> u16 {
    w.raw_block(p[0], p[1], p[2])
        .map_or(NO_BLOCK, |raw| t.index(raw))
}

/// [`Follower::watch`] for the path of `c` in `w` ([`WATCH_CELLS`] entries per step).
fn snapshot<W: BlockSource + ?Sized>(c: &Controller, w: &W) -> Vec<u16> {
    let t = table(c.path().version);
    let steps = &c.path().steps;
    let mut v = vec![NO_BLOCK; steps.len() * WATCH_CELLS];
    for (k, s) in steps.iter().enumerate() {
        let (cells, n) = watched(c.path().version, k.checked_sub(1).map(|j| &steps[j]), s);
        for (i, p) in cells[..n].iter().enumerate() {
            v[k * WATCH_CELLS + i] = index_at(t, w, *p);
        }
    }
    v
}

/// How much further than [`crate::Config::max_fall`] the player may fall (a jump's rise
/// before a planned drop) before the safety guard ends the leg.
const FALL_MARGIN: f64 = 0.5;

/// Searches of at least this many nodes are freed on a later tick ([`Follower::spent`]).
const SPENT_NODES: usize = 20_000;

/// Ticks after a push or a hurt within which a stuck or off-path move is not blamed on the
/// move.
const PUSH_GRACE: u32 = 40;
/// Replans after pushes per goal that do not count against the replan budget.
const MAX_PUSHED_REPLANS: u32 = 16;
/// Most ticks a new plan waits for the player to land (a long fall, levitation, a boost).
const MAX_AIR_WAIT: u32 = 100;

/// The class of the block at `p` (`None`: unloaded).
fn class_at<W: BlockSource + ?Sized>(t: &Table, w: &W, p: [i32; 3]) -> Option<Class> {
    w.raw_block(p[0], p[1], p[2])
        .map(|raw| t.classes[t.index(raw) as usize])
}

/// Whether the player's box at feet `pos` overlaps lava or a hazard block it would be inside
/// (fire, a cobweb, a berry bush, powder snow, ...; solid ones like a cactus are only touched).
fn touches_hazard<W: BlockSource + ?Sized>(t: &Table, w: &W, pos: [f64; 3]) -> bool {
    const HALF: f64 = 0.3;
    const EPS: f64 = 1e-7;
    let [px, py, pz] = pos;
    for x in (px - HALF).floor() as i32..=(px + HALF - EPS).floor() as i32 {
        for z in (pz - HALF).floor() as i32..=(pz + HALF - EPS).floor() as i32 {
            for y in py.floor() as i32..=(py + 1.8 - EPS).floor() as i32 {
                if class_at(t, w, [x, y, z]).is_some_and(|c| {
                    c.has(flag::LAVA) || (c.has(flag::AVOID) && !c.has(flag::SOLID))
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// 1.14+ (1.16.5, 26.x): sneaking shrinks the box to 1.5, and with the keys released a
/// ceiling too low for the standing box keeps the player crouched (`Player.updatePlayerPose`
/// falls back to the crouching pose). 1.8 – 1.12 have no such pose: the player always stands.
const fn ceiling_crouches(version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => false,
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => false,
        #[allow(unreachable_patterns)]
        _ => true,
    }
}

/// Whether a standing player's box (0.6 × 1.8) at feet `pos` is clear of collision, by the
/// planner's block classes (a cell's collision counts over the whole cell; an unloaded cell
/// counts as clear, so the standing eyes stay the judge there).
fn standing_fits<W: BlockSource + ?Sized>(t: &Table, w: &W, pos: [f64; 3]) -> bool {
    const HALF: f64 = 0.3;
    const EPS: f64 = 1e-7;
    let [px, py, pz] = pos;
    let top = py + crate::moves::HEIGHT;
    for x in (px - HALF + EPS).floor() as i32..=(px + HALF - EPS).floor() as i32 {
        for z in (pz - HALF + EPS).floor() as i32..=(pz + HALF - EPS).floor() as i32 {
            for y in (py + EPS).floor() as i32..=(top - EPS).floor() as i32 {
                let fy = f64::from(y);
                if class_at(t, w, [x, y, z])
                    .is_some_and(|c| c.blocks_between((py - fy) as f32, (top - fy) as f32))
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Most ticks [`rest_is_safe`] lets the player slide with the keys released before it must be
/// at rest (a sprint on ice slides longer: not a moment to let go).
const REST_TICKS: u32 = 40;

/// Deepest the player may go down while it comes to rest with the keys released (a step's
/// height): anything deeper is a fall off a ledge, a slide down a ladder or a sink in water.
const REST_DROP: f64 = 0.6;

/// Horizontal speed (blocks per tick) under which a player on the ground counts as at rest.
const REST_SPEED: f64 = 0.003;

/// Whether the player, from its state now and with every key released, comes to rest on the
/// ground within [`REST_TICKS`] without going down more than [`REST_DROP`] below the highest
/// point on the way, without touching lava or a hazard block, and with its eyes out of water
/// at rest (unless it breathes under water). Runs `version`'s vanilla-exact physics on the
/// world as the client sees it (unknown blocks read as air, so a player over unloaded terrain
/// is never at rest).
fn rest_is_safe<I: Io + ?Sized>(ctx: &I, version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => rest_is_safe_as::<crate::physics::P18, I>(ctx),
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => rest_is_safe_as::<crate::physics::P12, I>(ctx),
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => rest_is_safe_as::<crate::physics::P16, I>(ctx),
        #[cfg(feature = "v26_1")]
        Version::V26_1 => rest_is_safe_as::<crate::physics::P26, I>(ctx),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => rest_is_safe_as::<crate::physics::P262, I>(ctx),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => rest_is_safe_as::<crate::physics::P263, I>(ctx),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => rest_is_safe_as::<crate::physics::P264, I>(ctx),
    }
}

/// [`rest_is_safe`] for one version's physics.
fn rest_is_safe_as<P: crate::physics::Physics, I: Io + ?Sized>(ctx: &I) -> bool {
    let world = world_of(ctx);
    let t = table(P::VERSION);
    let obs = ctx.observation();
    if touches_hazard(t, &world, obs.pos) {
        return false;
    }
    let mut live = Live::default();
    ctx.legacy_live(&mut live);
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        live.set_modern(p);
    }
    let view = crate::physics::SourceView::<P, _>::new(&world);
    let mut s = P::from_observation(&obs, &live);
    let mut o = obs;
    let at_rest = |o: &Observation| o.on_ground && o.vel[0].hypot(o.vel[2]) < REST_SPEED;
    let mut top = obs.pos[1];
    let mut ticks = 0;
    while !at_rest(&o) {
        if ticks == REST_TICKS {
            return false;
        }
        ticks += 1;
        P::tick(&mut s, Keys::NONE, obs.yaw, obs.pitch, &view);
        o = P::observe(&s);
        top = top.max(o.pos[1]);
        if top - o.pos[1] > REST_DROP + 1e-9 || touches_hazard(t, &world, o.pos) {
            return false;
        }
    }
    let eyes = [
        o.pos[0].floor() as i32,
        (o.pos[1] + 1.62).floor() as i32,
        o.pos[2].floor() as i32,
    ];
    ctx.breathes_under_water() || !class_at(t, &world, eyes).is_some_and(|c| c.has(flag::WATER))
}

/// Plans per goal and replan: the first one and two repairs after failed simulations.
const VERIFY_ATTEMPTS: u32 = 3;

/// Whether the goal's place lies wholly in loaded terrain, so that a search that expanded all
/// the reachable loaded terrain (or ran out of nodes without coming closer) without reaching
/// it shows it unreachable. A height ([`Goal::Y`]) has no place: the searches never stop at the
/// edge of the loaded terrain for it, so it counts as loaded.
fn goal_loaded<W: BlockSource + ?Sized>(goal: &Goal, world: &W) -> bool {
    match goal {
        Goal::Xz { x, z } => world.is_column_loaded(x >> 4, z >> 4),
        Goal::AnyOf(gs) => !gs.is_empty() && gs.iter().all(|g| goal_loaded(g, world)),
        Goal::AllOf(gs) => gs.iter().all(|g| goal_loaded(g, world)),
        // A height, a distance to get away, a custom goal: no place.
        g => g.place().is_none_or(|(pos, radius)| {
            crate::plan::near_columns(pos, radius).all(|(cx, cz)| world.is_column_loaded(cx, cz))
        }),
    }
}

/// Moves left on a leg at which the follower offers the next part of the way a running search
/// expects (so the walk goes on without stopping at the leg's end).
const EXTEND_AT: usize = 4;
/// Most moves one offered part of the way adds.
const MAX_OFFER: usize = 12;
/// Fewest moves an offered part of the way adds (a shorter one waits for the next slice).
const MIN_OFFER: usize = 2;
/// Moves left on a partial path at which the follower plans the next leg from its end.
const PREPLAN_AT: usize = 8;
/// Time of a tick's planning budget kept back for the overrun of a search slice and the offer
/// of a part of the way after it (see [`Follower::propose`]).
const SLICE_RESERVE: Duration = Duration::from_micros(250);
/// Steps of a finished path a join search may lead onto ([`Follower::join`]).
const JOIN_NODES: usize = 48;
/// Largest drop of a move walked on an offered part of the way (a step down and a half).
const OFFER_DROP: f64 = 1.5;

/// Whether a simulation step is worth starting with `left` of this tick's planning time
/// (`budget`): its first tick always runs, so not when that tick, expected to cost as much as
/// the simulation's last one, would overrun what is left, unless at least half the budget is
/// left (a tick dearer than that has to run some time; a later tick of the plan has no more).
fn fits(sim: &Simulation, left: Option<Duration>, budget: Option<Duration>) -> bool {
    let Some(left) = left else {
        return true;
    };
    !left.is_zero() && (left >= sim.tick_cost() || budget.is_some_and(|b| left * 2 >= b))
}

/// Whether the move from `a` into `b` is one the follower walks before the search has decided
/// on it: a walk, a diagonal, a step up, a swim or a small drop, with nothing to dig, place or
/// open (the player can turn back from it if the finished path goes another way).
fn plain_move(a: &crate::Step, b: &crate::Step) -> bool {
    b.dig.is_empty()
        && b.place.is_none()
        && match b.kind {
            MoveKind::Walk | MoveKind::Diagonal | MoveKind::Ascend | MoveKind::Swim => true,
            MoveKind::Descend => a.feet_y - b.feet_y <= OFFER_DROP + 1e-9,
            _ => false,
        }
}

/// Whether the move out of step `k` of `path` (if any) is a [`plain_move`].
fn plain_from(path: &Path, k: usize) -> bool {
    match (path.steps.get(k), path.steps.get(k + 1)) {
        (Some(a), Some(b)) => plain_move(a, b),
        _ => true,
    }
}

/// The same node of the planner's graph.
fn same_node(a: &crate::Step, b: &crate::Step) -> bool {
    a.pos == b.pos && a.node == b.node && (a.feet_y - b.feet_y).abs() < 1e-6
}

/// Whether the player is under way from the step `c` reached to the next one.
fn under_way(c: &Controller) -> bool {
    c.progress() == Progress::Moving && c.reached() + 1 < c.path().steps.len()
}

/// The way from step `reached` of `leg` onto `path`: the leg's steps up to the first one (from
/// `reached` on) that `path` passes, then `path` on from there. `None` when `path` passes none
/// of them (it goes another way). With `moving` (the player is under way to the next step)
/// the way may leave the leg at the step reached only where `path` goes on to that next step
/// too (a turn there would start behind the player). The first step becomes the start.
fn splice(leg: &Path, reached: usize, path: &Path, moving: bool) -> Option<Path> {
    let (k, j) = leg
        .steps
        .iter()
        .enumerate()
        .skip(reached)
        .find_map(|(k, s)| {
            let j = path.steps.iter().rposition(|p| same_node(p, s))?;
            let behind = moving
                && k == reached
                && !matches!(
                    (path.steps.get(j + 1), leg.steps.get(k + 1)),
                    (Some(a), Some(b)) if same_node(a, b)
                );
            (!behind).then_some((k, j))
        })?;
    let mut steps = leg.steps[reached..=k].to_vec();
    steps.extend_from_slice(&path.steps[j + 1..]);
    let s0 = &mut steps[0];
    s0.kind = MoveKind::Start;
    s0.dig.clear();
    s0.place = None;
    Some(Path {
        steps,
        cost: path.cost,
        partial: path.partial,
        expanded: path.expanded,
        version: path.version,
    })
}

impl Follower {
    /// A follower without a goal.
    #[must_use]
    pub fn new(pathfinder: Pathfinder, cfg: FollowConfig) -> Self {
        Follower {
            pf: pathfinder,
            cfg,
            goal: None,
            ctrl: None,
            status: FollowStatus::Idle,
            replans: 0,
            banned: HashSet::new(),
            partial_best: f64::INFINITY,
            unreachable: false,
            place_wait: 0,
            digging: false,
            dig_at: None,
            undone: HashMap::new(),
            refused_moves: HashSet::new(),
            broken_seen: 0,
            hit_seen: 0,
            dig_rest: 0,
            dig_under_falling: false,
            kit: Kit::default(),
            tools: ToolCache::default(),
            worked: false,
            confirm_wait: 0,
            settle: 0,
            settle_wait: 0,
            slid: false,
            centre_missed: false,
            plans: 0,
            path_changes: 0,
            planning: None,
            plan_ticks: 0,
            goal_loaded: None,
            aimed: false,
            watch: Vec::new(),
            world_replans: 0,
            stats: FollowStats::default(),
            setbacks: HashMap::new(),
            loose_setbacks: 0,
            top: f64::NEG_INFINITY,
            leg_hurt: false,
            leg_escaping: false,
            held: true,
            air_wait: 0,
            busy_ticks: 0,
            recheck: false,
            ticks: 0,
            last_push: None,
            fails: HashMap::new(),
            spent: None,
            provisional: false,
            expected: Vec::new(),
            expected_closest: Vec::new(),
            trial: None,
            trial_bans: HashSet::new(),
            pending: None,
            standing: false,
            ctrl_cost: Duration::ZERO,
            tick_budget: None,
            anchor: None,
            fail_after: None,
            paused: false,
            braking: false,
            braked: false,
        }
    }

    /// Sets a new goal (planned on the next [`Follower::tick`]). A move under way that cannot
    /// be broken off safely (a gap jump, a deep drop, a jump up, any move while the player is
    /// in the air) is finished first: the new goal is planned from its end meanwhile.
    pub fn goto(&mut self, goal: Goal) {
        let keep = self.committed();
        self.set_goal(goal, keep);
    }

    /// Whether the player is under way on a move it has to finish before it may stop or turn
    /// (keys released there would drop it into a gap or let it drift off a landing): a gap
    /// jump, a drop deeper than [`OFFER_DROP`] or a jump up, and any move while the player is
    /// in the air.
    fn committed(&self) -> bool {
        matches!(self.status, FollowStatus::Moving)
            && self.ctrl.as_ref().is_some_and(|c| {
                if !under_way(c) {
                    return false;
                }
                let steps = &c.path().steps;
                let (a, b) = (&steps[c.reached()], &steps[c.reached() + 1]);
                !self.held
                    || match b.kind {
                        MoveKind::Parkour { .. } | MoveKind::Ascend => true,
                        MoveKind::Descend => a.feet_y - b.feet_y > OFFER_DROP + 1e-9,
                        _ => false,
                    }
            })
    }

    /// Sets a new goal; with `keep` the move under way is finished (the leg ends after it) and
    /// the new goal is planned from its end.
    fn set_goal(&mut self, goal: Goal, keep: bool) {
        let ctrl = if keep { self.ctrl.take() } else { None };
        let top = self.top;
        self.goal = Some(goal);
        self.ctrl = None;
        self.drop_plan();
        self.status = FollowStatus::Moving;
        self.replans = 0;
        self.banned.clear();
        self.undone.clear();
        self.refused_moves.clear();
        self.partial_best = f64::INFINITY;
        self.unreachable = false;
        self.world_replans = 0;
        self.worked = false;
        self.confirm_wait = 0;
        self.settle = 0;
        self.settle_wait = 0;
        self.slid = false;
        self.centre_missed = false;
        self.stats = FollowStats::default();
        self.setbacks.clear();
        self.loose_setbacks = 0;
        self.top = f64::NEG_INFINITY;
        self.leg_hurt = false;
        self.air_wait = 0;
        self.busy_ticks = 0;
        self.last_push = None;
        self.fails.clear();
        if let Some(c) = ctrl {
            let k = (c.reached() + 1).min(c.path().steps.len() - 1);
            self.ctrl = Some(c);
            self.cut_leg(k);
            // Planned from the end of the move under way on the next tick; the fall so far
            // still counts.
            self.anchor = Some(k);
            self.top = top;
        }
    }

    /// Sets a new goal like [`Follower::goto`], but a player walking a path keeps walking while
    /// the new goal is planned: the current move is finished and the new path, planned from
    /// its end, joins the walk there (with [`FollowConfig::with_walk_while_planning`] on; off,
    /// the same as [`Follower::goto`]). For a goal that moves (an entity followed), retargeting
    /// on every few blocks it moves no longer stops the player each time. A plan under way is
    /// dropped and starts anew, so wait for [`Follower::is_planning`] to end between two calls
    /// (a long plan would never finish).
    pub fn retarget(&mut self, goal: Goal) {
        let keep = self.committed()
            || (self.walking_allowed()
                && matches!(self.status, FollowStatus::Moving)
                && self.ctrl.as_ref().is_some_and(|c| {
                    c.progress() == Progress::Moving && plain_from(c.path(), c.reached())
                }));
        // What the world showed on the way stays true for the new goal: the blocks the
        // server put back and the moves that needed them (else a behaviour retargeting
        // every few ticks digs a protected block forever), and the time spent busy (else it
        // never fails with `FollowError::Busy`).
        let undone = std::mem::take(&mut self.undone);
        let refused = std::mem::take(&mut self.refused_moves);
        let busy = self.busy_ticks;
        self.set_goal(goal, keep);
        self.undone = undone;
        self.banned.extend(refused.iter().copied());
        self.refused_moves = refused;
        self.busy_ticks = busy;
    }

    /// Plans, replans, nodes expanded, planning ticks and path steps for the current (or
    /// last) goal, reset by [`Follower::goto`]. The failure reason is in
    /// [`Follower::status`].
    #[must_use]
    pub fn stats(&self) -> FollowStats {
        FollowStats {
            replans: self.replans,
            world_replans: self.world_replans,
            ..self.stats
        }
    }

    /// Drops the goal and releases the keys and buttons (in this tick).
    pub fn stop(&mut self, ctx: &mut TickContext<'_>) {
        self.goal = None;
        self.ctrl = None;
        self.drop_plan();
        self.status = FollowStatus::Idle;
        self.paused = false;
        self.braking = false;
        self.braked = false;
        self.release(ctx);
    }

    /// Whether the follower may [`Follower::pause`] now without harm: the keys and buttons it
    /// holds can be let go this tick. Ask before [`Follower::tick`] in the same tick.
    ///
    /// `true` when it holds nothing (no goal, arrived, failed, already paused, the player
    /// busy or dead). Otherwise `false` during a move that has to be finished (a gap jump
    /// and its run-up, a jump up, a drop deeper than a step and a half, any move in the air),
    /// during a dig, a place or a door click and while the server's answer to one is awaited;
    /// else the player, run in the version's vanilla-exact physics from its state now with
    /// every key released, must come to rest on the ground within 40 ticks without going
    /// down more than 0.6 blocks (a fall off a ledge or a bridge, a slide down a ladder, a
    /// sink in water), without touching lava or a hazard block, and with its eyes out of
    /// water at rest unless it breathes under water.
    ///
    /// The simulation runs only here, never in a normal tick: a few dozen physics ticks at
    /// most per call. When no safe moment comes by itself (a long bridge walked at a sprint),
    /// [`Follower::set_braking`] brings one about.
    #[must_use]
    pub fn can_pause(&self, ctx: &TickContext<'_>) -> bool {
        self.can_pause_io(ctx)
    }

    /// [`Follower::can_pause`] over any [`Io`].
    pub(crate) fn can_pause_io<I: Io + ?Sized>(&self, ctx: &I) -> bool {
        if self.paused || self.goal.is_none() || !matches!(self.status, FollowStatus::Moving) {
            return true;
        }
        if ctx.is_dead() || ctx.busy().is_some() {
            // Released already (or nothing to hold).
            return true;
        }
        if self.committed()
            || self.digging
            || self.dig_at.is_some()
            || self.place_wait > 0
            || self
                .ctrl
                .as_ref()
                .is_some_and(|c| c.progress() == Progress::Working)
            || (self.worked && ctx.predictions_pending())
        {
            return false;
        }
        match ctx.version() {
            Some(version) => rest_is_safe(ctx, version),
            None => true,
        }
    }

    /// Lets go of the controls for someone else (another task that eats, fights, opens a
    /// window): releases the keys and the left button in this tick and drops the path and any
    /// plan in progress. The goal stays, and so does what the follower learned on the way
    /// (the moves it avoids, the blocks the server put back) and its replan count.
    ///
    /// While paused, [`Follower::tick`] touches no control and counts no time (no stuck,
    /// busy or replan limit runs); it only notices a death or a respawn, which fails the goal
    /// with [`FollowError::Interrupted`] (calling it while paused is optional). Pause when
    /// [`Follower::can_pause`] says so; a pause forced at any other moment (in mid-air, on a
    /// ladder) is survivable too: [`Follower::resume`] waits for the landing and plans from
    /// wherever the player ended. [`Follower::goto`] and [`Follower::retarget`] keep the
    /// pause; [`Follower::stop`] ends it.
    pub fn pause(&mut self, ctx: &mut TickContext<'_>) {
        self.pause_io(ctx);
    }

    /// [`Follower::pause`] over any [`Io`].
    pub(crate) fn pause_io<I: Io + ?Sized>(&mut self, ctx: &mut I) {
        if !self.paused {
            self.release(ctx);
            self.pause_released();
        }
    }

    /// [`Follower::pause`] for controls that were already taken from the follower (a forced
    /// hand-over that released them itself): the same pause, but nothing is written to the
    /// client. The left button counts as released.
    pub fn pause_released(&mut self) {
        if self.paused {
            return;
        }
        self.paused = true;
        self.braking = false;
        self.braked = false;
        self.ctrl = None;
        self.drop_plan();
        self.digging = false;
        self.dig_at = None;
        self.place_wait = 0;
        self.confirm_wait = 0;
        self.aimed = false;
        self.standing = false;
    }

    /// Ends a [`Follower::pause`]: the next [`Follower::tick`] plans again from where the
    /// player stands (after its landing, if it is in the air), with the bans, the blocks the
    /// server put back, the refused moves and the replan count kept. Whatever happened
    /// meanwhile (the player moved, teleported or pushed, blocks changed) is read afresh. A
    /// no-op unless paused.
    pub fn resume(&mut self) {
        if !self.paused {
            return;
        }
        self.paused = false;
        self.unbrake();
    }

    /// Whether the follower is [`Follower::pause`]d.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// With `on`, the follower stops at the next moment it may (on the ground, no move that
    /// has to be finished, no dig, place or door click under way) and holds the player there:
    /// movement keys released, sneaking while on the ground (vanilla keeps a sneaking player
    /// from sliding off an edge), no planning. Once the player is at rest,
    /// [`Follower::can_pause`] says so. In water, on a ladder or in the air it goes on with
    /// the path until it stands on the ground again (a swim or a climb has no moment to stop
    /// at before its end).
    ///
    /// Off again before the player was stopped, the path goes on as before; once stopped (or
    /// on [`Follower::resume`] after a pause), the next tick plans from where the player
    /// stands, keeping what the follower learned like [`Follower::resume`].
    pub fn set_braking(&mut self, on: bool) {
        if on {
            self.braking = true;
        } else if self.braked {
            self.unbrake();
        } else {
            // Not stopped yet: the path goes on as it was.
            self.braking = false;
        }
    }

    /// Whether [`Follower::set_braking`] is on.
    #[must_use]
    pub fn braking(&self) -> bool {
        self.braking
    }

    /// Ends the brake; a pause or brake that held the player leaves a fresh plan from where
    /// it stands for the next tick.
    fn unbrake(&mut self) {
        self.braking = false;
        self.braked = false;
        self.ctrl = None;
        self.drop_plan();
        self.top = f64::NEG_INFINITY;
        self.air_wait = 0;
        self.leg_hurt = false;
        self.leg_escaping = false;
        self.confirm_wait = 0;
        self.dig_at = None;
        self.place_wait = 0;
    }

    /// Holds the braked player: movement keys and the left button released, sneaking on the
    /// ground.
    fn hold_brake<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation) {
        self.release(ctx);
        if obs.on_ground {
            ctx.set_keys(Keys {
                sneak: true,
                ..Keys::NONE
            });
        }
        self.aimed = false;
    }

    /// The goal.
    #[must_use]
    pub fn goal(&self) -> Option<&Goal> {
        self.goal.as_ref()
    }

    /// The current state.
    #[must_use]
    pub fn status(&self) -> FollowStatus {
        self.status
    }

    /// The path being followed.
    #[must_use]
    pub fn path(&self) -> Option<&crate::Path> {
        self.ctrl.as_ref().map(Controller::path)
    }

    /// How many steps of [`Follower::path`] the player has reached, its first (where the player
    /// stood) included: `1` at the start, all of them at the end, `0` without a path. It goes
    /// back a step or two when the player slips off one.
    #[must_use]
    pub fn steps_done(&self) -> usize {
        self.ctrl.as_ref().map_or(0, |c| c.reached() + 1)
    }

    /// Counts up whenever [`Follower::path`] becomes another path: a new plan's, one extended
    /// or cut short on the way. As long as it stays the same, so do the steps of the path (there
    /// may be none meanwhile): whoever copies them needs to do it only when this changes.
    #[must_use]
    pub fn path_changes(&self) -> u64 {
        self.path_changes
    }

    /// The point the follower walks to now (the next step's block centre at its feet height),
    /// `None` without a path being followed.
    #[must_use]
    pub fn waypoint(&self) -> Option<[f64; 3]> {
        self.ctrl.as_ref().and_then(Controller::waypoint)
    }

    /// The move (`from`, `to` feet blocks) being followed.
    #[must_use]
    pub fn current_move(&self) -> Option<([i32; 3], [i32; 3])> {
        self.ctrl.as_ref().and_then(Controller::current_move)
    }

    /// Whether the last [`Follower::tick`] set the aim (always, unless
    /// [`FollowConfig::with_movement_only`] is on and the move did not need the look).
    #[must_use]
    pub fn aiming(&self) -> bool {
        self.aimed
    }

    /// Plans made since the follower was created (for logs and tests).
    #[must_use]
    pub fn plans(&self) -> u64 {
        self.plans
    }

    /// A plan is in progress. The player stands still (keys released, no turning; the client
    /// keeps sending its normal movement packet every tick) unless it walks a checked part of
    /// the way meanwhile ([`FollowConfig::with_walk_while_planning`], on by default).
    #[must_use]
    pub fn is_planning(&self) -> bool {
        self.planning.is_some()
    }

    /// Ticks the current (or the last) plan took, verification included (1 = planned within
    /// the tick it started).
    #[must_use]
    pub fn plan_ticks(&self) -> u32 {
        self.plan_ticks
    }

    /// The planner.
    #[must_use]
    pub fn pathfinder(&self) -> &Pathfinder {
        &self.pf
    }

    fn release<I: Io + ?Sized>(&mut self, ctx: &mut I) {
        ctx.set_keys(Keys::NONE);
        if self.digging || ctx.left_button() {
            ctx.set_left_button(false);
        }
        self.digging = false;
    }

    /// What the left button did last tick: a block it broke counts against that block's
    /// tries ([`MAX_WORK_TRIES`], whatever the controller asks next: a block the server puts
    /// back while the controller still wants it, or that a held button breaks again and again
    /// without a new start on 1.16.5 / 26.x, is caught too), and a break that set the hit
    /// delay starts the wait before the next fresh press ([`HIT_DELAY`]).
    fn watch_digs<I: Io + ?Sized>(&mut self, ctx: &I) {
        let broken = ctx.broken();
        let delay = ctx.hit_delay();
        let fresh_break = broken != self.broken_seen;
        // A survival break under the held button set the delay from 0 (the dig went on only
        // with none left); an instant break on a fresh press leaves what was there; every
        // creative dig sets it.
        if fresh_break && delay >= HIT_DELAY && (self.hit_seen < HIT_DELAY || ctx.creative()) {
            self.dig_rest = HIT_DELAY;
        } else {
            self.dig_rest = self.dig_rest.saturating_sub(1);
        }
        if fresh_break
            && let Some(d) = self.dig_at
            && !self.dig_under_falling
        {
            *self.undone.entry(d).or_insert(0) += 1;
        }
        self.broken_seen = broken;
        self.hit_seen = delay;
    }

    /// The server refused the dig or place at `block` [`MAX_WORK_TRIES`] times, or the client
    /// may not dig it: the move
    /// that needs it is avoided and the path planned again.
    fn refused_work<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        what: &str,
        block: [i32; 3],
    ) -> FollowStatus {
        let m = self.ctrl.as_ref().and_then(Controller::current_move);
        log::debug!("pathfinder: the {what} at {block:?} is refused, avoiding {m:?}");
        if let Some(m) = m {
            self.banned.insert(m);
            self.refused_moves.insert(m);
        }
        self.stats.refused += 1;
        self.ctrl = None;
        self.drop_plan();
        self.replans += 1;
        self.release(ctx);
        if self.replans > self.cfg.max_replans {
            return self.fail(ctx, FollowError::GaveUp);
        }
        self.status
    }

    fn fail<I: Io + ?Sized>(&mut self, ctx: &mut I, e: FollowError) -> FollowStatus {
        self.ctrl = None;
        self.drop_plan();
        self.status = FollowStatus::Failed(e);
        self.release(ctx);
        self.status
    }

    /// The error for a failed plan: [`FollowError::CannotCentre`] for a `NoPath` right after a
    /// centring at the end gave up (the end was there, the player could not stand in it).
    fn plan_failed(&self, e: PlanError) -> FollowError {
        if e == PlanError::NoPath && self.centre_missed {
            FollowError::CannotCentre
        } else {
            FollowError::Plan(e)
        }
    }

    /// Forgets the ways the running search expected (a new search starts).
    fn forget_expected(&mut self) {
        self.expected.clear();
        self.expected_closest.clear();
    }

    /// Drops the plan in progress and everything walked or checked for it.
    fn drop_plan(&mut self) {
        self.planning = None;
        self.trial = None;
        self.trial_bans.clear();
        self.pending = None;
        self.forget_expected();
        self.anchor = None;
        self.fail_after = None;
    }

    /// Whether the player may walk while a plan is in progress.
    fn walking_allowed(&self) -> bool {
        self.cfg.walk_while_planning && self.cfg.verify
    }

    /// Ends the leg being walked at its step `k` (a plan goes on from there).
    fn cut_leg(&mut self, k: usize) {
        if let Some(c) = &mut self.ctrl {
            let steps = c.path().steps.len();
            c.end_at(k);
            self.path_changes += u64::from(c.path().steps.len() != steps);
            self.watch.truncate(c.path().steps.len() * WATCH_CELLS);
            self.provisional = true;
        }
    }

    /// Reads what the next plan may use from the hotbar: the best tools' break times (with
    /// digging and [`FollowConfig::tools`] on) and the blocks to build with (with placing on).
    fn refresh_kit<I: Io + ?Sized>(&mut self, ctx: &I, version: Version) {
        let cfg = self.pf.config();
        self.kit.dig = match &cfg.dig {
            Some(d) if self.cfg.tools => ctx.dig_ticks(version, d.max_hardness, &mut self.tools),
            _ => None,
        };
        self.kit.blocks = match cfg.place {
            Some(_) => ctx
                .build_slots(version, &self.cfg.throwaway)
                .map(|s| s.iter().sum()),
            None => None,
        };
    }

    /// Starts a plan from feet block `start` (the player's, or the end of the leg it walks).
    fn start_plan<I: Io + ?Sized>(&mut self, ctx: &I, version: Version, start: [i32; 3]) {
        let goal = self.goal.clone().expect("planning without a goal");
        self.plans += 1;
        self.stats.plans += 1;
        self.goal_loaded = Some(goal_loaded(&goal, ctx.world()));
        self.start_search(ctx, version, start, goal, None);
    }

    /// Starts a search from `start` to `goal` (a join search with `join`).
    fn start_search<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        version: Version,
        start: [i32; 3],
        goal: Goal,
        join: Option<Box<(Path, bool)>>,
    ) {
        self.plan_ticks = 0;
        self.trial = None;
        self.trial_bans.clear();
        self.pending = None;
        self.forget_expected();
        self.refresh_kit(ctx, version);
        let mut search = with_player(
            ctx,
            self.pf.search(version, start, goal, self.banned.clone()),
            &self.kit,
        );
        if join.is_none() {
            // A plan from where the player stands: its goal test at the start is the
            // arrival's (from the real feet).
            search = search.with_start_feet(ctx.observation().pos);
        }
        self.planning = Some(Planning::Search {
            search: Box::new(search),
            bans: HashSet::new(),
            attempt: 0,
            last: None,
            join,
        });
    }

    /// The finished `path` (its search exhausted or not) goes another way than the leg being
    /// walked: the leg ends after the move under way, and a small search looks for the way
    /// from there onto the path (the player walks on meanwhile). A path too long for that is
    /// planned anew from there.
    fn join<I: Io + ?Sized>(&mut self, ctx: &I, path: Path, exhausted: bool) {
        self.drop_plan();
        let Some(c) = &self.ctrl else {
            return;
        };
        let k = (c.reached() + 1).min(c.path().steps.len() - 1);
        let version = c.path().version;
        // Standing at the leg's end, whose floor is another one by now (a carpet laid, snow
        // fallen) than when the leg was planned: no path fits that end any more. Plan from
        // where the player stands.
        let end = &c.path().steps[k];
        if c.progress() == Progress::Arrived
            && path
                .steps
                .iter()
                .any(|s| s.pos == end.pos && !same_node(s, end))
        {
            self.ctrl = None;
            return;
        }
        self.cut_leg(k);
        let start = self.ctrl.as_ref().expect("checked above").path().steps[k].pos;
        log::debug!("pathfinder: the plan went another way than the walk, joining it");
        self.stats.joins += 1;
        let goal = Goal::AnyOf(
            path.steps
                .iter()
                .skip(1)
                .take(JOIN_NODES)
                .map(|s| Goal::Block(s.pos))
                .collect(),
        );
        self.start_search(ctx, version, start, goal, Some(Box::new((path, exhausted))));
    }

    /// While the search runs: offers the next part of the way it expects for the player to
    /// walk (checked in the simulation first, see [`Follower::trial`]): the moves its last two
    /// slices agree on (within a block), plain ones only ([`plain_move`]), joined onto the leg
    /// being walked when that is near its end (or from where the player stands). A finished
    /// path that goes another way is joined by a small search ([`Follower::join`]).
    fn propose<I: Io + ?Sized>(&mut self, ctx: &I, search: &Search) {
        // The moves both slices expect, within a block of each other (on open ground many
        // ways of the same cost differ only in the order of their straight and diagonal
        // moves): of the way to the node the search expands next, else of the way to the node
        // closest to the goal (steadier while the search floods a large area).
        let agreed = |exp: &Path, prev: &[[i32; 3]]| {
            let mut n = 1;
            while n < exp.steps.len()
                && prev.get(n).is_some_and(|q| {
                    let p = exp.steps[n].pos;
                    (p[0] - q[0]).abs() <= 1 && (p[1] - q[1]).abs() <= 1 && (p[2] - q[2]).abs() <= 1
                })
            {
                n += 1;
            }
            n
        };
        let (Some(next), Some(closest)) = (search.provisional(false), search.provisional(true))
        else {
            return;
        };
        let (n_next, n_closest) = (
            agreed(&next, &self.expected),
            agreed(&closest, &self.expected_closest),
        );
        self.expected = next.steps.iter().map(|s| s.pos).collect();
        self.expected_closest = closest.steps.iter().map(|s| s.pos).collect();
        // Only the nearer half of the agreed moves: the further ones change more often.
        let (n_next, n_closest) = (n_next.div_ceil(2), n_closest.div_ceil(2));
        if n_next > MIN_OFFER || n_closest <= n_next {
            self.offer(ctx, next, n_next);
        } else {
            self.offer(ctx, closest, n_closest);
        }
    }

    /// While the plan's path is being checked: offers the part of it the check has passed
    /// (see [`Follower::propose`]).
    fn propose_checked<I: Io + ?Sized>(&mut self, ctx: &I, sim: &Simulation) {
        let n = sim.report().reached + 1;
        self.offer(ctx, sim.path().clone(), n);
    }

    /// Offers the first `n` steps of `exp` (a path from the plan's start), as far as their
    /// moves are plain ([`plain_move`]) and not failed in a trial, joined onto the leg being
    /// walked when that is near its end (or from where the player stands): checked in the
    /// simulation first ([`Follower::trial`]).
    fn offer<I: Io + ?Sized>(&mut self, ctx: &I, exp: Path, n: usize) {
        if self.trial.is_some() || self.pending.is_some() || !self.held {
            return;
        }
        let (leg_left, leg) = match &self.ctrl {
            None => (0, None),
            Some(c) => {
                if !matches!(c.progress(), Progress::Moving | Progress::Arrived) {
                    return;
                }
                let left = c.path().steps.len() - 1 - c.reached();
                if left > EXTEND_AT {
                    return;
                }
                (left, Some(c))
            }
        };
        // Plain moves only, not failed in a trial.
        let n = n.min(exp.steps.len());
        let mut k = 1;
        while k < n
            && plain_move(&exp.steps[k - 1], &exp.steps[k])
            && !self
                .trial_bans
                .contains(&(exp.steps[k - 1].pos, exp.steps[k].pos))
        {
            k += 1;
        }
        let mut offer = exp;
        offer.steps.truncate(k);
        let leg_path = match leg {
            Some(c) => match splice(c.path(), c.reached(), &offer, under_way(c)) {
                Some(t) => t,
                None => return,
            },
            None => {
                let here = Pathfinder::start_block_in(
                    offer.version,
                    &world_of(ctx),
                    ctx.observation().pos,
                );
                if offer.steps[0].pos != here {
                    return;
                }
                offer
            }
        };
        let moves = leg_path.steps.len() - 1;
        if moves < leg_left + MIN_OFFER {
            return;
        }
        let mut leg_path = leg_path;
        leg_path.steps.truncate(leg_left + MAX_OFFER + 1);
        // The player waits at the leg's end for the plan: on a floor, not swimming, climbing
        // or under water (released there, it sinks or slides down).
        let (t, world) = (table(leg_path.version), world_of(ctx));
        let rests = |s: &crate::Step| {
            s.node == crate::moves::NodeKind::Ground
                && !(s.pos[1]..=s.pos[1] + 1).all(|y| {
                    class_at(t, &world, [s.pos[0], y, s.pos[2]]).is_some_and(|c| c.has(flag::WATER))
                })
        };
        while leg_path.steps.len() > leg_left + 1 && !leg_path.steps.last().is_some_and(rests) {
            leg_path.steps.pop();
        }
        if leg_path.steps.len() - 1 < leg_left + MIN_OFFER {
            return;
        }
        self.trial = Some(Box::new(new_sim(ctx, &leg_path, &self.cfg.controller)));
    }

    /// Runs the check of an offered leg ([`Follower::propose`]) for at most `time`: a leg the
    /// simulated player walks to its end is walked (on a tick the player stands, swims or
    /// climbs); a failed move is not offered again for this search.
    fn trial_step<I: Io + ?Sized>(&mut self, ctx: &I, time: Option<Duration>) {
        let budget = self.tick_budget;
        let Some(sim) = &mut self.trial else {
            return;
        };
        if !fits(sim, time, budget) {
            return;
        }
        let Some((outcome, reached)) = sim
            .step(&world_of(ctx), self.cfg.verify_ticks, time)
            .map(|r| (r.outcome, r.reached))
        else {
            return;
        };
        let sim = self.trial.take().expect("checked above");
        let path = sim.path();
        if outcome == SimOutcome::Arrived {
            self.pending = Some((path.clone(), false));
        } else {
            let k = (reached + 1).min(path.steps.len() - 1);
            if k > 0 {
                log::debug!(
                    "pathfinder: walk while planning: {outcome:?} on move {:?}",
                    (path.steps[k - 1].pos, path.steps[k].pos)
                );
                self.trial_bans
                    .insert((path.steps[k - 1].pos, path.steps[k].pos));
            }
        }
    }

    /// Plans the next leg of a partial path (the goal beyond the loaded terrain, or the node
    /// budget) from its end while the player walks its last moves, so it walks on without
    /// stopping there. Counted like a plan at the leg's end: against the replan budget unless
    /// the end is closer to the goal than any partial path's before.
    fn preplan<I: Io + ?Sized>(&mut self, ctx: &I) -> Result<(), FollowError> {
        let Some(c) = &self.ctrl else {
            return Ok(());
        };
        let path = c.path();
        let left = path.steps.len() - 1 - c.reached();
        if !self.walking_allowed()
            || self.provisional
            || self.unreachable
            || !path.partial
            || left > PREPLAN_AT
            || c.progress() != Progress::Moving
            || !self.held
            // A leg that digs, places or opens on its way ends with the checks of its end.
            || self.worked
            || path.steps[c.reached()..].iter().any(|s| {
                !s.dig.is_empty()
                    || s.place.is_some()
                    || matches!(
                        s.kind,
                        MoveKind::Door { .. } | MoveKind::DigDown | MoveKind::Pillar
                    )
            })
        {
            return Ok(());
        }
        let end = path.steps.last().expect("non-empty path").pos;
        let version = path.version;
        let goal = self.goal.as_ref().expect("following without a goal");
        let d = goal.distance(end);
        if d < self.partial_best - 0.5 {
            self.partial_best = d;
        } else {
            self.replans += 1;
            if self.replans > self.cfg.max_replans {
                return Err(FollowError::GaveUp);
            }
        }
        self.start_plan(ctx, version, end);
        Ok(())
    }

    /// Follows `path` from now on (a checked leg or the plan's final path), from the step of
    /// it the player has reached on the leg it walked.
    fn adopt<I: Io + ?Sized>(&mut self, ctx: &I, mut path: Path, last: bool) -> Result<(), Path> {
        // A path planned from inside a hazard: the planner's way out of it.
        let way_out = touches_hazard(table(path.version), &world_of(ctx), path.steps[0].target());
        if let Some(c) = &self.ctrl {
            let steps = &c.path().steps;
            let here = &steps[c.reached()];
            let i = path
                .steps
                .iter()
                .position(|s| same_node(s, here))
                .filter(|&i| {
                    // Under way to the leg's next step: the path has to go there too.
                    !under_way(c)
                        || matches!(
                            (path.steps.get(i + 1), steps.get(c.reached() + 1)),
                            (Some(a), Some(b)) if same_node(a, b)
                        )
                });
            let Some(i) = i else {
                // The player went on past the way the path joins: no longer fits.
                return Err(path);
            };
            if i > 0 {
                path.steps.drain(..i);
                let s0 = &mut path.steps[0];
                s0.kind = MoveKind::Start;
                s0.dig.clear();
                s0.place = None;
            }
        }
        // A leg from inside a hazard (the planner let it out of one): not stopped for it. Not
        // a first contact on this tick: a leg taken over mid-walk stays escaping only while
        // the one before it was, a new one only when it was planned from the hazard.
        let hit = touches_hazard(table(path.version), &world_of(ctx), ctx.observation().pos);
        self.leg_escaping = hit
            && if self.ctrl.is_some() {
                self.leg_escaping
            } else {
                way_out
            };
        let c =
            Controller::new(path, self.cfg.controller.clone()).with_dig_ticks(self.kit.dig.clone());
        self.watch = snapshot(&c, &world_of(ctx));
        self.recheck = self.plan_ticks > 1;
        self.ctrl = Some(c);
        self.path_changes += 1;
        self.settle = 0;
        self.settle_wait = 0;
        self.slid = false;
        self.provisional = !last;
        if last {
            self.centre_missed = false;
            self.confirm_wait = 0;
            self.leg_hurt = false;
            self.forget_expected();
            self.trial = None;
            self.trial_bans.clear();
        }
        Ok(())
    }

    /// This tick's share of the plan in progress (for at most `time`): the path once it is
    /// ready.
    fn work<I: Io + ?Sized>(&mut self, ctx: &I, time: Option<Duration>) -> Result<Work, PlanError> {
        self.plan_ticks += 1;
        self.stats.planning_ticks += 1;
        let t0 = Instant::now();
        let left = |budget: Option<Duration>| budget.map(|b| b.saturating_sub(t0.elapsed()));
        // No planning time left at all after the controller's share and the reserve (a time
        // budget no larger than those): the first slice of the tick runs anyway (a search
        // slice checks its clock every 64 nodes, a simulation runs its first tick), so the
        // plan still goes on.
        let starved = self.tick_budget.is_some_and(|b| b.is_zero());
        let mut more = false;
        loop {
            let first = starved && !std::mem::replace(&mut more, true);
            if !first
                && let Some(max) = time
                && t0.elapsed() >= max
            {
                return Ok(Work::Busy);
            }
            let Some(phase) = self.planning.take() else {
                return Ok(Work::Busy);
            };
            match phase {
                Planning::Search {
                    mut search,
                    bans,
                    attempt,
                    last,
                    join,
                } => {
                    let budget = Budget {
                        nodes: self.cfg.budget.nodes,
                        time: left(time),
                    };
                    let result = search.step(&world_of(ctx), budget);
                    let exhausted = search.exhausted();
                    let from = search.from();
                    if result.is_some() {
                        self.stats.expanded += search.expanded() as u64;
                        // Freed on a later tick (a large search takes milliseconds to free).
                        if search.expanded() >= SPENT_NODES {
                            self.spent = Some(search);
                        }
                    } else {
                        if self.walking_allowed() {
                            self.propose(ctx, &search);
                        }
                        self.planning = Some(Planning::Search {
                            search,
                            bans,
                            attempt,
                            last,
                            join,
                        });
                        return Ok(Work::Busy);
                    }
                    if let Some(j) = join {
                        // The way from the leg's end onto the finished path, then that path.
                        let (target, exhausted) = *j;
                        let joined = match result {
                            Some(Ok(c)) if !c.partial => {
                                let end = c.steps.last().expect("non-empty path");
                                target
                                    .steps
                                    .iter()
                                    .rposition(|s| same_node(s, end))
                                    .map(|i| {
                                        let mut q = c.clone();
                                        q.steps.extend_from_slice(&target.steps[i + 1..]);
                                        q.cost += target.cost;
                                        q.partial = target.partial;
                                        q
                                    })
                            }
                            _ => None,
                        };
                        match joined {
                            Some(path) => {
                                self.planning = Some(Planning::Found {
                                    path,
                                    bans: HashSet::new(),
                                    attempt: 0,
                                    exhausted,
                                });
                            }
                            None => {
                                // No way onto it nearby: plan anew from the leg's end.
                                self.start_plan(ctx, target.version, from);
                            }
                        }
                        continue;
                    }
                    match result {
                        None => return Ok(Work::Busy),
                        Some(Err(e)) => match last {
                            // A repair failed: follow the previous path after all.
                            Some((p, ex)) => return Ok(Work::Ready(self.ready(p, ex))),
                            None => return Err(e),
                        },
                        // A repair that no longer reaches the goal: the path before it, which
                        // does, after all.
                        Some(Ok(path))
                            if path.partial && last.as_ref().is_some_and(|(p, _)| !p.partial) =>
                        {
                            let (p, ex) = last.expect("checked above");
                            return Ok(Work::Ready(self.ready(p, ex)));
                        }
                        Some(Ok(path)) => {
                            if self.capped_without_progress(&path) {
                                log::debug!(
                                    "pathfinder: the node budget ran out again with nothing \
                                     closer, giving up"
                                );
                                return Err(PlanError::NoPath);
                            }
                            self.planning = Some(Planning::Found {
                                path,
                                bans,
                                attempt,
                                exhausted,
                            });
                        }
                    }
                }
                Planning::Found {
                    path,
                    bans,
                    attempt,
                    exhausted,
                } => {
                    // Joined onto the leg being walked (from a place the player holds, so the
                    // check starts where the follower will).
                    let path = match &self.ctrl {
                        None => path,
                        Some(_) if !self.held => {
                            self.planning = Some(Planning::Found {
                                path,
                                bans,
                                attempt,
                                exhausted,
                            });
                            return Ok(Work::Busy);
                        }
                        Some(c) => match splice(c.path(), c.reached(), &path, under_way(c)) {
                            Some(p) => p,
                            None => return Ok(Work::Diverged(path, exhausted)),
                        },
                    };
                    if !self.cfg.verify {
                        return Ok(Work::Ready(self.ready(path, exhausted)));
                    }
                    let sim = new_sim(ctx, &path, &self.cfg.controller);
                    self.planning = Some(Planning::Verify {
                        sim: Box::new(sim),
                        bans,
                        attempt,
                        exhausted,
                    });
                }
                Planning::Verify {
                    mut sim,
                    mut bans,
                    attempt,
                    exhausted,
                } => {
                    if !first && !fits(&sim, left(time), self.tick_budget) {
                        self.planning = Some(Planning::Verify {
                            sim,
                            bans,
                            attempt,
                            exhausted,
                        });
                        return Ok(Work::Busy);
                    }
                    let Some((outcome, reached)) = sim
                        .step(&world_of(ctx), self.cfg.verify_ticks, left(time))
                        .map(|r| (r.outcome, r.reached))
                    else {
                        if self.walking_allowed() {
                            self.propose_checked(ctx, &sim);
                        }
                        self.planning = Some(Planning::Verify {
                            sim,
                            bans,
                            attempt,
                            exhausted,
                        });
                        return Ok(Work::Busy);
                    };
                    let path = sim.path();
                    if outcome == SimOutcome::Arrived {
                        let path = path.clone();
                        return Ok(Work::Ready(self.ready(path, exhausted)));
                    }
                    // Plan around the move the simulation failed.
                    let k = (reached + 1).min(path.steps.len() - 1);
                    let m = (path.steps[k.saturating_sub(1)].pos, path.steps[k].pos);
                    log::debug!("pathfinder: simulation {outcome:?} on move {m:?}");
                    if k == 0 || attempt + 1 >= VERIFY_ATTEMPTS || !bans.insert(m) {
                        let path = path.clone();
                        return Ok(Work::Ready(self.ready(path, exhausted)));
                    }
                    let goal = self.goal.clone().expect("planning without a goal");
                    let mut all = self.banned.clone();
                    all.extend(bans.iter().copied());
                    let search = with_player(
                        ctx,
                        self.pf.search(path.version, path.steps[0].pos, goal, all),
                        &self.kit,
                    );
                    self.forget_expected();
                    self.planning = Some(Planning::Search {
                        search: Box::new(search),
                        bans,
                        attempt: attempt + 1,
                        last: Some((path.clone(), exhausted)),
                        join: None,
                    });
                }
            }
        }
    }

    /// Whether a block of the next [`WATCH_STEPS`] steps changed since the path was planned
    /// so that the planner no longer makes a move into or out of its step (a wall filled into
    /// the way, a gate shut, a floor dug away). Reads the blocks of [`watched`] per watched
    /// step (three for a plain walk); the moves are checked again only when one of them
    /// changed, or all of them once after a plan that took more than one tick (a block that
    /// changed after the search read it is in the snapshot already). Moves the follower
    /// changes blocks for itself (digs, places, doors) are left to the controller.
    /// Returns the step the first move no longer made starts from (the player may walk on up
    /// to it), `None` while the way ahead holds.
    fn path_broken<I: Io + ?Sized>(&mut self, ctx: &I) -> Option<usize> {
        let ctrl = self.ctrl.as_ref()?;
        let steps = &ctrl.path().steps;
        if self.world_replans >= MAX_WORLD_REPLANS || self.watch.len() != steps.len() * WATCH_CELLS
        {
            return None;
        }
        let version = ctrl.path().version;
        let t = table(version);
        let world = world_of(ctx);
        let (first, last) = (
            ctrl.reached(),
            (ctrl.reached() + 1 + WATCH_STEPS).min(steps.len()),
        );
        let recheck = std::mem::take(&mut self.recheck);
        let mut changed = [usize::MAX; WATCH_STEPS + 1];
        let mut n = 0;
        for k in first..last {
            let mut moved = recheck;
            let (cells, m) = watched(version, k.checked_sub(1).map(|j| &steps[j]), &steps[k]);
            for (i, p) in cells[..m].iter().enumerate() {
                let now = index_at(t, &world, *p);
                let seen = &mut self.watch[WATCH_CELLS * k + i];
                if now != *seen {
                    *seen = now;
                    moved = true;
                }
            }
            if moved && n < changed.len() {
                changed[n] = k;
                n += 1;
            }
        }
        if n == 0 {
            return None;
        }
        #[allow(unused_mut)]
        let mut cfg = self.pf.config().clone();
        #[cfg(ghast_modern)]
        if let Some(p) = ctx.modern_player() {
            crate::plan::Limits::of(p).apply(&mut cfg);
        }
        if let Some(l) = legacy_limits(ctx) {
            l.apply(&mut cfg);
        }
        let holds = |b: usize| {
            let Some(s) = steps.get(b) else {
                return true;
            };
            if b <= first {
                return true;
            }
            // Moves into or out of a block the follower changes itself (a door it opens on
            // the way, a dug or placed block) are left to the controller.
            let a = &steps[b - 1];
            !s.dig.is_empty()
                || s.place.is_some()
                || matches!(
                    s.kind,
                    MoveKind::Door { .. } | MoveKind::DigDown | MoveKind::Pillar
                )
                || matches!(
                    a.kind,
                    MoveKind::Door { .. } | MoveKind::DigDown | MoveKind::Pillar
                )
                || !a.dig.is_empty()
                || a.place.is_some()
                || move_holds(&cfg, version, &world, a, s)
        };
        // The step the first broken move starts from: the walk is good up to there.
        let anchor = changed[..n].iter().find_map(|&k| {
            if !holds(k) {
                Some(k - 1)
            } else if !holds(k + 1) {
                Some(k)
            } else {
                None
            }
        });
        if anchor.is_some() {
            log::debug!("pathfinder: a block on the path ahead changed, replanning");
        }
        anchor
    }

    /// Whether `path` comes from a search the node budget stopped ([`crate::Config::max_nodes`],
    /// goal in loaded terrain) that found no node closer to the goal than its start, while its
    /// start is the closest place any partial path has reached: another search from anywhere
    /// it could lead would only find this place again (an unreachable goal in terrain larger
    /// than the budget).
    fn capped_without_progress(&self, path: &Path) -> bool {
        if !path.partial || self.unreachable || self.goal_loaded != Some(true) {
            return false;
        }
        let Some(goal) = &self.goal else {
            return false;
        };
        let (Some(first), Some(last)) = (path.steps.first(), path.steps.last()) else {
            return false;
        };
        let start = goal.distance(first.pos);
        start <= self.partial_best + 0.5 && goal.distance(last.pos) >= start - 0.5
    }

    /// Updates [`Follower::top`] and returns the fall so far: on the tick the player lands (or
    /// reaches water or a ladder) the whole fall, then 0.
    fn track_fall<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> f64 {
        let [x, y, z] = obs.pos;
        let fall = (self.top - y).max(0.0);
        let held = obs.on_ground
            || ctx.version().is_some_and(|v| {
                class_at(
                    table(v),
                    &world_of(ctx),
                    [x.floor() as i32, y.floor() as i32, z.floor() as i32],
                )
                .is_some_and(|c| c.has(flag::WATER | flag::LAVA | flag::CLIMB))
            });
        if held || y > self.top {
            self.top = y;
        }
        self.held = held;
        if held && !obs.on_ground {
            // Water and ladders break the fall.
            return 0.0;
        }
        fall
    }

    /// Whether the player touches lava or a hazard block (see [`touches_hazard`]).
    /// Not while [`Follower::leg_escaping`].
    fn in_hazard<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> bool {
        let Some(c) = &self.ctrl else {
            return false;
        };
        let hit = touches_hazard(table(c.path().version), &world_of(ctx), obs.pos);
        if self.leg_escaping {
            // Out of the hazard the leg started in: from now on one counts again.
            self.leg_escaping = hit;
            return false;
        }
        hit
    }

    /// Records a server move (a teleport or an anticheat setback) during the current move:
    /// the second one on the same move bans it. `true` when it counts as a replan (a move
    /// banned, or [`MAX_LOOSE_SETBACKS`] server moves while no move was followed).
    fn count_setback(&mut self, to: [f64; 3]) -> bool {
        self.stats.setbacks += 1;
        // The controller counts a step reached as soon as the body's centre is in its block:
        // a setback to the previous step's block undoes the move into the step just reached.
        let back = Pathfinder::start_block(to);
        let m = self.ctrl.as_ref().and_then(|c| {
            let s = &c.path().steps;
            let k = c.reached();
            if k >= 1 && k < s.len() && s[k - 1].pos == back {
                Some((s[k - 1].pos, s[k].pos))
            } else {
                c.current_move()
            }
        });
        match m {
            Some(m) => {
                let n = self.setbacks.entry(m).or_insert(0);
                *n += 1;
                if *n >= MAX_SETBACKS {
                    log::debug!("pathfinder: set back {n} times on move {m:?}, avoiding it");
                    self.setbacks.remove(&m);
                    self.banned.insert(m);
                    return true;
                }
                false
            }
            None => {
                self.loose_setbacks += 1;
                if self.loose_setbacks >= MAX_LOOSE_SETBACKS {
                    self.loose_setbacks = 0;
                    return true;
                }
                false
            }
        }
    }

    fn ready(&mut self, path: Path, exhausted: bool) -> Path {
        // An exhausted search knows every block reachable through the loaded terrain: if the
        // goal lies in loaded terrain too, its partial path is as close as one gets.
        self.unreachable = path.partial && exhausted && self.goal_loaded.unwrap_or(false);
        self.stats.steps += path.steps.len() as u32;
        self.stats.partial_paths += u32::from(path.partial);
        log::debug!(
            "pathfinder: {} steps, cost {:.0} ticks, {} nodes{}, planned in {} ticks",
            path.steps.len(),
            path.cost,
            path.expanded,
            if self.unreachable {
                ", partial (goal unreachable)"
            } else if path.partial {
                ", partial"
            } else {
                ""
            },
            self.plan_ticks
        );
        self.planning = None;
        path
    }

    /// One tick: plans when needed, then aims and sets the keys (and digs / places). Returns
    /// the status after this tick.
    pub fn tick(&mut self, ctx: &mut TickContext<'_>) -> FollowStatus {
        self.step(ctx)
    }

    /// [`Follower::tick`] over any [`Io`].
    pub(crate) fn step<I: Io + ?Sized>(&mut self, ctx: &mut I) -> FollowStatus {
        let status = self.step_inner(ctx);
        #[cfg(test)]
        ctx.stepped(self, status);
        status
    }

    #[inline]
    fn step_inner<I: Io + ?Sized>(&mut self, ctx: &mut I) -> FollowStatus {
        if self.paused
            && self.goal.is_some()
            && matches!(self.status, FollowStatus::Moving)
            && (ctx.is_dead() || ctx.respawned())
        {
            // The controls belong to someone else: nothing is released.
            self.status = FollowStatus::Failed(FollowError::Interrupted);
        }
        if self.paused || self.goal.is_none() || !matches!(self.status, FollowStatus::Moving) {
            // Idle: free the last large search (an unreachable goal's), a part per tick.
            if let Some(s) = &mut self.spent
                && s.free_part()
            {
                self.spent = None;
            }
            return self.status;
        }
        self.ticks = self.ticks.wrapping_add(1);
        self.watch_digs(ctx);
        if ctx.pushed() || ctx.hurt() {
            self.last_push = Some(self.ticks);
        }
        let tick0 = Instant::now();
        self.standing = false;
        if ctx.is_dead() || ctx.respawned() {
            // The goal was set in this life and dimension: never walk on to its coordinates
            // in another one.
            return self.fail(ctx, FollowError::Interrupted);
        }
        if let Some(busy) = ctx.busy() {
            // In a vehicle, asleep or in a container window: stand with the keys released
            // and the timers stopped, go on once it ends; a ride (or the server) moves the
            // player, so the way is planned again from where it is then.
            self.ticks = self.ticks.wrapping_sub(1);
            self.release(ctx);
            self.busy_ticks += 1;
            if self.busy_ticks == 1 {
                log::debug!("follower: busy ({busy:?}), waiting");
            }
            if busy == Busy::Vehicle || ctx.moved_by_server() {
                self.ctrl = None;
                self.drop_plan();
                self.top = f64::NEG_INFINITY;
            }
            if self.cfg.max_busy_ticks.is_some_and(|m| self.busy_ticks > m) {
                return self.fail(ctx, FollowError::Busy);
            }
            return self.status;
        }
        self.busy_ticks = 0;
        if ctx.moved_by_server() {
            let counted = self.count_setback(ctx.observation().pos);
            self.ctrl = None;
            self.drop_plan();
            self.top = f64::NEG_INFINITY;
            if counted {
                self.replans += 1;
                if self.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
            }
        }
        let obs = ctx.observation();
        // The fall counts only for a leg that was under way (not one planned this tick).
        let fall = self.track_fall(ctx, &obs);
        let under_way = self.ctrl.is_some();
        let fall = if under_way { fall } else { 0.0 };
        if self.braking && !self.braked && !under_way && obs.on_ground {
            // Standing for a plan: stop planning too.
            self.braked = true;
            self.drop_plan();
        }
        if self.braked {
            self.hold_brake(ctx, &obs);
            return self.status;
        }
        if self.planning.is_none() && self.pending.is_none() && self.fail_after.is_none() {
            if let Some(c) = &self.ctrl {
                let version = c.path().version;
                if let Some(k) = self.anchor.take() {
                    // Plan on from the end of the leg (a retarget).
                    let start = c.path().steps[k.min(c.path().steps.len() - 1)].pos;
                    self.start_plan(ctx, version, start);
                } else if let Err(e) = self.preplan(ctx) {
                    return self.fail(ctx, e);
                }
            } else {
                let Some(version) = ctx.version() else {
                    return self.fail(ctx, FollowError::UnsupportedVersion);
                };
                if !self.held && self.air_wait < MAX_AIR_WAIT {
                    // In the air (fell, knocked back, set back): a plan from here would start
                    // as if standing in a block the player only passes through. Wait for the
                    // landing (or water, a ladder).
                    self.air_wait += 1;
                    self.release(ctx);
                    return self.status;
                }
                self.air_wait = 0;
                let start = Pathfinder::start_block_in(version, &world_of(ctx), obs.pos);
                self.start_plan(ctx, version, start);
            }
        }
        if self.planning.is_some() || self.trial.is_some() {
            // The controller's share of the tick stays off the planning budget, and so does
            // the last stretch of a search slice (the clock is read every 64 nodes) and the
            // offer of a part of the way to walk after it.
            let reserve = if self.walking_allowed() {
                SLICE_RESERVE
            } else {
                Duration::ZERO
            };
            // A player standing for the plan drives no controller this tick (its cost from
            // the last walking tick no longer counts).
            let ctrl_cost = if self.ctrl.is_some() {
                self.ctrl_cost
            } else {
                Duration::ZERO
            };
            let budget = self
                .cfg
                .budget
                .time
                .map(|b| b.saturating_sub(ctrl_cost + reserve));
            self.tick_budget = budget;
            let left = || budget.map(|b| b.saturating_sub(tick0.elapsed()));
            self.trial_step(ctx, left());
            if self.planning.is_some() {
                match self.work(ctx, left()) {
                    Ok(Work::Busy) => {}
                    Ok(Work::Ready(p)) => {
                        self.trial = None;
                        self.pending = Some((p, true));
                    }
                    Ok(Work::Diverged(p, exhausted)) => self.join(ctx, p, exhausted),
                    // Mid-jump (or in the air): the move is finished first.
                    Err(e) if self.committed() => {
                        self.planning = None;
                        self.fail_after = Some(self.plan_failed(e));
                    }
                    Err(e) => {
                        let e = self.plan_failed(e);
                        return self.fail(ctx, e);
                    }
                }
            }
            // A leg offered this tick.
            self.trial_step(ctx, left());
        }
        if self.fail_after.is_some() && !self.committed() {
            let e = self.fail_after.take().expect("checked above");
            return self.fail(ctx, e);
        }
        // A checked path replaces the leg being walked where the player holds its place.
        if let Some((p, last)) = self.pending.take() {
            if self.ctrl.is_some() && !self.held {
                self.pending = Some((p, last));
            } else if let Err(p) = self.adopt(ctx, p, last)
                && last
            {
                // The player walked on past where the path joins its leg: join it again.
                let exhausted = self.unreachable;
                self.join(ctx, p, exhausted);
            }
        }
        if self.ctrl.is_none() {
            // Still planning: stand still; the movement packet goes out as usual.
            self.standing = true;
            self.stats.standing_ticks += 1;
            self.release(ctx);
            return self.status;
        }
        self.leg_hurt |= ctx.hurt();
        // The fall allowed: the planned drop of the move under way (a dive into deep water
        // may be far deeper than `max_fall`), at least `max_fall`; an unplanned fall is caught.
        let planned = self.ctrl.as_ref().map_or(0.0, |c| {
            let (s, r) = (&c.path().steps, c.reached());
            s.get(r + 1).map_or(0.0, |n| s[r].feet_y - n.feet_y)
        });
        let max_fall = self.pf.config().max_fall.max(planned);
        if fall > max_fall + FALL_MARGIN || self.in_hazard(ctx, &obs) {
            // Off the plan into danger: stop pushing on, avoid the move, plan again.
            let m = self.ctrl.as_ref().and_then(Controller::current_move);
            log::debug!("pathfinder: hazard on move {m:?} (fell {fall:.2}), replanning");
            if let Some(m) = m {
                self.banned.insert(m);
            }
            self.stats.hazards += 1;
            self.ctrl = None;
            self.drop_plan();
            self.replans += 1;
            self.release(ctx);
            if self.replans > self.cfg.max_replans {
                return self.fail(ctx, FollowError::GaveUp);
            }
            return self.status;
        }
        // Watched on the ground and while swimming or climbing (a replan there starts from a
        // place the player holds); not in mid-air, and from the tick after the snapshot.
        if under_way
            && self.held
            && let Some(k) = self.path_broken(ctx)
        {
            // A block on the way ahead changed: plan again before running into it, from the
            // end of the move under way if the way still leads there, else from here.
            self.world_replans += 1;
            let committed = self.committed();
            self.drop_plan();
            let c = self.ctrl.as_ref().expect("under way");
            let reached = c.reached();
            // A dig, place or door move under way is not finished first: its step stands in a
            // block that is not open yet, no plan could start there.
            let plain = plain_from(c.path(), reached);
            if ((self.walking_allowed() && plain) || committed) && k > reached {
                // The move under way is finished (not the whole way up to the change: the new
                // path may turn off well before it; a gap jump or a deep drop under way is
                // finished even when walking while planning is off).
                let k = k.min(reached + 1);
                self.cut_leg(k);
                let c = self.ctrl.as_ref().expect("under way");
                let (version, start) = (c.path().version, c.path().steps[k].pos);
                self.start_plan(ctx, version, start);
            } else {
                self.ctrl = None;
                self.release(ctx);
                return self.status;
            }
        }
        if self.braking
            && obs.on_ground
            && !self.committed()
            && !self.digging
            && self.place_wait == 0
            && self
                .ctrl
                .as_ref()
                .is_some_and(|c| c.progress() != Progress::Working)
        {
            // A moment to stop at: hold the player here; the way is planned again after it.
            self.braked = true;
            self.ctrl = None;
            self.drop_plan();
            self.dig_at = None;
            self.hold_brake(ctx, &obs);
            return self.status;
        }
        let t_ctrl = Instant::now();
        let ctrl = self.ctrl.as_mut().expect("planned above");
        #[cfg(ghast_modern)]
        if let Some(p) = ctx.modern_player() {
            ctrl.set_modern_player(p);
        }
        ctx.legacy_live(ctrl.live_mut());
        let (yaw, pitch) = ctrl.aim(&obs, &world_of(ctx));
        let done = matches!(
            ctrl.progress(),
            Progress::Arrived | Progress::Stuck | Progress::OffPath
        );
        let steer = self.cfg.movement_only && !ctrl.needs_look();
        self.aimed = !done && !steer;
        if self.aimed {
            ctx.set_aim(yaw, pitch);
        }
        let look = ctx.planned_look();
        let cmd = if steer {
            // The keys for the wanted look, pressed relative to the behaviour's look.
            let mut cmd = ctrl.keys(&obs, (yaw, look.1), &world_of(ctx));
            cmd.keys = ctrl.steer_keys(&obs, cmd.keys, look, &world_of(ctx));
            ctrl.pressed(&obs, look, cmd.keys, &world_of(ctx));
            cmd
        } else {
            ctrl.keys(&obs, look, &world_of(ctx))
        };
        self.ctrl_cost = t_ctrl.elapsed();
        let ctrl_version = ctrl.path().version;
        match ctrl.progress() {
            Progress::Arrived
                if self.provisional
                    || self.planning.is_some()
                    || self.trial.is_some()
                    || self.pending.is_some() =>
            {
                // The end of a leg walked while planning: wait there for the plan.
                if self.planning.is_none() && self.trial.is_none() && self.pending.is_none() {
                    // Nothing planned on from here (cannot happen): plan from here.
                    self.ctrl = None;
                }
                self.standing = true;
                self.stats.standing_ticks += 1;
                self.release(ctx);
                return self.status;
            }
            Progress::Arrived => {
                if self.worked {
                    // The end may stand on the client's prediction of its own digs / places:
                    // wait for the server's answer, then check it kept them.
                    if ctx.predictions_pending() && self.confirm_wait < MAX_CONFIRM_TICKS {
                        self.confirm_wait += 1;
                        self.release(ctx);
                        return self.status;
                    }
                    if !ctrl.end_holds(&obs, &world_of(ctx)) {
                        log::debug!("pathfinder: the server undid a dig / place, replanning");
                        self.worked = false;
                        self.ctrl = None;
                        self.replans += 1;
                        self.release(ctx);
                        if self.replans > self.cfg.max_replans {
                            return self.fail(ctx, FollowError::GaveUp);
                        }
                        return self.status;
                    }
                }
                if self.leg_hurt {
                    // Hurt on the way: the end may not be where it seems (knocked off, fell);
                    // check with a fresh plan from here before reporting arrival.
                    log::debug!("pathfinder: hurt during the leg, planning again");
                    self.leg_hurt = false;
                    self.ctrl = None;
                    self.release(ctx);
                    return self.status;
                }
                let path = ctrl.path();
                let goal = self.goal.as_ref().expect("following without a goal");
                // Arrival needs the block in sight and range from where the player really
                // stands. Judged from the standing eyes: the planner's, and the player's once
                // `release` stands it up (so a live pose still sneaking after a centring tap
                // cannot make the planner and the follower disagree and replan the same path
                // again and again). The live, lower eyes count only where the player cannot
                // stand up: a ceiling too low for the standing box keeps it crouched with the
                // keys released (1.14+).
                let end = path.steps.last().expect("non-empty path");
                let live = ctx.eye_height();
                let stays_crouched = live < crate::sight::EYE_HEIGHT - 1e-9
                    && ceiling_crouches(path.version)
                    && !standing_fits(table(path.version), &world_of(ctx), obs.pos);
                let from = |p: [i32; 3], feet: [f64; 3]| {
                    let sees =
                        |eye: f64| goal.reached_at(p, feet, eye, path.version, &world_of(ctx));
                    sees(crate::sight::EYE_HEIGHT) || (stays_crouched && sees(live))
                };
                // Every goal is judged where the player stands once a slide out of it was
                // braked for (below); a `Reach` always.
                let (miss, centre_sees) = if !path.partial && (goal.needs_world() || self.slid) {
                    let here = from(Pathfinder::start_block(obs.pos), obs.pos);
                    // The search judged the end of a path with moves at its block's centre;
                    // the controller stops anywhere within its stop tolerance of it.
                    (
                        !here,
                        !here && path.steps.len() > 1 && from(end.pos, end.target()),
                    )
                } else {
                    (false, false)
                };
                if !miss
                    && !path.partial
                    && self.settle_wait < MAX_REST_TICKS
                    && !(obs.on_ground && obs.vel[0].hypot(obs.vel[2]) < REST_SPEED)
                    && from(Pathfinder::start_block(obs.pos), obs.pos)
                    && ctrl
                        .coast_rest(&obs, look, &world_of(ctx), Keys::NONE)
                        .is_some_and(|r| !from(Pathfinder::start_block(r), r))
                {
                    // In the goal but still moving, and coasting from here would carry the
                    // player out of it (ice, blue ice): not arrived yet. Brake against the
                    // motion (sneaking, when that is enough or overshoots less) and judge again
                    // next tick; once out of the goal at rest, the centring or a new plan takes
                    // over. Where the coast ends in the goal (every ordinary floor), arrival is
                    // reported at once, as before.
                    self.slid = true;
                    self.settle_wait += 1;
                    let full = Controller::brake_keys(&obs, look);
                    let soft = Keys {
                        sneak: true,
                        ..full
                    };
                    let w = world_of(ctx);
                    let rest = |k: Keys| ctrl.coast_rest(&obs, look, &w, k);
                    let (rs, rf) = (rest(soft), rest(full));
                    let holds = |r: Option<[f64; 3]>| {
                        r.is_some_and(|r| from(Pathfinder::start_block(r), r))
                    };
                    let near = |r: Option<[f64; 3]>| {
                        r.map_or(f64::INFINITY, |r| {
                            (r[0] - obs.pos[0]).hypot(r[2] - obs.pos[2])
                        })
                    };
                    let keys = if holds(rs) || (!holds(rf) && near(rs) <= near(rf)) {
                        soft
                    } else {
                        full
                    };
                    ctrl.pressed(&obs, look, keys, &world_of(ctx));
                    ctx.set_keys(keys);
                    return self.status;
                }
                if centre_sees
                    && self.settle < MAX_SETTLE_TICKS
                    && self.settle_wait < MAX_REST_TICKS
                    && let Some(keys) = ctrl.centre_end(&obs, look, &world_of(ctx))
                {
                    // In sight from the end's centre, where the planner judged it: get there
                    // (key taps from rest) before reporting arrival. Only the taps count
                    // against their budget: on ice, coming to rest takes longer than a tap.
                    if keys == Keys::NONE {
                        self.settle_wait += 1;
                    } else {
                        self.settle += 1;
                        self.settle_wait = 0;
                    }
                    ctrl.pressed(&obs, look, keys, &world_of(ctx));
                    ctx.set_keys(keys);
                    return self.status;
                }
                let path = ctrl.path();
                if miss {
                    // At the end, but the block to reach is out of sight from where the
                    // player stands (a block in the way now, a push, a centre the taps did
                    // not get near enough), or the player slid out of the goal: plan again
                    // from here.
                    log::debug!("pathfinder: the goal fails where the player stands, replanning");
                    // The centring gave up where the end's centre would do: a replan that finds
                    // no other end says so ([`FollowError::CannotCentre`]).
                    self.centre_missed = centre_sees;
                    self.ctrl = None;
                    self.replans += 1;
                    self.release(ctx);
                    if self.replans > self.cfg.max_replans {
                        return self.fail(ctx, FollowError::GaveUp);
                    }
                    return self.status;
                }
                if !path.partial {
                    self.release(ctx);
                    self.status = FollowStatus::Arrived;
                    return self.status;
                }
                if self.unreachable {
                    // As close as it gets: no path exists through the loaded terrain.
                    return self.fail(ctx, FollowError::Plan(PlanError::NoPath));
                }
                // The end of a partial path: plan the rest from here. Count it against the
                // replan budget unless it got closer to the goal than any partial path before.
                let goal = self.goal.as_ref().expect("following without a goal");
                let d = path
                    .steps
                    .last()
                    .map_or(f64::INFINITY, |s| goal.distance(s.pos));
                if d < self.partial_best - 0.5 {
                    self.partial_best = d;
                } else {
                    self.replans += 1;
                }
                self.ctrl = None;
                self.release(ctx);
                if self.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
                return self.status;
            }
            Progress::Stuck | Progress::OffPath => {
                // Pushed or hurt shortly before (knockback, an explosion, water, a piston):
                // the move may be fine; it is avoided only when it fails again.
                let excused = self
                    .last_push
                    .is_some_and(|t| self.ticks.wrapping_sub(t) <= PUSH_GRACE);
                if let Some(m) = ctrl.current_move() {
                    log::debug!(
                        "pathfinder: {:?} on move {m:?}{}, replanning",
                        ctrl.progress(),
                        if excused { " after a push" } else { "" }
                    );
                    let n = self.fails.entry(m).or_insert(0);
                    *n += 1;
                    if !excused || *n >= 2 {
                        self.banned.insert(m);
                    }
                }
                self.ctrl = None;
                self.drop_plan();
                if excused && self.stats.pushed_replans < MAX_PUSHED_REPLANS {
                    self.stats.pushed_replans += 1;
                } else {
                    self.replans += 1;
                }
                self.release(ctx);
                if self.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
                return self.status;
            }
            Progress::Moving | Progress::Working => {}
        }
        ctx.set_keys(cmd.keys);
        // Walking ticks have time to spare: free the last large search here, a part per tick.
        if under_way
            && self.planning.is_none()
            && let Some(s) = &mut self.spent
            && s.free_part()
        {
            self.spent = None;
        }
        if let Some(d) = cmd.dig {
            // Broken twice already (counted by `watch_digs`) and wanted again: the server
            // keeps putting it back.
            if self.undone.get(&d).is_some_and(|&n| n >= MAX_WORK_TRIES) {
                return self.refused_work(ctx, "dig", d);
            }
            // A new dig (not one under way): the best tool first, the dig from the next tick
            // (the slot packet goes before this tick's movement packet, like a hotbar key).
            let held = ctx.left_button();
            let fresh = self.dig_at != Some(d) || !held;
            // Nothing is being dug while the hit delay runs: a held button may stay held
            // (it counts the delay down like a player's, whatever block the crosshair is on).
            let waiting = held && ctx.hit_delay() > 0;
            let tools = self.cfg.tools && self.pf.config().dig.is_some();
            if fresh && !ctx.may_dig(d, tools) {
                return self.refused_work(ctx, "dig", d);
            }
            let switch = if fresh && tools {
                ctx.dig_slot(d).filter(|&k| k != ctx.held_slot())
            } else {
                None
            };
            if let Some(k) = switch {
                ctx.select_slot(k);
                ctx.set_left_button(waiting);
                self.dig_at = None;
            } else if fresh && !held && self.dig_rest > 0 {
                // A press now would start this block sooner after the last one than a held
                // button would: wait.
                self.dig_at = None;
            } else {
                let on = ctx.targets(d);
                ctx.set_left_button(on || waiting);
                if on && self.dig_at != Some(d) {
                    self.dig_under_falling =
                        class_at(table(ctrl_version), &world_of(ctx), [d[0], d[1] + 1, d[2]])
                            .is_some_and(|c| c.has(flag::FALLING));
                }
                self.dig_at = on.then_some(d);
                self.worked |= on;
            }
            self.digging = true;
        } else if self.digging {
            ctx.set_left_button(false);
            self.digging = false;
            self.dig_at = None;
        }
        if let Some(p) = cmd.place {
            let slots = ctx.build_slots(ctrl_version, &self.cfg.throwaway);
            let held = usize::from(ctx.held_slot());
            let ready = slots.is_none_or(|s| s[held] > 0);
            if !ready {
                // Something else is held: the next slot with blocks, placed from the next tick;
                // none left: plan again without placing.
                match slots.and_then(|s| s.iter().position(|&n| n > 0)) {
                    Some(k) => ctx.select_slot(k as u8),
                    None => {
                        log::debug!("pathfinder: no blocks left to place, replanning");
                        self.ctrl = None;
                        self.drop_plan();
                        self.replans += 1;
                        self.release(ctx);
                        if self.replans > self.cfg.max_replans {
                            return self.fail(ctx, FollowError::GaveUp);
                        }
                        return self.status;
                    }
                }
            } else if self.place_wait > 0 {
                self.place_wait -= 1;
            } else if self
                .undone
                .get(&p.pos)
                .is_some_and(|&n| n >= MAX_WORK_TRIES)
            {
                // Sent twice already (this path or an earlier one), and the block is not there.
                return self.refused_work(ctx, "place", p.pos);
            } else if ctx.place_against(p.against, p.face()) {
                self.place_wait = 10;
                self.worked = true;
                *self.undone.entry(p.pos).or_insert(0) += 1;
            }
        } else if let Some(b) = cmd.interact {
            // A second click would close the door again: wait for the server's answer.
            if self.place_wait > 0 {
                self.place_wait -= 1;
            } else if ctx.activate(b) {
                self.place_wait = 20;
                self.worked = true;
            }
        } else {
            self.place_wait = 0;
        }
        self.status
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
pub(crate) mod tests {
    //! The follower driven tick by tick in the physics (a simulated client): mazes, unreachable
    //! goals, gap jumps.

    use std::time::{Duration, Instant};

    use ghast_physics::Keys;

    use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
    use crate::physics::{Observation, P12, P16, P18, P26, P262, Physics, SourceView};
    use crate::plan::{Config, Pathfinder, PlanError};
    use crate::sim::Turner;
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// The world as the simulated client sees it: the test's world plus the blocks the player
    /// dug, placed or clicked (doors).
    pub(crate) struct Overlay<'w, W> {
        base: &'w W,
        pub(crate) set: std::collections::HashMap<[i32; 3], u32>,
    }

    impl<W: BlockSource> BlockSource for Overlay<'_, W> {
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            match self.set.get(&[x, y, z]) {
                Some(&r) => Some(r),
                None => self.base.raw_block(x, y, z),
            }
        }

        fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
            self.base.is_column_loaded(cx, cz)
        }

        fn build_height(&self) -> Option<(i32, i32)> {
            self.base.build_height()
        }

        fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
            self.base.world_border()
        }
    }

    /// Block changes: positions and raw states.
    pub(crate) type BlockChanges = Vec<([i32; 3], u32)>;

    /// A dig the client predicted, waiting for the server's answer in [`SimIo`].
    struct Predicted {
        /// Ticks until the answer.
        left: u32,
        pos: [i32; 3],
        /// The block before the dig.
        before: u32,
        /// The player's position at the dig.
        at: [f64; 3],
        /// The server refuses the dig.
        refused: bool,
    }

    thread_local! {
        /// [`Digest`]s made on this thread (the test harness runs each test on its own).
        static DIGESTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// A running hash of everything the follower does to one [`SimIo`], what comes of it and
    /// what the follower reports: the same before and after a change that must not alter
    /// behaviour. Recorded only when the environment variable `GHAST_FOLLOWER_DIGEST` names a
    /// file; dropped, it appends the line `<test> <number within the test> <ticks> <hash>`.
    /// The name is the thread's, so the tests must not run with `--test-threads=1` (the
    /// harness then runs them all on the main thread).
    struct Digest {
        file: Option<std::ffi::OsString>,
        number: u32,
        ticks: u32,
        hash: u64,
    }

    impl Digest {
        fn new() -> Digest {
            Digest {
                file: std::env::var_os("GHAST_FOLLOWER_DIGEST"),
                number: DIGESTS.replace(DIGESTS.get() + 1),
                ticks: 0,
                hash: 0xcbf2_9ce4_8422_2325,
            }
        }

        fn mix(&mut self, x: u64) {
            self.hash = (self.hash ^ x)
                .wrapping_mul(0x100_0000_01b3)
                .rotate_left(23);
        }
    }

    /// For the types that derive [`std::hash::Hash`].
    impl std::hash::Hasher for Digest {
        fn finish(&self) -> u64 {
            self.hash
        }

        fn write(&mut self, bytes: &[u8]) {
            for c in bytes.chunks(8) {
                let mut b = [0; 8];
                b[..c.len()].copy_from_slice(c);
                self.mix(u64::from_le_bytes(b));
            }
        }
    }

    impl Drop for Digest {
        fn drop(&mut self) {
            use std::io::Write;
            let Some(file) = &self.file else {
                return;
            };
            let thread = std::thread::current();
            let line = format!(
                "{} {} {} {:016x}\n",
                thread.name().unwrap_or("?"),
                self.number,
                self.ticks,
                self.hash
            );
            // One write per line: tests run in parallel. A failure must not panic in a drop.
            let done = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .and_then(|mut f| f.write_all(line.as_bytes()));
            if let Err(e) = done {
                eprintln!("follower digest: {e}");
            }
        }
    }

    /// A simulated client: the player in `ghast-physics`, turning in whole mouse counts. Digs,
    /// places and clicks go through a crosshair ray from the pose of the previous tick (the
    /// one the server has), within 4.5 blocks, like the real client: a dig breaks the block
    /// after `5 + 30 × hardness` ticks, a place or a door click takes effect two ticks after it
    /// was sent (the server's answer).
    pub(crate) struct SimIo<'w, P: Physics, W: BlockSource> {
        pub(crate) world: Overlay<'w, W>,
        pub(crate) state: P::State,
        turner: Turner,
        aim: (f32, f32),
        pub(crate) keys: Keys,
        left: bool,
        digging: Option<([i32; 3], u32)>,
        /// Block changes on their way from the server: (ticks left, position, raw).
        pending: Vec<(u32, [i32; 3], u32)>,
        /// Ticks from a dig until the server answers the client's prediction of it (26.x
        /// `block_changed_ack`); 0: the client keeps no predictions (the default).
        pub(crate) ack_delay: u32,
        /// The digs (counted from 1) the server refuses: the answer puts the block back and,
        /// when it would hold the player, moves the player back to where it was dug from.
        pub(crate) refuse: Vec<u32>,
        /// A protected region: digs of these blocks are always refused (as [`SimIo::refuse`]),
        /// places into these cells are sent but nothing appears.
        pub(crate) protected: Vec<[i32; 3]>,
        /// Blocks the client may not dig (adventure mode): a dig on them makes no progress.
        pub(crate) forbidden: Vec<[i32; 3]>,
        /// After the dig numbered `.0`, the server teleports the player to `.2` `.1` ticks
        /// later.
        pub(crate) teleport: Option<(u32, u32, [f64; 3])>,
        /// Digs that broke a block.
        pub(crate) digs: u32,
        /// Predictions waiting for their answer.
        predicted: Vec<Predicted>,
        /// A teleport on its way: (ticks left, position).
        teleport_due: Option<(u32, [f64; 3])>,
        /// The server moved the player in the last [`SimIo::advance`].
        moved: bool,
        /// Places and clicks sent.
        pub(crate) places: u32,
        /// Places asked for while the new block's cell overlapped the player's box (a
        /// client's placed-block prediction would not apply; vanilla refuses them).
        pub(crate) overlapping: u32,
        pub(crate) clicks: u32,
        /// An anticheat that sets the player back to where it was whenever it makes this move
        /// (`from`, `to` feet blocks).
        pub(crate) setback_on: Option<([i32; 3], [i32; 3])>,
        /// Setbacks sent.
        pub(crate) setbacks: u32,
        /// A trap: once the player's feet block is `.0`, the blocks `.1` change at once (too
        /// late for any watching).
        pub(crate) trap: Option<([i32; 3], BlockChanges)>,
        /// Ticks ([`SimIo::advance`] calls, from 1) after which the player is hurt by
        /// something else (an attack).
        pub(crate) hurt_at: Vec<u32>,
        /// Hurt in the last [`SimIo::advance`]: a landing after a fall of more than 3, lava or
        /// a hazard block in the box, or [`SimIo::hurt_at`].
        hurt: bool,
        /// Ticks the player was hurt.
        pub(crate) hurts: u32,
        /// [`SimIo::advance`] calls.
        pub(crate) ticks: u32,
        /// Pushes (knockback): before the tick numbered `.0` (from 1) the velocity `.1` is
        /// added.
        pub(crate) push_at: Vec<(u32, [f64; 3])>,
        /// Pushed in the last [`SimIo::advance`].
        pushed: bool,
        /// The food level the client shows ([`SimIo::set_food`]).
        food: i32,
        /// The player is dead.
        pub(crate) dead: bool,
        /// The server moves of [`SimIo::teleport_in`] are respawns (or dimension changes).
        pub(crate) respawns: bool,
        /// A hotbar (`None`: the follower sees no items; digs take `5 + 30 × hardness` ticks
        /// and places put stone, as before items were modelled).
        pub(crate) kit: Option<SimKit>,
        /// The follower is not told the live player's effects and movement speed on 1.8 – 1.16
        /// ([`Io::legacy_live`] stores nothing: a client before it was).
        pub(crate) hide_live: bool,
        /// The air supply ([`Io::air_supply`]).
        pub(crate) air: i32,
        /// Water breathing ([`Io::breathes_under_water`]): the air stays.
        pub(crate) breathing: bool,
        /// The follower is not told the air (a client before it was).
        pub(crate) hide_air: bool,
        /// Drowning hurts (the air 20 ticks past 0).
        pub(crate) drowned: u32,
        /// The client's hit delay: 5 after a block broke under the held button, counted down
        /// by the held ticks on a block; a held button starts no dig while it runs, a press
        /// does (and its held ticks count it down before the dig makes progress).
        hit_delay: u32,
        /// The left button was held last tick (a press is a click).
        left_was: bool,
        /// The tick ([`SimIo::ticks`]) of the last block that broke under the held button.
        last_finish: Option<u32>,
        /// Dig starts (a press, or the held button on a new block).
        pub(crate) starts: u32,
        /// Dig starts sooner after the last finish than a held button allows (six ticks).
        pub(crate) early_starts: u32,
        /// Ticks a refused dig's block takes to come back (default 3; with
        /// [`SimIo::ack_delay`] the larger of both).
        pub(crate) refuse_delay: u32,
        /// Busy ([`Io::busy`]) while [`SimIo::ticks`] is in the range.
        pub(crate) busy_at: Option<(std::ops::Range<u32>, super::Busy)>,
        /// The live eye height ([`Io::eye_height`]): a pose that still reads sneaking (`None`:
        /// a standing player's).
        pub(crate) live_eyes: Option<f64>,
        digest: Digest,
    }

    /// The simulated client's hotbar: items are the test's numbers (0 = empty).
    pub(crate) struct SimKit {
        /// Item and count per slot.
        pub(crate) hotbar: [(u16, u32); 9],
        pub(crate) held: u8,
        /// Ticks to break the raw state with the item (0: the hand); `None` = never.
        pub(crate) ticks: fn(u16, u32) -> Option<f64>,
        /// The registry name of the full cube an item places (placed as stone), if any.
        pub(crate) block: fn(u16) -> Option<&'static str>,
        /// Slots selected, in order.
        pub(crate) selects: Vec<u8>,
        /// Slot changes while the left button was held on a block being dug.
        pub(crate) mid_dig: u32,
        /// The slot held when each block broke.
        pub(crate) dug_with: Vec<u8>,
        /// Right clicks on a face with an item that places no block.
        pub(crate) bad_places: u32,
    }

    impl SimKit {
        /// A hotbar holding `slots` (item, count) from slot 0, slot 0 selected.
        pub(crate) fn new(
            slots: &[(u16, u32)],
            ticks: fn(u16, u32) -> Option<f64>,
            block: fn(u16) -> Option<&'static str>,
        ) -> SimKit {
            let mut hotbar = [(0, 0); 9];
            hotbar[..slots.len()].copy_from_slice(slots);
            SimKit {
                hotbar,
                held: 0,
                ticks,
                block,
                selects: Vec::new(),
                mid_dig: 0,
                dug_with: Vec::new(),
                bad_places: 0,
            }
        }

        fn item(&self, slot: u8) -> u16 {
            let (id, n) = self.hotbar[usize::from(slot)];
            if n > 0 { id } else { 0 }
        }

        /// The fewest ticks any slot breaks `raw` in, and the slot (the held one on a tie).
        fn best(&self, raw: u32) -> Option<(u8, f64)> {
            let t = |k: u8| (self.ticks)(self.item(k), raw).unwrap_or(f64::INFINITY);
            let mut best = (self.held, t(self.held));
            for k in 0..9u8 {
                if t(k) < best.1 {
                    best = (k, t(k));
                }
            }
            best.1.is_finite().then_some(best)
        }
    }

    impl<'w, P: Physics, W: BlockSource> SimIo<'w, P, W> {
        pub(crate) fn new(world: &'w W, feet: [f64; 3]) -> Self {
            let mut state = P::new_state(feet, 0.0, 0.0);
            let view = SourceView::<P, W>::new(world);
            for _ in 0..3 {
                P::tick(&mut state, Keys::NONE, 0.0, 0.0, &view);
            }
            SimIo {
                world: Overlay {
                    base: world,
                    set: std::collections::HashMap::new(),
                },
                state,
                turner: Turner::default(),
                aim: (0.0, 0.0),
                keys: Keys::NONE,
                left: false,
                digging: None,
                pending: Vec::new(),
                ack_delay: 0,
                refuse: Vec::new(),
                protected: Vec::new(),
                forbidden: Vec::new(),
                teleport: None,
                digs: 0,
                predicted: Vec::new(),
                teleport_due: None,
                moved: false,
                places: 0,
                overlapping: 0,
                clicks: 0,
                setback_on: None,
                setbacks: 0,
                trap: None,
                hurt_at: Vec::new(),
                hurt: false,
                hurts: 0,
                ticks: 0,
                push_at: Vec::new(),
                food: 20,
                dead: false,
                respawns: false,
                pushed: false,
                kit: None,
                hide_live: false,
                air: crate::plan::MAX_AIR,
                breathing: false,
                hide_air: false,
                drowned: 0,
                hit_delay: 0,
                left_was: false,
                last_finish: None,
                starts: 0,
                early_starts: 0,
                refuse_delay: 3,
                busy_at: None,
                live_eyes: None,
                digest: Digest::new(),
            }
        }

        /// Held ticks of progress `b` needs with the held item.
        fn dig_need(&self, b: [i32; 3]) -> u32 {
            if self.forbidden.contains(&b) {
                return u32::MAX;
            }
            match &self.kit {
                Some(k) => {
                    let raw = self.world.raw_block(b[0], b[1], b[2]).unwrap_or(0);
                    (k.ticks)(k.item(k.held), raw).map_or(u32::MAX, |t| t.ceil() as u32)
                }
                None => 5 + (f64::from(self.class(b).hardness.max(0.0)) * 30.0) as u32,
            }
        }

        /// A dig start on `b`; an instant block breaks at once (no hit delay). Whether it
        /// broke.
        fn start_dig(&mut self, b: [i32; 3]) -> bool {
            self.starts += 1;
            if self
                .last_finish
                .is_some_and(|f| self.ticks.wrapping_sub(f) < super::HIT_DELAY + 1)
            {
                self.early_starts += 1;
            }
            self.digging = Some((b, 0));
            if self.dig_need(b) <= 1 {
                self.break_block(b);
                return true;
            }
            false
        }

        /// `b` breaks (and the server's answer is scheduled).
        fn break_block(&mut self, b: [i32; 3]) {
            if let Some(k) = &mut self.kit {
                k.dug_with.push(k.held);
            }
            let before = self.world.raw_block(b[0], b[1], b[2]).unwrap_or(0);
            self.world.set.insert(b, 0);
            self.digging = None;
            self.digs += 1;
            let protected = self.protected.contains(&b);
            if self.ack_delay > 0 || protected {
                self.predicted.push(Predicted {
                    left: self.ack_delay.max(self.refuse_delay),
                    pos: b,
                    before,
                    at: P::observe(&self.state).pos,
                    refused: protected || self.refuse.contains(&self.digs),
                });
            }
            if let Some((nth, delay, to)) = self.teleport
                && nth == self.digs
            {
                self.teleport_due = Some((delay, to));
            }
        }

        /// Runs this tick's movement with what the follower asked for.
        pub(crate) fn advance(&mut self) {
            self.record_input();
            self.run_tick();
            self.record_movement();
        }

        /// What the follower asked for, into the [`Digest`].
        fn record_input(&mut self) {
            if self.digest.file.is_none() {
                return;
            }
            let k = self.keys;
            let keys = [
                k.forward, k.back, k.left, k.right, k.jump, k.sneak, k.sprint, self.left,
            ];
            let keys = keys.iter().fold(0, |n, &b| n << 1 | u64::from(b));
            let slot = u64::from(self.held_slot());
            self.digest.ticks += 1;
            for x in [
                u64::from(self.aim.0.to_bits()),
                u64::from(self.aim.1.to_bits()),
                keys,
                slot,
                u64::from(self.places),
                u64::from(self.clicks),
                u64::from(self.digs),
                u64::from(self.starts),
            ] {
                self.digest.mix(x);
            }
        }

        /// Where the tick left the player, into the [`Digest`].
        fn record_movement(&mut self) {
            if self.digest.file.is_none() {
                return;
            }
            let o = P::observe(&self.state);
            for x in o.pos.into_iter().chain(o.vel) {
                self.digest.mix(x.to_bits());
            }
            self.digest.mix(u64::from(o.yaw.to_bits()));
            self.digest.mix(u64::from(o.pitch.to_bits()));
        }

        fn run_tick(&mut self) {
            // The digging hand first (the server judges it with the pose sent last tick).
            let target = self.ray().map(|(b, _)| b);
            let press = self.left && !self.left_was;
            self.left_was = self.left;
            match (self.left, target) {
                (true, Some(b)) => {
                    // The press's click: a start (an instant block breaks at once).
                    let broke = press && self.start_dig(b);
                    // The held button: the hit delay first, then the dig's progress (a new
                    // block under the crosshair is a start, without progress this tick).
                    if broke {
                    } else if self.hit_delay > 0 {
                        self.hit_delay -= 1;
                    } else if let Some((d, n)) = self.digging.filter(|&(d, _)| d == b) {
                        if n + 1 >= self.dig_need(b) {
                            self.break_block(b);
                            self.hit_delay = 5;
                            self.last_finish = Some(self.ticks);
                        } else {
                            self.digging = Some((d, n + 1));
                        }
                    } else {
                        self.start_dig(b);
                    }
                }
                _ => self.digging = None,
            }
            for p in &mut self.pending {
                p.0 -= 1;
            }
            let (due, rest): (Vec<_>, Vec<_>) = self.pending.drain(..).partition(|p| p.0 == 0);
            self.pending = rest;
            for (_, pos, raw) in due {
                self.world.set.insert(pos, raw);
            }
            self.moved = false;
            for p in &mut self.predicted {
                p.left -= 1;
            }
            let (due, rest): (Vec<_>, Vec<_>) = self.predicted.drain(..).partition(|p| p.left == 0);
            self.predicted = rest;
            for p in due.into_iter().filter(|p| p.refused) {
                self.world.set.insert(p.pos, p.before);
                // `absSnapTo`: no teleport packet, the client moves the player itself.
                if self.overlaps_player(p.pos) {
                    let o = P::observe(&self.state);
                    self.state = P::new_state(p.at, o.yaw, o.pitch);
                }
            }
            if let Some((left, to)) = &mut self.teleport_due {
                *left = left.saturating_sub(1);
                if *left == 0 {
                    let o = P::observe(&self.state);
                    self.state = P::new_state(*to, o.yaw, o.pitch);
                    self.teleport_due = None;
                    self.moved = true;
                }
            }
            let o = P::observe(&self.state);
            let look = self.turner.step(o.yaw, o.pitch, self.aim);
            self.pushed = false;
            if let Some(&(_, v)) = self.push_at.iter().find(|p| p.0 == self.ticks + 1) {
                let mut o = P::observe(&self.state);
                for (a, b) in o.vel.iter_mut().zip(v) {
                    *a += b;
                }
                o.on_ground = o.on_ground && v[1] <= 0.0;
                self.state = P::from_observation(&o, &crate::physics::Live::default());
                self.pushed = true;
            }
            let view = SourceView::<P, Overlay<'w, W>>::new(&self.world);
            let fall = P::fall_distance(&self.state);
            P::tick(&mut self.state, self.keys, look.0, look.1, &view);
            self.ticks += 1;
            let now = P::observe(&self.state);
            let t = crate::class::table(P::VERSION);
            // Air: one tick less with the eyes in water, refilled by 4 out of it (1.13+;
            // 1.8 refills at once); 20 ticks past 0 the player drowns a little.
            let eyes = [
                now.pos[0].floor() as i32,
                (now.pos[1] + 1.62).floor() as i32,
                now.pos[2].floor() as i32,
            ];
            if !self.breathing && self.class(eyes).has(crate::class::flag::WATER) {
                self.air -= 1;
            } else {
                self.air = (self.air + 4).min(crate::plan::MAX_AIR);
            }
            let drowning = self.air <= -20;
            if drowning {
                self.air = 0;
                self.drowned += 1;
            }
            self.hurt = (now.on_ground && fall > 3.0)
                || super::touches_hazard(t, &self.world, now.pos)
                || self.hurt_at.contains(&self.ticks)
                || drowning;
            self.hurts += u32::from(self.hurt);
            if let Some((at, changes)) = &self.trap
                && crate::Pathfinder::start_block(now.pos) == *at
            {
                for &(p, raw) in changes {
                    self.world.set.insert(p, raw);
                }
                self.trap = None;
            }
            if let Some(m) = self.setback_on
                && self.teleport_due.is_none()
                && (
                    crate::Pathfinder::start_block(o.pos),
                    crate::Pathfinder::start_block(self.feet()),
                ) == m
            {
                self.setbacks += 1;
                self.teleport_due = Some((1, o.pos));
            }
        }

        pub(crate) fn feet(&self) -> [f64; 3] {
            P::observe(&self.state).pos
        }

        /// The server teleports the player to `to` after `ticks` more ticks.
        pub(crate) fn teleport_in(&mut self, ticks: u32, to: [f64; 3]) {
            self.teleport_due = Some((ticks, to));
        }

        /// The player's food level from now on (at 6 or less it cannot sprint).
        pub(crate) fn set_food(&mut self, food: i32) {
            let mut o = P::observe(&self.state);
            o.food = food;
            self.state = P::from_observation(&o, &crate::physics::Live::default());
            self.food = food;
        }

        pub(crate) fn class(&self, p: [i32; 3]) -> crate::class::Class {
            let t = crate::class::table(P::VERSION);
            self.world
                .raw_block(p[0], p[1], p[2])
                .map_or(crate::class::Class::UNKNOWN, |r| {
                    t.classes[t.index(r) as usize]
                })
        }

        /// The block the crosshair is on and the face it enters (as a unit offset), from the
        /// pose the server has; cells with any collision box count as whole cubes.
        pub(crate) fn ray(&self) -> Option<([i32; 3], [i32; 3])> {
            let o = P::observe(&self.state);
            let (yaw, pitch) = (
                f64::from(o.yaw).to_radians(),
                f64::from(o.pitch).to_radians(),
            );
            let d = [
                -yaw.sin() * pitch.cos(),
                -pitch.sin(),
                yaw.cos() * pitch.cos(),
            ];
            let e = [o.pos[0], o.pos[1] + 1.62, o.pos[2]];
            let mut c = [
                e[0].floor() as i32,
                e[1].floor() as i32,
                e[2].floor() as i32,
            ];
            let step = d.map(|v| if v > 0.0 { 1 } else { -1 });
            let mut tmax = [0.0f64; 3];
            let mut tdelta = [0.0f64; 3];
            for i in 0..3 {
                if d[i].abs() < 1e-12 {
                    tmax[i] = f64::INFINITY;
                    tdelta[i] = f64::INFINITY;
                } else {
                    let next = if d[i] > 0.0 {
                        f64::from(c[i]) + 1.0
                    } else {
                        f64::from(c[i])
                    };
                    tmax[i] = (next - e[i]) / d[i];
                    tdelta[i] = 1.0 / d[i].abs();
                }
            }
            loop {
                let i = (0..3).min_by(|&a, &b| tmax[a].total_cmp(&tmax[b])).unwrap();
                if tmax[i] > 4.5 {
                    return None;
                }
                c[i] += step[i];
                tmax[i] += tdelta[i];
                let k = self.class(c);
                if k.has(crate::class::flag::SOLID) {
                    let mut face = [0; 3];
                    face[i] = -step[i];
                    return Some((c, face));
                }
            }
        }

        /// Whether a block at `p` would overlap the player's box.
        fn overlaps_player(&self, p: [i32; 3]) -> bool {
            let o = P::observe(&self.state).pos;
            let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
            o[0] + 0.3 > x
                && o[0] - 0.3 < x + 1.0
                && o[1] + 1.8 > y
                && o[1] < y + 1.0
                && o[2] + 0.3 > z
                && o[2] - 0.3 < z + 1.0
        }
    }

    impl<'w, P: Physics, W: BlockSource> Io for SimIo<'w, P, W> {
        type World<'a>
            = Overlay<'w, W>
        where
            Self: 'a;

        fn world(&self) -> &Overlay<'w, W> {
            &self.world
        }

        fn version(&self) -> Option<Version> {
            Some(P::VERSION)
        }

        fn observation(&self) -> Observation {
            let mut o = P::observe(&self.state);
            o.food = self.food;
            o
        }

        fn moved_by_server(&self) -> bool {
            self.moved
        }

        fn eye_height(&self) -> f64 {
            self.live_eyes.unwrap_or(crate::sight::EYE_HEIGHT)
        }

        fn respawned(&self) -> bool {
            self.moved && self.respawns
        }

        fn hurt(&self) -> bool {
            self.hurt
        }

        fn pushed(&self) -> bool {
            self.pushed
        }

        fn is_dead(&self) -> bool {
            self.dead
        }

        fn predictions_pending(&self) -> bool {
            !self.predicted.is_empty()
        }

        fn set_aim(&mut self, yaw: f32, pitch: f32) {
            self.aim = (yaw, pitch);
        }

        fn planned_look(&self) -> (f32, f32) {
            let o = P::observe(&self.state);
            let mut t = self.turner;
            t.step(o.yaw, o.pitch, self.aim)
        }

        fn set_keys(&mut self, keys: Keys) {
            self.keys = keys;
        }

        fn left_button(&self) -> bool {
            self.left
        }

        fn set_left_button(&mut self, on: bool) {
            self.left = on;
        }

        fn targets(&self, block: [i32; 3]) -> bool {
            self.ray().is_some_and(|(b, _)| b == block)
        }

        fn broken(&self) -> u64 {
            u64::from(self.digs)
        }

        fn hit_delay(&self) -> u32 {
            self.hit_delay
        }

        fn place_against(&mut self, against: [i32; 3], dir: [i32; 3]) -> bool {
            if self.ray() != Some((against, dir)) {
                return false;
            }
            let pos = [
                against[0] + dir[0],
                against[1] + dir[1],
                against[2] + dir[2],
            ];
            if self.overlaps_player(pos) {
                self.overlapping += 1;
                return false;
            }
            if !self.class(pos).has(crate::class::flag::REPLACEABLE) {
                return false;
            }
            if let Some(k) = &mut self.kit {
                if (k.block)(k.item(k.held)).is_none() {
                    k.bad_places += 1;
                    return false;
                }
                k.hotbar[usize::from(k.held)].1 -= 1;
            }
            self.places += 1;
            if !self.protected.contains(&pos) {
                self.pending
                    .push((2, pos, crate::sim::stone_raw(P::VERSION)));
            }
            true
        }

        fn held_slot(&self) -> u8 {
            self.kit.as_ref().map_or(0, |k| k.held)
        }

        fn select_slot(&mut self, slot: u8) {
            let digging = self.left && self.digging.is_some();
            if let Some(k) = &mut self.kit
                && slot != k.held
            {
                k.mid_dig += u32::from(digging);
                k.held = slot;
                k.selects.push(slot);
            }
        }

        fn dig_ticks(
            &self,
            _version: Version,
            _max_hardness: f64,
            _cache: &mut super::ToolCache,
        ) -> Option<super::DigTicks> {
            let k = self.kit.as_ref()?;
            let (ticks, items) = (k.ticks, k.hotbar.map(|(id, n)| if n > 0 { id } else { 0 }));
            Some(super::DigTicks(std::sync::Arc::new(move |raw: u32| {
                std::iter::once(0)
                    .chain(items)
                    .filter_map(|i| ticks(i, raw))
                    .reduce(f64::min)
            })))
        }

        fn dig_slot(&self, block: [i32; 3]) -> Option<u8> {
            let k = self.kit.as_ref()?;
            let raw = self.world.raw_block(block[0], block[1], block[2])?;
            k.best(raw).map(|b| b.0)
        }

        fn may_dig(&self, block: [i32; 3], _any: bool) -> bool {
            !self.forbidden.contains(&block)
        }

        fn build_slots(&self, _version: Version, throwaway: &[String]) -> Option<[u32; 9]> {
            let k = self.kit.as_ref()?;
            let mut out = [0; 9];
            for (s, n) in out.iter_mut().enumerate() {
                let (id, count) = k.hotbar[s];
                if let Some(name) = (k.block)(id)
                    && (s == usize::from(k.held) || throwaway.iter().any(|t| t == name))
                {
                    *n = count;
                }
            }
            Some(out)
        }

        fn activate(&mut self, block: [i32; 3]) -> bool {
            if self.ray().map(|(b, _)| b) != Some(block) {
                return false;
            }
            self.clicks += 1;
            if let Some(changes) = crate::door::toggle(P::VERSION, &self.world, block) {
                for (p, raw) in changes {
                    self.pending.push((2, p, raw));
                }
            }
            true
        }

        fn modern_player(&self) -> Option<&ghast_physics::modern::PlayerState> {
            P::as_modern(&self.state)
        }

        fn air_supply(&self) -> Option<i32> {
            (!self.hide_air).then_some(self.air)
        }

        fn breathes_under_water(&self) -> bool {
            self.breathing
        }

        fn busy(&self) -> Option<super::Busy> {
            self.busy_at
                .as_ref()
                .filter(|(r, _)| r.contains(&self.ticks))
                .map(|(_, b)| *b)
        }

        fn legacy_live(&self, live: &mut crate::physics::Live) {
            if !self.hide_live {
                P::feed(live, &self.state);
            }
        }

        fn stepped(&mut self, f: &Follower, status: FollowStatus) {
            use std::hash::Hash;
            if self.digest.file.is_none() {
                return;
            }
            let can_pause = f.can_pause_io(self);
            let d = &mut self.digest;
            status.hash(d);
            f.stats().hash(d);
            d.mix(f.steps_done() as u64);
            d.mix(f.path_changes());
            for b in [f.is_planning(), f.is_paused(), f.braking(), can_pause] {
                d.mix(u64::from(b));
            }
            match f.waypoint() {
                Some(p) => p.iter().for_each(|x| d.mix(x.to_bits())),
                None => d.mix(1),
            }
        }
    }

    /// How a drive went.
    #[derive(Debug)]
    pub(crate) struct Drive {
        pub(crate) status: FollowStatus,
        pub(crate) ticks: u32,
        /// Ticks the follower stood still planning.
        pub(crate) planning_ticks: u32,
        /// The longest follower tick (wall clock).
        pub(crate) worst_tick: Duration,
        pub(crate) plans: u64,
        pub(crate) end: [f64; 3],
    }

    /// Drives `follower` to `goal` from standing at `feet`, at most `max` ticks.
    pub(crate) fn drive<P: Physics, W: BlockSource>(
        world: &W,
        feet: [f64; 3],
        mut follower: Follower,
        goal: Goal,
        max: u32,
    ) -> Drive {
        let mut io = SimIo::<P, W>::new(world, feet);
        drive_io(&mut io, &mut follower, goal, max)
    }

    /// [`drive`] with a prepared simulated client.
    pub(crate) fn drive_io<P: Physics, W: BlockSource>(
        io: &mut SimIo<'_, P, W>,
        follower: &mut Follower,
        goal: Goal,
        max: u32,
    ) -> Drive {
        follower.goto(goal);
        let mut d = Drive {
            status: FollowStatus::Moving,
            ticks: 0,
            planning_ticks: 0,
            worst_tick: Duration::ZERO,
            plans: 0,
            end: io.feet(),
        };
        while d.ticks < max {
            let t0 = Instant::now();
            d.status = follower.step(io);
            // The first tick of a process also measures the move costs once.
            if d.ticks > 0 {
                d.worst_tick = d.worst_tick.max(t0.elapsed());
            }
            if follower.is_planning() {
                d.planning_ticks += 1;
            }
            d.ticks += 1;
            if d.status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        d.plans = follower.plans();
        d.end = io.feet();
        d
    }

    const STONE18: u16 = 1 << 4;

    fn rng(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    /// A perfect maze (recursive backtracker) of `n` × `n` cells with `h`-high stone walls on
    /// a stone floor at y = 63; grid (2n + 1)², corner (ox, oz). Cell (i, j) has its feet
    /// block at (ox + 2i + 1, 64, oz + 2j + 1). Entrances: west of cell (0, 0), east of
    /// cell (n - 1, n - 1).
    pub(crate) fn maze<B: Copy>(
        w: &mut ghast_physics::MemoryWorld<B>,
        (ox, oz): (i32, i32),
        n: i32,
        h: i32,
        seed: u64,
    ) {
        let size = 2 * n + 1;
        w.fill_raw(
            [ox, 64, oz],
            [ox + size - 1, 63 + h, oz + size - 1],
            STONE18,
        );
        let carve = |w: &mut ghast_physics::MemoryWorld<B>, gx: i32, gz: i32| {
            w.fill_raw([ox + gx, 64, oz + gz], [ox + gx, 63 + h, oz + gz], 0);
        };
        let mut s = seed | 1;
        let mut seen = vec![false; (n * n) as usize];
        let mut stack = vec![(0, 0)];
        seen[0] = true;
        carve(w, 1, 1);
        while let Some(&(cx, cz)) = stack.last() {
            let nb: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .map(|(dx, dz)| (cx + dx, cz + dz))
                .filter(|&(x, z)| x >= 0 && z >= 0 && x < n && z < n && !seen[(z * n + x) as usize])
                .collect();
            if nb.is_empty() {
                stack.pop();
                continue;
            }
            let (nx, nz) = nb[(rng(&mut s) % nb.len() as u64) as usize];
            seen[(nz * n + nx) as usize] = true;
            carve(w, 2 * nx + 1, 2 * nz + 1);
            carve(w, cx + nx + 1, cz + nz + 1);
            stack.push((nx, nz));
        }
        carve(w, 0, 1);
        carve(w, size - 1, size - 2);
    }

    /// A flat stone world over chunks -r..=r.
    pub(crate) fn flat(r: i32) -> ghast_physics::v1_8::MemoryWorld {
        flat_in(ghast_physics::v1_8::memory_world(), r)
    }

    /// [`flat`] in a world of any version with 1.8 raw ids (1.8 and 1.12).
    pub(crate) fn flat_in<B: Copy>(
        mut w: ghast_physics::MemoryWorld<B>,
        r: i32,
    ) -> ghast_physics::MemoryWorld<B> {
        w.load_chunks(-r, -r, r, r);
        w.fill_raw(
            [-16 * r, 63, -16 * r],
            [16 * r + 15, 63, 16 * r + 15],
            STONE18,
        );
        w
    }

    fn follower() -> Follower {
        Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
    }

    /// Movement only: the behaviour looks a fixed way (a fight's target) the whole time, the
    /// follower never touches the aim and still walks the maze with strafe-relative keys.
    #[test]
    fn movement_only_walks_a_maze_with_the_behaviours_look() {
        for (n, seed) in [(7, 3u64), (15, 5)] {
            let mut w = flat(6);
            maze(&mut w, (-n, -n), n, 2, seed);
            let c = if n % 2 == 1 { 0 } else { 1 };
            let goal = Goal::Near {
                pos: [c, 64, c],
                radius: 1.0,
            };
            let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
            for look in [37.0f32, -120.0, 180.0] {
                let mut f = Follower::new(
                    Pathfinder::new(Config::default()),
                    FollowConfig::default().with_movement_only(true),
                );
                f.goto(goal.clone());
                let mut io = SimIo::<P18, _>::new(&w, from);
                let mut status = FollowStatus::Moving;
                let mut ticks = 0;
                while ticks < 20_000 {
                    io.set_aim(look, 0.0);
                    status = f.step(&mut io);
                    if status != FollowStatus::Moving {
                        break;
                    }
                    assert!(!f.aiming(), "a plain walk aimed");
                    io.advance();
                    ticks += 1;
                }
                eprintln!(
                    "maze {n} look {look}: {status:?} in {ticks} ticks, {} plans",
                    f.plans()
                );
                assert_eq!(status, FollowStatus::Arrived, "maze {n} look {look}");
                assert!(goal.is_reached(Pathfinder::start_block(io.feet())));
            }
        }
    }

    /// Mazes of 15, 31 and 63 blocks: the bot starts outside, the goal is the centre cell,
    /// whose way through the maze is many times the straight distance.
    #[test]
    fn mazes_are_solved() {
        for (n, seed) in [(7, 3u64), (15, 5), (31, 7)] {
            let mut w = flat(6);
            maze(&mut w, (-n, -n), n, 2, seed);
            let centre = [
                if n % 2 == 1 { 0 } else { 1 },
                64,
                if n % 2 == 1 { 0 } else { 1 },
            ];
            let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
            let d = drive::<P18, _>(
                &w,
                from,
                follower(),
                Goal::Near {
                    pos: centre,
                    radius: 1.0,
                },
                20_000,
            );
            eprintln!("maze {}: {d:?}", 2 * n + 1);
            assert_eq!(d.status, FollowStatus::Arrived, "maze {}", 2 * n + 1);
            let end = Pathfinder::start_block(d.end);
            assert!(
                Goal::Near {
                    pos: centre,
                    radius: 1.0
                }
                .is_reached(end)
            );
        }
    }

    /// Unreachable goals end cleanly: the bot walks to the reachable block closest to the
    /// goal, then fails with `NoPath`, after a single search (no second full search from the
    /// closest block).
    #[test]
    fn unreachable_goals_end_after_one_search() {
        // A goal in the air (a flying player) and a goal sealed inside a maze.
        let w = flat(4);
        let d = drive::<P18, _>(
            &w,
            [-20.5, 64.0, 3.5],
            follower(),
            Goal::Near {
                pos: [10, 70, -4],
                radius: 2.0,
            },
            3000,
        );
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert_eq!(d.plans, 1, "{d:?}");
        let end = Pathfinder::start_block(d.end);
        assert!((end[0] - 10).abs() <= 1 && (end[2] + 4).abs() <= 1, "{d:?}");
        let mut w = flat(4);
        maze(&mut w, (-15, -15), 15, 2, 11);
        w.fill_raw([-2, 64, -2], [2, 65, 2], STONE18);
        w.fill_raw([0, 64, 0], [0, 65, 0], 0);
        let d = drive::<P18, _>(
            &w,
            [-18.5, 64.0, 18.5],
            follower(),
            Goal::Block([0, 64, 0]),
            20_000,
        );
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert_eq!(d.plans, 1, "{d:?}");
    }

    /// A `Goal::Block` far up in the air (the climb dominates every estimate, so they tie): the
    /// bot walks under it, then fails with `NoPath` after one search.
    #[test]
    fn block_goal_in_the_air_walks_under_it() {
        let w = flat(4);
        let d = drive::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            follower(),
            Goal::Block([10, 74, 0]),
            3000,
        );
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert_eq!(d.plans, 1, "{d:?}");
        assert_eq!(Pathfinder::start_block(d.end), [10, 64, 0], "{d:?}");
    }

    /// A goal beyond the loaded terrain: the search ends at the edge of the loaded terrain on
    /// the way to it, without expanding all the loaded terrain (view distance 10 here, some
    /// 110 000 nodes). A goal in loaded terrain behind a wall still searches it all.
    #[test]
    fn partial_plans_toward_unloaded_goals_stay_small() {
        let mut w = flat(10);
        let pf = Pathfinder::new(Config::default());
        let p = pf
            .plan(Version::V1_8, &w, [0, 64, 0], &Goal::Block([400, 64, 30]))
            .unwrap();
        assert!(p.partial);
        let end = p.steps.last().unwrap().pos;
        assert!(end[0] == 175 || end[2] == 175, "{end:?}");
        assert!(p.expanded < 3000, "{} nodes", p.expanded);
        let open = p.expanded;
        // A wall across the way, open at one end: the way out goes round it.
        w.fill_raw([20, 64, -160], [20, 65, 150], STONE18);
        let p = pf
            .plan(Version::V1_8, &w, [0, 64, 0], &Goal::Block([400, 64, 0]))
            .unwrap();
        assert!(p.partial);
        assert!(p.steps.iter().any(|s| s.pos[0] == 20 && s.pos[2] > 150));
        // Goal loaded but sealed off: exhausted, as before.
        w.fill_raw([100, 64, -1], [102, 65, 1], STONE18);
        w.set_raw(101, 64, 0, 0);
        w.set_raw(101, 65, 0, 0);
        let mut s = pf.search(
            Version::V1_8,
            [0, 64, 0],
            Goal::Block([101, 64, 0]),
            std::collections::HashSet::new(),
        );
        let r = s.step(&w, crate::Budget::UNLIMITED).unwrap();
        assert!(r.is_err() || r.unwrap().partial);
        assert!(s.exhausted());
        eprintln!(
            "edge of the loaded terrain: {open} nodes, round a wall {} nodes; all of it: {} nodes",
            p.expanded,
            s.expanded()
        );
    }

    /// A node budget far below what the maze needs: partial paths into dead ends must not make
    /// the bot wander (and search) forever.
    #[test]
    fn capped_searches_give_up() {
        let mut w = flat(4);
        maze(&mut w, (-31, -31), 31, 2, 13);
        let f = Follower::new(
            Pathfinder::new(Config::default().with_max_nodes(1500)),
            FollowConfig::default(),
        );
        let d = drive::<P18, _>(&w, [-34.5, 64.0, -29.5], f, Goal::Block([0, 64, 0]), 40_000);
        eprintln!("{d:?}");
        assert_ne!(d.status, FollowStatus::Moving, "still wandering: {d:?}");
        assert!(d.plans <= 20, "{d:?}");
    }

    /// A player standing inside a closed fence gate's cell beside the gate's bar (a gate shut
    /// in front of it) starts from the neighbour its box reaches into: it plans, opens the gate
    /// when the way leads through it, and arrives on either side.
    #[test]
    fn start_inside_a_closed_gate_cell() {
        // 1.8: oak fence gate id 107, meta 3 = facing east, closed.
        let gate18 = 107 << 4 | 3;
        let gate26 = id26("oak_fence_gate[facing=east,open=false]");
        let stone26 = id26("stone");
        for wall in [false, true] {
            let mut w = flat(4);
            if wall {
                w.fill_raw([3, 64, -64], [3, 65, 63], STONE18);
            }
            w.set_raw(3, 64, 0, gate18);
            w.set_raw(3, 65, 0, 0);
            let mut m = ghast_physics::modern::memory_world_26_1();
            m.load_chunks(-4, -4, 4, 4);
            m.fill_raw([-64, 63, -64], [63, 63, 63], stone26);
            if wall {
                m.fill_raw([3, 64, -64], [3, 65, 63], stone26);
            }
            m.set_raw(3, 64, 0, gate26);
            m.set_raw(3, 65, 0, 0);
            let from = [3.07, 64.0, 0.5];
            assert_eq!(
                Pathfinder::start_block_in(Version::V1_8, &w, from),
                [2, 64, 0]
            );
            assert_eq!(
                Pathfinder::start_block_in(Version::V26_1, &m, from),
                [2, 64, 0]
            );
            // Away from the gate's cell the plain feet block stays.
            assert_eq!(
                Pathfinder::start_block_in(Version::V1_8, &w, [4.5, 64.0, 0.5]),
                [4, 64, 0]
            );
            for goal in [[10, 64, 0], [-6, 64, 0]] {
                let d = drive::<P18, _>(&w, from, follower(), Goal::Block(goal), 2000);
                assert_eq!(
                    d.status,
                    FollowStatus::Arrived,
                    "1.8 wall {wall} {goal:?}: {d:?}"
                );
                let d = drive::<P26, _>(&m, from, follower(), Goal::Block(goal), 2000);
                assert_eq!(
                    d.status,
                    FollowStatus::Arrived,
                    "26.1 wall {wall} {goal:?}: {d:?}"
                );
            }
        }
    }

    /// Drives `follower` to `goal` from `feet`; at tick `at` the blocks of `change` are set
    /// (raw states, as a server's block updates would). Returns the status, the plans and
    /// the smallest distance from the player's centre to `near` after the change.
    pub(crate) fn drive_changing<P: Physics, W: BlockSource>(
        world: &W,
        feet: [f64; 3],
        goal: Goal,
        at: u32,
        change: &[([i32; 3], u32)],
        near: [f64; 2],
    ) -> (FollowStatus, u64, u32, f64) {
        let mut io = SimIo::<P, W>::new(world, feet);
        let mut f = follower();
        f.goto(goal);
        let mut status = FollowStatus::Moving;
        let mut closest = f64::INFINITY;
        let mut plans_near = 0;
        for t in 0..3000 {
            if t == at {
                for &(p, raw) in change {
                    io.world.set.insert(p, raw);
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            if t >= at {
                let p = io.feet();
                let d = (p[0] - near[0]).hypot(p[2] - near[1]);
                if d < 1.2 && closest >= 1.2 {
                    plans_near = f.plans();
                }
                closest = closest.min(d);
            }
        }
        // The plans made before the player first came near the changed blocks.
        assert!(
            closest >= 1.2 || plans_near >= 2,
            "no replan before reaching the change"
        );
        let st = f.stats();
        assert_eq!(u64::from(st.plans), f.plans());
        assert_eq!((st.replans, st.world_replans), (0, st.plans - 1), "{st:?}");
        assert!(st.expanded > 0 && st.planning_ticks >= st.plans && st.steps > 0);
        (status, f.plans(), io.clicks, closest)
    }

    /// A wall filled across the way and a gate shut on it while the player walks: the follower
    /// sees the changed blocks ahead and plans again before it runs into them (one replan, no
    /// stuck detection), through the gap or the gate.
    #[test]
    fn replans_when_the_path_ahead_changes() {
        let gate18 = |open: bool| (107 << 4 | 3 | if open { 4 } else { 0 }) as u32;
        let gate26 =
            |open: bool| u32::from(id26(&format!("oak_fence_gate[facing=east,open={open}]")));
        let stone26 = u32::from(id26("stone"));
        // A wall at x = 15 (z -8..=8, two high) appears at tick 10, with the way open
        // around its ends.
        let wall = |stone: u32| -> Vec<([i32; 3], u32)> {
            (-8..=8)
                .flat_map(|z| [([15, 64, z], stone), ([15, 65, z], stone)])
                .collect()
        };
        let w = flat(4);
        let (s, plans, _, closest) = drive_changing::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Goal::Block([30, 64, 0]),
            10,
            &wall(u32::from(STONE18)),
            [15.5, 0.5],
        );
        assert_eq!(s, FollowStatus::Arrived);
        assert_eq!(plans, 2, "1.8 wall");
        assert!(closest > 1.5, "1.8: ran into the wall ({closest})");
        let mut m = ghast_physics::modern::memory_world_26_1();
        m.load_chunks(-4, -4, 4, 4);
        m.fill_raw([-64, 63, -64], [63, 63, 63], stone26 as u16);
        let (s, plans, _, closest) = drive_changing::<P26, _>(
            &m,
            [0.5, 64.0, 0.5],
            Goal::Block([30, 64, 0]),
            10,
            &wall(stone26),
            [15.5, 0.5],
        );
        assert_eq!(s, FollowStatus::Arrived);
        assert_eq!(plans, 2, "26.1 wall");
        assert!(closest > 1.5, "26.1: ran into the wall ({closest})");
        // A long wall at x = 15 with an open gate at z = 0; the gate shuts at tick 10.
        let mut w = flat(4);
        w.fill_raw([15, 64, -64], [15, 65, 63], STONE18);
        w.set_raw(15, 64, 0, gate18(true) as u16);
        w.set_raw(15, 65, 0, 0);
        let (s, plans, clicks, _) = drive_changing::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Goal::Block([30, 64, 0]),
            10,
            &[([15, 64, 0], gate18(false))],
            [15.5, 0.5],
        );
        assert_eq!(s, FollowStatus::Arrived);
        assert_eq!((plans, clicks), (2, 1), "1.8 gate");
        m.fill_raw([15, 64, -64], [15, 65, 63], stone26 as u16);
        m.set_raw(15, 64, 0, gate26(true) as u16);
        m.set_raw(15, 65, 0, 0);
        let (s, plans, clicks, _) = drive_changing::<P26, _>(
            &m,
            [0.5, 64.0, 0.5],
            Goal::Block([30, 64, 0]),
            10,
            &[([15, 64, 0], gate26(false))],
            [15.5, 0.5],
        );
        assert_eq!(s, FollowStatus::Arrived);
        assert_eq!((plans, clicks), (2, 1), "26.1 gate");
        // Blocks changing beside the way (not on it) cost no replan.
        let w = flat(4);
        let (s, plans, _, _) = drive_changing::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Goal::Block([30, 64, 0]),
            10,
            &[
                ([15, 64, 3], u32::from(STONE18)),
                ([20, 64, -3], u32::from(STONE18)),
            ],
            [15.5, 3.5],
        );
        assert_eq!((s, plans), (FollowStatus::Arrived, 1));
    }

    /// The per-tick work stays in the budget on the biggest maze. The wall-clock check runs
    /// only with `GHAST_TIMING` set, in release builds (debug builds are ~10 times slower,
    /// and a loaded machine stretches any tick).
    #[test]
    fn per_tick_budget_on_a_big_maze() {
        let mut w = flat(10);
        maze(&mut w, (-63, -63), 63, 2, 17);
        let budget = FollowConfig::default().budget;
        let d = drive::<P18, _>(
            &w,
            [-67.5, 64.0, 67.5],
            follower(),
            Goal::Near {
                pos: [1, 64, 1],
                radius: 1.0,
            },
            40_000,
        );
        eprintln!("maze 127, view distance 10: {d:?}");
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        if !cfg!(debug_assertions) && std::env::var_os("GHAST_TIMING").is_some() {
            let max = budget.time.unwrap() + Duration::from_millis(3);
            assert!(d.worst_tick <= max, "{d:?}");
        }
        let _ = P16::VERSION;
    }

    /// The parkour corridor of `lab/pathfinder-course.sh` (superflat: grass y 3, feet y 4),
    /// east and back west, driven by the follower.
    #[test]
    fn the_lab_parkour_corridor() {
        let w = corridor(ghast_physics::v1_8::memory_world());
        run_corridor::<P18, _>(&w);
        let w = corridor(ghast_physics::v1_12::memory_world());
        run_corridor::<P12, _>(&w);
    }

    /// The 1.12 rules through mazes and an unreachable goal as well.
    #[test]
    fn mazes_on_1_12() {
        let n = 15;
        let mut w = flat_in(ghast_physics::v1_12::memory_world(), 6);
        maze(&mut w, (-n, -n), n, 2, 5);
        let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
        let goal = Goal::Near {
            pos: [1, 64, 1],
            radius: 1.0,
        };
        let d = drive::<P12, _>(&w, from, follower(), goal, 20_000);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        let air = Goal::Near {
            pos: [1, 70, 1],
            radius: 2.0,
        };
        let d = drive::<P12, _>(&w, from, follower(), air, 20_000);
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert_eq!(d.plans, 1, "{d:?}");
    }

    fn corridor<B: Copy>(mut w: ghast_physics::MemoryWorld<B>) -> ghast_physics::MemoryWorld<B> {
        w.load_chunks(0, -2, 9, 2);
        w.fill_raw([0, 0, -32], [159, 0, 47], 7 << 4);
        w.fill_raw([0, 1, -32], [159, 2, 47], 3 << 4);
        w.fill_raw([0, 3, -32], [159, 3, 47], 2 << 4);
        for z in [-2, 2] {
            w.fill_raw([60, 1, z], [123, 7, z], STONE18);
        }
        w.fill_raw([123, 4, -2], [123, 7, 2], STONE18);
        let trench = |w: &mut ghast_physics::MemoryWorld<B>, a: i32, b: i32| {
            w.fill_raw([a, 1, -1], [b, 3, 1], 0);
        };
        trench(&mut w, 66, 66);
        trench(&mut w, 71, 72);
        trench(&mut w, 77, 79);
        trench(&mut w, 84, 84);
        w.fill_raw([85, 4, -1], [89, 4, 1], STONE18);
        trench(&mut w, 90, 91);
        trench(&mut w, 96, 111);
        for (x, top) in [(98, 3), (100, 3), (104, 3), (107, 4), (109, 3)] {
            w.fill_raw([x, 1, 0], [x, top, 0], STONE18);
        }
        w
    }

    /// A 26.1 block's state id.
    fn id26(spec: &str) -> u16 {
        ghast_data::v26_1::BlockState::parse(spec)
            .unwrap_or_else(|| panic!("{spec}"))
            .id()
    }

    /// The lab corridor in a 26.1 world (same layout, 26.1 ids).
    fn corridor_26() -> ghast_physics::modern::MemoryWorld26 {
        let mut w = ghast_physics::modern::memory_world_26_1();
        let stone = id26("stone");
        w.load_chunks(0, -2, 9, 2);
        w.fill_raw([0, 0, -32], [159, 0, 47], id26("bedrock"));
        w.fill_raw([0, 1, -32], [159, 2, 47], id26("dirt"));
        w.fill_raw([0, 3, -32], [159, 3, 47], id26("grass_block"));
        for z in [-2, 2] {
            w.fill_raw([60, 1, z], [123, 7, z], stone);
        }
        w.fill_raw([123, 4, -2], [123, 7, 2], stone);
        let trench = |w: &mut ghast_physics::modern::MemoryWorld26, a: i32, b: i32| {
            w.fill_raw([a, 1, -1], [b, 3, 1], 0);
        };
        trench(&mut w, 66, 66);
        trench(&mut w, 71, 72);
        trench(&mut w, 77, 79);
        trench(&mut w, 84, 84);
        w.fill_raw([85, 4, -1], [89, 4, 1], stone);
        trench(&mut w, 90, 91);
        trench(&mut w, 96, 111);
        for (x, top) in [(98, 3), (100, 3), (104, 3), (107, 4), (109, 3)] {
            w.fill_raw([x, 1, 0], [x, top, 0], stone);
        }
        w
    }

    /// The parkour corridor driven by the follower on 26.1.
    #[test]
    fn the_lab_parkour_corridor_26_1() {
        run_corridor::<P26, _>(&corridor_26());
    }

    /// 26.1: a maze (in negative Y, under the overworld's old floor) and an unreachable goal.
    #[test]
    fn mazes_on_26_1() {
        let n = 15;
        let (y, stone) = (-40, id26("stone"));
        let mut w = ghast_physics::modern::memory_world_26_1();
        w.load_chunks(-6, -6, 6, 6);
        w.fill_raw([-96, y - 1, -96], [111, y - 1, 111], stone);
        let size = 2 * n + 1;
        let (ox, oz) = (-n, -n);
        w.fill_raw([ox, y, oz], [ox + size - 1, y + 1, oz + size - 1], stone);
        let mut s = 5u64 | 1;
        let mut seen = vec![false; (n * n) as usize];
        let mut stack = vec![(0, 0)];
        seen[0] = true;
        let carve = |w: &mut ghast_physics::modern::MemoryWorld26, gx: i32, gz: i32| {
            w.fill_raw([ox + gx, y, oz + gz], [ox + gx, y + 1, oz + gz], 0);
        };
        carve(&mut w, 1, 1);
        while let Some(&(cx, cz)) = stack.last() {
            let nb: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .map(|(dx, dz)| (cx + dx, cz + dz))
                .filter(|&(x, z)| x >= 0 && z >= 0 && x < n && z < n && !seen[(z * n + x) as usize])
                .collect();
            if nb.is_empty() {
                stack.pop();
                continue;
            }
            let (nx, nz) = nb[(rng(&mut s) % nb.len() as u64) as usize];
            seen[(nz * n + nx) as usize] = true;
            carve(&mut w, 2 * nx + 1, 2 * nz + 1);
            carve(&mut w, cx + nx + 1, cz + nz + 1);
            stack.push((nx, nz));
        }
        carve(&mut w, 0, 1);
        carve(&mut w, size - 1, size - 2);
        let from = [
            f64::from(-n - 4) + 0.5,
            f64::from(y),
            f64::from(n + 4) + 0.5,
        ];
        let goal = Goal::Near {
            pos: [1, y, 1],
            radius: 1.0,
        };
        let d = drive::<P26, _>(&w, from, follower(), goal, 20_000);
        eprintln!("26.1 maze 31: {d:?}");
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        let air = Goal::Near {
            pos: [1, y + 6, 1],
            radius: 2.0,
        };
        let d = drive::<P26, _>(&w, from, follower(), air, 20_000);
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert_eq!(d.plans, 1, "{d:?}");
    }

    /// The live attributes drive the look-ahead and the verification: with jump strength 0
    /// (a server attribute) a one-block step cannot be climbed, and the follower plans around
    /// it instead of jumping in place forever.
    #[test]
    fn live_attributes_26_1() {
        use ghast_physics::modern::AttributeKind;
        let stone = id26("stone");
        let mut w = ghast_physics::modern::memory_world_26_1();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], stone);
        // A wall one block high across the way, with a gap at z = 6.
        w.fill_raw([4, 64, -32], [4, 64, 31], stone);
        w.set_raw(4, 64, 6, 0);
        let goal = Goal::Block([8, 64, 0]);
        // Default attributes: straight over the step.
        let d = drive::<P26, _>(&w, [0.5, 64.0, 0.5], follower(), goal.clone(), 2000);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        // No jumping: around through the gap.
        let mut io = SimIo::<P26, _>::new(&w, [0.5, 64.0, 0.5]);
        io.state
            .apply_attribute(AttributeKind::JumpStrength, 0.0, &[]);
        let mut f = follower();
        f.goto(goal);
        let mut through_gap = false;
        let mut status = FollowStatus::Moving;
        for _ in 0..3000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            let p = io.feet();
            through_gap |= p[0].floor() as i32 == 4 && p[2].floor() as i32 == 6;
        }
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert!(through_gap, "the step was not avoided");
        // Planned around at plan time (the move set follows the attributes), not by repairs.
        assert_eq!(f.plans(), 1, "replanned");
    }

    /// Digging straight down through dirt (the probe's `dig_down_6`), driven by the follower
    /// in a client that digs through its crosshair: six digs, each aimed a tick before it
    /// starts, and a goal level six blocks down.
    #[test]
    fn dig_down_6_follower() {
        let cfg = Config::default().with_dig(Some(crate::DigCost {
            base: 8.0,
            ticks_per_hardness: 30.0,
            max_hardness: 1.0,
        }));
        let mut w = flat(2);
        w.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
        let f = Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        let status = run(&mut io, f, Goal::Block([0, 64, 0]), 2000);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
        // 26.2 (the version the probe runs).
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-1, -1, 1, 1);
        w.fill_raw([-8, 63, -8], [8, 63, 8], id262("stone"));
        w.fill_raw([-3, 64, -3], [3, 69, 3], id262("dirt"));
        let f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
        let status = run(&mut io, f, Goal::Y(64), 2000);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(Pathfinder::start_block(io.feet())[1], 64);
    }

    /// Drives `f` to `goal` in `io` like [`run`]; also returns the ticks it took and whether
    /// the client still showed a prediction of its own when the follower reported the goal.
    fn run_acked<P: Physics, W: BlockSource>(
        io: &mut SimIo<'_, P, W>,
        f: &mut Follower,
        goal: Goal,
        max: u32,
    ) -> (FollowStatus, u32, bool) {
        f.goto(goal);
        let mut status = FollowStatus::Moving;
        let mut ticks = 0;
        for _ in 0..max {
            status = f.step(io);
            ticks += 1;
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        (status, ticks, io.predictions_pending())
    }

    /// The dig-down world of [`dig_down_6_follower`] and its follower, in 1.8.9 and 26.2.
    fn dig_down_cfg() -> Config {
        Config::default().with_dig(Some(crate::DigCost {
            base: 8.0,
            ticks_per_hardness: 30.0,
            max_hardness: 1.0,
        }))
    }

    fn dig_down_18() -> ghast_physics::v1_8::MemoryWorld {
        let mut w = flat(2);
        w.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
        w
    }

    fn dig_down_262() -> ghast_physics::modern::MemoryWorld262 {
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-1, -1, 1, 1);
        w.fill_raw([-8, 63, -8], [8, 63, 8], id262("stone"));
        w.fill_raw([-3, 64, -3], [3, 69, 3], id262("dirt"));
        w
    }

    /// The last dig of the way down is still the client's prediction when the player lands on
    /// the goal: the follower reports Arrived only after the server's answer.
    #[test]
    fn arrived_waits_for_the_dig_answer() {
        let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
        let w = dig_down_18();
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        let (s, plain, _) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
        assert_eq!(s, FollowStatus::Arrived);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        io.ack_delay = 20;
        let (s, held, pending) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
        assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
        assert!(!pending, "Arrived on an unanswered prediction");
        assert!(held > plain, "no wait: {held} vs {plain} ticks");
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
        let w = dig_down_262();
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
        io.ack_delay = 20;
        let (s, _, pending) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
        assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
        assert!(!pending, "26.2: Arrived on an unanswered prediction");
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    }

    /// The server refuses the last dig: the block comes back under the player, who is moved
    /// back up to where it was dug from; the follower plans again and digs it a second time.
    #[test]
    fn refused_dig_replans() {
        let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
        let w = dig_down_18();
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        io.ack_delay = 10;
        io.refuse = vec![6];
        let mut f = new();
        let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 2000);
        assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
        assert!(!pending);
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
        assert_eq!(io.digs, 7, "the refused block was not dug again");
        assert!(f.stats().replans >= 1, "{:?}", f.stats());
        let w = dig_down_262();
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
        io.ack_delay = 10;
        io.refuse = vec![6];
        let mut f = new();
        let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 2000);
        assert_eq!(s, FollowStatus::Arrived, "26.2: {:?}", io.feet());
        assert!(!pending);
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
        assert_eq!(io.digs, 7, "26.2: the refused block was not dug again");
    }

    /// A block the client may not dig (adventure mode): the follower goes around it at once
    /// instead of holding the button until the move's time limit.
    #[test]
    fn a_forbidden_dig_replans_at_once() {
        let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
        let w = dig_down_18();
        let goal = Goal::Block([0, 64, 0]);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        let (s, plain, _) = run_acked(&mut io, &mut new(), goal.clone(), 2000);
        assert_eq!(s, FollowStatus::Arrived);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
        io.forbidden = vec![[0, 66, 0]];
        let mut f = new();
        let (s, ticks, _) = run_acked(&mut io, &mut f, goal, 2000);
        assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
        // (one for each move that needs the block)
        assert!((1..=4).contains(&f.stats().refused), "{:?}", f.stats());
        assert_eq!(io.world.raw_block(0, 66, 0), Some(3 << 4));
        // The way around takes 7 more digs of about 32 ticks; one time limit alone is 400 ticks.
        assert!(ticks < plain + 350, "{ticks} vs {plain} ticks");
    }

    /// A teleport arrives while the last dig waits for its answer: the follower plans again
    /// from where the server put the player instead of reporting the goal.
    #[test]
    fn teleport_before_the_dig_answer_replans() {
        let w = dig_down_262();
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
        // The player lands on the goal a few ticks after the dig; the teleport comes later.
        io.ack_delay = 25;
        io.teleport = Some((6, 12, [3.5, 70.0, 0.5]));
        let mut f = Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
        let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 3000);
        assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
        assert!(!pending);
        assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
        assert!(f.plans() >= 2, "no plan after the teleport");
    }

    /// Through a closed oak door (the probe's `door_closed`) and an open one, driven by the
    /// follower in a client that clicks through its crosshair; the approach comes in at an
    /// angle, so the walk lines up with the door's free side on its own.
    #[test]
    fn doors_follower() {
        for open in [false, true] {
            for hinge in ["left", "right"] {
                let mut w = ghast_physics::modern::memory_world_26_2();
                w.load_chunks(-2, -2, 2, 2);
                w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
                w.fill_raw([3, 64, -32], [3, 66, 31], id262("stone"));
                for (y, half) in [(64, "lower"), (65, "upper")] {
                    w.set_raw(
                        3,
                        y,
                        0,
                        id262(&format!(
                            "oak_door[facing=east,half={half},hinge={hinge},open={open}]"
                        )),
                    );
                }
                let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, -3.5]);
                let status = run(&mut io, follower(), Goal::Block([7, 64, 2]), 1500);
                assert_eq!(
                    status,
                    FollowStatus::Arrived,
                    "open {open} {hinge}: {:?}",
                    io.feet()
                );
                assert_eq!(io.clicks, u32::from(!open), "open {open} {hinge}");
            }
        }
        // 1.8.9: the door's state is split over both halves.
        let mut w = flat(2);
        w.fill_raw([3, 64, -32], [3, 66, 31], STONE18);
        w.set_raw(3, 64, 0, 64 << 4); // lower half: facing east, closed
        w.set_raw(3, 65, 0, 64 << 4 | 8); // upper half: left hinge
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, -3.5]);
        let status = run(&mut io, follower(), Goal::Block([7, 64, 2]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(io.clicks, 1);
    }

    /// Bridging over a three-wide gap and towering up three blocks (the probe's
    /// `bridge_gap_3` and `tower_up_3`), driven by the follower in a client that places only
    /// where its crosshair, from the pose the server has, is on the clicked face and the new
    /// block clears the player.
    #[test]
    fn bridge_and_tower_follower() {
        let cfg = Config::default().with_place(Some(20.0)).with_parkour(false);
        let follower = || Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
        // 26.2
        let stone = id262("stone");
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-8, 63, -8], [1, 63, 8], stone);
        w.fill_raw([5, 63, -8], [12, 63, 8], stone);
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 2000);
        assert_eq!(
            status,
            FollowStatus::Arrived,
            "bridge 26.2: {:?}",
            io.feet()
        );
        assert_eq!(io.places, 3, "bridge 26.2");
        assert_eq!(
            io.overlapping, 0,
            "bridge 26.2: a place overlapped the player"
        );
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-8, 63, -8], [8, 63, 8], stone);
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([0, 67, 0]), 2000);
        assert_eq!(status, FollowStatus::Arrived, "tower 26.2: {:?}", io.feet());
        assert_eq!(io.places, 3, "tower 26.2");
        assert_eq!(
            io.overlapping, 0,
            "tower 26.2: a place overlapped the player"
        );
        // 1.8.9
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-8, 63, -8], [1, 63, 8], STONE18);
        w.fill_raw([5, 63, -8], [12, 63, 8], STONE18);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 2000);
        assert_eq!(status, FollowStatus::Arrived, "bridge 1.8: {:?}", io.feet());
        let w = flat(2);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([0, 67, 0]), 2000);
        assert_eq!(status, FollowStatus::Arrived, "tower 1.8: {:?}", io.feet());
        assert_eq!(
            io.overlapping, 0,
            "tower 1.8: a place overlapped the player"
        );
    }

    /// A staircase down through dirt to a goal ten lower and ten away, on 26.2, driven by the
    /// follower in a client that digs through its crosshair.
    #[test]
    fn staircase_follower() {
        let cfg = Config::default().with_dig(Some(crate::DigCost {
            base: 8.0,
            ticks_per_hardness: 30.0,
            max_hardness: 1.0,
        }));
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
        w.fill_raw([-32, 64, -32], [31, 80, 31], id262("dirt"));
        w.fill_raw([0, 74, 0], [0, 75, 0], 0);
        let f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 74.0, 0.5]);
        let status = run(&mut io, f, Goal::Block([10, 64, 0]), 6000);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    }

    /// A closed oak trapdoor at head height in a two-high opening, clicked open through the
    /// crosshair (26.2 and 1.8.9).
    #[test]
    fn trapdoor_follower() {
        let mut w = ghast_physics::modern::memory_world_26_2();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
        w.fill_raw([3, 64, -32], [3, 66, 31], id262("stone"));
        w.set_raw(3, 64, 0, 0);
        w.set_raw(
            3,
            65,
            0,
            id262("oak_trapdoor[facing=north,half=bottom,open=false]"),
        );
        let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, -2.5]);
        let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(io.clicks, 1);
        let mut w = flat(2);
        w.fill_raw([3, 64, -32], [3, 66, 31], STONE18);
        w.set_raw(3, 64, 0, 0);
        w.set_raw(3, 65, 0, 96 << 4); // trapdoor, facing north, bottom half, closed
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, -2.5]);
        let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(io.clicks, 1);
    }

    /// A 26.2 block's state id.
    pub(crate) fn id262(spec: &str) -> u16 {
        ghast_data::v26_2::BlockState::parse(spec)
            .unwrap_or_else(|| panic!("{spec}"))
            .id()
    }

    /// Drives a follower in `io` to `goal` for at most `max` ticks.
    pub(crate) fn run<P: Physics, W: BlockSource>(
        io: &mut SimIo<'_, P, W>,
        mut f: Follower,
        goal: Goal,
        max: u32,
    ) -> FollowStatus {
        f.goto(goal);
        let mut status = FollowStatus::Moving;
        for _ in 0..max {
            status = f.step(io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        status
    }

    fn run_corridor<P: Physics, W: BlockSource>(w: &W) {
        let d = drive::<P, _>(
            w,
            [62.5, 4.0, 0.5],
            follower(),
            Goal::Xz { x: 119, z: 0 },
            4000,
        );
        eprintln!("{:?} east: {d:?}", P::VERSION);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        let d = drive::<P, _>(w, d.end, follower(), Goal::Xz { x: 62, z: 0 }, 4000);
        eprintln!("{:?} west: {d:?}", P::VERSION);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    }
}

/// 26.3: the follower through the blocks new in 26.3, in the simulated client of
/// [`tests`] (clicks, digs and places through the crosshair of the pose the server has).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_3"
))]
mod tests_26_3 {
    use super::tests::{SimIo, run};
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::Goal;
    use crate::physics::P263;
    use crate::plan::{Config, Pathfinder};

    fn id(spec: &str) -> u16 {
        ghast_data::v26_3::BlockState::parse(spec)
            .unwrap_or_else(|| panic!("{spec}"))
            .id()
    }

    fn follower() -> Follower {
        Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
    }

    /// Stone floor at y = 63 and a stone wall at x = 3 (y 64..=66) with an opening at z = 0.
    fn walled() -> ghast_physics::modern::MemoryWorld263 {
        let mut w = ghast_physics::modern::memory_world_26_3();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
        w.fill_raw([3, 64, -32], [3, 66, 31], id("stone"));
        w.fill_raw([3, 64, 0], [3, 65, 0], 0);
        w
    }

    /// A closed and an open poplar door, both hinges.
    #[test]
    fn poplar_door() {
        for open in [false, true] {
            for hinge in ["left", "right"] {
                let mut w = walled();
                for (y, half) in [(64, "lower"), (65, "upper")] {
                    w.set_raw(
                        3,
                        y,
                        0,
                        id(&format!(
                            "poplar_door[facing=east,half={half},hinge={hinge},open={open}]"
                        )),
                    );
                }
                let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -3.5]);
                let status = run(&mut io, follower(), Goal::Block([7, 64, 2]), 1500);
                assert_eq!(
                    status,
                    FollowStatus::Arrived,
                    "open {open} {hinge}: {:?}",
                    io.feet()
                );
                assert_eq!(io.clicks, u32::from(!open), "open {open} {hinge}");
            }
        }
    }

    /// A closed poplar fence gate in a poplar fence (1.5 high: no jumping over it).
    #[test]
    fn poplar_fence_gate() {
        let mut w = ghast_physics::modern::memory_world_26_3();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
        w.fill_raw(
            [3, 64, -32],
            [3, 64, 31],
            id("poplar_fence[east=false,north=true,south=true,waterlogged=false,west=false]"),
        );
        w.set_raw(
            3,
            64,
            0,
            id("poplar_fence_gate[facing=east,in_wall=false,open=false,powered=false]"),
        );
        let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -2.5]);
        let status = run(&mut io, follower(), Goal::Block([7, 64, 1]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(io.clicks, 1);
    }

    /// A closed poplar trapdoor at head height in a two-high opening.
    #[test]
    fn poplar_trapdoor() {
        let mut w = walled();
        w.set_raw(
            3,
            65,
            0,
            id("poplar_trapdoor[facing=north,half=bottom,open=false,powered=false,waterlogged=false]"),
        );
        let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -2.5]);
        let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
        assert_eq!(io.clicks, 1);
    }

    /// Up a staircase of half steps (concrete slabs, bottom and double) and the matching
    /// concrete stairs, to a goal three blocks higher.
    #[test]
    fn concrete_slab_staircase() {
        let bottom = id("white_concrete_slab[type=bottom,waterlogged=false]");
        let double = id("white_concrete_slab[type=double,waterlogged=false]");
        let stairs =
            id("red_concrete_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]");
        for (name, step) in [("slabs", None), ("stairs", Some(stairs))] {
            let mut w = ghast_physics::modern::memory_world_26_3();
            w.load_chunks(-2, -2, 2, 2);
            w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
            // x = 2k + 2: a half step at height k, x = 2k + 3: a full block (k = 0, 1, 2).
            for k in 0..3 {
                let x = 2 * k + 2;
                w.fill_raw([x, 64, -1], [x + 1, 63 + k, 1], double);
                w.fill_raw([x, 64 + k, -1], [x, 64 + k, 1], step.unwrap_or(bottom));
                w.fill_raw([x + 1, 64 + k, -1], [x + 1, 64 + k, 1], double);
            }
            w.fill_raw([8, 64, -1], [10, 66, 1], double);
            let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
            let status = run(&mut io, follower(), Goal::Block([9, 67, 0]), 2000);
            assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        }
    }

    /// Shelf mushrooms (ledges at y 0.375..0.6875 that bounce 0.75): the planner does not
    /// stand on a partial block that floats above its cell's bottom (`moves::spot`), so a
    /// mushroom is an obstacle: walked around in the open, and no plan when it is the only
    /// step onto a platform 1.5 high (a bottom slab in its place is climbed, see the check).
    #[test]
    fn shelf_mushroom_is_an_obstacle() {
        let mut w = ghast_physics::modern::memory_world_26_3();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
        w.fill_raw(
            [3, 64, -1],
            [3, 64, 1],
            id("shelf_mushroom[age=1,facing=west]"),
        );
        let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 1500);
        assert_eq!(status, FollowStatus::Arrived, "around: {:?}", io.feet());

        for (step, arrives) in [
            ("shelf_mushroom[age=1,facing=west]", false),
            ("smooth_stone_slab[type=bottom,waterlogged=false]", true),
        ] {
            let mut w = ghast_physics::modern::memory_world_26_3();
            w.load_chunks(-2, -2, 2, 2);
            w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
            w.fill_raw([4, 64, -32], [10, 64, 31], id("stone"));
            w.fill_raw(
                [4, 65, -32],
                [10, 65, 31],
                id("smooth_stone_slab[type=bottom,waterlogged=false]"),
            );
            w.set_raw(3, 64, 0, id(step));
            let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
            let status = run(&mut io, follower(), Goal::Block([6, 65, 0]), 2000);
            assert_eq!(
                status == FollowStatus::Arrived,
                arrives,
                "{step}: {status:?} {:?}",
                io.feet()
            );
        }
    }
}

/// The follower's safety rules, driven in the physics like [`tests`]: setbacks, hazards,
/// pushes, mid-air replans, unreachable goals.
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod tests_safety {
    use super::tests::{SimIo, drive_io, flat};
    use super::{FollowConfig, FollowError, FollowStatus, Follower};
    use crate::Goal;
    use crate::physics::P18;
    use crate::plan::{Config, Pathfinder, PlanError};

    const STONE18: u16 = 1 << 4;

    fn follower() -> Follower {
        Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
    }

    /// An anticheat sets the player back on one move every time: the follower avoids the move
    /// after the second setback instead of replanning the same path forever. In a 1-wide
    /// corridor (no other way) it ends with no path; in the open it goes round.
    #[test]
    fn setback_loops_end() {
        let m = ([9, 64, 0], [10, 64, 0]);
        let mut w = flat(2);
        w.fill_raw([-2, 64, -1], [24, 65, 1], STONE18);
        w.fill_raw([0, 64, 0], [22, 65, 0], 0);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.setback_on = Some(m);
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 4000);
        eprintln!("corridor: {d:?}, {} setbacks, {:?}", io.setbacks, f.stats());
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        // Momentum after a setback at the cell's edge may carry the standing player over once
        // more; those count as loose setbacks.
        assert!(io.setbacks <= 8 && d.ticks < 400, "{d:?}");
        assert_eq!(f.stats().setbacks, io.setbacks);

        let w = flat(2);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.setback_on = Some(m);
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 4000);
        eprintln!("open: {d:?}, {} setbacks, {:?}", io.setbacks, f.stats());
        // The simulated anticheat judges block crossings, so a diagonal that cuts through the
        // same crossing is set back too: each such move is avoided after two setbacks.
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        assert!(
            f.stats().replans <= f.stats().setbacks / 2,
            "{:?}",
            f.stats()
        );
    }

    /// 1.8 still lava.
    const LAVA18: u32 = 11 << 4;

    /// Drives `f` with `io` toward `goal` for at most `max` ticks; also returns whether the
    /// keys were still pressed in the air after a fall deeper than `deep`.
    fn drive_watching(
        io: &mut SimIo<'_, P18, ghast_physics::v1_8::MemoryWorld>,
        f: &mut Follower,
        goal: Goal,
        max: u32,
        deep: f64,
    ) -> (FollowStatus, bool) {
        use super::Io;
        f.goto(goal);
        let mut top = io.feet()[1];
        let mut pressed_deep = false;
        for _ in 0..max {
            let status = f.step(io);
            if status != FollowStatus::Moving {
                return (status, pressed_deep);
            }
            let o = io.observation();
            top = if o.on_ground {
                o.pos[1]
            } else {
                top.max(o.pos[1])
            };
            if !o.on_ground && top - o.pos[1] > deep && io.keys != ghast_physics::Keys::NONE {
                pressed_deep = true;
            }
            io.advance();
        }
        (FollowStatus::Moving, pressed_deep)
    }

    /// A flat world with a 6-deep pit (floor at y 57) along the way at z 1..=4.
    fn beside_a_pit() -> ghast_physics::v1_8::MemoryWorld {
        let mut w = flat(2);
        w.fill_raw([-2, 57, 1], [20, 57, 4], STONE18);
        w.fill_raw([-2, 58, 1], [20, 63, 4], 0);
        w
    }

    /// A push throws the player off the edge into a 6-deep pit beside the way (no block
    /// changes: nothing for the watch to see). The guard lets go of the keys once the fall
    /// passes the allowed drop, avoids the move and plans again after landing at the bottom
    /// (no way out: no path).
    #[test]
    fn deep_fall_ends_the_leg() {
        let w = beside_a_pit();
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.push_at = vec![(10, [0.0, 0.2, 0.45])];
        let mut f = follower();
        let (status, pressed) = drive_watching(&mut io, &mut f, Goal::Block([12, 64, 0]), 600, 3.6);
        eprintln!(
            "{status:?} {:?} {:?} hurts {}",
            io.feet(),
            f.stats(),
            io.hurts
        );
        // Planned again only after landing at the bottom.
        assert_eq!(io.feet()[1], 58.0, "did not land: {:?}", io.feet());
        assert_eq!(f.stats().hazards, 1, "{:?}", f.stats());
        assert!(!pressed, "keys held while falling deep");
        assert_eq!(
            status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath))
        );
    }

    /// A push throws the player into lava beside the way: the follower stops instead of
    /// wading on toward the goal, plans its shortest way out of the lava and goes on from the
    /// shore, never back in.
    #[test]
    fn lava_contact_ends_the_leg() {
        use super::Io;
        let mut w = flat(2);
        w.fill_raw([-2, 62, 1], [20, 62, 4], STONE18);
        w.fill_raw([-2, 63, 1], [20, 63, 4], LAVA18 as u16);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.push_at = vec![(10, [0.0, 0.2, 0.45])];
        let mut f = follower();
        f.goto(Goal::Block([12, 64, 0]));
        let t = crate::class::table(crate::Version::V1_8);
        let (mut status, mut lava, mut left) = (FollowStatus::Moving, 0u32, false);
        let mut lava_x = (f64::INFINITY, f64::NEG_INFINITY);
        for _ in 0..600 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            let p = io.observation().pos;
            if super::touches_hazard(t, &w, p) {
                assert!(!left, "back in the lava at {p:?}");
                lava += 1;
                lava_x = (lava_x.0.min(p[0]), lava_x.1.max(p[0]));
            } else if lava > 0 {
                left = true;
            }
        }
        eprintln!(
            "{status:?} {:?} {:?} hurts {}, {lava} ticks in lava over x {lava_x:?}",
            io.feet(),
            f.stats(),
            io.hurts
        );
        assert!(f.stats().hazards >= 1, "{:?}", f.stats());
        assert_eq!(status, FollowStatus::Arrived);
        // Out the shortest way (to the side it came from), not along the lava to the goal.
        assert!(lava_x.1 - lava_x.0 < 1.5, "waded through lava: {lava_x:?}");
        // Lava holds a player to about 0.02 blocks a tick.
        assert!(lava <= 150, "{lava} ticks in lava");
    }

    /// The server puts the player three blocks up in the air mid-way: the next plan waits for the
    /// landing and starts from the block the player lands in, not from one it falls through.
    #[test]
    fn no_plan_in_mid_air() {
        let w = flat(2);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.teleport_in(10, [5.5, 67.0, 3.5]);
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 600);
        let start = f.path().map(|p| p.steps[0].pos);
        eprintln!("{d:?} {:?} start {start:?}", f.stats());
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        assert_eq!(d.plans, 2, "{d:?}");
        assert_eq!(start, Some([5, 64, 3]));
    }

    /// A knockback throws the player back along its only way (a 1-wide corridor): the move it
    /// was on is not blamed (no ban), so the goal stays reachable.
    #[test]
    fn knockback_does_not_ban_the_move() {
        let mut w = flat(2);
        w.fill_raw([-2, 64, -1], [12, 65, 1], STONE18);
        w.fill_raw([-1, 64, 0], [12, 65, 0], 0);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.push_at = vec![(30, [-4.0, 0.4, 0.0])];
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 1000);
        eprintln!("{d:?} {:?}", f.stats());
        assert_eq!(f.stats().pushed_replans, 1, "{:?}", f.stats());
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    }

    /// Hurt on the way (an attack): the follower checks the end with a fresh plan instead of
    /// reporting arrival from the leg it was hurt in.
    #[test]
    fn hurt_leg_is_not_reported_arrived() {
        let w = flat(2);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.hurt_at = vec![6];
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([10, 64, 0]), 600);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        assert_eq!(d.plans, 2, "{d:?}");
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let d = drive_io(&mut io, &mut f, Goal::Block([10, 64, 0]), 600);
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    }

    /// A flat world of chunks -r..=r with a goal block sealed in stone at `g`.
    fn sealed(r: i32, g: [i32; 3]) -> ghast_physics::v1_8::MemoryWorld {
        let mut w = flat(r);
        w.fill_raw([g[0] - 1, 64, g[2] - 1], [g[0] + 1, 66, g[2] + 1], STONE18);
        w.fill_raw([g[0], 64, g[2]], [g[0], 65, g[2]], 0);
        w
    }

    /// A sealed goal in a world larger than the node budget: every search ends at the budget,
    /// not exhausted. After the first search reached the closest point, a second one from
    /// there that finds nothing closer ends the goal (no walking back and forth between
    /// searches until the replan budget runs out).
    #[test]
    fn capped_search_without_progress_ends() {
        let w = sealed(6, [90, 64, 90]);
        let f = Follower::new(
            Pathfinder::new(Config::default().with_max_nodes(10_000)),
            FollowConfig::default(),
        );
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let mut f = f;
        let d = drive_io(&mut io, &mut f, Goal::Block([90, 64, 90]), 20_000);
        eprintln!("{d:?} {:?}", f.stats());
        assert_eq!(
            d.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{d:?}"
        );
        assert!(d.plans <= 2, "{d:?} {:?}", f.stats());
    }

    /// The measured case: a sealed goal on a 33 × 33 chunk flat world (more than the default
    /// 250 000 nodes). Prints ticks, plans, nodes and the worst follower tick.
    #[test]
    #[ignore = "measurement, about a minute"]
    fn unreachable_on_a_big_world() {
        let w = sealed(16, [200, 64, 200]);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([200, 64, 200]), 20_000);
        eprintln!("{d:?} {:?}", f.stats());
    }

    /// A hungry player (food 6) cannot sprint: the plan check runs the live player, so it
    /// fails the 3-block gap jump (it needs a sprint) and the follower walks round the trench
    /// at once instead of refusing the jump at its edge and replanning there.
    #[test]
    fn plan_check_uses_the_live_player() {
        let mut w = flat(2);
        w.fill_raw([5, 63, -20], [7, 63, 20], 0);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        io.set_food(6);
        let mut f = follower();
        let d = drive_io(&mut io, &mut f, Goal::Block([12, 64, 0]), 2000);
        eprintln!("{d:?} {:?}", f.stats());
        assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
        assert_eq!(f.stats().replans, 0, "{:?}", f.stats());
        assert!(
            f.path().is_some_and(|p| !p
                .steps
                .iter()
                .any(|s| matches!(s.kind, crate::MoveKind::Parkour { gap: 3 }))),
            "{:?}",
            f.path()
        );
    }

    /// A pillar appears in a side column of a diagonal step ahead: watched, so the follower
    /// plans again before it brushes or runs into it.
    #[test]
    fn diagonal_side_column_is_watched() {
        let w = flat(2);
        let pillar = [([7, 64, 6], STONE18.into()), ([7, 65, 6], STONE18.into())];
        let (s, plans, _, _) = super::tests::drive_changing::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Goal::Block([12, 64, 12]),
            8,
            &pillar,
            [7.5, 6.5],
        );
        assert_eq!(s, FollowStatus::Arrived);
        assert_eq!(plans, 2);
    }

    /// A wall appears near the start while a plan spreads over several ticks: the search
    /// already read (and cached) those blocks, so the snapshot taken at its end holds the wall.
    /// The first check after the plan validates the moves ahead anyway and plans again before
    /// the player walks into it.
    #[test]
    fn change_during_a_long_plan_is_seen() {
        let w = flat(3);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let mut f = Follower::new(
            Pathfinder::new(Config::default()),
            // Without the simulated check (which would read the new wall and plan round it).
            FollowConfig::default()
                .with_budget(crate::Budget::nodes(4))
                .with_verify(false),
        );
        f.goto(Goal::Block([30, 64, 0]));
        let mut status = FollowStatus::Moving;
        for t in 0..2000 {
            if t == 2 {
                assert!(f.is_planning());
                for z in -8..=8 {
                    for y in 64..=65 {
                        io.world.set.insert([1, y, z], STONE18.into());
                    }
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        let st = f.stats();
        eprintln!("{status:?} {st:?}");
        assert_eq!(status, FollowStatus::Arrived);
        assert_eq!((st.replans, st.world_replans), (0, 1), "{st:?}");
    }

    /// A wall appears in the water ahead while the player swims: watched while swimming too,
    /// so it swims round it after a replan instead of getting stuck on it.
    #[test]
    fn swimming_paths_are_watched() {
        const WATER18: u32 = 9 << 4;
        let mut w = flat(2);
        w.fill_raw([3, 59, -32], [20, 59, 47], STONE18);
        w.fill_raw([3, 60, -32], [20, 63, 47], WATER18 as u16);
        let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
        let mut f = follower();
        f.goto(Goal::Block([24, 64, 0]));
        let mut status = FollowStatus::Moving;
        let mut placed = false;
        for _ in 0..3000 {
            if !placed && io.feet()[0] > 7.0 {
                placed = true;
                assert!(!super::Io::observation(&io).on_ground, "{:?}", io.feet());
                for z in -1..=1 {
                    for y in 60..=64 {
                        io.world.set.insert([13, y, z], STONE18.into());
                    }
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        let st = f.stats();
        eprintln!("{status:?} {st:?} {:?}", io.feet());
        assert!(placed);
        assert_eq!(status, FollowStatus::Arrived);
        assert_eq!((st.replans, st.world_replans), (0, 1), "{st:?}");
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
mod tests_walk {
    //! Walking while planning: plans that take many ticks (small per-tick budgets here, so the
    //! runs are the same on any machine) do not keep the player standing; each test runs the
    //! same course with the switch off too, which stands.

    use super::tests::{SimIo, flat, maze};
    use super::{FollowConfig, FollowError, FollowStats, FollowStatus, Follower};
    use crate::physics::{P18, P26, Physics};
    use crate::plan::{Config, Pathfinder, PlanError};
    use crate::world::BlockSource;
    use crate::{Budget, Goal};
    use ghast_physics::Keys;

    const STONE18: u16 = 1 << 4;

    #[derive(Debug)]
    struct Run {
        status: FollowStatus,
        ticks: u32,
        /// The first tick the player moved.
        first_move: Option<u32>,
        /// Ticks with the movement keys released after tick `released_from` (to the end).
        released: u32,
        stats: FollowStats,
        end: [f64; 3],
    }

    /// Slow planning: a few nodes and simulated ticks per game tick.
    fn slow(walk: bool) -> FollowConfig {
        FollowConfig::default()
            .with_budget(Budget::nodes(40))
            .with_verify_ticks(40)
            .with_walk_while_planning(walk)
    }

    /// [`Follower::path_changes`] and the steps after a tick, checked against those before it:
    /// other steps never come under the same number, and the steps done are steps of the path.
    fn path_told(
        f: &Follower,
        (changes, steps): (u64, Vec<crate::Step>),
    ) -> (u64, Vec<crate::Step>) {
        let Some(path) = f.path() else {
            assert_eq!(f.steps_done(), 0);
            return (changes, steps);
        };
        assert!((1..=path.steps.len()).contains(&f.steps_done()));
        if f.path_changes() == changes {
            assert_eq!(path.steps, steps, "the same number, another path");
        }
        (f.path_changes(), path.steps.clone())
    }

    /// Drives a follower with `cfg` to `goal`; `each` runs before every tick. Counts the
    /// ticks with the keys released after tick `released_from`.
    #[allow(clippy::too_many_arguments)]
    fn run<P: Physics, W: BlockSource>(
        w: &W,
        feet: [f64; 3],
        pf: Config,
        cfg: FollowConfig,
        goal: Goal,
        max: u32,
        released_from: u32,
        mut each: impl FnMut(u32, &mut SimIo<'_, P, W>, &mut Follower),
    ) -> Run {
        let mut io = SimIo::<P, W>::new(w, feet);
        let mut f = Follower::new(Pathfinder::new(pf), cfg);
        f.goto(goal);
        let mut r = Run {
            status: FollowStatus::Moving,
            ticks: 0,
            first_move: None,
            released: 0,
            stats: FollowStats::default(),
            end: feet,
        };
        let mut prev = io.feet();
        let mut told = (0, Vec::new());
        while r.ticks < max {
            each(r.ticks, &mut io, &mut f);
            r.status = f.step(&mut io);
            r.ticks += 1;
            told = path_told(&f, told);
            if r.status != FollowStatus::Moving {
                break;
            }
            if r.ticks > released_from && io.keys == Keys::NONE {
                r.released += 1;
            }
            io.advance();
            let q = io.feet();
            let moved =
                (q[0] - prev[0]).hypot(q[2] - prev[2]) > 1e-3 || (q[1] - prev[1]).abs() > 1e-3;
            if moved && r.first_move.is_none() {
                r.first_move = Some(r.ticks);
            }
            prev = q;
        }
        r.stats = f.stats();
        r.end = io.feet();
        r
    }

    fn block(p: [f64; 3]) -> [i32; 3] {
        Pathfinder::start_block(p)
    }

    /// A stone floor at y = 63 over chunks -r..=r of a 26.1 world.
    fn flat26(r: i32) -> ghast_physics::modern::MemoryWorld26 {
        let mut w = ghast_physics::modern::memory_world_26_1();
        w.load_chunks(-r, -r, r, r);
        let stone = ghast_data::v26_1::Block::STONE.default_state().id();
        w.fill_raw(
            [-16 * r, 63, -16 * r],
            [16 * r + 15, 63, 16 * r + 15],
            stone,
        );
        w
    }

    /// A long plan (many ticks of search and check): the player starts walking within a few
    /// ticks instead of standing until the whole plan is ready, and arrives sooner.
    #[test]
    fn long_plans_start_walking_at_once() {
        fn course<P: Physics, W: BlockSource>(w: &W) {
            let (from, goal) = ([-60.5, 64.0, 0.5], Goal::Block([70, 64, 5]));
            let go = |walk| {
                run::<P, W>(
                    w,
                    from,
                    Config::default(),
                    slow(walk),
                    goal.clone(),
                    4000,
                    0,
                    |_, _, _| {},
                )
            };
            let (on, off) = (go(true), go(false));
            assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
            assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
            assert!(off.first_move.unwrap() > 10, "{off:?}");
            assert!(on.first_move.unwrap() <= 3, "{on:?}");
            assert!(on.ticks + 10 < off.ticks, "on {on:?}\noff {off:?}");
            assert_eq!((on.stats.plans, on.stats.replans), (1, 0), "{on:?}");
        }
        course::<P18, _>(&flat(4));
        course::<P26, _>(&flat26(4));
    }

    /// A maze. Found in one tick and checked over many, the path's checked part is walked
    /// meanwhile: it arrives sooner. Found over many ticks, the walk follows the way the search
    /// expects, which in a maze may be a dead end the search leaves later: the finished path is
    /// then joined by a small search, and the run is about as long as standing (not longer
    /// than 2 %) but hardly stands.
    #[test]
    fn mazes_are_walked_while_planning() {
        let n = 15;
        let mut w = flat(4);
        maze(&mut w, (-n, -n), n, 2, 9);
        let from = [f64::from(-n - 3) + 0.5, 64.0, f64::from(-n + 1) + 0.5];
        let goal = Goal::Block([n + 2, 64, n - 2]);
        let go = |cfg: FollowConfig, walk| {
            run::<P18, _>(
                &w,
                from,
                Config::default(),
                cfg.with_walk_while_planning(walk),
                goal.clone(),
                20_000,
                0,
                |_, _, _| {},
            )
        };
        let checked = FollowConfig::default()
            .with_budget(Budget::nodes(2000))
            .with_verify_ticks(40);
        let (on, off) = (go(checked.clone(), true), go(checked, false));
        for r in [&on, &off] {
            assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
        }
        assert!(off.first_move.unwrap() > 4, "{off:?}");
        assert!(on.first_move.unwrap() <= 2, "{on:?}");
        assert!(on.ticks + 3 < off.ticks, "on {on:?}\noff {off:?}");
        let (on, off) = (go(slow(true), true), go(slow(false), false));
        for r in [&on, &off] {
            assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
        }
        assert!(on.first_move.unwrap() <= 3, "{on:?}");
        assert!(
            on.ticks <= off.ticks + off.ticks / 50,
            "on {on:?}\noff {off:?}"
        );
        assert!(
            on.stats.standing_ticks * 4 < off.stats.standing_ticks,
            "on {on:?}\noff {off:?}"
        );
    }

    /// A node budget smaller than the way: one partial path after another. The next leg is
    /// planned from a leg's end while the player walks its last moves: no stop at leg ends.
    #[test]
    fn partial_legs_run_on() {
        let w = flat(4);
        let pf = Config::default().with_max_nodes(40);
        let go = |walk| {
            run::<P18, _>(
                &w,
                [-60.5, 64.0, 0.5],
                pf.clone(),
                slow(walk),
                Goal::Block([70, 64, 0]),
                4000,
                0,
                |_, _, _| {},
            )
        };
        let (on, off) = (go(true), go(false));
        assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
        assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
        assert!(off.stats.partial_paths >= 2, "{off:?}");
        assert!(on.stats.partial_paths >= 2, "{on:?}");
        assert!(
            on.stats.standing_ticks * 4 < off.stats.standing_ticks,
            "on {on:?}\noff {off:?}"
        );
        assert!(on.ticks < off.ticks, "on {on:?}\noff {off:?}");
    }

    /// A moving goal: `retarget` keeps the player walking while the new goal is planned;
    /// `goto` stops it for the first slices of the plan.
    #[test]
    fn retarget_keeps_walking() {
        let w = flat(4);
        let go = |retarget: bool| {
            run::<P18, _>(
                &w,
                [0.5, 64.0, 0.5],
                Config::default(),
                slow(true),
                Goal::Block([40, 64, 0]),
                4000,
                30,
                |t, _, f| {
                    if t == 30 {
                        let g = Goal::Block([45, 64, 12]);
                        if retarget {
                            f.retarget(g);
                        } else {
                            f.goto(g);
                        }
                    }
                },
            )
        };
        let (on, off) = (go(true), go(false));
        assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
        assert_eq!(block(on.end), [45, 64, 12], "{on:?}");
        assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
        assert_eq!(on.stats.standing_ticks, 0, "on {on:?}\noff {off:?}");
        assert!(off.stats.standing_ticks >= 1, "on {on:?}\noff {off:?}");
    }

    /// A wall appears across the way: the replan runs while the player finishes its move
    /// and goes on round the wall with less standing still.
    #[test]
    fn change_ahead_replans_on_the_move() {
        let w = flat(4);
        let go = |walk| {
            run::<P18, _>(
                &w,
                [0.5, 64.0, 0.5],
                Config::default(),
                slow(walk),
                Goal::Block([30, 64, 0]),
                4000,
                40,
                |t, io, _| {
                    if t == 40 {
                        for z in -8..=8 {
                            for y in 64..=65 {
                                io.world.set.insert([15, y, z], STONE18.into());
                            }
                        }
                    }
                },
            )
        };
        let (on, off) = (go(true), go(false));
        for r in [&on, &off] {
            assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
            assert_eq!(r.stats.world_replans, 1, "{r:?}");
        }
        assert!(
            on.stats.standing_ticks * 2 < off.stats.standing_ticks,
            "on {on:?}\noff {off:?}"
        );
        assert!(on.released < off.released, "on {on:?}\noff {off:?}");
    }

    /// An unreachable goal (sealed in) on a large world: the player walks toward the closest
    /// place while the search floods the world, instead of standing until it gives up. A search
    /// that ends early (`AllOf`: a kind of goal none does for) takes it to the same place.
    #[test]
    fn unreachable_goal_walks_meanwhile() {
        let mut w = flat(6);
        w.fill_raw([48, 64, -2], [52, 68, 2], STONE18);
        w.fill_raw([50, 64, 0], [50, 65, 0], 0);
        let go = |walk, goal| {
            let cfg = FollowConfig::default()
                .with_budget(Budget::nodes(2000))
                .with_walk_while_planning(walk);
            run::<P18, _>(
                &w,
                [0.5, 64.0, 0.5],
                Config::default(),
                cfg,
                goal,
                4000,
                0,
                |_, _, _| {},
            )
        };
        let block = Goal::Block([50, 64, 0]);
        let slow = Goal::AllOf(vec![block.clone()]);
        let (on, off) = (go(true, slow.clone()), go(false, slow));
        let early = go(false, block);
        for r in [&on, &off, &early] {
            assert_eq!(
                r.status,
                FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
                "{r:?}"
            );
            assert_eq!(r.stats.plans, 1, "{r:?}");
            assert_eq!(
                Pathfinder::start_block(r.end),
                Pathfinder::start_block(off.end),
                "{r:?}"
            );
        }
        assert!(off.first_move.unwrap() > 20, "{off:?}");
        assert!(on.first_move.unwrap() <= 3, "{on:?}");
        assert!(on.ticks < off.ticks, "on {on:?}\noff {off:?}");
        assert!(
            early.stats.expanded * 4 < off.stats.expanded,
            "early {early:?}\noff {off:?}"
        );
    }

    /// A trench to jump on the way: while the plan is not final the player walks only plain
    /// moves, so it never jumps (or stands past the take-off) before the plan with the jump
    /// is checked from the live player.
    #[test]
    fn no_gap_jump_before_the_plan_is_final() {
        let mut w = flat(4);
        // Walls 1..=8 apart: a corridor along +X, a 2-wide trench at x = 20..=21.
        w.fill_raw([-8, 64, -2], [40, 66, -2], STONE18);
        w.fill_raw([-8, 64, 2], [40, 66, 2], STONE18);
        w.fill_raw([20, 59, -1], [21, 63, 1], 0);
        let mut planning_past = 0;
        let r = run::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Config::default(),
            slow(true),
            Goal::Block([35, 64, 0]),
            4000,
            0,
            |_, io, f| {
                if f.is_planning() && io.feet()[0] > 19.7 {
                    planning_past += 1;
                }
            },
        );
        assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
        assert_eq!(planning_past, 0, "{r:?}");
        assert!(r.first_move.unwrap() <= 3, "{r:?}");
        assert!(r.end[1] >= 64.0, "{r:?}");
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_escape {
    //! A player inside a hazard (a portal it arrived through, a cobweb, lava beside a shore)
    //! plans its way out and walks on, on a legacy and a 26.x version.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// Raw ids of the blocks the courses use.
    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        portal: u16,
        web: u16,
        lava: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        portal: 90 << 4 | 1,
        web: 30 << 4,
        lava: 11 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            portal: id("nether_portal[axis=x]"),
            web: id("cobweb"),
            lava: id("lava"),
        }
    }

    /// The courses: a hazard at the origin of a flat stone floor (y 63), the goal 6 east.
    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// Standing in a nether portal (both blocks of the body).
        Portal,
        /// Standing in a cobweb.
        Web,
        /// Standing in a 1-deep lava pool 5x5, the shore 2 blocks away, one block up.
        Lava,
    }

    /// Fills `course` into a world through `fill` (a `fill_raw`).
    fn build(course: Course, ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        match course {
            Course::Portal => fill([0, 64, 0], [0, 65, 0], ids.portal),
            Course::Web => fill([0, 64, 0], [0, 64, 0], ids.web),
            Course::Lava => {
                fill([-2, 62, -2], [2, 62, 2], ids.stone);
                fill([-2, 63, -2], [2, 63, 2], ids.lava);
            }
        }
    }

    /// The start feet of `course`.
    fn start(course: Course) -> [f64; 3] {
        match course {
            Course::Lava => [0.5, 63.0, 0.5],
            _ => [0.5, 64.0, 0.5],
        }
    }

    /// Plans from the hazard: the path leaves it and never enters one again. Then the
    /// follower walks it to the goal: arrived, no hazard stop, out of the hazard soon and
    /// never back in.
    fn escape<P: Physics, W: BlockSource>(w: &W, version: Version, course: Course) {
        let feet = start(course);
        let lava = matches!(course, Course::Lava);
        let name = &format!("{version:?} {course:?}");
        let goal = Goal::Block([6, 64, 0]);
        let from = Pathfinder::start_block_in(version, w, feet);
        let path = Pathfinder::new(Config::default())
            .plan(version, w, from, &goal)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let t = crate::class::table(version);
        let hazard = |p: [i32; 3]| {
            (p[1]..=p[1] + 1).any(|y| {
                super::class_at(t, w, [p[0], y, p[2]])
                    .unwrap()
                    .has(crate::class::flag::AVOID | crate::class::flag::LAVA)
            })
        };
        let out = path.steps.iter().position(|s| !hazard(s.pos));
        let out = out.unwrap_or_else(|| panic!("{name}: never out: {path:?}"));
        assert!(out >= 1, "{name}: started out of the hazard");
        for s in &path.steps[out..] {
            assert!(!hazard(s.pos), "{name}: step {s:?} back in a hazard");
        }
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let mut io = SimIo::<P, W>::new(w, feet);
        let (mut status, mut ticks, mut out_at) = (FollowStatus::Moving, 0u32, None);
        while ticks < 1500 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            ticks += 1;
            let inside = super::touches_hazard(t, w, io.feet());
            match out_at {
                None if !inside => out_at = Some(ticks),
                Some(_) => assert!(!inside, "{name}: back in a hazard at tick {ticks}"),
                None => {}
            }
        }
        eprintln!(
            "{name}: {status:?} in {ticks} ticks, out at {out_at:?}, {:?}",
            f.stats()
        );
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        // Lava slows a player wading on its floor: 2.5 blocks to the shore take about 60
        // ticks (1.8.9 64, 26.4 62); swimming up instead never reached a step and doubled it.
        let max = if lava { 75 } else { 40 };
        assert!(
            out_at.is_some_and(|t| t <= max),
            "{name}: out at {out_at:?}"
        );
        assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
        // One plan out (and the follower's first check), no replan after a stuck step.
        assert!(f.stats().plans <= 2, "{name}: {:?}", f.stats());
    }

    #[test]
    fn start_inside_a_hazard_1_8() {
        for course in [Course::Portal, Course::Web, Course::Lava] {
            let mut w = super::tests::flat(2);
            build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            escape::<P18, _>(&w, Version::V1_8, course);
        }
    }

    #[test]
    fn start_inside_a_hazard_26_4() {
        let ids = ids_26_4();
        for course in [Course::Portal, Course::Web, Course::Lava] {
            let mut w = ghast_physics::modern::memory_world_26_4();
            w.load_chunks(-2, -2, 2, 2);
            build(course, ids, |a, b, r| w.fill_raw(a, b, r));
            escape::<P264, _>(&w, Version::V26_4, course);
        }
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_ends {
    //! Area goals (`Y`, `Near`, `Xz`) end standing on a floor when one is a few nodes past the
    //! first swimming or climbing node that reaches them; released there, the player stays.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::moves::NodeKind;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        /// A ladder on the west face of a block (facing west).
        ladder: u16,
        water: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        ladder: 65 << 4 | 4,
        water: 9 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            ladder: id("ladder[facing=west]"),
            water: id("water"),
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// `Y(70)` up a ladder on a tower's west face whose top is the goal height too.
        LadderUp,
        /// `Xz` of a ladder column, from the top of a 2-high tower: its foot is a floor.
        LadderDown,
        /// `Near` a point in a 2-deep pool with a 1-block island in reach.
        Pool,
    }

    /// Builds `course` on a stone floor (y 63); its start feet and goal.
    fn build(
        course: Course,
        ids: Ids,
        mut fill: impl FnMut([i32; 3], [i32; 3], u16),
    ) -> ([f64; 3], Goal) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        match course {
            Course::LadderUp => {
                fill([3, 64, -1], [5, 69, 1], ids.stone);
                fill([2, 64, 0], [2, 70, 0], ids.ladder);
                ([-3.5, 64.0, 0.5], Goal::Y(70))
            }
            Course::LadderDown => {
                fill([3, 64, -1], [5, 65, 1], ids.stone);
                fill([2, 64, 0], [2, 66, 0], ids.ladder);
                ([4.5, 66.0, 0.5], Goal::Xz { x: 2, z: 0 })
            }
            Course::Pool => {
                fill([1, 62, -4], [9, 63, 4], ids.water);
                fill([1, 61, -4], [9, 61, 4], ids.stone);
                fill([4, 62, 0], [4, 63, 0], ids.stone);
                let goal = Goal::Near {
                    pos: [4, 63, 0],
                    radius: 2.5,
                };
                ([-2.5, 64.0, 0.5], goal)
            }
        }
    }

    /// The plan ends on a floor; the follower arrives there and the player is still there 40
    /// ticks after the keys were released.
    fn ends_on_a_floor<P: Physics, W: BlockSource>(
        w: &W,
        version: Version,
        c: Course,
        s: [f64; 3],
        goal: Goal,
    ) {
        let name = format!("{version:?} {c:?}");
        let from = Pathfinder::start_block_in(version, w, s);
        let path = Pathfinder::new(Config::default())
            .plan(version, w, from, &goal)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let last = path.steps.last().unwrap();
        eprintln!(
            "{name}: ends {:?} {:?} after {} steps",
            last.pos,
            last.node,
            path.steps.len()
        );
        assert_eq!(last.node, NodeKind::Ground, "{name}: {path:?}");
        assert!(goal.is_reached(last.pos), "{name}");
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let mut io = SimIo::<P, W>::new(w, s);
        let mut status = FollowStatus::Moving;
        for _ in 0..1500 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        let at = io.feet();
        for _ in 0..40 {
            f.step(&mut io);
            io.advance();
        }
        let now = io.feet();
        assert!(
            (now[1] - at[1]).abs() < 0.1 && goal.is_reached(Pathfinder::start_block(now)),
            "{name}: arrived at {at:?}, 40 ticks later at {now:?}"
        );
    }

    #[test]
    fn area_goals_end_on_a_floor() {
        for c in [Course::LadderUp, Course::LadderDown, Course::Pool] {
            let mut w = super::tests::flat(2);
            let (s, goal) = build(c, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            ends_on_a_floor::<P18, _>(&w, Version::V1_8, c, s, goal);
            let mut w = ghast_physics::modern::memory_world_26_4();
            w.load_chunks(-2, -2, 2, 2);
            let (s, goal) = build(c, ids_26_4(), |a, b, r| w.fill_raw(a, b, r));
            ends_on_a_floor::<P264, _>(&w, Version::V26_4, c, s, goal);
        }
    }

    /// A `Block` goal is exact: in the water it ends in the water.
    #[test]
    fn block_goals_end_where_asked() {
        let mut w = super::tests::flat(2);
        let (s, _) = build(Course::Pool, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        let path = Pathfinder::new(Config::default())
            .plan(
                Version::V1_8,
                &w,
                Pathfinder::start_block(s),
                &Goal::Block([3, 63, 0]),
            )
            .unwrap();
        let last = path.steps.last().unwrap();
        assert_eq!((last.pos, last.node), ([3, 63, 0], NodeKind::Swim));
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_triggers {
    //! Redstone triggers (tripwire, pressure plates) are passable at a cost, not hazards;
    //! a step down of more than half a block onto farmland (it may trample) is not planned.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Path, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        tripwire: u16,
        plate: u16,
        farmland: u16,
        slab: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        tripwire: 132 << 4,
        plate: 70 << 4,
        farmland: 60 << 4,
        slab: 44 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            tripwire: id("tripwire"),
            plate: id("stone_pressure_plate"),
            farmland: id("farmland"),
            slab: id("smooth_stone_slab[type=bottom]"),
        }
    }

    fn plan<W: BlockSource>(w: &W, v: Version, from: [i32; 3], to: [i32; 3]) -> Path {
        Pathfinder::new(Config::default())
            .plan(v, w, from, &Goal::Block(to))
            .unwrap_or_else(|e| panic!("{v:?} {from:?} -> {to:?}: {e:?}"))
    }

    fn cells(p: &Path) -> Vec<[i32; 3]> {
        p.steps.iter().map(|s| s.pos).collect()
    }

    /// Runs the follower to `to` from feet `s`: arrived, no hazard stop, no replan.
    fn follow<P: Physics, W: BlockSource>(w: &W, s: [f64; 3], to: [i32; 3], name: &str) {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block(to));
        let mut io = SimIo::<P, W>::new(w, s);
        let mut status = FollowStatus::Moving;
        for _ in 0..1000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        let st = f.stats();
        assert_eq!((st.hazards, st.replans), (0, 0), "{name}: {st:?}");
    }

    /// Fills the courses: a stone floor (y 63); a 1-wide corridor along +x at z = 0 (walls at
    /// z = +-1, x 2..=14) with a tripwire at x 5; an open field at z 6.. with a tripwire line at
    /// x 5, z 4..=8 and a pressure plate at (5, 64, 12) between walls with a 3-wide gap; a slab on
    /// a block at (0, 64..65, 20) beside farmland at (1, 64, 20), stone around.
    fn build(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        fill([2, 64, -1], [14, 65, -1], ids.stone);
        fill([2, 64, 1], [14, 65, 1], ids.stone);
        fill([5, 64, 0], [5, 64, 0], ids.tripwire);
        fill([5, 64, 4], [5, 64, 8], ids.tripwire);
        fill([5, 64, 10], [5, 65, 10], ids.stone);
        fill([5, 64, 14], [5, 65, 14], ids.stone);
        fill([5, 64, 12], [5, 64, 12], ids.plate);
        fill([0, 64, 20], [0, 64, 20], ids.stone);
        fill([0, 65, 20], [0, 65, 20], ids.slab);
        fill([1, 63, 20], [1, 63, 20], ids.stone);
        fill([1, 64, 20], [1, 64, 20], ids.farmland);
        fill([-1, 64, 19], [1, 66, 19], ids.stone);
        fill([-1, 64, 21], [1, 66, 21], ids.stone);
    }

    fn check<P: Physics, W: BlockSource>(w: &W, v: Version) {
        // Through the corridor's tripwire: the only way, walked like any other.
        let p = plan(w, v, [0, 64, 0], [8, 64, 0]);
        assert!(cells(&p).contains(&[5, 64, 0]), "{v:?}: {:?}", cells(&p));
        follow::<P, W>(w, [0.5, 64.0, 0.5], [8, 64, 0], &format!("{v:?} corridor"));
        // Round a short tripwire line in the open.
        let p = plan(w, v, [2, 64, 6], [8, 64, 6]);
        assert!(
            cells(&p)
                .iter()
                .all(|c| !(c[0] == 5 && (4..=8).contains(&c[2]))),
            "{v:?}: {:?}",
            cells(&p)
        );
        // Round a pressure plate in a 3-wide gap.
        let p = plan(w, v, [2, 64, 12], [8, 64, 12]);
        assert!(!cells(&p).contains(&[5, 64, 12]), "{v:?}: {:?}", cells(&p));
        // Never off the slab straight down onto the farmland (0.56 down).
        let p =
            Pathfinder::new(Config::default()).plan(v, w, [0, 65, 20], &Goal::Block([1, 64, 20]));
        if let Ok(p) = &p {
            let c = cells(p);
            assert!(
                !c.windows(2)
                    .any(|s| s[0] == [0, 65, 20] && s[1] == [1, 64, 20]),
                "{v:?}: {c:?}"
            );
        }
    }

    #[test]
    fn triggers_and_farmland() {
        let mut w = super::tests::flat(2);
        build(IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        check::<P18, _>(&w, Version::V1_8);
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        build(ids_26_4(), |a, b, r| w.fill_raw(a, b, r));
        check::<P264, _>(&w, Version::V26_4);
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_interrupt {
    //! A death, a respawn or a dimension change ends the goal (its coordinates were meant for
    //! the old life / dimension): `FollowError::Interrupted`, keys released, no walking on.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
    use crate::Goal;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;

    /// Walks toward (20, 64, 0) and dies (`die`) or respawns elsewhere at tick 10.
    fn interrupted<P: Physics, W: BlockSource>(w: &W, die: bool) {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block([20, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        if !die {
            io.respawns = true;
            io.teleport_in(10, [-6.5, 64.0, 7.5]);
        }
        let mut status = FollowStatus::Moving;
        for t in 0..400 {
            if die && t == 10 {
                io.dead = true;
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(
            status,
            FollowStatus::Failed(FollowError::Interrupted),
            "die {die}: {:?}",
            io.feet()
        );
        assert_eq!(io.keys, ghast_physics::Keys::NONE);
        assert!(io.observation().pos[0] < 8.0, "die {die}: walked on");
    }

    #[test]
    fn death_and_respawn_interrupt() {
        let w = super::tests::flat(2);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        m.fill_raw([-32, 63, -32], [47, 63, 47], stone);
        for die in [false, true] {
            interrupted::<P18, _>(&w, die);
            interrupted::<P264, _>(&m, die);
        }
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_watch_jumps {
    //! The watch list of a diagonal gap jump holds the cells the jump sweeps at the
    //! take-off's feet and head height (not the cells of a jump along the diagonal).

    use crate::jump::{Frame, Jumps, Key, select};
    use crate::moves::MoveKind;
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// Stepping stones over a pit: (0, 63, 0) to (2, 63, 1) (gap 1, one to the side) to
    /// (5, 62, 3) (gap 2, two to the side, one down).
    fn stones(stone: u16, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-4, 58, -4], [12, 58, 12], stone);
        for p in [[0, 63, 0], [2, 63, 1], [5, 62, 3]] {
            fill(p, p, stone);
        }
    }

    fn check<W: BlockSource>(w: &W, v: Version) {
        let cfg = Config::default().with_diagonal_jumps(true);
        let path = Pathfinder::new(cfg)
            .plan(v, w, [0, 64, 0], &Goal::Block([5, 63, 3]))
            .unwrap_or_else(|e| panic!("{v:?}: {e:?}"));
        let t = crate::class::table(v);
        let mut diagonal = 0;
        for s in path.steps.windows(2) {
            let MoveKind::Parkour { gap } = s[1].kind else {
                continue;
            };
            let a = s[0].pos;
            let (frame, along, side) = Frame::of((s[1].pos[0] - a[0], s[1].pos[2] - a[2])).unwrap();
            if side == 0 {
                continue;
            }
            diagonal += 1;
            let key = Key {
                gap,
                dy: (s[1].feet_y - s[0].feet_y).round() as i8,
                run: u8::try_from(along - i32::from(gap) - 1).unwrap(),
                side: u8::try_from(side).unwrap(),
            };
            let spec = select(&Jumps::of(v), a, frame, key, true, |q| {
                super::class_at(t, w, q).unwrap()
            })
            .unwrap_or_else(|| panic!("{v:?}: no mode for {key:?}"));
            let (cells, n) = super::watched(v, Some(&s[0]), &s[1]);
            for c in spec
                .cells
                .iter()
                .filter(|c| !c.speed && (0..=1).contains(&c.up))
            {
                let q = frame.at(a, c.along, c.side, c.up);
                assert!(
                    cells[..n].contains(&q),
                    "{v:?} {key:?}: {q:?} not watched in {:?}",
                    &cells[..n]
                );
            }
        }
        assert!(diagonal >= 1, "{v:?}: no diagonal jump in {path:?}");
    }

    #[test]
    fn diagonal_jump_cells_are_watched() {
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-1, -1, 1, 1);
        stones(1 << 4, |a, b, r| w.fill_raw(a, b, r));
        check(&w, Version::V1_8);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-1, -1, 1, 1);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        stones(stone, |a, b, r| m.fill_raw(a, b, r));
        check(&m, Version::V26_4);
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_commit {
    //! A new goal set while a move is under way that cannot be broken off (a gap jump, a deep
    //! drop, a jump up, any tick in the air) finishes that move first: the player never drops
    //! into the gap or drifts off the landing with its keys released.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower, Io};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        lava: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        lava: 11 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            lava: id("lava"),
        }
    }

    /// The courses, in a corridor along +x (floor y = 63, walls at z = -2 and 2), the move of
    /// interest out of x = 9.
    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// A gap this wide over lava (9 deep).
        Gap(i32),
        /// A 3-block drop onto x = 10, a pit soon after it (x 12-13, lava 4 deep), the floor
        /// on from x = 14.
        Drop,
        /// A jump up one block, onto x = 10.
        JumpUp,
    }

    fn build(course: Course, ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-8, 63, -3], [40, 63, 3], ids.stone);
        fill([-8, 56, -2], [40, 67, -2], ids.stone);
        fill([-8, 56, 2], [40, 67, 2], ids.stone);
        match course {
            Course::Gap(g) => {
                fill([10, 55, -1], [9 + g, 63, 1], 0);
                fill([10, 55, -1], [9 + g, 55, 1], ids.lava);
            }
            Course::Drop => {
                fill([10, 60, -1], [40, 63, 1], 0);
                fill([10, 60, -1], [40, 60, 1], ids.stone);
                fill([12, 56, -1], [13, 60, 1], 0);
                fill([12, 56, -1], [13, 56, 1], ids.lava);
            }
            Course::JumpUp => fill([10, 64, -1], [40, 64, 1], ids.stone),
        }
    }

    fn goal(course: Course) -> Goal {
        match course {
            Course::Gap(_) => Goal::Block([25, 64, 0]),
            Course::Drop => Goal::Block([25, 61, 0]),
            Course::JumpUp => Goal::Block([25, 65, 0]),
        }
    }

    /// The far end of the move of interest along x (the player is in the air for it while
    /// 8.5 < x < this).
    fn end_x(course: Course) -> f64 {
        match course {
            Course::Gap(g) => 10.0 + f64::from(g),
            Course::Drop | Course::JumpUp => 10.7,
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call {
        None,
        Goto,
        Retarget,
    }

    /// Follows `course` and calls `call` (to the same goal) on the `nth` tick in the air of
    /// the move of interest (1 = first). Returns the status, whether the call was made, the
    /// ticks in the air of that move, whether the player touched lava and its hurts.
    fn follow<P: Physics, W: BlockSource>(
        w: &W,
        course: Course,
        call: Call,
        nth: u32,
    ) -> (FollowStatus, bool, u32, bool, u32) {
        let goal = goal(course);
        let t = crate::class::table(P::VERSION);
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let (mut status, mut air, mut called, mut lava) = (FollowStatus::Moving, 0, false, false);
        for _ in 0..1500 {
            let o = io.observation();
            if !o.on_ground && o.pos[0] > 8.5 && o.pos[0] < end_x(course) && o.pos[1] > 60.9 {
                air += 1;
                if air == nth {
                    called = true;
                    match call {
                        Call::None => {}
                        Call::Goto => f.goto(goal.clone()),
                        Call::Retarget => f.retarget(goal.clone()),
                    }
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            lava |= super::touches_hazard(t, w, io.feet());
        }
        (status, called, air, lava, io.hurts)
    }

    /// Every call at every tick in the air: arrives, never in the lava, never hurt. Returns
    /// the failed cases.
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version, course: Course) -> Vec<String> {
        let (status, _, air, lava, hurts) = follow::<P, W>(w, course, Call::None, 0);
        let name = format!("{v:?} {course:?}");
        assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
        assert!(!lava && hurts == 0, "{name}: hurt without a call");
        assert!(air >= 3, "{name}: {air} ticks in the air");
        let mut failed = Vec::new();
        for call in [Call::Goto, Call::Retarget] {
            for nth in 1..=air {
                let (status, called, _, lava, hurts) = follow::<P, W>(w, course, call, nth);
                if !called || status != FollowStatus::Arrived || lava || hurts > 0 {
                    failed.push(format!(
                        "{name} {call:?} at air tick {nth}/{air}: called {called}, {status:?}, \
                         lava {lava}, hurts {hurts}"
                    ));
                }
            }
        }
        failed
    }

    const COURSES: [Course; 4] = [Course::Gap(3), Course::Gap(4), Course::Drop, Course::JumpUp];

    fn report(failed: &[String]) {
        for f in failed {
            eprintln!("{f}");
        }
        assert!(failed.is_empty(), "{} failed cases", failed.len());
    }

    #[test]
    fn new_goal_mid_move_1_8() {
        let mut failed = Vec::new();
        for course in COURSES {
            let mut w = super::tests::flat(2);
            w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
            build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            failed.extend(check::<P18, _>(&w, Version::V1_8, course));
        }
        report(&failed);
    }

    #[test]
    fn new_goal_mid_move_26_4() {
        let ids = ids_26_4();
        let mut failed = Vec::new();
        for course in COURSES {
            let mut w = ghast_physics::modern::memory_world_26_4();
            w.load_chunks(-2, -2, 2, 2);
            build(course, ids, |a, b, r| w.fill_raw(a, b, r));
            failed.extend(check::<P264, _>(&w, Version::V26_4, course));
        }
        report(&failed);
    }

    /// A parkour course over lava (gaps 2, 3, 4 level, 2 up one, 1 down one), the goal set
    /// again on every tick with `retarget`: arrives, never in the lava. Each plan finishes
    /// within its tick here (a plan restarted on every tick that needs more never ends).
    fn storm<P: Physics, W: BlockSource>(w: &W, v: Version) {
        let goal = Goal::Block([34, 64, 0]);
        let t = crate::class::table(v);
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let cfg = FollowConfig::default()
            .with_budget(crate::Budget::UNLIMITED)
            .with_verify_ticks(100_000);
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
        f.goto(goal.clone());
        let mut status = FollowStatus::Moving;
        for _ in 0..2000 {
            f.retarget(goal.clone());
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            assert!(
                !super::touches_hazard(t, w, io.feet()),
                "{v:?}: in the lava at {:?}",
                io.feet()
            );
        }
        assert_eq!(status, FollowStatus::Arrived, "{v:?}: {:?}", io.feet());
        assert_eq!(io.hurts, 0, "{v:?}: hurt");
    }

    fn parkour(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        build(Course::Gap(1), ids, &mut fill);
        // Pits (air down to lava at y 55) and platforms along x.
        let pit = |fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), a: i32, b: i32| {
            fill([a, 55, -1], [b, 63, 1], 0);
            fill([a, 55, -1], [b, 55, 1], ids.lava);
        };
        pit(&mut fill, 5, 6);
        pit(&mut fill, 10, 12);
        pit(&mut fill, 15, 18);
        pit(&mut fill, 21, 22);
        fill([23, 64, -1], [25, 64, 1], ids.stone);
        pit(&mut fill, 26, 26);
    }

    #[test]
    fn retarget_storm_on_a_parkour_course() {
        let mut w = super::tests::flat(2);
        w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
        parkour(IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        storm::<P18, _>(&w, Version::V1_8);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        parkour(ids_26_4(), |a, b, r| m.fill_raw(a, b, r));
        storm::<P264, _>(&m, Version::V26_4);
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_trigger_sweep {
    //! A pressure plate the body sweeps over without standing on it (the side column of a
    //! diagonal, the inner corner of a turn, the cells a gap jump passes) is set off like one
    //! stood on: the way round it is taken where there is one.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        plate: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        plate: 70 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            plate: id("stone_pressure_plate"),
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// Plates in one side column of every step of a diagonal line (0, 0) -> (4, 4).
        Diagonal,
        /// A turn round an inner corner holding a plate: east along z = 0, then north along
        /// x = 3 (walls fill the rest of the square).
        Corner,
        /// A pit `pit` wide from x = 1 in a 1-wide corridor, a plate on the block after it,
        /// `dy` lower than the take-off, the floor on from there at that height.
        Jump { pit: i32, dy: i32 },
    }

    const COURSES: [Course; 6] = [
        Course::Diagonal,
        Course::Corner,
        Course::Jump { pit: 1, dy: 1 },
        Course::Jump { pit: 1, dy: 2 },
        Course::Jump { pit: 2, dy: 1 },
        Course::Jump { pit: 2, dy: 2 },
    ];

    /// Fills `course`; returns the plates, the start feet and the goal.
    fn build(
        course: Course,
        ids: Ids,
        mut fill: impl FnMut([i32; 3], [i32; 3], u16),
    ) -> (Vec<[i32; 3]>, [f64; 3], [i32; 3]) {
        fill([-16, 63, -16], [24, 63, 24], ids.stone);
        let plates: Vec<[i32; 3]> = match course {
            Course::Diagonal => (0..4).map(|k| [k + 1, 64, k]).collect(),
            Course::Corner => {
                fill([-1, 64, 1], [1, 65, 4], ids.stone);
                fill([2, 64, 2], [2, 65, 4], ids.stone);
                fill([-1, 64, -1], [4, 65, -1], ids.stone);
                fill([4, 64, 0], [4, 65, 4], ids.stone);
                vec![[2, 64, 1]]
            }
            Course::Jump { pit, dy } => {
                fill([-4, 64, -1], [10, 66, -1], ids.stone);
                fill([-4, 64, 1], [10, 66, 1], ids.stone);
                fill([1, 55, 0], [10, 63, 0], 0);
                fill([1, 55, 0], [pit, 55, 0], ids.stone);
                fill([pit + 1, 63 - dy, 0], [10, 63 - dy, 0], ids.stone);
                vec![[pit + 1, 64 - dy, 0]]
            }
        };
        for &p in &plates {
            fill(p, p, ids.plate);
        }
        let goal = match course {
            Course::Diagonal => [4, 64, 4],
            Course::Corner => [3, 64, 3],
            Course::Jump { dy, .. } => [7, 64 - dy, 0],
        };
        (plates, [0.5, 64.0, 0.5], goal)
    }

    /// Whether a body with feet at `pos` presses the plate in cell `p` (its sensitive box:
    /// inset by `inset` at the sides, a quarter block high).
    fn presses(pos: [f64; 3], p: [i32; 3], inset: f64) -> bool {
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        pos[0] + 0.3 > x + inset
            && pos[0] - 0.3 < x + 1.0 - inset
            && pos[2] + 0.3 > z + inset
            && pos[2] - 0.3 < z + 1.0 - inset
            && pos[1] < y + 0.25
            && pos[1] + 1.8 > y
    }

    /// A run: the status, the ticks a plate was pressed and the first path's cells.
    type Run = (FollowStatus, u32, Vec<[i32; 3]>);

    /// Follows `course`; returns the status, the ticks a plate was pressed and the path.
    fn follow<P: Physics, W: BlockSource>(
        w: &W,
        plates: &[[i32; 3]],
        from: [f64; 3],
        goal: [i32; 3],
        inset: f64,
    ) -> Run {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block(goal));
        let mut io = SimIo::<P, W>::new(w, from);
        let (mut status, mut pressed) = (FollowStatus::Moving, 0);
        let mut cells = Vec::new();
        for _ in 0..1000 {
            status = f.step(&mut io);
            if cells.is_empty()
                && let Some(p) = f.path()
            {
                cells = p.steps.iter().map(|s| s.pos).collect();
            }
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            pressed += u32::from(plates.iter().any(|&p| presses(io.feet(), p, inset)));
        }
        (status, pressed, cells)
    }

    #[test]
    fn swept_plates() {
        let mut failed = Vec::new();
        let mut check = |v: Version, course: Course, plates: &[[i32; 3]], r: Run| {
            let (status, pressed, cells) = r;
            eprintln!("{v:?} {course:?}: {status:?} pressed {pressed} path {cells:?}");
            // A plate pressed only where the path stands on it (the jump with no landing but
            // the plate's block).
            let on_plate = plates.iter().any(|p| cells.contains(p));
            if status != FollowStatus::Arrived || (pressed > 0 && !on_plate) {
                failed.push(format!("{v:?} {course:?}: {status:?} pressed {pressed}"));
            }
            if matches!(course, Course::Diagonal | Course::Corner) && on_plate {
                failed.push(format!("{v:?} {course:?}: stands on a plate: {cells:?}"));
            }
        };
        for course in COURSES {
            let mut w = super::tests::flat(2);
            w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
            let (plates, from, goal) = build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            let r = follow::<P18, _>(&w, &plates, from, goal, 0.125);
            check(Version::V1_8, course, &plates, r);
            let mut m = ghast_physics::modern::memory_world_26_4();
            m.load_chunks(-2, -2, 2, 2);
            let (plates, from, goal) = build(course, ids_26_4(), |a, b, r| m.fill_raw(a, b, r));
            let r = follow::<P264, _>(&m, &plates, from, goal, 1.0 / 16.0);
            check(Version::V26_4, course, &plates, r);
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_review {
    //! Follower cases from a review: planned dives into deep water, escapes that plan over
    //! several ticks, block changes ahead of dig / gate moves, an idle follower's memory.

    use super::tests::SimIo;
    use super::{FollowConfig, FollowStatus, Follower, Io};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        water: u16,
        lava: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        water: 9 << 4,
        lava: 11 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            water: id("water"),
            lava: id("lava"),
        }
    }

    /// A `fill_raw` of a world.
    type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

    /// Runs `f` on a 1.8.9 and a 26.4 world (chunks -2..=2), each filled by `build`.
    fn both(
        build: impl Fn(Ids, Fill<'_>),
        f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version),
        f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version),
    ) {
        both_r(2, build, f18, f26);
    }

    /// [`both`] with chunks -r..=r.
    fn both_r(
        r: i32,
        build: impl Fn(Ids, Fill<'_>),
        mut f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version),
        mut f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version),
    ) {
        let mut w = super::tests::flat(r);
        build(IDS_1_8, &mut |a, b, r| w.fill_raw(a, b, r));
        f18(&w, Version::V1_8);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-r, -r, r, r);
        build(ids_26_4(), &mut |a, b, r| m.fill_raw(a, b, r));
        f26(&m, Version::V26_4);
    }

    /// Steps the follower to the end (at most `max` ticks); the status, the ticks and whether
    /// the player ever touched lava or a hazard block.
    fn run<P: Physics, W: BlockSource>(
        io: &mut SimIo<'_, P, W>,
        f: &mut Follower,
        version: Version,
        max: u32,
    ) -> (FollowStatus, u32) {
        let mut status = FollowStatus::Moving;
        let mut ticks = 0;
        while ticks < max {
            status = f.step(io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            ticks += 1;
        }
        let _ = version;
        (status, ticks)
    }

    /// A stone floor (y 60-63), a 1x1 tower at the origin up to y 69 (feet 70), a 2-deep pool
    /// (water y 62-63) of `size` x `size` blocks east of it. The only way down is the 7-block
    /// dive into the pool: a planned fall deeper than `max_fall`, which the fall guard must
    /// let the player finish with the keys held (steering into the pool).
    fn dive(size: i32) -> impl Fn(Ids, Fill<'_>) {
        move |ids, fill| {
            fill([-32, 60, -32], [31, 63, 31], ids.stone);
            fill([0, 64, 0], [0, 69, 0], ids.stone);
            fill([1, 62, 0], [size, 63, size - 1], ids.water);
        }
    }

    fn dive_run<P: Physics, W: BlockSource>(w: &W, version: Version, size: i32) {
        let name = format!("{version:?} pool {size}");
        let goal = Goal::Block([8, 64, 0]);
        let feet = [0.5, 70.0, 0.5];
        let from = Pathfinder::start_block_in(version, w, feet);
        let path = Pathfinder::new(Config::default())
            .plan(version, w, from, &goal)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        eprintln!(
            "{name}: {:?}",
            path.steps
                .iter()
                .map(|s| (s.pos, s.kind))
                .collect::<Vec<_>>()
        );
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal);
        let mut io = SimIo::<P, W>::new(w, feet);
        let (status, ticks) = run(&mut io, &mut f, version, 1500);
        eprintln!(
            "{name}: {status:?} in {ticks} ticks {:?} hurts {}",
            f.stats(),
            io.hurts
        );
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
        assert_eq!(f.stats().replans, 0, "{name}: {:?}", f.stats());
        assert_eq!(io.hurts, 0, "{name}");
    }

    #[test]
    fn planned_dive_into_deep_water() {
        for size in [2, 3] {
            both(
                dive(size),
                |w, v| dive_run::<P18, _>(w, v, size),
                |w, v| dive_run::<P264, _>(w, v, size),
            );
        }
    }

    /// A 7x7 lava pool (1 deep, floor y 62) at the origin of a stone floor (y 63), the player
    /// in its middle: three cells of lava to wade through to the shore.
    fn lava_pool(ids: Ids, fill: Fill<'_>) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        fill([-3, 62, -3], [3, 62, 3], ids.stone);
        fill([-3, 63, -3], [3, 63, 3], ids.lava);
    }

    /// From the middle of [`lava_pool`] to a far goal with a small node budget, so the plan
    /// takes several ticks (the watch re-checks the whole path after it): out of the lava
    /// soon, never back in, without world replans.
    fn escape_slowly<P: Physics, W: BlockSource>(w: &W, version: Version, walk: bool) {
        let name = format!("{version:?} walk {walk}");
        let cfg = FollowConfig::default()
            .with_budget(crate::Budget::nodes(40))
            .with_walk_while_planning(walk);
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
        f.goto(Goal::Block([28, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 63.0, 0.5]);
        let t = crate::class::table(version);
        let (mut status, mut ticks, mut out_at) = (FollowStatus::Moving, 0u32, None);
        while ticks < 3000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            ticks += 1;
            let inside = super::touches_hazard(t, w, io.feet());
            match out_at {
                None if !inside => out_at = Some(ticks),
                Some(_) => assert!(!inside, "{name}: back in a hazard at tick {ticks}"),
                None => {}
            }
        }
        eprintln!(
            "{name}: {status:?} in {ticks} ticks, out at {out_at:?}, {:?}",
            f.stats()
        );
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        assert!(
            out_at.is_some_and(|t| t <= 100),
            "{name}: out at {out_at:?}"
        );
        assert_eq!(f.stats().world_replans, 0, "{name}: {:?}", f.stats());
        assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
    }

    #[test]
    fn escape_planned_over_several_ticks() {
        for walk in [false, true] {
            both(
                lava_pool,
                |w, v| escape_slowly::<P18, _>(w, v, walk),
                |w, v| escape_slowly::<P264, _>(w, v, walk),
            );
        }
    }

    /// A wall across the way at x = 3 with a closed gate (1.8.9) at z = 0, or a stone block
    /// to dig (`dig`); the goal 9 east. While the controller opens the gate (or digs), a block
    /// appears on the way ahead (x 6, z 0, two high; the way round it stays open): the
    /// follower plans again from where the player is, not from the gate's (still closed)
    /// cell, and arrives.
    fn work_then_change<P: Physics, W: BlockSource>(w: &W, version: Version, stone: u32) {
        let name = format!("{version:?}");
        let mut f = Follower::new(
            Pathfinder::new(Config::default().with_dig(Some(crate::DigCost::default()))),
            FollowConfig::default(),
        );
        f.goto(Goal::Block([12, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let (mut status, mut changed) = (FollowStatus::Moving, false);
        for _ in 0..1500 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            let working = f
                .ctrl
                .as_ref()
                .is_some_and(|c| c.progress() == crate::control::Progress::Working);
            if working && !changed {
                changed = true;
                io.world.set.insert([6, 64, 0], stone);
                io.world.set.insert([6, 65, 0], stone);
            }
            io.advance();
        }
        eprintln!("{name}: {status:?} {:?} {:?}", io.feet(), f.stats());
        assert!(changed, "{name}: never worked");
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    }

    /// Standing in a nether portal at the origin with a strip of lava right beside it
    /// (x 1, z -10..=10, on the floor) between it and the goal 6 east: the way out of the
    /// portal goes round the lava, not through it.
    fn portal_beside_lava<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let name = format!("{version:?}");
        let t = crate::class::table(version);
        let lava = |p: [i32; 3]| {
            (p[1]..=p[1] + 1).any(|y| {
                super::class_at(t, w, [p[0], y, p[2]])
                    .is_some_and(|c| c.has(crate::class::flag::LAVA))
            })
        };
        let goal = Goal::Block([6, 64, 0]);
        let feet = [0.5, 64.0, 0.5];
        let from = Pathfinder::start_block_in(version, w, feet);
        let path = Pathfinder::new(Config::default())
            .plan(version, w, from, &goal)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let cells: Vec<_> = path.steps.iter().map(|s| s.pos).collect();
        assert!(
            !cells.iter().any(|&p| lava(p)),
            "{name}: through the lava: {cells:?}"
        );
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal);
        let mut io = SimIo::<P, W>::new(w, feet);
        let (mut status, mut burnt) = (FollowStatus::Moving, 0);
        for _ in 0..1500 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            let p = io.feet();
            let fb = Pathfinder::start_block(p);
            if lava(fb) || super::touches_hazard(t, w, p) && fb[0] >= 1 {
                burnt += 1;
            }
        }
        eprintln!("{name}: {status:?} {:?} {:?}", io.feet(), f.stats());
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        assert_eq!(burnt, 0, "{name}: ticks in the lava");
    }

    #[test]
    fn escape_does_not_open_other_hazards() {
        let portal18 = 90 << 4 | 1;
        let portal26 = ghast_data::v26_4::BlockState::parse("nether_portal[axis=x]")
            .unwrap()
            .id();
        both(
            |ids, fill| {
                fill([-32, 63, -32], [31, 63, 31], ids.stone);
                let portal = if ids.stone == IDS_1_8.stone {
                    portal18
                } else {
                    portal26
                };
                fill([0, 64, 0], [0, 65, 0], portal);
                fill([1, 64, -10], [1, 64, 10], ids.lava);
            },
            portal_beside_lava::<P18, _>,
            portal_beside_lava::<P264, _>,
        );
    }

    /// A corridor along +x (floor y 63, walls at z -2 and 2) with a `gap`-wide gap over lava
    /// from x = 10; the goal on the far side.
    fn gap_course(gap: i32) -> impl Fn(Ids, Fill<'_>) {
        lower_gap_course(gap, 0)
    }

    /// [`gap_course`] with the floor past the gap `drop` blocks lower (goal at y 64 - drop).
    fn lower_gap_course(gap: i32, drop: i32) -> impl Fn(Ids, Fill<'_>) {
        move |ids, fill| {
            fill([-32, 63, -32], [31, 63, 31], 0);
            fill([-8, 63, -3], [30, 63, 3], ids.stone);
            fill([-8, 56, -2], [30, 67, -2], ids.stone);
            fill([-8, 56, 2], [30, 67, 2], ids.stone);
            fill([10, 55, -1], [30, 63, 1], 0);
            fill([10 + gap, 63 - drop, -1], [30, 63 - drop, 1], ids.stone);
            fill([10, 55, -1], [9 + gap, 55, 1], ids.lava);
        }
    }

    /// Follows the gap course without the simulated check and calls `goto(call)` on the `nth`
    /// tick on the ground of the gap jump under way (its run-up; 0 = never); the plans after
    /// the call get a small node budget. The status, the run-up ticks seen, whether the
    /// player touched lava, its hurts.
    fn run_up_goto<P: Physics, W: BlockSource>(
        w: &W,
        version: Version,
        nth: u32,
        call: &Goal,
    ) -> (FollowStatus, u32, bool, u32) {
        let goal = Goal::Block([20, 64, 0]);
        let t = crate::class::table(version);
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let cfg = FollowConfig::default().with_verify(false);
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg.clone());
        f.goto(goal.clone());
        if nth > 0 {
            // The plan after the call takes a few ticks.
            f.cfg = cfg.with_budget(crate::Budget::nodes(6));
        }
        let (mut status, mut ground, mut lava) = (FollowStatus::Moving, 0, false);
        for _ in 0..1500 {
            let jumping = f.ctrl.as_ref().is_some_and(|c| {
                let s = &c.path().steps;
                matches!(
                    s.get(c.reached() + 1).map(|s| s.kind),
                    Some(crate::MoveKind::Parkour { .. })
                )
            });
            if jumping && io.observation().on_ground && f.planning.is_none() {
                ground += 1;
                if ground == nth {
                    f.goto(call.clone());
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            lava |= super::touches_hazard(t, w, io.feet());
        }
        (status, ground, lava, io.hurts)
    }

    fn run_up<P: Physics, W: BlockSource>(w: &W, version: Version, gap: i32) {
        let name = format!("{version:?} gap {gap}");
        let same = Goal::Block([20, 64, 0]);
        let (status, ground, lava, hurts) = run_up_goto::<P, W>(w, version, 0, &same);
        assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
        assert!(!lava && hurts == 0, "{name}: hurt without a call");
        eprintln!("{name}: {ground} ticks on the ground");
        let mut failed = Vec::new();
        let landing = Goal::Block([10 + gap, 64, 0]);
        let back = Goal::Block([0, 64, 0]);
        let past = Goal::Block([12 + gap, 64, 0]);
        for call in [same, landing, back, past] {
            for nth in 1..=ground {
                let (status, _, lava, hurts) = run_up_goto::<P, W>(w, version, nth, &call);
                if status != FollowStatus::Arrived || lava || hurts > 0 {
                    failed.push(format!(
                        "{call:?} {nth}/{ground}: {status:?} lava {lava} hurts {hurts}"
                    ));
                }
            }
        }
        assert!(failed.is_empty(), "{name}: {failed:#?}");
    }

    /// Follows [`lower_gap_course`] and calls `goto` (the same goal) on the `nth` tick in the
    /// air of the gap jump (0 = never); the plan from the landing then takes a few ticks. The
    /// status, the ticks, the air ticks seen, the replans and whether a move was banned.
    fn air_goto<P: Physics, W: BlockSource>(
        w: &W,
        nth: u32,
        drop: i32,
    ) -> (FollowStatus, u32, u32, u32, bool) {
        let goal = Goal::Block([20, 64 - drop, 0]);
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let (mut status, mut ticks, mut air) = (FollowStatus::Moving, 0, 0);
        while ticks < 1500 {
            let o = io.observation();
            if !o.on_ground && o.pos[0] > 9.0 && o.pos[1] > 62.0 - f64::from(drop) {
                air += 1;
                if air == nth {
                    f.goto(goal.clone());
                    // The plan from the landing takes a few ticks.
                    f.cfg = f.cfg.clone().with_budget(crate::Budget::nodes(1));
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            ticks += 1;
        }
        (status, ticks, air, f.stats().replans, !f.banned.is_empty())
    }

    fn air_gotos<P: Physics, W: BlockSource>(w: &W, version: Version, gap: i32, drop: i32) {
        let name = format!("{version:?} gap {gap} drop {drop}");
        let (status, base, air, _, _) = air_goto::<P, W>(w, 0, drop);
        assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
        let mut failed = Vec::new();
        for nth in 1..=air {
            let (status, ticks, _, replans, banned) = air_goto::<P, W>(w, nth, drop);
            if status != FollowStatus::Arrived || replans > 0 || banned || ticks > base + 20 {
                failed.push(format!(
                    "{nth}/{air}: {status:?} in {ticks} (base {base}) replans {replans} \
                     banned {banned}"
                ));
            }
        }
        assert!(failed.is_empty(), "{name}: {failed:#?}");
    }

    #[test]
    fn goto_in_the_air_of_a_gap_jump() {
        for (gap, drop) in [
            (1, 0),
            (1, 1),
            (1, 2),
            (2, 0),
            (3, 0),
            (4, 0),
            (2, 1),
            (2, 2),
            (3, 1),
            (3, 2),
            (4, 2),
        ] {
            both(
                lower_gap_course(gap, drop),
                |w, v| air_gotos::<P18, _>(w, v, gap, drop),
                |w, v| air_gotos::<P264, _>(w, v, gap, drop),
            );
        }
    }

    /// A goal sealed in stone right under the start on a flat world of chunks -5..=5: one
    /// large search ends the goal (no path) with nothing to walk. The follower, still ticked
    /// while idle, frees that search over the next ticks instead of keeping it until the next
    /// goal walks.
    fn idle_after_unreachable<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        // (`AllOf`: a kind of goal no search ends early for.)
        let goal = Goal::AllOf(vec![Goal::Block([0, 60, 0])]);
        let d = super::tests::drive_io(&mut io, &mut f, goal, 20_000);
        assert_eq!(
            d.status,
            FollowStatus::Failed(super::FollowError::Plan(crate::PlanError::NoPath)),
            "{version:?}: {d:?}"
        );
        assert!(
            f.stats().expanded >= super::SPENT_NODES as u64,
            "{:?}",
            f.stats()
        );
        assert!(
            f.spent.is_some(),
            "{version:?}: no large search left to free"
        );
        for _ in 0..100 {
            f.step(&mut io);
            io.advance();
        }
        assert!(
            f.spent.is_none(),
            "{version:?}: the last search is still held"
        );
    }

    #[test]
    fn idle_follower_frees_its_last_search() {
        both_r(
            5,
            |ids, fill| {
                fill([-80, 63, -80], [95, 63, 95], ids.stone);
                fill([-1, 58, -1], [1, 62, 1], ids.stone);
                fill([0, 60, 0], [0, 61, 0], 0);
            },
            idle_after_unreachable::<P18, _>,
            idle_after_unreachable::<P264, _>,
        );
    }

    /// A lake 7 deep across the way (x 3..=25), the goal past it, a slow search (a small node
    /// budget): the legs walked while planning stop on a floor, not out in the water where the
    /// player would sink while it waits. Returns the ticks the player waited released in water
    /// deeper than its body and the follower's replans.
    fn lake<P: Physics, W: BlockSource>(w: &W, version: Version) -> (u32, u32) {
        let name = format!("{version:?}");
        let cfg = FollowConfig::default().with_budget(crate::Budget::nodes(30));
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
        f.goto(Goal::Block([30, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let t = crate::class::table(version);
        let (mut status, mut wet_waits) = (FollowStatus::Moving, 0);
        for _ in 0..3000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            let p = Pathfinder::start_block(io.feet());
            let deep = (p[1] - 1..=p[1] + 1).all(|y| {
                super::class_at(t, w, [p[0], y, p[2]])
                    .is_some_and(|c| c.has(crate::class::flag::WATER))
            });
            if deep && io.keys == ghast_physics::Keys::NONE {
                wet_waits += 1;
            }
            io.advance();
        }
        eprintln!(
            "{name}: {status:?} {:?} waited in deep water {wet_waits}",
            f.stats()
        );
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        (wet_waits, f.stats().replans)
    }

    #[test]
    fn legs_walked_while_planning_end_on_a_floor() {
        let check = |v: Version, r: (u32, u32)| assert_eq!(r, (0, 0), "{v:?}: waits, replans");
        both_r(
            3,
            |ids, fill| {
                fill([-48, 56, -48], [47, 63, 47], ids.stone);
                fill([3, 57, -20], [25, 63, 20], ids.water);
            },
            |w, v| check(v, lake::<P18, _>(w, v)),
            |w, v| check(v, lake::<P264, _>(w, v)),
        );
    }

    /// Walking while a slow plan runs (legs adopted every few ticks) beside a lava strip
    /// (z 1..=4, lava on the floor's level), a push into the lava on tick `push`: the guard
    /// stops the leg (a hazard counted) whatever tick the contact falls on. The hazards
    /// counted, the ticks in lava, the status.
    fn pushed_into_lava<P: Physics, W: BlockSource>(
        w: &W,
        version: Version,
        push: u32,
    ) -> (u32, u32, FollowStatus) {
        let cfg = FollowConfig::default().with_budget(crate::Budget::nodes(3));
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
        f.goto(Goal::Block([30, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        io.push_at = vec![(push, [0.0, 0.2, 0.45])];
        let t = crate::class::table(version);
        let (mut status, mut lava) = (FollowStatus::Moving, 0);
        for _ in 0..2000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            if super::touches_hazard(t, w, io.feet()) {
                lava += 1;
            }
        }
        (f.stats().hazards, lava, status)
    }

    fn pushes<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let mut failed = Vec::new();
        for push in 2..100 {
            let (hazards, lava, status) = pushed_into_lava::<P, W>(w, version, push);
            if lava > 0 && (hazards == 0 || lava > 150) || status != FollowStatus::Arrived {
                failed.push(format!(
                    "push {push}: hazards {hazards} lava {lava} {status:?}"
                ));
            }
        }
        assert!(failed.is_empty(), "{version:?}: {failed:#?}");
    }

    #[test]
    fn lava_contact_on_any_tick_of_a_slow_plan() {
        both(
            |ids, fill| {
                fill([-32, 63, -32], [31, 63, 31], ids.stone);
                fill([-2, 62, 1], [31, 62, 4], ids.stone);
                fill([-2, 63, 1], [31, 63, 4], ids.lava);
            },
            pushes::<P18, _>,
            pushes::<P264, _>,
        );
    }

    /// A time budget no larger than the follower's own reserve (walking while planning on and
    /// off): the plan still makes progress each tick and the player arrives.
    fn tiny_time_budget<P: Physics, W: BlockSource>(w: &W, version: Version) {
        for walk in [true, false] {
            let budget =
                crate::Budget::nodes(2000).with_time(std::time::Duration::from_micros(100));
            let cfg = FollowConfig::default()
                .with_budget(budget)
                .with_walk_while_planning(walk);
            let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
            let d = super::tests::drive_io(
                &mut SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]),
                &mut f,
                Goal::Block([12, 64, 3]),
                600,
            );
            assert_eq!(
                d.status,
                FollowStatus::Arrived,
                "{version:?} walk {walk}: {d:?}"
            );
        }
    }

    #[test]
    fn plans_with_a_tiny_time_budget() {
        both(
            |ids, fill| fill([-32, 63, -32], [31, 63, 31], ids.stone),
            tiny_time_budget::<P18, _>,
            tiny_time_budget::<P264, _>,
        );
    }

    #[test]
    fn goto_during_a_run_up_without_verify() {
        for gap in [3, 4] {
            both(
                gap_course(gap),
                |w, v| run_up::<P18, _>(w, v, gap),
                |w, v| run_up::<P264, _>(w, v, gap),
            );
        }
    }

    #[test]
    fn change_ahead_while_working() {
        // A closed fence gate (1.8.9 raw: facing east, closed).
        let gate18 = 107 << 4 | 3;
        let gate26 = ghast_data::v26_4::BlockState::parse("oak_fence_gate[facing=east,open=false]")
            .unwrap()
            .id();
        for dig in [false, true] {
            both(
                |ids, fill| {
                    fill([-32, 63, -32], [31, 63, 31], ids.stone);
                    fill([3, 64, -32], [3, 65, 31], ids.stone);
                    if !dig {
                        let gate = if ids.stone == IDS_1_8.stone {
                            gate18
                        } else {
                            gate26
                        };
                        fill([3, 64, 0], [3, 64, 0], gate);
                        fill([3, 65, 0], [3, 65, 0], 0);
                    }
                },
                |w, v| work_then_change::<P18, _>(w, v, u32::from(IDS_1_8.stone)),
                |w, v| work_then_change::<P264, _>(w, v, u32::from(ids_26_4().stone)),
            );
        }
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
mod tests_sprint_jump_food {
    //! The planner offers sprinting gap jumps only where the controller takes them: not at
    //! food 7 (`control::SPRINT_JUMP_FOOD`), where the sprint may not last the run.

    use super::tests::{SimIo, drive_io, flat};
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::moves::MoveKind;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// A 3-wide trench across the way (it needs a sprinting jump), with a way round at its
    /// end. At food 7 the follower plans the way round at once (one plan, no replans); at
    /// food 8 it jumps.
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version) {
        for (food, jumps) in [(7, false), (8, true)] {
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            io.set_food(food);
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            let d = drive_io(&mut io, &mut f, Goal::Block([12, 64, 0]), 3000);
            let s = f.stats();
            assert_eq!(
                d.status,
                FollowStatus::Arrived,
                "{v:?} food {food}: {d:?} {s:?}"
            );
            assert_eq!((s.plans, s.replans), (1, 0), "{v:?} food {food}: {s:?}");
            let jumped = f.path().is_some_and(|p| {
                p.steps
                    .iter()
                    .any(|s| matches!(s.kind, MoveKind::Parkour { gap: 3 }))
            });
            assert_eq!(jumped, jumps, "{v:?} food {food}: {:?}", f.path());
        }
    }

    #[test]
    fn food_7_plans_round_a_sprint_jump() {
        let mut w = flat(2);
        w.fill_raw([5, 63, -20], [7, 63, 20], 0);
        check::<P18, _>(&w, Version::V1_8);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        m.fill_raw([-32, 63, -32], [47, 63, 47], stone);
        m.fill_raw([5, 63, -20], [7, 63, 20], 0);
        check::<P264, _>(&m, Version::V26_4);
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
#[path = "follower_tools_tests.rs"]
mod tests_tools;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
#[path = "follower_live_tests.rs"]
mod tests_live;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
#[path = "follower_edge_tests.rs"]
mod tests_edge;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
#[path = "follower_air_tests.rs"]
mod tests_air;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
#[path = "follower_pause_tests.rs"]
mod tests_pause;
