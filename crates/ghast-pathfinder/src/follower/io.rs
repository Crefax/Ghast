//! What the follower reads and does in one tick: the trait [`Io`], ghast-client's
//! [`TickContext`] behind it, and what a plan may use from the hotbar.

use std::sync::atomic::{AtomicU32, Ordering};

use ghast_client::{BlockPos, Buttons, Controls, Face, TickContext};
use ghast_physics::Keys;

#[cfg(doc)]
use super::FollowConfig;
#[cfg(any(test, doc))]
use super::{FollowStatus, Follower};
use crate::Version;
use crate::class::{flag, table};
use crate::physics::{Live, Observation};
use crate::plan::DigTicks;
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
    /// An item is in use: the player walks slowly and does not sprint (`TickContext::using_item`).
    fn using_item(&self) -> bool {
        false
    }
    /// The player's highest drop without fall damage now when it is not vanilla's 3
    /// (`Limits::max_fall`).
    fn safe_drop(&self) -> Option<f64> {
        #[cfg(ghast_modern)]
        if let Some(p) = self.modern_player() {
            return crate::plan::Limits::safe_drop(p);
        }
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
pub(super) struct Kit {
    /// Break ticks per state of the best tools ([`FollowConfig::tools`]).
    pub(super) dig: Option<DigTicks>,
    /// Blocks to build with ([`FollowConfig::throwaway`]); `None`: not known.
    pub(super) blocks: Option<u32>,
}

/// The client's world with the dimension's build height (unknown below it).
pub(super) struct Height<'a, W: ?Sized> {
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
pub(super) fn world_of<I: Io + ?Sized>(ctx: &I) -> Height<'_, I::World<'_>> {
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

    fn using_item(&self) -> bool {
        TickContext::using_item(self)
    }

    fn safe_drop(&self) -> Option<f64> {
        #[cfg(feature = "v1_16_5")]
        if let Some(p) = self.v1_16_5_player() {
            return crate::plan::Limits::safe_drop_v16(p);
        }
        #[cfg(ghast_modern)]
        if let Some(p) = TickContext::modern_player(self) {
            return crate::plan::Limits::safe_drop(p);
        }
        None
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
