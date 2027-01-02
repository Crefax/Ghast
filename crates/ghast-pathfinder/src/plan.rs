//! The planner: A* over feet blocks with physics-measured move costs.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::sync::Arc;

use crate::Version;
use crate::class::{Class, flag};
use crate::constraints::{Constraints, Resolved};
use crate::control::ControllerConfig;
use crate::cost::Costs;
use crate::door;
use crate::goal::{Goal, Heuristic};
use crate::jump;
use crate::moves::{
    HEIGHT, JUMP_APEX, JUMP_MARGIN, MAX_JUMP_UP, MoveKind, NodeKind, STEP, Spot, ceiling, clear,
    climb_wall, spot,
};
use crate::sim::{SimOutcome, SimReport, simulate};
use crate::world::{BlockSource, BuildKeyHasher, Grid, Sections};

mod settled;
use settled::{Looks, settled};

/// Digging through blocks (off by default): cost per block in ticks
/// `base + ticks_per_hardness * hardness`, blocks harder than `max_hardness` are never dug.
/// With break ticks per block state ([`Search::with_dig_ticks`]; the follower passes its
/// hotbar's) the cost is `base` plus those ticks instead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DigCost {
    /// Fixed ticks per block (aiming, the server's confirmation).
    pub base: f64,
    /// Ticks per unit of vanilla hardness (hand on dirt ≈ 30, a good pickaxe on stone ≈ 4).
    pub ticks_per_hardness: f64,
    /// Hardest block that may be dug.
    pub max_hardness: f64,
}

impl Default for DigCost {
    fn default() -> Self {
        DigCost {
            base: 6.0,
            ticks_per_hardness: 30.0,
            max_hardness: 2.0,
        }
    }
}

/// Planner options. Build with [`Config::default`] and the `with_*` methods.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Config {
    /// Sprint on straight runs (costs assume sprinting; needs food > 6). Default on.
    pub sprint: bool,
    /// Jump over gaps: up to 3 blocks on the level, onto a block one higher or up to two
    /// lower, each only where the vanilla-exact physics lands the jump (some need sprinting).
    /// Default on.
    pub parkour: bool,
    /// With [`Config::parkour`], also jump diagonally: onto a block one or two blocks to the
    /// side of the jump's axis, again only where the physics lands it. Default off: on rough
    /// terrain the extra candidates cost planning time (a quarter to a half more in the
    /// repository's rich-terrain sweep) for little gain; over stepping stones they open ways
    /// that axis jumps do not.
    pub diagonal_jumps: bool,
    /// Highest drop onto a floor, in blocks (3 = no fall damage). Default 3.
    pub max_fall: f64,
    /// Highest drop into water at least 2 blocks deep. Default 16.
    pub max_water_fall: f64,
    /// Swim. Default on.
    pub swim: bool,
    /// Climb ladders and vines. Default on.
    pub climb: bool,
    /// Dig through blocks in the way (default off): tunnels, jump-ups into dug space,
    /// straight down ([`MoveKind::DigDown`]) and staircases down (a [`MoveKind::Descend`]
    /// with digs). The follower digs with the hotbar's best tool for each block and prices the
    /// digs by it (`FollowConfig::with_tools`). Never dug are blocks beside or under water and
    /// lava, and ice that would leave water behind: over a block or a liquid, also with a silk
    /// touch tool and in the nether, where it would leave none (the follower digs it in creative
    /// mode).
    pub dig: Option<DigCost>,
    /// Place blocks, at this cost in ticks per block (default off): fill a one-deep hole,
    /// bridge over a gap (sneaking to the edge, placing against the side of the floor block),
    /// tower straight up (jump, place under the feet). The follower places a held full cube
    /// or the hotbar's throwaway blocks, at most as many as it has
    /// (`FollowConfig::with_throwaway`, [`Search::with_place_budget`]).
    pub place: Option<f64>,
    /// Node budget per plan; when exhausted the best partial path is returned. Default
    /// 250 000: enough to search all the terrain a client loads at view distance 10 on a
    /// flat world (a maze whose way is far longer than the straight line needs that); at
    /// most some 30–40 MB while it runs and half a second of one desktop core.
    pub max_nodes: usize,
    /// Heuristic weight (1 = optimal; larger plans faster, slightly longer paths).
    pub heuristic_weight: f64,
    /// Blocks not to break, step on or place against, areas to stay out of (none by default;
    /// see [`Constraints`]).
    pub constraints: Constraints,
    /// Hold each stretch with the head under water to what the player's air lasts (300 ticks
    /// full, the live air for the stretch the player is already in, see
    /// [`Search::with_air_supply`]), with a margin. Default on.
    pub air: bool,
    /// Walk through closed wooden doors, fence gates and trapdoors by clicking them
    /// ([`MoveKind::Door`]). Default on. Off, they are walls (open ones are still walked
    /// through), and a path without digging and placing never uses the hands: a bot that
    /// shares the hands with other code (a plugin swapping a totem) can walk meanwhile.
    pub doors: bool,
    /// What the player's body can do (26.1 attributes; vanilla by default).
    pub(crate) limits: Limits,
    /// With [`Config::sprint`], also the gap jumps that need a sprint (off for a player whose
    /// food is too low for the sprint to last a run and its jump; the follower's controller
    /// refuses those, see `control::SPRINT_JUMP_FOOD`).
    pub(crate) sprint_jumps: bool,
    /// Extra ticks of a gap jump ([`Search::with_jump_wait`]).
    pub(crate) jump_wait: f64,
    /// With [`Config::dig`], the break ticks per block state ([`Search::with_dig_ticks`]);
    /// `None`: the linear [`DigCost`] estimate.
    pub(crate) dig_ticks: Option<DigTicks>,
    /// Broken ice leaves water behind (not in creative mode).
    pub(crate) ice_melts: bool,
}

/// Break ticks per raw block state (see [`Search::with_dig_ticks`]); compared by pointer.
#[derive(Clone)]
pub(crate) struct DigTicks(pub(crate) Arc<DigTicksFn>);

/// The function of [`DigTicks`].
pub(crate) type DigTicksFn =
    dyn Fn(u32) -> Option<f64> + Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe;

impl std::fmt::Debug for DigTicks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DigTicks(..)")
    }
}

impl PartialEq for DigTicks {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Plan-time movement limits of the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Limits {
    /// Highest step walked up.
    pub(crate) step: f64,
    /// Highest block jumped onto.
    pub(crate) jump_up: f64,
    /// The measured gap-jump table applies (vanilla jump, gravity, speed and size).
    pub(crate) parkour: bool,
    /// The highest drop without fall damage when it is not vanilla's 3 (26.x
    /// `safe_fall_distance`; slow falling: [`SLOW_FALL_DROP`]). Replaces a
    /// [`Config::max_fall`] left at its default.
    pub(crate) max_fall: Option<f64>,
}

/// [`Config::max_fall`]'s default: vanilla's highest drop without fall damage.
const DEFAULT_MAX_FALL: f64 = 3.0;

/// The highest drop planned under slow falling (no fall damage at all; the deepest the
/// planner searches below the player like [`Config::max_water_fall`]).
#[cfg_attr(not(any(ghast_modern, feature = "v1_16_5")), allow(dead_code))]
const SLOW_FALL_DROP: f64 = 16.0;

impl Default for Limits {
    fn default() -> Self {
        Limits {
            step: STEP,
            jump_up: MAX_JUMP_UP,
            parkour: true,
            max_fall: None,
        }
    }
}

/// Height of the highest point a jump of `power` reaches under `gravity` (vanilla's air drag
/// 0.98 after each tick's gravity).
#[cfg_attr(
    not(any(
        ghast_modern,
        all(
            feature = "client",
            any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")
        )
    )),
    allow(dead_code)
)]
fn jump_apex(power: f64, gravity: f64) -> f64 {
    let (mut y, mut v, mut apex) = (0.0f64, power, 0.0f64);
    for _ in 0..200 {
        y += v;
        apex = apex.max(y);
        v = (v - gravity) * 0.98;
        if v <= 0.0 {
            break;
        }
    }
    apex
}

impl Limits {
    /// The limits of a 1.8 – 1.16 player: the apex of a standing jump (0.42 plus jump boost,
    /// gravity 0.08); the gap-jump table only without jump boost, at the vanilla walking speed
    /// (`speed`: the movement speed attribute's value without the sprint modifier) and with
    /// vanilla gravity (`altered`: levitation or slow falling).
    #[cfg_attr(
        not(all(
            feature = "client",
            any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")
        )),
        allow(dead_code)
    )]
    fn legacy(jump_boost: Option<i32>, speed: f64, altered: bool) -> Limits {
        // `jump`: motionY 0.42 plus 0.1 per jump boost level (`float` sums).
        let boost = jump_boost.map_or(0.0, |amp| f64::from((amp + 1) as f32 * 0.1));
        let apex = jump_apex(f64::from(0.42f32) + boost, 0.08);
        Limits {
            step: STEP,
            jump_up: MAX_JUMP_UP.min(apex - 0.2),
            parkour: boost == 0.0 && (speed - f64::from(0.1f32)).abs() < 1e-9 && !altered,
            max_fall: None,
        }
    }

    /// Plans `cfg` with these limits: a [`Config::max_fall`] left at vanilla's 3 follows
    /// [`Limits::max_fall`].
    #[cfg_attr(not(any(ghast_modern, feature = "client")), allow(dead_code))]
    pub(crate) fn apply(self, cfg: &mut Config) {
        cfg.max_fall = cfg.fall_limit(self.max_fall);
        cfg.limits = self;
    }

    /// The movement speed of a legacy player without its sprint modifier.
    #[cfg_attr(
        not(all(
            feature = "client",
            any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")
        )),
        allow(dead_code)
    )]
    fn walk_speed(mut m: ghast_physics::attribute::Modifiers, base: f64) -> f64 {
        m.remove(ghast_physics::attribute::SPRINT_UUID);
        m.value(base)
    }

    /// The limits of a live 1.8.9 player (speed and slowness are movement speed modifiers).
    #[cfg(feature = "v1_8")]
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn of_v18(p: &ghast_physics::v1_8::PlayerState) -> Limits {
        let speed = Self::walk_speed(p.speed_modifiers, p.movement_speed_base);
        Self::legacy(p.effects.jump_boost, speed, false)
    }

    /// The limits of a live 1.12.2 player.
    #[cfg(feature = "v1_12_2")]
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn of_v12(p: &ghast_physics::v1_12::PlayerState) -> Limits {
        let speed = Self::walk_speed(p.speed_modifiers, p.movement_speed_base);
        Self::legacy(p.effects.jump_boost, speed, p.effects.levitation.is_some())
    }

    /// The limits of a live 1.16.5 player.
    #[cfg(feature = "v1_16_5")]
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn of_v16(p: &ghast_physics::v1_16_5::PlayerState) -> Limits {
        let speed = Self::walk_speed(p.speed_modifiers, p.movement_speed_base);
        let altered = p.effects.levitation.is_some() || p.effects.slow_falling;
        let mut l = Self::legacy(p.effects.jump_boost, speed, altered);
        l.max_fall = Self::safe_drop_v16(p);
        l
    }

    /// The limits of a 26.1 player from its attributes and effects: step height, the apex of a
    /// standing jump (jump strength, jump boost, gravity); the gap-jump table only with vanilla
    /// jump, gravity, movement speed and scale.
    #[cfg(ghast_modern)]
    pub(crate) fn of(p: &ghast_physics::modern::PlayerState) -> Limits {
        let a = &p.attributes;
        let boost = p
            .effects
            .jump_boost
            .map_or(0.0, |amp| 0.1 * f64::from(amp + 1));
        let power = a.jump_strength.value() + boost;
        let gravity = a.gravity.value();
        let apex = jump_apex(power, gravity);
        let eq = |x: f64, d: f64| (x - d).abs() < 1e-9;
        // The speed the player walks at: speed and slowness effects and other modifiers
        // count, sprinting does not (the table's jumps are measured sprinting).
        let mut speed = a.movement_speed;
        speed.remove(ghast_physics::modern::sprinting_id());
        let vanilla = eq(a.jump_strength.value(), f64::from(0.42f32))
            && boost == 0.0
            && eq(gravity, 0.08)
            && eq(speed.value(), f64::from(0.1f32))
            && eq(a.scale.value(), 1.0)
            && !p.effects.slow_falling
            && p.effects.levitation.is_none();
        Limits {
            step: f64::from(p.step_height()).min(STEP),
            // Room for the arc: what the vanilla jump keeps above the 1-block step (~0.25).
            jump_up: MAX_JUMP_UP.min(apex - 0.2),
            parkour: vanilla,
            max_fall: Self::safe_drop(p),
        }
    }

    /// [`Limits::max_fall`] of a 26.1 player: fall damage counts the distance past
    /// `safe_fall_distance`; slow falling keeps the distance at 0.
    #[cfg(ghast_modern)]
    pub(crate) fn safe_drop(p: &ghast_physics::modern::PlayerState) -> Option<f64> {
        if p.effects.slow_falling {
            return Some(SLOW_FALL_DROP);
        }
        let safe = p.attributes.safe_fall_distance.value();
        (safe != DEFAULT_MAX_FALL).then(|| safe.clamp(0.0, SLOW_FALL_DROP))
    }

    /// [`Limits::max_fall`] of a 1.16.5 player: under slow falling the fall distance stays 0, no
    /// drop hurts.
    #[cfg(feature = "v1_16_5")]
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn safe_drop_v16(p: &ghast_physics::v1_16_5::PlayerState) -> Option<f64> {
        p.effects.slow_falling.then_some(SLOW_FALL_DROP)
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            sprint: true,
            parkour: true,
            diagonal_jumps: false,
            max_fall: 3.0,
            max_water_fall: 16.0,
            swim: true,
            climb: true,
            dig: None,
            place: None,
            max_nodes: 250_000,
            heuristic_weight: 1.0,
            constraints: Constraints::default(),
            air: true,
            doors: true,
            limits: Limits::default(),
            sprint_jumps: true,
            jump_wait: 0.0,
            dig_ticks: None,
            ice_melts: true,
        }
    }
}

impl Config {
    /// The highest drop onto a floor for a player whose [`Limits::max_fall`] is `safe`.
    #[cfg_attr(not(any(ghast_modern, feature = "client")), allow(dead_code))]
    pub(crate) fn fall_limit(&self, safe: Option<f64>) -> f64 {
        match safe {
            Some(m) if self.max_fall == DEFAULT_MAX_FALL => m,
            _ => self.max_fall,
        }
    }

    /// Sprinting on or off.
    #[must_use]
    pub fn with_sprint(mut self, on: bool) -> Self {
        self.sprint = on;
        self
    }
    /// Gap jumps on or off.
    #[must_use]
    pub fn with_parkour(mut self, on: bool) -> Self {
        self.parkour = on;
        self
    }
    /// Diagonal gap jumps on or off (see [`Config::diagonal_jumps`]).
    #[must_use]
    pub fn with_diagonal_jumps(mut self, on: bool) -> Self {
        self.diagonal_jumps = on;
        self
    }
    /// Highest drop onto a floor.
    #[must_use]
    pub fn with_max_fall(mut self, blocks: f64) -> Self {
        self.max_fall = blocks;
        self
    }
    /// Swimming on or off.
    #[must_use]
    pub fn with_swim(mut self, on: bool) -> Self {
        self.swim = on;
        self
    }
    /// Climbing on or off.
    #[must_use]
    pub fn with_climb(mut self, on: bool) -> Self {
        self.climb = on;
        self
    }
    /// The air limit of stretches under water ([`Config::air`]) on or off.
    #[must_use]
    pub fn with_air(mut self, on: bool) -> Self {
        self.air = on;
        self
    }
    /// Clicking closed doors, fence gates and trapdoors on the way ([`Config::doors`]) on or
    /// off.
    ///
    /// ```
    /// use ghast_pathfinder::Config;
    /// let no_clicks = Config::default().with_doors(false);
    /// assert!(!no_clicks.doors);
    /// ```
    #[must_use]
    pub fn with_doors(mut self, on: bool) -> Self {
        self.doors = on;
        self
    }
    /// Digging (None = off).
    #[must_use]
    pub fn with_dig(mut self, dig: Option<DigCost>) -> Self {
        self.dig = dig;
        self
    }

    /// The dig settings the moves use (`None`: digging off).
    #[inline]
    pub(crate) fn digging(&self) -> Option<Digging<'_>> {
        self.dig.as_ref().map(|cost| Digging {
            cost,
            ticks: self.dig_ticks.as_ref(),
            melts: self.ice_melts,
        })
    }
    /// Placing blocks: filling holes, bridging, towering up (cost in ticks per block; None =
    /// off).
    #[must_use]
    pub fn with_place(mut self, cost: Option<f64>) -> Self {
        self.place = cost;
        self
    }
    /// Node budget.
    #[must_use]
    pub fn with_max_nodes(mut self, n: usize) -> Self {
        self.max_nodes = n;
        self
    }
    /// Heuristic weight (>= 1).
    #[must_use]
    pub fn with_heuristic_weight(mut self, w: f64) -> Self {
        self.heuristic_weight = w.max(1.0);
        self
    }
    /// Blocks not to break, step on or place against, areas to stay out of (see
    /// [`Constraints`]).
    #[must_use]
    pub fn with_constraints(mut self, c: Constraints) -> Self {
        self.constraints = c;
        self
    }
}

/// A block to place before (or during) a step: the new block at `pos`, clicked on the face of
/// `against` toward `pos` (`against` is a neighbour of `pos`: the block below it when filling
/// a hole or towering up, the floor block beside it when bridging).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    /// Where the new block goes.
    pub pos: [i32; 3],
    /// The block whose face is clicked.
    pub against: [i32; 3],
}

impl Place {
    /// The clicked face of [`Place::against`] as a unit offset (`pos - against`): `[0, 1, 0]`
    /// is the top face.
    #[must_use]
    pub fn face(&self) -> [i32; 3] {
        [
            self.pos[0] - self.against[0],
            self.pos[1] - self.against[1],
            self.pos[2] - self.against[2],
        ]
    }
}

/// One step of a path: the feet block to reach and how.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Step {
    /// Feet block.
    pub pos: [i32; 3],
    /// Feet height when standing there (swim / climb steps: the block's y).
    pub feet_y: f64,
    /// The move that reaches this step from the previous one.
    pub kind: MoveKind,
    /// How the player is held up here.
    pub node: NodeKind,
    /// Blocks to break before the move (in order).
    pub dig: Vec<[i32; 3]>,
    /// Block to place before the move.
    pub place: Option<Place>,
}

impl Step {
    /// A step that digs and places nothing (set [`Step::dig`] and [`Step::place`] after).
    #[must_use]
    pub fn new(pos: [i32; 3], feet_y: f64, kind: MoveKind, node: NodeKind) -> Self {
        Step {
            pos,
            feet_y,
            kind,
            node,
            dig: Vec::new(),
            place: None,
        }
    }

    /// Centre of the step at feet height.
    #[must_use]
    pub fn target(&self) -> [f64; 3] {
        [
            f64::from(self.pos[0]) + 0.5,
            self.feet_y,
            f64::from(self.pos[2]) + 0.5,
        ]
    }
}

/// A planned path.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Path {
    /// `steps[0]` is the start; the last step reaches the goal (or the best node found).
    pub steps: Vec<Step>,
    /// Estimated cost in ticks.
    pub cost: f64,
    /// The goal was not reached (node budget, unknown terrain, or unreachable): the path ends
    /// at the node closest to the goal (or, when the node budget ran out with no node closer
    /// than the start, at the most promising node not expanded yet). A goal in unloaded
    /// terrain ends the search at the first node it expands at the edge of the loaded terrain
    /// (the cheapest way out toward the goal) instead of searching all the loaded terrain.
    /// Replan from there.
    pub partial: bool,
    /// Nodes expanded.
    pub expanded: usize,
    /// The version the path was planned for.
    pub version: Version,
}

impl Path {
    /// A complete path made by hand (cost 0, nothing expanded); `steps[0]` is the start. The
    /// planner's rules are not checked.
    #[must_use]
    pub fn new(version: Version, steps: Vec<Step>) -> Self {
        Path {
            steps,
            cost: 0.0,
            partial: false,
            expanded: 0,
            version,
        }
    }
}

/// Why planning failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PlanError {
    /// The start block is not loaded.
    StartUnknown,
    /// The player cannot stand in the start block (inside a block, in lava, ...).
    StartBlocked,
    /// No node closer to the goal is reachable.
    NoPath,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PlanError::StartUnknown => "start block not loaded",
            PlanError::StartBlocked => "cannot stand at the start",
            PlanError::NoPath => "no path",
        })
    }
}

impl std::error::Error for PlanError {}

/// The path planner. Cheap to clone; holds only its configuration.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pathfinder {
    cfg: Config,
}

#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub(crate) to: [i32; 3],
    pub(crate) spot: Spot,
    pub(crate) kind: MoveKind,
    pub(crate) cost: f64,
    pub(crate) dig: [Option<[i32; 3]>; 3],
    pub(crate) place: Option<Place>,
}

/// A search node (kept small: a large search holds a few hundred thousand of them).
#[derive(Clone)]
struct Rec {
    pos: [i32; 3],
    spot: Spot,
    g: f64,
    h: f64,
    parent: u32,
    /// Index into [`SearchState::work`] of the digs / place of the move here, or `NO_WORK`.
    work: u32,
    kind: MoveKind,
    closed: bool,
}

/// [`Rec::work`] of a move without digs or places.
const NO_WORK: u32 = u32::MAX;

/// Digs and place of a move.
type Work = ([Option<[i32; 3]>; 3], Option<Place>);

#[derive(Clone, PartialEq)]
struct Open {
    f: f64,
    h: f64,
    idx: u32,
}

impl Eq for Open {}

impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Min-heap on f, then on h (deeper nodes first).
        other
            .f
            .total_cmp(&self.f)
            .then_with(|| other.h.total_cmp(&self.h))
    }
}

impl Pathfinder {
    /// A planner with this configuration.
    #[must_use]
    pub fn new(cfg: Config) -> Self {
        Pathfinder { cfg }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// The start block of a player at feet position `pos` (the block under the feet when it
    /// stands on a partial block, else the block containing the feet).
    #[must_use]
    pub fn start_block(pos: [f64; 3]) -> [i32; 3] {
        [
            pos[0].floor() as i32,
            (pos[1] + 1e-4).floor() as i32,
            pos[2].floor() as i32,
        ]
    }

    /// The start block of a player at feet position `pos` in `world`: the block of
    /// [`Pathfinder::start_block`] when the player can stand there, else the block (of those
    /// the player's 0.6-wide box overlaps, the most overlapped first) it can stand in. A player
    /// whose feet block holds a thin shape beside the box (a closed fence gate it stands next
    /// to inside the gate's cell) starts from the neighbour its box reaches into, and the path
    /// then leads through the gate like any other. The same for a block only partly inside
    /// the world border (the planner treats it as outside), unless the box reaches into none
    /// that is wholly inside: then the player starts from beyond the border. A swimmer pressed
    /// against a ceiling with no room for a standing body starts from the water block below.
    #[must_use]
    pub fn start_block_in<S: BlockSource + ?Sized>(
        version: Version,
        world: &S,
        pos: [f64; 3],
    ) -> [i32; 3] {
        let base = Self::start_block(pos);
        let mut g = Grid::new(world, version);
        if let Some(c) = Self::start_in(&mut g, base, pos) {
            return c;
        }
        let mut g = Grid::new(world, version);
        if g.start_from(base)
            && let Some(c) = Self::start_in(&mut g, base, pos)
        {
            return c;
        }
        base
    }

    /// [`Pathfinder::start_block_in`] as `g` has the world; `None`: no block to start from.
    fn start_in<S: BlockSource + ?Sized>(
        g: &mut Grid<'_, S>,
        base: [i32; 3],
        pos: [f64; 3],
    ) -> Option<[i32; 3]> {
        // Blocked, or unknown: a block only partly inside a world border (an edge at x.5) is
        // outside for the planner, while the player stands in it against the border.
        if start_spot(g, base).is_ok() {
            return Some(base);
        }
        let half = 0.3;
        let overlap = |c: i32, p: f64| {
            let (lo, hi) = (f64::from(c), f64::from(c) + 1.0);
            ((p + half).min(hi) - (p - half).max(lo)).max(0.0)
        };
        let mut cells: Vec<([i32; 3], f64)> = Vec::with_capacity(3);
        for x in (pos[0] - half).floor() as i32..=(pos[0] + half).floor() as i32 {
            for z in (pos[2] - half).floor() as i32..=(pos[2] + half).floor() as i32 {
                let a = overlap(x, pos[0]) * overlap(z, pos[2]);
                if (x, z) != (base[0], base[2]) && a > 1e-9 {
                    cells.push(([x, base[1], z], a));
                }
            }
        }
        cells.sort_by(|a, b| b.1.total_cmp(&a.1));
        if let Some(c) = cells
            .iter()
            .map(|&(c, _)| c)
            .find(|&c| start_spot(g, c).is_ok())
        {
            return Some(c);
        }
        // Swimming (26.x, 0.6 high) pressed against a ceiling: the feet block has no room for
        // a standing body; the water block below it has.
        std::iter::once(base)
            .chain(cells.iter().map(|&(c, _)| c))
            .map(|c| [c[0], c[1] - 1, c[2]])
            .find(|&c| g.class(c[0], c[1], c[2]).has(flag::WATER) && start_spot(g, c).is_ok())
    }

    /// Plans a path from the feet block `from` to `goal`.
    ///
    /// # Errors
    /// [`PlanError`] when the start is unknown or blocked, or no node closer to the goal can
    /// be reached.
    pub fn plan<S: BlockSource + ?Sized>(
        &self,
        version: Version,
        world: &S,
        from: [i32; 3],
        goal: &Goal,
    ) -> Result<Path, PlanError> {
        self.plan_avoiding(version, world, from, goal, &HashSet::new())
    }

    /// Like [`Pathfinder::plan`], never using the moves in `banned` (`(from, to)` feet blocks).
    ///
    /// # Errors
    /// See [`Pathfinder::plan`].
    pub fn plan_avoiding<S: BlockSource + ?Sized>(
        &self,
        version: Version,
        world: &S,
        from: [i32; 3],
        goal: &Goal,
        banned: &HashSet<([i32; 3], [i32; 3])>,
    ) -> Result<Path, PlanError> {
        let mut search = self.search(version, from, goal.clone(), banned.clone());
        match search.step(world, Budget::UNLIMITED) {
            Some(r) => r,
            None => unreachable!("an unlimited slice finishes the search"),
        }
    }

    /// The same search as [`Pathfinder::plan_avoiding`], run in slices: each
    /// [`Search::step`] expands at most a [`Budget`] of nodes (and stops at its time limit),
    /// so a long plan never blocks one tick. The result is identical to the one-shot plan on
    /// the same world: the slices only pause the same A*. The world is read during the steps
    /// (a slice may see blocks that changed since the previous one).
    ///
    /// ```
    /// use std::collections::HashSet;
    /// use ghast_pathfinder::{Budget, Config, Goal, MemorySource, Pathfinder, Version};
    ///
    /// for &v in Version::ALL {
    ///     let stone = v.block_state("stone").unwrap();
    ///     let mut world = MemorySource::new();
    ///     world.fill([-30, 63, -30], [30, 63, 30], stone);
    ///     world.fill([5, 64, -20], [5, 66, 20], stone); // a wall to go around
    ///     let pf = Pathfinder::new(Config::default());
    ///     let goal = Goal::Block([10, 64, 0]);
    ///     let mut search = pf.search(v, [0, 64, 0], goal.clone(), HashSet::new());
    ///     let path = loop {
    ///         // e.g. once per tick:
    ///         if let Some(r) = search.step(&world, Budget::nodes(200)) {
    ///             break r.unwrap();
    ///         }
    ///     };
    ///     assert_eq!(path, pf.plan(v, &world, [0, 64, 0], &goal).unwrap());
    /// }
    /// ```
    #[must_use]
    pub fn search(
        &self,
        version: Version,
        from: [i32; 3],
        goal: Goal,
        banned: HashSet<([i32; 3], [i32; 3])>,
    ) -> Search {
        Search {
            cfg: self.cfg.clone(),
            heur: self.heuristic(Costs::of(version)),
            version,
            from,
            world_goal: goal.needs_world(),
            goal,
            banned,
            state: None,
            result: None,
            exhausted: false,
            outside: false,
            beyond: false,
            rules: self.cfg.constraints.resolve(version),
            place_budget: None,
            air: self.cfg.air.then_some((MAX_AIR, MAX_AIR)),
            start_feet: None,
            looks: Looks::default(),
        }
    }

    /// Plans, then runs the path through the vanilla-exact physics ([`crate::simulate`]) with
    /// a [`crate::Controller`]; a move the simulation fails is avoided and the path replanned,
    /// up to `attempts` plans. Returns the last path and its simulation: check
    /// [`SimReport::outcome`] (anything but [`crate::SimOutcome::Arrived`] means even the
    /// last plan failed in the simulation, at [`SimReport::reached`]).
    ///
    /// ```
    /// use ghast_pathfinder::{Config, Goal, MemorySource, Pathfinder, SimOutcome, Version};
    ///
    /// for &v in Version::ALL {
    ///     let mut world = MemorySource::new();
    ///     world.fill([-10, 63, -10], [10, 63, 10], v.block_state("stone").unwrap());
    ///     let pf = Pathfinder::new(Config::default());
    ///     let (path, sim) = pf.plan_verified(v, &world, [0, 64, 0], &Goal::Block([6, 64, 3]), 3).unwrap();
    ///     assert_eq!(sim.outcome, SimOutcome::Arrived);
    ///     assert!(!path.partial);
    /// }
    /// ```
    ///
    /// # Errors
    /// See [`Pathfinder::plan`].
    pub fn plan_verified<S: BlockSource + ?Sized>(
        &self,
        version: Version,
        world: &S,
        from: [i32; 3],
        goal: &Goal,
        attempts: usize,
    ) -> Result<(Path, SimReport), PlanError> {
        let ctrl = ControllerConfig::default().with_sprint(self.cfg.sprint);
        self.plan_verified_avoiding(
            version,
            world,
            from,
            goal,
            &mut HashSet::new(),
            attempts,
            &ctrl,
        )
    }

    /// [`Pathfinder::plan_verified`] with moves to avoid (failed moves are added to `banned`)
    /// and the controller options the simulation uses.
    ///
    /// # Errors
    /// See [`Pathfinder::plan`].
    #[allow(clippy::too_many_arguments)]
    pub fn plan_verified_avoiding<S: BlockSource + ?Sized>(
        &self,
        version: Version,
        world: &S,
        from: [i32; 3],
        goal: &Goal,
        banned: &mut HashSet<([i32; 3], [i32; 3])>,
        attempts: usize,
        controller: &ControllerConfig,
    ) -> Result<(Path, SimReport), PlanError> {
        let mut last = None;
        for _ in 0..attempts.max(1) {
            let path = self.plan_avoiding(version, world, from, goal, banned)?;
            let sim = simulate(&path, world, controller);
            if sim.outcome == SimOutcome::Arrived {
                return Ok((path, sim));
            }
            let k = (sim.reached + 1).min(path.steps.len() - 1);
            if k == 0 || !banned.insert((path.steps[k - 1].pos, path.steps[k].pos)) {
                return Ok((path, sim));
            }
            last = Some((path, sim));
        }
        Ok(last.expect("at least one attempt"))
    }

    fn heuristic(&self, c: &Costs) -> Heuristic {
        let per_block = 1.0
            / if self.cfg.sprint {
                c.sprint_speed
            } else {
                c.walk_speed
            };
        // A walked step-up from a half block onto a full one (a slab, soul sand) raises the
        // feet block by one for a walk.
        let per_up = (c.jump_up)
            .min(1.0 / c.climb_up_speed)
            .min(1.0 / c.swim_up_speed)
            .min(per_block)
            .max(1.0);
        // A block of a fall takes the less time the deeper the fall is: the deepest allowed.
        let deepest = f64::from(fall_blocks(self.cfg.max_fall.max(self.cfg.max_water_fall)));
        let deepest = deepest.max(24.0);
        let fall = c.fall_ticks(deepest) / deepest;
        let per_down = fall
            .min(1.0 / c.climb_down_speed)
            .min(1.0 / c.swim_down_speed);
        Heuristic {
            per_block,
            per_up,
            per_down,
        }
    }
}

/// How much work one [`Search::step`] may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Budget {
    /// Most nodes to expand (at least 1).
    pub nodes: usize,
    /// Wall-clock limit, checked every 64 nodes (`None`: no limit).
    pub time: Option<std::time::Duration>,
}

impl Budget {
    /// No limit: the step finishes the search.
    pub const UNLIMITED: Budget = Budget {
        nodes: usize::MAX,
        time: None,
    };

    /// At most `n` nodes.
    #[must_use]
    pub const fn nodes(n: usize) -> Budget {
        Budget {
            nodes: n,
            time: None,
        }
    }

    /// And at most `d` of wall-clock time.
    #[must_use]
    pub const fn with_time(mut self, d: std::time::Duration) -> Budget {
        self.time = Some(d);
        self
    }
}

/// Nodes per block of [`Recs`]: a block stays below the allocator's 128 KiB threshold for
/// mapping fresh pages (with 4096 nodes every plan mapped and touched a new block: some 75
/// page faults per plan instead of none).
const REC_BLOCK: usize = 1024;
/// Nodes the first block of [`Recs`] makes room for at the start.
const FIRST_RECS: usize = 128;

/// The search nodes in blocks of [`REC_BLOCK`]: growing never moves the nodes already found
/// (a doubling `Vec` of a few hundred thousand nodes copies megabytes in one tick).
#[derive(Clone, Default)]
struct Recs {
    blocks: Vec<Vec<Rec>>,
    len: usize,
}

impl Recs {
    fn len(&self) -> usize {
        self.len
    }

    fn push(&mut self, r: Rec) {
        if self.len.is_multiple_of(REC_BLOCK) {
            // The first block grows from small like any vector (most plans are short); the
            // later ones are allocated whole.
            let cap = if self.len == 0 { FIRST_RECS } else { REC_BLOCK };
            self.blocks.push(Vec::with_capacity(cap));
        }
        self.blocks[self.len / REC_BLOCK].push(r);
        self.len += 1;
    }
}

impl std::ops::Index<usize> for Recs {
    type Output = Rec;
    #[inline]
    fn index(&self, i: usize) -> &Rec {
        &self.blocks[i / REC_BLOCK][i % REC_BLOCK]
    }
}

impl std::ops::IndexMut<usize> for Recs {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut Rec {
        &mut self.blocks[i / REC_BLOCK][i % REC_BLOCK]
    }
}

/// Feet blocks per region of [`NodeIndex`]: 16 × 4 × 16 (x, y, z).
const REGION: usize = 16 * 4 * 16;
/// [`NodeIndex`] entry of a block without a node.
const NO_NODE: u32 = u32::MAX;

/// The search node of each feet block: dense tables per region of [`REGION`] blocks, found
/// through a small hash map of the regions. Growing allocates one more region; it never
/// rehashes the nodes (a hash map of a few hundred thousand nodes takes milliseconds to grow
/// in one tick).
#[derive(Clone, Default)]
struct NodeIndex {
    regions: HashMap<u64, u32, BuildKeyHasher>,
    tables: Vec<Box<[u32; REGION]>>,
    /// The last region looked up (neighbours mostly share it).
    last: Option<(u64, u32)>,
}

impl NodeIndex {
    fn new() -> Self {
        NodeIndex {
            regions: HashMap::with_capacity_and_hasher(16, BuildKeyHasher),
            tables: Vec::new(),
            last: None,
        }
    }

    /// Region key (26 bits of x / 16, 26 of z / 16, 12 of y / 4) and the offset in its table.
    #[inline]
    fn locate(p: [i32; 3]) -> (u64, usize) {
        let key = ((p[0] >> 4) as u32 as u64 & 0x3ff_ffff) << 38
            | ((p[2] >> 4) as u32 as u64 & 0x3ff_ffff) << 12
            | ((p[1] >> 2) as u32 as u64 & 0xfff);
        let off =
            (((p[1] & 3) as usize) << 8) | (((p[2] & 15) as usize) << 4) | (p[0] & 15) as usize;
        (key, off)
    }

    #[inline]
    fn table(&mut self, key: u64) -> Option<u32> {
        match self.last {
            Some((k, t)) if k == key => Some(t),
            _ => {
                let t = *self.regions.get(&key)?;
                self.last = Some((key, t));
                Some(t)
            }
        }
    }

    #[inline]
    fn get(&mut self, p: [i32; 3]) -> Option<u32> {
        let (key, off) = Self::locate(p);
        let t = self.table(key)?;
        let i = self.tables[t as usize][off];
        (i != NO_NODE).then_some(i)
    }

    fn insert(&mut self, p: [i32; 3], i: u32) {
        let (key, off) = Self::locate(p);
        let t = match self.table(key) {
            Some(t) => t,
            None => {
                let t = self.tables.len() as u32;
                self.tables.push(Box::new([NO_NODE; REGION]));
                self.regions.insert(key, t);
                self.last = Some((key, t));
                t
            }
        };
        self.tables[t as usize][off] = i;
    }
}

/// The open A* state of a [`Search`].
#[derive(Clone)]
struct SearchState {
    cache: Sections,
    recs: Recs,
    work: Vec<Work>,
    /// Per node, the blocks placed on the way to it from the start; kept only with a place
    /// budget ([`Search::with_place_budget`]). Exact for the node's parent chain: a node
    /// only gets a new parent while open, before it has children.
    placed: Vec<u16>,
    index: NodeIndex,
    open: BinaryHeap<Open>,
    best: u32,
    expanded: usize,
    edges: Vec<Edge>,
    /// Nodes reached by a placing building move so far ([`BUILDING_NODES`]).
    building: usize,
    /// What [`Search::free_part`] has freed: 0 not all the block cache yet, 1 the cache, 2
    /// the node index, the open set and the digs too (then the nodes, a share per call).
    freeing: u8,
    /// Hazard cells the start is let out of ([`escape_start`]) until the first node out of
    /// them is expanded.
    escape: Escape,
    /// The first node found that reaches the goal swimming or on a ladder, with its `f`: the
    /// end unless one on a floor turns up within [`GROUND_END_TICKS`].
    wet_end: Option<(u32, f64)>,
    /// The start breaks a no-step rule ([`Config::constraints`]): moves may stand on no-step
    /// cells, at [`ESCAPE_TICKS`] each, until the first node off them is expanded.
    rule_escape: bool,
    /// Nodes expanded when the search next looks whether its answer is final ([`settled`]).
    look_at: usize,
}

/// How much more a path may cost to end standing on a floor instead of swimming or on a
/// ladder (an area goal: [`Goal::prefers_ground`]): a few nodes (two swims and the way out of
/// the water cost about 31).
const GROUND_END_TICKS: f64 = 50.0;

/// Node blocks [`Search::free_part`] frees per call.
const FREE_BLOCKS: usize = 64;

/// Most nodes one search reaches by placing moves (towering, bridging): far more than any real
/// path places, small next to the node budget. Digging moves are only held to progress: a deep
/// descent through solid ground has to try many columns (the dig costs dwarf the heuristic).
const BUILDING_NODES: usize = 4096;

/// How much further from the goal (in [`Goal::blocks_left`] terms) a building move may lead:
/// a sideways bridge step adds at most `sqrt(2) - 1`, a step straight away a whole block.
const BUILD_SLACK: f64 = 0.5;

/// A move that builds its own way (see [`BUILDING_NODES`]). Tunnels, jump-ups into dug space
/// and filled holes are not counted: they stay next to the terrain.
fn is_building(e: &Edge) -> bool {
    match e.kind {
        MoveKind::Pillar | MoveKind::DigDown => true,
        MoveKind::Descend => e.dig[0].is_some(),
        _ => e.place.is_some_and(|p| p.face()[1] == 0),
    }
}

/// [`SearchState::placed`] of a node reached from node `from` by `e` (`None` without a place
/// budget: the table is empty).
#[inline]
fn placed_after(placed: &[u16], from: u32, e: &Edge) -> Option<u16> {
    let n = *placed.get(from as usize)?;
    Some(n.saturating_add(u16::from(e.place.is_some())))
}

/// Blocks placed on the way from the start to node `i`, walking its parent chain (the tests'
/// check of [`SearchState::placed`]).
#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
fn placed_on_way(recs: &Recs, work: &[Work], mut i: u32) -> u32 {
    let mut n = 0;
    while i != u32::MAX {
        let r = &recs[i as usize];
        if work.get(r.work as usize).is_some_and(|w| w.1.is_some()) {
            n += 1;
        }
        i = r.parent;
    }
    n
}

/// A player's full air supply in ticks (`getMaxAir`).
pub(crate) const MAX_AIR: i32 = 300;

/// Ticks of air a stretch under water keeps in reserve (the move costs are estimates; the
/// player drowns 20 ticks after the air reaches 0).
const AIR_MARGIN: i32 = 60;

/// Real ticks per tick of move cost under water: the swim costs are measured in open water,
/// and a swim under a ceiling (a flooded tunnel) takes about 1.4 times as long.
const AIR_TICKS_PER_COST: f64 = 1.5;

/// The fewest ticks a stretch under water the player is already in may last (a way up costs
/// a little damage at worst, rather than no path at all).
const AIR_MIN_ESCAPE: i32 = 40;

/// How much more a move under water costs past the air limit in the stretch the player is
/// already in. Such moves are not refused: a player deep in water or under ice with little air
/// left must always get a way out if one exists. Priced this high, the search takes the way
/// with the fewest ticks under water past the limit (the nearest air, straight up in open
/// water) over any cheaper way through a long flooded stretch; a stretch entered from the air
/// stays refused past the limit.
const AIR_ESCAPE_FACTOR: f64 = 20.0;

/// Ticks with the head under water on the way to node `i`, counted back to the last node
/// with the head out of it (the move costs into each node), and whether that stretch reaches
/// back to the start (the player is in it already).
fn submerged_on_way(recs: &Recs, mut i: u32) -> (f64, bool) {
    let mut ticks = 0.0;
    loop {
        let r = &recs[i as usize];
        if !r.spot.submerged {
            return (ticks, false);
        }
        if r.parent == u32::MAX {
            return (ticks, true);
        }
        ticks += r.g - recs[r.parent as usize].g;
        i = r.parent;
    }
}

/// The most ticks under water a stretch may last with `air` (current, max): from the start
/// the current air (plus 10 of the 20 ticks before drowning, at least [`AIR_MIN_ESCAPE`]),
/// elsewhere a full supply; both less [`AIR_MARGIN`].
fn air_limit((current, max): (i32, i32), from_start: bool) -> f64 {
    let full = max - AIR_MARGIN;
    let ticks = if from_start {
        (current + 10).min(full).max(AIR_MIN_ESCAPE)
    } else {
        full
    };
    f64::from(ticks)
}

/// A resumable path search ([`Pathfinder::search`]). Owns its state (`Send`, no borrows),
/// so it can live in a behaviour between ticks.
#[derive(Clone)]
pub struct Search {
    cfg: Config,
    heur: Heuristic,
    version: Version,
    from: [i32; 3],
    goal: Goal,
    banned: HashSet<([i32; 3], [i32; 3])>,
    state: Option<SearchState>,
    result: Option<Result<Path, PlanError>>,
    /// The open set ran out (every reachable node was expanded).
    exhausted: bool,
    /// The goal lies in unloaded terrain (known once the search started): the search ends
    /// at the first node it expands at the edge of the loaded terrain.
    outside: bool,
    /// The start is not wholly inside the world border ([`Grid::start_from`], known once the
    /// search started).
    beyond: bool,
    /// [`Config::constraints`] resolved for the version (`None`: none).
    rules: Option<Box<Resolved>>,
    /// The goal test needs the world ([`Goal::Reach`]'s ray).
    world_goal: bool,
    /// Most blocks one path may place ([`Search::with_place_budget`]; `None`: no limit).
    place_budget: Option<u32>,
    /// The player's air (current, max) for [`Config::air`] (`None`: no limit).
    air: Option<(i32, i32)>,
    /// The player's real feet in the start block ([`Search::with_start_feet`]).
    start_feet: Option<[f64; 3]>,
    /// When to look for an early end ([`settled`]).
    looks: Looks,
}

/// The chunk columns a [`Goal::Near`] sphere of `radius` round `pos` reaches into (just the
/// centre's column for a radius over [`NEAR_COLUMNS_RADIUS`] blocks).
pub(crate) fn near_columns(pos: [i32; 3], radius: f64) -> impl Iterator<Item = (i32, i32)> {
    let r = if radius.is_finite() && radius <= NEAR_COLUMNS_RADIUS {
        radius.max(0.0)
    } else {
        0.0
    };
    // Goal blocks are those whose centre lies within the radius of the centre block's centre.
    let lo = |c: i32| ((f64::from(c) - r).ceil() as i32) >> 4;
    let hi = |c: i32| ((f64::from(c) + r).floor() as i32) >> 4;
    let (x0, x1, z0, z1) = (lo(pos[0]), hi(pos[0]), lo(pos[2]), hi(pos[2]));
    (x0..=x1).flat_map(move |cx| (z0..=z1).map(move |cz| (cx, cz)))
}

/// Largest [`Goal::Near`] radius whose chunk columns are all looked at.
const NEAR_COLUMNS_RADIUS: f64 = 64.0;

/// Whether every place of `goal` lies in unloaded terrain (goals without a place: no).
pub(crate) fn goal_outside<W: BlockSource + ?Sized>(goal: &Goal, world: &W) -> bool {
    match goal {
        Goal::Xz { x, z } => !world.is_column_loaded(x >> 4, z >> 4),
        Goal::AnyOf(gs) => !gs.is_empty() && gs.iter().all(|g| goal_outside(g, world)),
        // All at one place: outside when one of them is.
        Goal::AllOf(gs) => gs.iter().any(|g| goal_outside(g, world)),
        g => g.place().is_some_and(|(pos, radius)| {
            near_columns(pos, radius).all(|(cx, cz)| !world.is_column_loaded(cx, cz))
        }),
    }
}

/// Whether no ray can reach the goal's blocks ([`Goal::Reach`]: all six neighbours of the block
/// are loaded full cubes).
fn hidden<S: BlockSource + ?Sized>(goal: &Goal, g: &mut Grid<'_, S>) -> bool {
    match goal {
        Goal::Reach { pos, .. } => [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ]
        .iter()
        .all(|d| {
            // (wrapping: a goal at the limits lies in no world)
            let [x, y, z] = [0, 1, 2].map(|i| pos[i].wrapping_add(d[i]));
            let c = g.class(x, y, z);
            !g.unknown(x, y, z)
                && c.has(flag::SUPPORT)
                && !c.has(flag::THIN | flag::PANEL | flag::IRREGULAR | flag::DOOR_HALF)
                && c.bottom == 0.0
                && c.top == 1.0
                && c.top_any == 1.0
        }),
        Goal::AnyOf(gs) => gs.iter().all(|h| hidden(h, g)),
        Goal::AllOf(gs) => gs.iter().any(|h| hidden(h, g)),
        _ => false,
    }
}

/// Whether feet block `p` borders an unloaded chunk column (across a chunk edge).
#[inline]
pub(crate) fn at_frontier<W: BlockSource + ?Sized>(world: &W, p: [i32; 3]) -> bool {
    let (x, z) = (p[0] & 15, p[2] & 15);
    if x != 0 && x != 15 && z != 0 && z != 15 {
        return false;
    }
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let dx = if x == 0 {
        -1
    } else if x == 15 {
        1
    } else {
        0
    };
    let dz = if z == 0 {
        -1
    } else if z == 15 {
        1
    } else {
        0
    };
    (dx != 0 && !world.is_column_loaded(cx + dx, cz))
        || (dz != 0 && !world.is_column_loaded(cx, cz + dz))
        || (dx != 0 && dz != 0 && !world.is_column_loaded(cx + dx, cz + dz))
}

impl std::fmt::Debug for Search {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Search")
            .field("from", &self.from)
            .field("goal", &self.goal)
            .field("expanded", &self.expanded())
            .field("done", &self.result.is_some())
            .finish_non_exhaustive()
    }
}

impl Search {
    /// 26.1: plans with the moves the live player's attributes and effects allow (step height,
    /// jump strength, jump boost, gravity; gap jumps only with vanilla jump, gravity, movement
    /// speed and scale) instead of the vanilla ones; a [`Config::max_fall`] left at 3 becomes
    /// the player's `safe_fall_distance` (16 under slow falling). Call before the first
    /// [`Search::step`].
    #[cfg(ghast_modern)]
    #[must_use]
    pub fn with_modern_player(mut self, player: &ghast_physics::modern::PlayerState) -> Search {
        Limits::of(player).apply(&mut self.cfg);
        self
    }

    /// Plans with these movement limits (the live player's on 1.8 – 1.16). Call before the
    /// first [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_limits(mut self, limits: Limits) -> Search {
        limits.apply(&mut self.cfg);
        self
    }

    /// With [`Config::dig`]: prices each dig at `base` plus the ticks `ticks(raw)` gives for
    /// the block's raw state (the version's raw id, as [`BlockSource::raw_block`] reads it)
    /// instead of the linear hardness estimate of [`DigCost`]; `None` = the block cannot be
    /// broken (it is not dug). [`DigCost::max_hardness`] still decides which blocks may be
    /// dug at all. The `Follower` passes the break ticks of the hotbar's best tool
    /// for each state (`ghast_client::TickContext::dig_speed_of_state`); without a client,
    /// pass any table of your own. Call before the first [`Search::step`].
    ///
    /// ```no_run
    /// use ghast_pathfinder::{BlockSource, Budget, Config, DigCost, Goal, Pathfinder, Version};
    /// # fn f(world: &dyn BlockSource, version: Version) {
    /// let pf = Pathfinder::new(Config::default().with_dig(Some(DigCost::default())));
    /// // 1.8.9 raw ids are `id << 4 | meta`: stone (1) with a pickaxe, the rest by hand.
    /// let mut search = pf
    ///     .search(version, [0, 64, 0], Goal::Block([5, 64, 0]), Default::default())
    ///     .with_dig_ticks(|raw| Some(if raw >> 4 == 1 { 12.0 } else { 40.0 }));
    /// let result = search.step(world, Budget::nodes(100_000));
    /// # }
    /// ```
    #[must_use]
    pub fn with_dig_ticks(
        mut self,
        ticks: impl Fn(u32) -> Option<f64>
        + Send
        + Sync
        + std::panic::UnwindSafe
        + std::panic::RefUnwindSafe
        + 'static,
    ) -> Search {
        self.cfg.dig_ticks = Some(DigTicks(Arc::new(ticks)));
        self
    }

    /// [`Search::with_dig_ticks`] with a shared function.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_dig_table(mut self, ticks: Option<DigTicks>) -> Search {
        self.cfg.dig_ticks = ticks;
        self
    }

    /// The player's real feet in the start block: a goal that needs the world
    /// ([`Goal::Reach`]) is tested at the start from there (where the follower's arrival test
    /// looks), every other node from its centre. Call before the first [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_start_feet(mut self, feet: [f64; 3]) -> Search {
        self.start_feet = Some(feet);
        self
    }

    /// With [`Config::place`]: a path places at most `blocks` blocks (the blocks the player
    /// has to build with); `None`: no limit (the default). The count is kept along each
    /// node's way from the start, so the limit is exact for the path found, but the search
    /// is approximate about it: a node first reached by a way that placed more blocks may
    /// hide a dearer way there that placed fewer (the search then finds a worse path, or
    /// none, though one within the limit exists). The `Follower` passes the
    /// number of blocks in the hotbar it may build with
    /// (`FollowConfig::with_throwaway`). Call before the first [`Search::step`].
    #[must_use]
    pub fn with_place_budget(mut self, blocks: Option<u32>) -> Search {
        self.place_budget = blocks;
        self
    }

    /// With [`Config::air`]: the player's air supply `(current, max)` in ticks (vanilla: max
    /// 300; `ghast_client::TickContext::air_supply`), or `None` for no limit (water breathing,
    /// conduit power). The default is a full 300. A stretch with the head under water lasts at
    /// most the air less a margin of 60 ticks, its time taken as 1.5 times its move costs (a
    /// swim under a ceiling is slower than the open-water costs); the stretch the player is
    /// already in starts from `current` and is never refused: past the limit its moves cost
    /// far more, so a player with little or no air takes the way to the nearest air (up, or
    /// sideways under ice) if there is one.
    /// Counted along each node's way from the start (approximate like
    /// [`Search::with_place_budget`]): out of the water the air counts as full again. A
    /// partial path never ends with the head under water. The `Follower` passes the live air.
    /// Call before the first [`Search::step`].
    #[must_use]
    pub fn with_air_supply(mut self, air: Option<(i32, i32)>) -> Search {
        self.air = if self.cfg.air { air } else { None };
        self
    }

    /// Plans without sprinting (a player with food 6 or less cannot sprint): walking costs
    /// and only the gap jumps a walk makes. Call before the first [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn without_sprint(mut self) -> Search {
        self.cfg.sprint = false;
        self
    }

    /// Plans with sprinting walks but only the gap jumps a walk makes (a player whose food
    /// is too low for a sprint to last a run and its jump). Call before the first
    /// [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn without_sprint_jumps(mut self) -> Search {
        self.cfg.sprint_jumps = false;
        self
    }

    /// A player in creative mode: broken ice leaves nothing behind. Call before the first
    /// [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_creative(mut self, creative: bool) -> Search {
        self.cfg.ice_melts = !creative;
        self
    }

    /// Plans with gap jumps that have to wait `ticks` at their take-off. Call before the first
    /// [`Search::step`].
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_jump_wait(mut self, ticks: f64) -> Search {
        self.cfg.jump_wait = ticks;
        self
    }

    /// Nodes expanded so far.
    #[must_use]
    pub fn expanded(&self) -> usize {
        self.state.as_ref().map_or(0, |s| s.expanded)
    }

    /// The start feet block.
    #[must_use]
    pub fn from(&self) -> [i32; 3] {
        self.from
    }

    /// The goal.
    #[must_use]
    pub fn goal(&self) -> &Goal {
        &self.goal
    }

    /// Right after the step that ended the search: a partial path of the start alone.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn start_alone(&self) -> Option<Path> {
        let st = self.state.as_ref().filter(|st| st.recs.len() > 0)?;
        Some(st.path_to(0, true, self.version))
    }

    /// Whether the search has finished (the next [`Search::step`] returns the result).
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.result.is_some()
    }

    /// Whether the search ended because every node reachable from the start through known
    /// (loaded) terrain was expanded, or because the ones left could not change its result, not
    /// because of the node budget ([`Config::max_nodes`]). A partial result of an exhausted
    /// search is final for the world as it is: no path to the goal exists through the loaded
    /// terrain, and the path ends at the reachable node closest to the goal.
    #[must_use]
    pub fn exhausted(&self) -> bool {
        self.exhausted
    }

    /// Runs the search for at most `budget` in `world`; the result once it is done (`None`:
    /// call again). After the result, further steps return it again; the first of them frees
    /// the search's nodes (as does dropping the search), so the slice that finds the result
    /// does not pay for freeing a large search.
    ///
    /// # Errors
    /// The result is the one of [`Pathfinder::plan`].
    pub fn step<S: BlockSource + ?Sized>(
        &mut self,
        world: &S,
        budget: Budget,
    ) -> Option<Result<Path, PlanError>> {
        if self.result.is_some() {
            self.shed();
            return self.result.clone();
        }
        let started = budget.time.map(|_| crate::clock::Clock::now());
        let cache = self.state.as_mut().map(|s| std::mem::take(&mut s.cache));
        let mut g = match cache {
            Some(c) => Grid::with_cache(world, self.version, c),
            None => Grid::new(world, self.version),
        };
        g.beyond = self.beyond;
        if self.state.is_none() {
            self.beyond = g.start_from(self.from);
            let (start, escape) = match escape_start(&mut g, self.from) {
                Ok(s) => s,
                Err(e) => {
                    self.result = Some(Err(e));
                    return self.result.clone();
                }
            };
            if self.goal.is_empty() || (self.world_goal && hidden(&self.goal, &mut g)) {
                // Nothing can satisfy it (an empty `AnyOf`, a block to reach walled in on
                // every side): no search.
                restore(&mut g, &escape);
                self.result = Some(Err(PlanError::NoPath));
                return self.result.clone();
            }
            self.outside = goal_outside(&self.goal, world);
            let h0 = self.goal.estimate(self.from, &self.heur);
            let mut st = SearchState {
                cache: Sections::default(),
                recs: Recs::default(),
                work: Vec::new(),
                // The start: nothing placed yet.
                placed: if self.place_budget.is_some() {
                    vec![0]
                } else {
                    Vec::new()
                },
                index: NodeIndex::new(),
                open: BinaryHeap::with_capacity(FIRST_RECS),
                best: 0,
                expanded: 0,
                edges: Vec::with_capacity(32),
                building: 0,
                freeing: 0,
                escape,
                wet_end: None,
                rule_escape: false,
                look_at: self.looks.first,
            };
            if let Some(r) = &self.rules {
                st.rule_escape = r.steps_on(&mut g, self.from, false);
            }
            st.recs.push(Rec {
                pos: self.from,
                spot: start,
                g: 0.0,
                h: h0,
                parent: u32::MAX,
                work: NO_WORK,
                kind: MoveKind::Start,
                closed: false,
            });
            st.index.insert(self.from, 0);
            st.open.push(Open {
                f: h0 * self.cfg.heuristic_weight,
                h: h0,
                idx: 0,
            });
            self.state = Some(st);
        }
        let costs = Costs::of(self.version);
        let w = self.cfg.heuristic_weight;
        let st = self.state.as_mut().expect("initialised above");
        let limit = budget.nodes.max(1);
        let mut n = 0usize;
        // `Some(found)` once the search ends.
        let mut end: Option<Option<u32>> = None;
        // The next `n` to stop at: the limit, or a look whether the answer is final by now.
        let early = self.cfg.dig.is_none()
            && self.cfg.place.is_none()
            && self.rules.is_none()
            && !self.outside;
        let stop_at = |st: &SearchState, n: usize| {
            if early {
                limit.min(n.saturating_add(st.look_at.saturating_sub(st.expanded)))
            } else {
                limit
            }
        };
        let mut stop = stop_at(st, 0);
        loop {
            if n >= stop {
                if n >= limit {
                    break;
                }
                st.look_at = st.expanded.saturating_mul(2);
                stop = stop_at(st, n);
                if settled(&mut g, &self.cfg, (&self.goal, &self.heur), self.looks, st) {
                    // Expanding the rest would change nothing.
                    self.exhausted = true;
                    end = Some(None);
                    break;
                }
            }
            if n % 64 == 63
                && let (Some(t0), Some(max)) = (started, budget.time)
                && t0.after_nodes() >= max
            {
                break;
            }
            let Some(Open { idx, f, .. }) = st.open.pop() else {
                self.exhausted = true;
                end = Some(st.wet_end.map(|w| w.0));
                break;
            };
            let r = &mut st.recs[idx as usize];
            if r.closed {
                continue;
            }
            r.closed = true;
            let (pos, sp, gcost) = (r.pos, r.spot, r.g);
            let (kind, parent) = (r.kind, r.parent);
            if let Some((w, wf)) = st.wet_end
                && f > wf + GROUND_END_TICKS
            {
                // No end on a floor within reach: the swimming / climbing one it is.
                end = Some(Some(w));
                break;
            }
            let reached = if self.world_goal {
                // [`Goal::Reach`]: the distance from the node's real eyes, then the ray.
                let feet = match self.start_feet {
                    Some(f) if idx == 0 => f,
                    _ => [f64::from(pos[0]) + 0.5, sp.floor, f64::from(pos[2]) + 0.5],
                };
                // nodes stand: a standing player's eyes
                self.goal
                    .reached_at(pos, feet, crate::sight::EYE_HEIGHT, self.version, world)
            } else {
                self.goal.is_reached(pos)
            };
            if reached {
                if (sp.kind == NodeKind::Ground && !sp.submerged) || !self.goal.prefers_ground() {
                    end = Some(Some(idx));
                    break;
                }
                // Swimming or on a ladder: released there, the player sinks or slides off.
                // An end on a floor a little further is better; this one if there is none.
                st.wet_end.get_or_insert((idx, f));
            }
            if self.outside
                && idx != 0
                && !(sp.submerged && self.air.is_some())
                && at_frontier(world, pos)
            {
                // The goal lies beyond the loaded terrain and this is the cheapest way out of
                // it found so far (the lowest estimate of a whole path through here): a
                // partial path to it, planned on once more terrain is loaded.
                st.best = idx;
                end = Some(st.wet_end.map(|w| w.0));
                break;
            }
            if !st.escape.is_empty() && idx != 0 && !escaping(&st.escape, pos) {
                // The first node out of the hazard the search started in: from here on the
                // hazards are hazards again.
                restore(&mut g, &st.escape);
                st.escape.clear();
            }
            st.expanded += 1;
            n += 1;
            if st.expanded > self.cfg.max_nodes {
                end = Some(st.wet_end.map(|w| w.0));
                break;
            }
            st.edges.clear();
            successors(
                &mut g,
                &self.cfg,
                self.version,
                costs,
                pos,
                &sp,
                &mut st.edges,
            );
            debug_assert!(
                self.cfg.dig.is_some()
                    || self.cfg.place.is_some()
                    || st.edges.iter().all(|e| within_moves(&self.cfg, pos, e.to)),
                "a move beyond `within_moves` from {pos:?}"
            );
            if g.beyond {
                st.edges.retain(|e| g.admits(pos, e));
            }
            if matches!(kind, MoveKind::Walk | MoveKind::Ascend) {
                // A jump-up is priced by the move before it ([`ASCEND_TICKS`]).
                let p = &st.recs[parent as usize];
                let dir = (pos[0] - p.pos[0], pos[2] - p.pos[2]);
                let level = (sp.floor - p.spot.floor).abs() < 1e-6;
                for e in &mut st.edges {
                    if e.kind == MoveKind::Ascend && e.dig[0].is_none() && e.place.is_none() {
                        if kind == MoveKind::Ascend {
                            e.cost -= ASCEND_TICKS - ASCEND_CLIMB_TICKS;
                        } else if level && (e.to[0] - pos[0], e.to[2] - pos[2]) == dir {
                            e.cost -= ASCEND_TICKS;
                        }
                    }
                }
            }
            if !st.escape.is_empty() {
                // Still in the hazard the search started in: the way through it costs.
                for e in &mut st.edges {
                    if escaping(&st.escape, e.to) {
                        e.cost += ESCAPE_TICKS;
                    }
                }
            }
            if let Some(rules) = &self.rules {
                // The user's constraints. A start on a no-step cell walks off them the
                // cheapest way first (like a start in a hazard).
                if st.rule_escape && idx != 0 && !rules.steps_on(&mut g, pos, false) {
                    st.rule_escape = false;
                }
                let escape = st.rule_escape;
                st.edges.retain_mut(|e| {
                    if !rules.allows(&mut g, pos, e, escape) {
                        return false;
                    }
                    if escape && rules.steps_on(&mut g, e.to, false) {
                        e.cost += ESCAPE_TICKS;
                    }
                    true
                });
            }
            if let Some(budget) = self.place_budget
                && st.edges.iter().any(|e| e.place.is_some())
                && st
                    .placed
                    .get(idx as usize)
                    .is_some_and(|&n| u32::from(n) >= budget)
            {
                // Every block the player has is placed on the way here.
                st.edges.retain(|e| e.place.is_none());
            }
            if let Some(air) = self.air
                && st.edges.iter().any(|e| e.spot.submerged)
            {
                // No stretch under water longer than the air lasts.
                let (under, from_start) = submerged_on_way(&st.recs, idx);
                let limit = air_limit(air, from_start);
                st.edges.retain_mut(|e| {
                    if !e.spot.submerged || (under + e.cost) * AIR_TICKS_PER_COST <= limit {
                        return true;
                    }
                    // The stretch the player is in: never refused (that could leave no way
                    // out at all), only priced so that the way to air shortest under water
                    // wins (see [`AIR_ESCAPE_FACTOR`]).
                    e.cost *= AIR_ESCAPE_FACTOR;
                    from_start
                });
            }
            for e in &st.edges {
                if !self.banned.is_empty() && self.banned.contains(&(pos, e.to)) {
                    continue;
                }
                let ng = gcost + e.cost;
                // Building moves (towering, bridging, digging down) never away from the goal,
                // and a bounded number of placing ones per search: they open the whole sky /
                // void / ground to the search, which would otherwise expand all of it before
                // giving up on an unreachable goal. "Away" is more than [`BUILD_SLACK`] blocks
                // further: a bridge one cell sideways round an obstacle, or a staircase step
                // that trades one block across for one down, still counts as on the way.
                let building = is_building(e);
                if building
                    && self.goal.blocks_left(e.to) > self.goal.blocks_left(pos) + BUILD_SLACK
                {
                    continue;
                }
                let work = |w: &mut Vec<Work>| {
                    if e.dig[0].is_none() && e.place.is_none() {
                        NO_WORK
                    } else {
                        w.push((e.dig, e.place));
                        (w.len() - 1) as u32
                    }
                };
                match st.index.get(e.to) {
                    Some(i) => {
                        let rr = &mut st.recs[i as usize];
                        if rr.closed || ng >= rr.g - 1e-9 {
                            continue;
                        }
                        rr.g = ng;
                        rr.parent = idx;
                        rr.spot = e.spot;
                        rr.kind = e.kind;
                        let h = rr.h;
                        if let Some(n) = placed_after(&st.placed, idx, e) {
                            st.placed[i as usize] = n;
                        }
                        // Reuse the node's slot of digs / place instead of growing the list.
                        let old = rr.work;
                        let wk = if old != NO_WORK && (e.dig[0].is_some() || e.place.is_some()) {
                            st.work[old as usize] = (e.dig, e.place);
                            old
                        } else {
                            work(&mut st.work)
                        };
                        st.recs[i as usize].work = wk;
                        // A cheaper way to a node tied with the best one may make it the best.
                        if i != st.best {
                            let b = &st.recs[st.best as usize];
                            if h == b.h
                                && self.goal.blocks_left(e.to) == self.goal.blocks_left(b.pos)
                                && ng < b.g
                                && !(e.spot.submerged && self.air.is_some())
                            {
                                st.best = i;
                            }
                        }
                        st.open.push(Open {
                            f: ng + h * w,
                            h,
                            idx: i,
                        });
                    }
                    None => {
                        if building && e.place.is_some() {
                            if st.building >= BUILDING_NODES {
                                continue;
                            }
                            st.building += 1;
                        }
                        let h = self.goal.estimate(e.to, &self.heur);
                        let i = st.recs.len() as u32;
                        let wk = work(&mut st.work);
                        st.recs.push(Rec {
                            pos: e.to,
                            spot: e.spot,
                            g: ng,
                            h,
                            parent: idx,
                            work: wk,
                            kind: e.kind,
                            closed: false,
                        });
                        if let Some(n) = placed_after(&st.placed, idx, e) {
                            st.placed.push(n);
                        }
                        st.index.insert(e.to, i);
                        let b = &st.recs[st.best as usize];
                        // Equal estimates (a goal far above: the climb bounds them all): the
                        // node fewer blocks from the goal, then the cheaper one.
                        let better = h < b.h
                            || (h == b.h && {
                                let (d, bd) =
                                    (self.goal.blocks_left(e.to), self.goal.blocks_left(b.pos));
                                d < bd || (d == bd && ng < b.g)
                            });
                        // A partial path never ends with the head under water (where a
                        // replan may find no way on before the air runs out).
                        if better && !(e.spot.submerged && self.air.is_some()) {
                            st.best = i;
                        }
                        st.open.push(Open {
                            f: ng + h * w,
                            h,
                            idx: i,
                        });
                    }
                }
            }
        }
        st.cache = g.into_cache();
        let found = end?;
        let r = st.finish(found, self.exhausted, self.version);
        // The search state is not needed any more; it is freed by the next step or the drop
        // (freeing a large search takes milliseconds: not in this slice).
        self.result = Some(r);
        self.result.clone()
    }

    /// While the search runs: the way from the start to the node it would expand next (the
    /// lowest estimate of a whole path so far), or with `closest` to the node closest to the
    /// goal found so far (where a partial path would end); `None` before the first step or
    /// once done. Its first steps are where the search currently expects the path to go; a
    /// later step may still find another way (see the follower's walking while planning).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn provisional(&self, closest: bool) -> Option<Path> {
        if self.result.is_some() {
            return None;
        }
        let st = self.state.as_ref()?;
        let end = match st.open.peek() {
            Some(o) if !closest && !st.recs[o.idx as usize].closed => o.idx,
            _ => st.best,
        };
        Some(st.path_to(end, true, self.version))
    }

    /// Frees a part of a finished search (the block cache, then a share of the nodes): `true`
    /// once nothing is left. Spreads freeing a large search over several calls (ticks).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn free_part(&mut self) -> bool {
        let Some(st) = self.state.as_mut().filter(|_| self.result.is_some()) else {
            return true;
        };
        if st.freeing == 0 {
            // The block cache: a share of its sections per call.
            if !st.cache.free_part() {
                return false;
            }
            st.freeing = 1;
            return false;
        }
        if st.freeing == 1 {
            st.freeing = 2;
            drop(std::mem::take(&mut st.index));
            drop(std::mem::take(&mut st.open));
            drop(std::mem::take(&mut st.work));
            drop(std::mem::take(&mut st.placed));
            return false;
        }
        if st.recs.blocks.len() > FREE_BLOCKS {
            let keep = st.recs.blocks.len() - FREE_BLOCKS;
            st.recs.blocks.truncate(keep);
            st.recs.len = keep * REC_BLOCK;
            return false;
        }
        self.shed();
        true
    }

    /// Frees the finished search's nodes (keeping the count).
    fn shed(&mut self) {
        if let Some(st) = &self.state
            && st.recs.len() > 0
        {
            let expanded = st.expanded;
            self.state = Some(SearchState {
                cache: Sections::default(),
                recs: Recs::default(),
                work: Vec::new(),
                placed: Vec::new(),
                index: NodeIndex::default(),
                open: BinaryHeap::new(),
                best: 0,
                expanded,
                edges: Vec::new(),
                building: 0,
                freeing: 0,
                escape: Vec::new(),
                wet_end: None,
                rule_escape: false,
                look_at: usize::MAX,
            });
        }
    }
}

impl SearchState {
    fn finish(
        &self,
        found: Option<u32>,
        exhausted: bool,
        version: Version,
    ) -> Result<Path, PlanError> {
        let (end, partial) = match found {
            Some(i) => (i, false),
            None if self.best != 0 => (self.best, true),
            // Out of nodes with nothing closer than the start (a dead end of a maze): the
            // most promising node not expanded yet, where the search would have gone on.
            None if !exhausted => match self
                .open
                .iter()
                .filter(|o| !self.recs[o.idx as usize].closed)
                // (one with the head out of the water, if there is any: the player waits there)
                .min_by(|a, b| {
                    let wet = |o: &Open| self.recs[o.idx as usize].spot.submerged;
                    wet(a)
                        .cmp(&wet(b))
                        .then(a.f.total_cmp(&b.f))
                        .then(a.h.total_cmp(&b.h))
                }) {
                Some(o) => (o.idx, true),
                None => return Err(PlanError::NoPath),
            },
            None => return Err(PlanError::NoPath),
        };
        Ok(self.path_to(end, partial, version))
    }

    /// The path from the start to node `end`.
    fn path_to(&self, end: u32, partial: bool, version: Version) -> Path {
        let mut steps = Vec::new();
        let mut i = end;
        while i != u32::MAX {
            let r = &self.recs[i as usize];
            let (dig, place) = match self.work.get(r.work as usize) {
                Some((d, p)) => (d.iter().flatten().copied().collect(), *p),
                None => (Vec::new(), None),
            };
            steps.push(Step {
                pos: r.pos,
                feet_y: r.spot.floor,
                kind: r.kind,
                node: r.spot.kind,
                dig,
                place,
            });
            i = r.parent;
        }
        steps.reverse();
        Path {
            cost: self.recs[end as usize].g,
            steps,
            partial,
            expanded: self.expanded,
            version,
        }
    }
}

/// Whether the planner, with `cfg`, still makes the move from step `a` into step `b` (same
/// target block and kind, without digging or placing for it) in `world` as it is now.
pub(crate) fn move_holds<S: BlockSource + ?Sized>(
    cfg: &Config,
    version: Version,
    world: &S,
    a: &Step,
    b: &Step,
) -> bool {
    let mut g = Grid::new(world, version);
    g.start_from(a.pos);
    // Any step of a way out of a hazard may stand in one (the search made its moves with the
    // hazard cells near the start passable); elsewhere this is `start_spot`.
    let Ok((from, _)) = escape_start(&mut g, a.pos) else {
        return false;
    };
    let mut out = Vec::with_capacity(32);
    successors(
        &mut g,
        cfg,
        version,
        Costs::of(version),
        a.pos,
        &from,
        &mut out,
    );
    out.iter().any(|e| {
        let same = e.to == b.pos && e.kind == b.kind;
        same && e.dig[0].is_none() && e.place.is_none() && g.admits(a.pos, e)
    })
}

fn start_spot<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    p: [i32; 3],
) -> Result<Spot, PlanError> {
    if g.unknown(p[0], p[1], p[2]) || g.unknown(p[0], p[1] - 1, p[2]) {
        return Err(PlanError::StartUnknown);
    }
    if let Some(s) = spot(g, p[0], p[1], p[2]) {
        return Ok(s);
    }
    // Mid-air or in a place the model does not stand in: start as if standing at the block's
    // bottom if the body fits there at all.
    let base = f64::from(p[1]);
    if clear(g, p[0], p[2], base, base + HEIGHT) {
        return Ok(Spot {
            kind: NodeKind::Ground,
            floor: base,
            floor_flags: 0,
            water: false,
            submerged: false,
            climb: false,
        });
    }
    Err(PlanError::StartBlocked)
}

/// Cells of a start in a hazard read as their escape class, with the class index each had.
type Escape = Vec<([i32; 3], u16)>;

/// How far (blocks along each horizontal axis) from a start inside a hazard the hazard cells
/// read as passable while it plans its way out (a lava pool's shore a few blocks away).
const ESCAPE_REACH: i32 = 3;
/// Extra ticks per node inside a hazard on the way out of one (lava and fire burn, a cobweb
/// holds): the planner takes the shortest way out, not the one toward the goal.
const ESCAPE_TICKS: f64 = 20.0;

/// [`start_spot`], and for a player inside a body hazard (lava, fire, a cobweb, a berry bush, a
/// portal, a bubble column, ...): the start as if the hazard cells near it (within
/// [`ESCAPE_REACH`], a block below the feet to above the head) were passable, lava as water,
/// so that it plans its way out. They stay so in `g` until the caller restores them (before
/// expanding the first node out of every hazard: from there on the path avoids them again).
fn escape_start<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    p: [i32; 3],
) -> Result<(Spot, Escape), PlanError> {
    match start_spot(g, p) {
        Err(PlanError::StartBlocked) => {}
        r => return r.map(|s| (s, Vec::new())),
    }
    let mut escape = Vec::new();
    // Cells to spread from, with their kind (lava or another hazard).
    let mut todo = Vec::new();
    // The start's own column first: without a hazard there it is blocked by something else.
    for y in p[1]..=p[1] + 2 {
        let lava = g.class(p[0], y, p[2]).has(flag::LAVA);
        if let Some(i) = g.escape(p[0], y, p[2]) {
            escape.push(([p[0], y, p[2]], i));
            todo.push(([p[0], y, p[2]], lava));
        }
    }
    if escape.is_empty() {
        return Err(PlanError::StartBlocked);
    }
    // Then the hazard the body is in, as far as it reaches: cells of the same kind joined to
    // those (faces), not another hazard beside it (a portal next to lava escapes round it).
    while let Some((q, lava)) = todo.pop() {
        for d in [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 0, 1],
            [0, 0, -1],
            [0, 1, 0],
            [0, -1, 0],
        ] {
            let n = [q[0] + d[0], q[1] + d[1], q[2] + d[2]];
            if (n[0] - p[0]).abs() > ESCAPE_REACH
                || (n[2] - p[2]).abs() > ESCAPE_REACH
                || !(p[1] - 1..=p[1] + 2).contains(&n[1])
                || escape.iter().any(|(c, _)| *c == n)
                || g.class(n[0], n[1], n[2]).has(flag::LAVA) != lava
            {
                continue;
            }
            if let Some(i) = g.escape(n[0], n[1], n[2]) {
                escape.push((n, i));
                todo.push((n, lava));
            }
        }
    }
    match start_spot(g, p) {
        Ok(s) => Ok((s, escape)),
        Err(e) => {
            restore(g, &escape);
            Err(e)
        }
    }
}

/// Puts the cells of an [`Escape`] back to their own classes.
fn restore<S: BlockSource + ?Sized>(g: &mut Grid<'_, S>, escape: &Escape) {
    for &(q, i) in escape {
        g.restore(q[0], q[1], q[2], i);
    }
}

/// Whether a body with feet in block `p` is in a cell of `escape`.
fn escaping(escape: &Escape, p: [i32; 3]) -> bool {
    escape
        .iter()
        .any(|(q, _)| q[0] == p[0] && q[2] == p[2] && (p[1]..=p[1] + 1).contains(&q[1]))
}

const CARDINALS: [(i32, i32); 4] = [(0, 1), (1, 0), (0, -1), (-1, 0)];
const DIAGONALS: [(i32, i32); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];

/// Extra ticks for the floor a step ends on.
fn floor_penalty(s: &Spot, per_block: f64) -> f64 {
    let mut p = 0.0;
    if s.floor_flags & flag::SLOW != 0 {
        p += per_block * 1.5;
    }
    if s.floor_flags & flag::SLIPPERY != 0 {
        p += 2.0;
    }
    if s.floor_flags & flag::BOUNCY != 0 {
        p += 12.0;
    }
    if s.submerged {
        p += 4.0;
    }
    p
}

/// The dig settings of a search: [`Config::dig`] and the break ticks per state, if given.
pub(crate) struct Digging<'a> {
    cost: &'a DigCost,
    ticks: Option<&'a DigTicks>,
    /// [`Config::ice_melts`].
    melts: bool,
}

fn dig_cost<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    d: &Digging<'_>,
    p: [i32; 3],
) -> Option<f64> {
    let c = g.class(p[0], p[1], p[2]);
    if !c.has(flag::SOLID) {
        return Some(0.0);
    }
    if !c.has(flag::DIGGABLE) || f64::from(c.hardness) > d.cost.max_hardness {
        return None;
    }
    // Never open a liquid or bring down a falling block.
    if g.class(p[0], p[1] + 1, p[2])
        .has(flag::FALLING | flag::WATER | flag::LAVA)
    {
        return None;
    }
    for (dx, dz) in CARDINALS {
        if g.class(p[0] + dx, p[1], p[2] + dz)
            .has(flag::WATER | flag::LAVA)
        {
            return None;
        }
    }
    // Ice becomes water over a block or a liquid (vanilla: unless the tool has silk touch, in the
    // nether, and in creative mode), and air over a hole.
    if d.melts
        && c.has(flag::MELTS)
        && g.class(p[0], p[1] - 1, p[2])
            .has(flag::SOLID | flag::WATER | flag::LAVA)
    {
        return None;
    }
    let ticks = match d.ticks {
        None => d.cost.ticks_per_hardness * f64::from(c.hardness),
        // The state as the source has it (the class merges blocks of one shape and hardness).
        Some(t) => (t.0)(g.source().raw_block(p[0], p[1], p[2])?)?,
    };
    Some(d.cost.base + ticks)
}

/// Whether stepping down `dh` (negative: down) onto `t` may trample it: vanilla breaks
/// farmland (a turtle egg) with a chance of the fall distance minus 0.5, so a step down of
/// more than half a block (a slab onto farmland) already can.
fn tramples(t: &Spot, dh: f64) -> bool {
    dh < -0.5 - 1e-6 && t.floor_flags & flag::FRAGILE != 0
}

/// Extra ticks for a node whose body sets off a trigger ([`flag::TRIGGER`]): a way round a
/// few blocks longer is taken instead.
const TRIGGER_TICKS: f64 = 20.0;

fn push(out: &mut Vec<Edge>, to: [i32; 3], spot: Spot, kind: MoveKind, cost: f64) {
    let trigger = if spot.floor_flags & flag::TRIGGER != 0 {
        TRIGGER_TICKS
    } else {
        0.0
    };
    out.push(Edge {
        to,
        spot,
        kind,
        cost: cost + trigger,
        dig: [None; 3],
        place: None,
    });
}

/// All moves out of `p` (standing as `s`).
pub(crate) fn successors<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    version: Version,
    c: &Costs,
    p: [i32; 3],
    s: &Spot,
    out: &mut Vec<Edge>,
) {
    moves_from(g, cfg, version, c, p, s, out);
    if g.saw_doors() {
        through_doors(g, cfg.doors, p, s, out);
    }
}

/// Whether a move may lead from feet block `p` to `q`, as far as where they lie tells: a gap
/// jump (every other move to a neighbouring column or in the same one lies within the same
/// bounds), or a drop from one column into the next. No edge of [`successors`] without digging
/// and placing leads elsewhere ([`Search::step`] checks each in debug builds), and [`settled`]
/// builds on that: **a new kind of move that leads further has to widen this and
/// `Look::sources`**.
fn within_moves(cfg: &Config, p: [i32; 3], q: [i32; 3]) -> bool {
    let (dx, dy, dz) = ((q[0] - p[0]).abs(), q[1] - p[1], (q[2] - p[2]).abs());
    (dx.max(dz) <= jump::REACH && (-2..=1).contains(&dy))
        || (dx + dz == 1 && (-deepest_move(cfg)..=0).contains(&dy))
}

/// Most blocks a move leads down.
fn deepest_move(cfg: &Config) -> i32 {
    fall_blocks(cfg.max_fall.max(cfg.max_water_fall).ceil()) + 1
}

/// [`successors`] before the door checks.
fn moves_from<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    version: Version,
    c: &Costs,
    p: [i32; 3],
    s: &Spot,
    out: &mut Vec<Edge>,
) {
    let per_block = 1.0
        / if cfg.sprint {
            c.sprint_speed
        } else {
            c.walk_speed
        };
    let swim_block = 1.0 / c.swim_speed;
    let [x, y, z] = p;
    let f0 = s.floor;

    // Vertical moves.
    match s.kind {
        NodeKind::Swim if cfg.swim => {
            if let Some(t) = spot(g, x, y + 1, z) {
                push(
                    out,
                    [x, y + 1, z],
                    t,
                    MoveKind::Swim,
                    1.0 / c.swim_up_speed + floor_penalty(&t, per_block),
                );
            }
            if let Some(t) = spot(g, x, y - 1, z) {
                push(
                    out,
                    [x, y - 1, z],
                    t,
                    MoveKind::Swim,
                    1.0 / c.swim_down_speed,
                );
            }
        }
        NodeKind::Ground if cfg.swim && s.water => {
            // Rise out of shallow water to swim at the surface.
            if let Some(t) = spot(g, x, y + 1, z)
                && t.kind == NodeKind::Swim
            {
                push(out, [x, y + 1, z], t, MoveKind::Swim, 1.0 / c.swim_up_speed);
            }
        }
        _ => {}
    }
    if cfg.climb && s.climb {
        if let Some(t) = spot(g, x, y + 1, z)
            && t.climb
            && (climb_wall(g, x, y, z).is_some() || climbs_without_wall(version))
        {
            push(
                out,
                [x, y + 1, z],
                t,
                MoveKind::ClimbUp,
                1.0 / c.climb_up_speed,
            );
        }
        if s.kind == NodeKind::Climb
            && let Some(t) = spot(g, x, y - 1, z)
            && (t.climb || t.kind == NodeKind::Ground)
        {
            push(
                out,
                [x, y - 1, z],
                t,
                MoveKind::ClimbDown,
                1.0 / c.climb_down_speed,
            );
        }
    }

    // Dig out the floor and fall onto the next one below.
    if s.kind == NodeKind::Ground
        && !s.water
        && let Some(d) = &cfg.digging()
    {
        dig_down(g, cfg, d, c, p, f0, out);
    }
    // Tower up: jump, place a block under the feet.
    if s.kind == NodeKind::Ground
        && !s.water
        && let Some(pc) = cfg.place
    {
        pillar(g, pc, c, p, s, out);
    }

    let swimming = s.kind == NodeKind::Swim;
    let climbing = s.kind == NodeKind::Climb;
    if (swimming && !cfg.swim) || (climbing && !cfg.climb) {
        return;
    }

    // Cardinal moves.
    for (dx, dz) in CARDINALS {
        let (bx, bz) = (x + dx, z + dz);
        let mut found = false;
        // One block up: step-up, jump-up, swim out, climb off.
        if let Some(t) = spot(g, bx, y + 1, bz)
            && t.kind == NodeKind::Ground
        {
            let dh = t.floor - f0;
            if climbing {
                if dh <= 1.5 + 1e-6 && clear(g, x, z, f0 + HEIGHT, t.floor + HEIGHT) {
                    push(
                        out,
                        [bx, y + 1, bz],
                        t,
                        MoveKind::ClimbExit,
                        1.0 / c.climb_up_speed + per_block + floor_penalty(&t, per_block),
                    );
                    found = true;
                }
            } else if swimming || s.water {
                if dh <= 1.2 && clear(g, x, z, f0 + HEIGHT, t.floor + HEIGHT + 0.4) {
                    push(
                        out,
                        [bx, y + 1, bz],
                        t,
                        MoveKind::Swim,
                        swim_block + c.jump_up + swim_out(s, &t) + floor_penalty(&t, per_block),
                    );
                    found = true;
                }
            } else if dh <= cfg.limits.step + 1e-6 {
                if clear(g, x, z, f0 + HEIGHT, t.floor + HEIGHT) {
                    push(
                        out,
                        [bx, y + 1, bz],
                        t,
                        MoveKind::Walk,
                        per_block + floor_penalty(&t, per_block),
                    );
                    found = true;
                }
            } else if (t.floor - f64::from(y + 1)).abs() < 1e-6
                && f64::from(y) + 0.5 - f0 <= cfg.limits.step + 1e-6
                && 0.5 <= cfg.limits.step + 1e-6
                && g.class(bx, y, bz).half_steps(dx, dz)
                && clear(g, x, z, f0 + HEIGHT, t.floor + HEIGHT)
            {
                // Up a bottom stair from its low side: two half step-ups, walked.
                push(
                    out,
                    [bx, y + 1, bz],
                    t,
                    MoveKind::Walk,
                    per_block + HALF_STEPS_TICKS + floor_penalty(&t, per_block),
                );
                found = true;
            } else if dh <= cfg.limits.jump_up
                && s.floor_flags & flag::LOW_JUMP == 0
                && jump_room(g, x, z, bx, bz, f0, &t)
            {
                push(
                    out,
                    [bx, y + 1, bz],
                    t,
                    MoveKind::Ascend,
                    c.jump_up + ASCEND_TICKS + floor_penalty(&t, per_block),
                );
                found = true;
            }
        }
        // Dig through to reach the step above (jump-up into a tunnel).
        if !found
            && !swimming
            && !climbing
            && let Some(d) = &cfg.digging()
            && (f0 - f64::from(y)).abs() < 1e-6
            // A jump-up: not from honey (a honey floor is never level with a block's top
            // anyway, so this only spells it out).
            && s.floor_flags & flag::LOW_JUMP == 0
        {
            found |= dig_up(g, d, c, p, (dx, dz), out);
        }
        if found {
            continue;
        }
        // Same level and drops.
        let lowest = y - deepest_move(cfg);
        let mut yt = y;
        while yt >= lowest.max(g.y_range().0 + 1) {
            if let Some(t) = spot(g, bx, yt, bz) {
                let dh = t.floor - f0;
                let top = t.floor.max(f0) + HEIGHT;
                if dh > cfg.limits.step + 1e-6 {
                    // A higher floor in the same block (soul sand, a slab on a step). Out of
                    // water (standing in it too) by swimming up, like onto the block above.
                    if !swimming
                        && !s.water
                        && !climbing
                        && dh <= cfg.limits.jump_up
                        && s.floor_flags & flag::LOW_JUMP == 0
                        && jump_room(g, x, z, bx, bz, f0, &t)
                    {
                        push(
                            out,
                            [bx, yt, bz],
                            t,
                            MoveKind::Ascend,
                            c.jump_up + ASCEND_TICKS + floor_penalty(&t, per_block),
                        );
                    } else if (swimming || s.water) && dh <= 1.2 {
                        push(
                            out,
                            [bx, yt, bz],
                            t,
                            MoveKind::Swim,
                            swim_block + c.jump_up + swim_out(s, &t),
                        );
                    }
                } else if dh >= -STEP - 1e-6 {
                    let kind = if swimming || t.kind == NodeKind::Swim || (s.water && t.water) {
                        MoveKind::Swim
                    } else {
                        MoveKind::Walk
                    };
                    let ok = match t.kind {
                        NodeKind::Swim => cfg.swim,
                        NodeKind::Climb => cfg.climb,
                        NodeKind::Ground => true,
                    };
                    // Walking into water: the run-up may carry the body past it.
                    let margin = if kind == MoveKind::Swim && !swimming && !s.water {
                        overshoot(g, cfg, [bx, yt, bz], t.floor, (dx, dz))
                    } else {
                        Some(0.0)
                    };
                    if ok
                        && let Some(margin) = margin
                        && !tramples(&t, dh)
                        && clear(g, x, z, f0 + HEIGHT, top)
                        && clear(g, bx, bz, t.floor + HEIGHT, top)
                    {
                        let cost = if kind == MoveKind::Swim {
                            swim_block + swim_out(s, &t)
                        } else {
                            per_block + half_down(s, &t)
                        };
                        push(
                            out,
                            [bx, yt, bz],
                            t,
                            kind,
                            cost + floor_penalty(&t, per_block) + margin,
                        );
                    }
                } else if t.kind == NodeKind::Climb && cfg.climb && -dh <= 1.5 + 1e-6 {
                    // Onto a ladder from above: fall into it and hold on.
                    if clear(g, bx, bz, t.floor + HEIGHT, f0 + HEIGHT) {
                        push(
                            out,
                            [bx, yt, bz],
                            t,
                            MoveKind::ClimbDown,
                            per_block + (-dh) / c.climb_down_speed,
                        );
                    }
                } else if !climbing {
                    let drop = -dh;
                    let deep = t.kind == NodeKind::Swim && g.class(bx, yt - 1, bz).has(flag::WATER);
                    let into_water = t.kind == NodeKind::Swim || t.water;
                    let limit = if deep {
                        cfg.max_water_fall
                    } else {
                        cfg.max_fall
                    };
                    let landing_ok = t.floor_flags & (flag::FRAGILE | flag::BOUNCY) == 0;
                    // A drop into water: the walk off the edge may carry the body past it.
                    let margin = if into_water && !swimming && !s.water {
                        overshoot(g, cfg, [bx, yt, bz], t.floor, (dx, dz))
                    } else {
                        Some(0.0)
                    };
                    if drop <= limit + 1e-6
                        && landing_ok
                        && (cfg.swim || !into_water)
                        && t.kind != NodeKind::Climb
                        && let Some(margin) = margin
                        && clear(g, bx, bz, t.floor + HEIGHT, f0 + HEIGHT)
                    {
                        push(
                            out,
                            [bx, yt, bz],
                            t,
                            MoveKind::Descend,
                            per_block
                                + c.fall_ticks(drop)
                                + DESCEND_TICKS
                                + floor_penalty(&t, per_block)
                                + margin,
                        );
                    }
                }
                found = true;
                break;
            }
            // Keep falling only through cells the body passes.
            if !clear(g, bx, bz, f64::from(yt), f64::from(yt) + 1.0) {
                break;
            }
            yt -= 1;
        }
        if !found
            && !swimming
            && !climbing
            && let Some(d) = &cfg.digging()
        {
            dig_through(g, d, per_block, p, f0, (dx, dz), out);
            dig_stair(g, d, c, per_block, p, f0, (dx, dz), out);
        }
        if !found && !swimming && !climbing && cfg.doors && g.saw_doors() {
            open_block(g, version, per_block, p, f0, (dx, dz), out);
        }
        // Filling a one-deep hole competes with dropping into it.
        if !swimming
            && !climbing
            && let Some(pc) = cfg.place
            && spot(g, bx, y, bz).is_none()
            && !fill_hole(g, pc, per_block, p, f0, (dx, dz), out)
        {
            bridge(g, pc, per_block, p, s, (dx, dz), out);
        }
        if cfg.parkour
            && cfg.limits.parkour
            && !swimming
            && !climbing
            && s.kind == NodeKind::Ground
            && !s.water
        {
            parkour(g, cfg, version, p, s, (dx, dz), out);
        }
    }

    // Diagonals (flat-ish only).
    if climbing {
        return;
    }
    for (dx, dz) in DIAGONALS {
        let (bx, bz) = (x + dx, z + dz);
        for yt in [y + 1, y, y - 1] {
            let Some(t) = spot(g, bx, yt, bz) else {
                continue;
            };
            let dh = t.floor - f0;
            if dh > cfg.limits.step + 1e-6 || dh < -STEP - 1e-6 {
                if yt == y {
                    break;
                }
                continue;
            }
            if (t.kind == NodeKind::Swim) != swimming || (t.kind == NodeKind::Climb && !cfg.climb) {
                break;
            }
            let lo = t.floor.max(f0);
            let hi = lo + HEIGHT;
            // The box crosses both side columns: each needs a floor near the path's (a hole
            // beside the corner catches a box that strays from the diagonal).
            let floored = |g: &mut Grid<'_, S>, sx: i32, sz: i32| {
                [y, yt].iter().any(|&yy| {
                    spot(g, sx, yy, sz).is_some_and(|sp| {
                        sp.kind == NodeKind::Ground && sp.floor >= t.floor.min(f0) - STEP - 1e-6
                    })
                })
            };
            if !swimming && (!floored(g, x + dx, z) || !floored(g, x, z + dz)) {
                break;
            }
            if !tramples(&t, dh)
                && clear(g, x + dx, z, lo, hi)
                && clear(g, x, z + dz, lo, hi)
                && clear(g, x, z, f0 + HEIGHT, hi)
                && clear(g, bx, bz, t.floor + HEIGHT, hi)
            {
                let base = if swimming || (s.water && t.water) {
                    swim_block
                } else {
                    per_block
                };
                let kind = if swimming || (s.water && t.water) {
                    MoveKind::Swim
                } else {
                    MoveKind::Diagonal
                };
                // The box crosses the corners of both side columns: a pressure plate or a
                // tripwire there is set off like one stood on.
                let trigger = |g: &mut Grid<'_, S>, sx: i32, sz: i32| {
                    [y, yt].iter().any(|&yy| {
                        spot(g, sx, yy, sz).is_some_and(|sp| sp.floor_flags & flag::TRIGGER != 0)
                    })
                };
                let side_trigger = if trigger(g, x + dx, z) || trigger(g, x, z + dz) {
                    TRIGGER_TICKS
                } else {
                    0.0
                };
                push(
                    out,
                    [bx, yt, bz],
                    t,
                    kind,
                    base * std::f64::consts::SQRT_2
                        + floor_penalty(&t, per_block)
                        + side_trigger
                        + if kind == MoveKind::Diagonal {
                            half_down(s, &t)
                        } else {
                            0.0
                        },
                );
            }
            break;
        }
    }
}

/// A fall limit as a number of blocks, at most more than any world is high (the limits may be
/// infinite).
fn fall_blocks(limit: f64) -> i32 {
    limit.min(8192.0) as i32
}

/// Room for a standing jump from `f0` in column (x, z) onto `t` in column (bx, bz).
fn jump_room<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    x: i32,
    z: i32,
    bx: i32,
    bz: i32,
    f0: f64,
    t: &Spot,
) -> bool {
    let top = f0 + HEIGHT + JUMP_APEX;
    let ca = ceiling(g, x, z, f0 + HEIGHT, top);
    let cb = ceiling(g, bx, bz, t.floor + HEIGHT, top);
    let apex = ca.min(cb) - HEIGHT - f0;
    // A hazard over the head (a cactus, fire) is no ceiling to bump: the head must not reach
    // its cell at all.
    apex >= (t.floor - f0) + JUMP_MARGIN
        && no_hazard(g, x, z, f0 + HEIGHT, top)
        && no_hazard(g, bx, bz, t.floor + HEIGHT, top)
}

/// No lava or avoided cell in column (x, z) overlaps the heights `lo..hi` (absolute).
fn no_hazard<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    x: i32,
    z: i32,
    lo: f64,
    hi: f64,
) -> bool {
    let (y0, y1) = (lo.floor() as i32, (hi - 1e-6).floor() as i32);
    (y0..=y1).all(|y| !g.class(x, y, z).has(flag::AVOID | flag::LAVA))
}

/// Gap jumps from `p` in direction `d`: over 1 to 5 columns onto a block up to one higher or
/// two lower, each only in a mode validated in the physics (see [`crate::jump`]) and only
/// where every cell the body sweeps in that mode is free.
///
/// A jump that needs a run-up (see [`jump::Spec::run`]) is one compound move from the
/// run-up's first block `p`: the A* state has no velocity, so the move itself carries the
/// run-up, from rest, over plain floors at `p`'s level straight toward the gap. Its step
/// starts `run + gap + 1` blocks before the landing; the controller derives the run-up from
/// that distance.
fn parkour<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    version: Version,
    p: [i32; 3],
    s: &Spot,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) {
    let [x, y, z] = p;
    // Exact full-block floors with ordinary friction at the start.
    if (s.floor - f64::from(y)).abs() > 1e-6 || !jump::plain_floor(g.class(x, y - 1, z)) {
        return;
    }
    // Something to walk onto (or step up onto): no gap.
    let walkable = |g: &mut Grid<'_, S>, cx: i32, cz: i32| {
        [y + 1, y].iter().any(|&yy| {
            spot(g, cx, yy, cz).is_some_and(|t| (t.floor - s.floor).abs() <= STEP + 1e-6)
        })
    };
    let jumps = jump::Jumps::of(version);
    diagonal_jumps(g, cfg, &jumps, p, (dx, dz), &walkable, out);
    for run in 0..=jumps.longest_run() {
        let r = i32::from(run);
        if run > 0 {
            // The run-up so far is a plain floor at the start's level, nothing else.
            let (cx, cz) = (x + dx * r, z + dz * r);
            let plain = spot(g, cx, y, cz).is_some_and(|t| {
                t.kind == NodeKind::Ground && !t.water && (t.floor - f64::from(y)).abs() < 1e-6
            }) && jump::plain_floor(g.class(cx, y - 1, cz));
            if !plain {
                return;
            }
        }
        // The take-off: something to walk onto next to it is no gap.
        let (ox, oz) = (x + dx * r, z + dz * r);
        if walkable(g, ox + dx, oz + dz) {
            continue;
        }
        gaps_from(g, cfg, &jumps, p, run, (dx, dz), &walkable, out);
        // A gap ends the run-up.
        return;
    }
}

/// The diagonal gap jumps of [`parkour`] from `p` with axis `dir`, to either side: onto a
/// block 1 or 2 blocks to the side and further along the axis (as far on a tie, which only
/// the x axis takes, like [`jump::Frame::of`]). None to a side whose diagonal neighbour is
/// walkable (walk there, jump from there).
fn diagonal_jumps<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    jumps: &jump::Jumps,
    p: [i32; 3],
    dir: (i32, i32),
    walkable: &impl Fn(&mut Grid<'_, S>, i32, i32) -> bool,
    out: &mut Vec<Edge>,
) {
    if !cfg.diagonal_jumps || !jumps.has_diagonals() {
        return;
    }
    // Something to walk onto straight ahead: walk there, jump from there.
    if walkable(g, p[0] + dir.0, p[2] + dir.1) {
        return;
    }
    for mirror in [false, true] {
        let frame = jump::Frame { dir, mirror };
        // Something to walk onto beside or diagonally ahead: walk there, jump (or walk on)
        // from there.
        let (d, s) = (frame.at(p, 1, 1, 0), frame.at(p, 0, 1, 0));
        if walkable(g, s[0], s[2]) || walkable(g, d[0], d[2]) {
            continue;
        }
        for modes in jumps.diagonals() {
            let Some(k) = modes.key() else {
                continue;
            };
            if i32::from(k.side) == k.reach() && dir.0 == 0 {
                continue;
            }
            land_jump(g, cfg, modes, p, frame, k, out);
        }
    }
}

/// The gap jumps of [`parkour`] from start block `p` over a run-up of `run` blocks (the
/// take-off block is `run` blocks ahead of `p`, the column after it is the gap's first).
#[allow(clippy::too_many_arguments)]
fn gaps_from<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    jumps: &jump::Jumps,
    p: [i32; 3],
    run: u8,
    (dx, dz): (i32, i32),
    walkable: &impl Fn(&mut Grid<'_, S>, i32, i32) -> bool,
    out: &mut Vec<Edge>,
) {
    let [x, _, z] = p;
    let r = i32::from(run);
    for gap in 1..=jumps.widest() {
        // A floor at the take-off level ends the run of gaps: walk there, jump from there.
        let c = r + i32::from(gap);
        if gap > 1 && walkable(g, x + dx * c, z + dz * c) {
            return;
        }
        let frame = jump::Frame {
            dir: (dx, dz),
            mirror: false,
        };
        for dy in jump::DYS {
            let k = jump::Key {
                gap,
                dy,
                run,
                side: 0,
            };
            let modes = jumps.lookup(k);
            if modes.is_empty() {
                continue;
            }
            land_jump(g, cfg, modes, p, frame, k, out);
        }
    }
}

/// Gap jump `k` from start block `p` in `frame`, if its landing is a plain floor, a validated
/// mode's cells are all free, its fall is allowed and an overshoot is safe.
fn land_jump<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    modes: jump::Modes,
    p: [i32; 3],
    frame: jump::Frame,
    k: jump::Key,
    out: &mut Vec<Edge>,
) {
    let reach = i8::try_from(k.reach()).unwrap_or(i8::MAX);
    let [tx, ty, tz] = frame.at(p, reach, k.side as i8, k.dy);
    // The floor first (one cached class): most columns have none at a given height.
    if !jump::plain_floor(g.class(tx, ty - 1, tz)) {
        return;
    }
    // Room for the feet (one cached class) before the full standing check.
    if g.class(tx, ty, tz).blocks_between(0.0, 1.0) {
        return;
    }
    let Some(t) = spot(g, tx, ty, tz) else {
        return;
    };
    if t.kind != NodeKind::Ground || t.water || (t.floor - f64::from(ty)).abs() > 1e-6 {
        return;
    }
    let Some(spec) = jump::select_modes(modes, p, frame, cfg.sprint && cfg.sprint_jumps, |q| {
        g.class(q[0], q[1], q[2])
    }) else {
        return;
    };
    if f64::from(spec.fall) > cfg.max_fall + 1e-6 {
        return;
    }
    // An overshoot carries on along the run: along the axis, and for a diagonal jump also to
    // its side and both.
    let a = frame.dir;
    let s = frame.at([0, 0, 0], 0, 1, 0);
    let ways: &[(i32, i32)] = if k.side > 0 {
        &[a, (s[0], s[2]), (a.0 + s[0], a.1 + s[2])]
    } else {
        &[a]
    };
    let mut margin = 0.0f64;
    for &w in ways {
        let Some(m) = overshoot(g, cfg, [tx, ty, tz], t.floor, w) else {
            return;
        };
        margin = margin.max(m);
    }
    push(
        out,
        [tx, ty, tz],
        t,
        MoveKind::Parkour { gap: k.gap },
        f64::from(spec.cost) + margin + cfg.jump_wait,
    );
}

/// Ticks the follower's controller takes on top of the physics minimum, measured per class of
/// move on generated rich terrain (`tests/costs.rs`, 1.8.9 and 26.4 agree within 0.2): a
/// jump-up after a turn or from rest (it lines up first). Straight on from a level walk it is
/// jumped from the run and costs the jump alone.
const ASCEND_TICKS: f64 = 2.0;
/// The same for a jump-up right after another one (from the landing of the first).
const ASCEND_CLIMB_TICKS: f64 = 0.75;
/// Extra ticks of walking up a bottom stair by two half step-ups (on top of a block's walk).
const HALF_STEPS_TICKS: f64 = 1.5;
/// Extra ticks of a walk down a half step (off a block onto a slab, ...): crossing the higher
/// floor, the fall, and braking so the landing stays in the step's column. Measured about 5,
/// walk and diagonal (`tests/costs.rs`).
const HALF_DOWN_TICKS: f64 = 5.0;
/// Extra ticks of leaving the water onto a floor (the jump out and the landing). Measured
/// with the way in: about 3.5 per pool.
const SWIM_OUT_TICKS: f64 = 3.5;

/// [`HALF_DOWN_TICKS`] for a walk from ground `s` onto ground `t` a quarter block or more
/// lower (within the step height), else 0. (Soul sand's eighth is no half step.)
fn half_down(s: &Spot, t: &Spot) -> f64 {
    if s.kind == NodeKind::Ground && t.kind == NodeKind::Ground && t.floor < s.floor - 0.25 {
        HALF_DOWN_TICKS
    } else {
        0.0
    }
}

/// [`SWIM_OUT_TICKS`] for a move from swimming `s` onto ground `t`, else 0.
fn swim_out(s: &Spot, t: &Spot) -> f64 {
    if s.kind == NodeKind::Swim && t.kind == NodeKind::Ground {
        SWIM_OUT_TICKS
    } else {
        0.0
    }
}
/// A drop's fixed extra on top of walking off the edge and the fall (landing). Measured about
/// 1.3 like [`ASCEND_TICKS`]; kept at 2 (rich seed 2678 on 1.8.9 / 1.12.2 then picks a drop
/// the controller fails).
const DESCEND_TICKS: f64 = 2.0;

/// Extra ticks of a move whose overshoot lands in a drop deeper than [`Config::max_fall`].
const OVERSHOOT_TICKS: f64 = 20.0;

/// What overshooting a landing costs: a move into water from the ground or a gap jump that
/// lands at feet block `to` (feet height `floor`) heading (dx, dz) may carry the body one
/// block on. `None` when lava lies in that column within reach of the fall, or lava or a
/// hazard block on the landing's level (never plan it),
/// [`OVERSHOOT_TICKS`] when the column drops so deep that a fall from a jump's height would
/// pass the allowed fall, else 0 (a wall, a floor close enough below, water).
fn overshoot<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    to: [i32; 3],
    floor: f64,
    (dx, dz): (i32, i32),
) -> Option<f64> {
    let (ox, oz) = (to[0] + dx, to[2] + dz);
    let reach = fall_blocks(cfg.max_fall.ceil()) + 1;
    let lo = (to[1] - reach).max(g.y_range().0 + 1);
    // From the head's height down to the first place to stand (or the fall's reach).
    for y in (lo..=to[1] + 1).rev() {
        let c = g.class(ox, y, oz);
        if c.has(flag::LAVA) {
            return None;
        }
        if c.has(flag::WATER) {
            return Some(0.0);
        }
        if y <= to[1]
            && let Some(t) = spot(g, ox, y, oz)
        {
            // An overshoot falls from a jump's height (up to about a block above the floor).
            return Some(if floor - t.floor + 1.0 <= cfg.max_fall + 1e-6 {
                0.0
            } else {
                OVERSHOOT_TICKS
            });
        }
        if y == to[1] + 1 {
            // Lava or a hazard block on the landing's level is not a wall: the body runs into
            // it (the head's cell was tested above).
            if g.class(ox, to[1], oz).has(flag::LAVA | flag::AVOID)
                || g.class(ox, y, oz).has(flag::AVOID)
            {
                return None;
            }
            if !clear(g, ox, oz, floor, floor + HEIGHT) {
                // A wall stops the overshoot.
                return Some(0.0);
            }
        }
    }
    Some(OVERSHOOT_TICKS)
}

/// Extra ticks of a door move: the click, the server's answer.
const DOOR_TICKS: f64 = 8.0;

/// The door slabs ([`flag::PANEL`]) in column (x, z) between heights `lo` and `hi`
/// (absolute): `(y, class)`, at most four.
fn panels_in<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    x: i32,
    z: i32,
    lo: f64,
    hi: f64,
) -> ([(i32, Class); 4], usize) {
    let mut out = [(0, Class::UNKNOWN); 4];
    let mut n = 0;
    for y in lo.floor() as i32..=(hi - 1e-6).floor() as i32 {
        let c = g.class(x, y, z);
        if c.has(flag::PANEL) && n < 4 {
            out[n] = (y, c);
            n += 1;
        }
    }
    (out, n)
}

/// Door slabs: keeps a move only when it crosses none of them, turns a walk through one
/// closed (or swung-into-the-way) wooden door into a [`MoveKind::Door`] move, and drops every
/// other move touching a door cell that is not a straight cardinal one. With `click` off
/// (`Config::doors`) a closed door drops the move too.
fn through_doors<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    click: bool,
    p: [i32; 3],
    s: &Spot,
    out: &mut Vec<Edge>,
) {
    let [x, _, z] = p;
    let mut i = 0;
    while i < out.len() {
        let e = out[i];
        let (dx, dz) = (e.to[0] - x, e.to[2] - z);
        if dx == 0 && dz == 0 {
            // Straight up or down at the centre: a side slab is never in the way.
            i += 1;
            continue;
        }
        let lo = s.floor.min(e.spot.floor);
        let hi = s.floor.max(e.spot.floor) + HEIGHT;
        let (from, nf) = panels_in(g, x, z, lo, hi);
        let (to, nt) = panels_in(g, e.to[0], e.to[2], lo, hi);
        if nf == 0 && nt == 0 {
            i += 1;
            continue;
        }
        let keep = if dx.abs() + dz.abs() != 1 || matches!(e.kind, MoveKind::Parkour { .. }) {
            false
        } else {
            let (out_wall, in_wall) = (door::wall_of(dx, dz), door::wall_of(-dx, -dz));
            let mut blocker: Option<([i32; 3], bool)> = None;
            let mut many = false;
            for (col, list, n, wall) in [
                ([x, z], &from, nf, out_wall),
                ([e.to[0], e.to[2]], &to, nt, in_wall),
            ] {
                for &(y, c) in &list[..n] {
                    if c.wall != wall {
                        continue;
                    }
                    let at = [col[0], y, col[1]];
                    // Doors and gates only: a trapdoor's slab across the way lies flat once
                    // clicked, which this move does not model.
                    let open = c.has(flag::OPENABLE) && !c.has(flag::HATCH);
                    match blocker {
                        None => blocker = Some((at, open)),
                        Some((b, o)) => {
                            // Both halves of one door: click the lower one.
                            if b[0] == at[0] && b[2] == at[2] {
                                blocker = Some((if at[1] < b[1] { at } else { b }, o && open));
                            } else {
                                many = true;
                            }
                        }
                    }
                }
            }
            match blocker {
                None => true,
                Some((at, true))
                    if click
                        && !many
                        && e.kind == MoveKind::Walk
                        && e.dig[0].is_none()
                        && e.place.is_none() =>
                {
                    out[i].kind = MoveKind::Door { block: at };
                    out[i].cost += DOOR_TICKS;
                    true
                }
                Some(_) => false,
            }
        };
        if keep {
            i += 1;
        } else {
            out.remove(i);
        }
    }
}

/// Through a closed fence gate or a trapdoor in the neighbour (bx, y, bz) at feet or head
/// height: click it, walk in, where its clicked state lets the body through (a trapdoor swings
/// to a side; across the way it would still block).
fn open_block<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    version: Version,
    per_block: f64,
    p: [i32; 3],
    f0: f64,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) {
    let [x, y, z] = p;
    if (f0 - f64::from(y)).abs() > 1e-6 {
        return;
    }
    let (bx, bz) = (x + dx, z + dz);
    let entry = door::wall_of(-dx, -dz);
    // The body's part of each cell, and whether a class lets it pass.
    let passes = |c: &Class, hi: f32| {
        !c.blocks_standing(0.0, hi) && !(c.has(flag::PANEL) && c.wall == entry)
    };
    let mut blocker = None;
    for (yy, hi) in [(y, 1.0f32), (y + 1, (HEIGHT - 1.0) as f32)] {
        let c = g.class(bx, yy, bz);
        if c.has(flag::AVOID | flag::LAVA) {
            return;
        }
        if passes(&c, hi) {
            continue;
        }
        if !c.has(flag::OPENABLE) || blocker.is_some() {
            return;
        }
        blocker = Some((yy, hi));
    }
    let Some((yy, hi)) = blocker else {
        return;
    };
    let fl = g.class(bx, y - 1, bz);
    if !fl.has(flag::SUPPORT)
        || fl.has(flag::IRREGULAR | flag::AVOID_FLOOR)
        || fl.top < 1.0 - 1e-6
        || fl.top_any > 1.0 + 1e-6
    {
        return;
    }
    match door::toggled_class(version, g.source(), [bx, yy, bz]) {
        Some(after) if passes(&after, hi) => {}
        _ => return,
    }
    out.push(Edge {
        to: [bx, y, bz],
        spot: Spot {
            kind: NodeKind::Ground,
            floor: f0,
            floor_flags: fl.flags,
            water: false,
            submerged: false,
            climb: false,
        },
        kind: MoveKind::Door {
            block: [bx, yy, bz],
        },
        cost: per_block + DOOR_TICKS,
        dig: [None; 3],
        place: None,
    });
}

/// Tunnel: walk into the neighbour at the same level after digging its body blocks.
fn dig_through<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    d: &Digging<'_>,
    per_block: f64,
    p: [i32; 3],
    f0: f64,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) -> bool {
    let [x, y, z] = p;
    if (f0 - f64::from(y)).abs() > 1e-6 {
        return false;
    }
    let (bx, bz) = (x + dx, z + dz);
    let fl = g.class(bx, y - 1, bz);
    if !(fl.has(flag::SUPPORT) && fl.top >= 1.0 - 1e-6 && fl.top_any <= 1.0 + 1e-6)
        || fl.has(flag::AVOID_FLOOR | flag::IRREGULAR)
    {
        return false;
    }
    let mut cost = per_block;
    let mut dig = [None; 3];
    let mut n = 0;
    for yy in [y + 1, y] {
        let c = g.class(bx, yy, bz);
        if g.unknown(bx, yy, bz) || c.has(flag::AVOID | flag::LAVA | flag::WATER) {
            return false;
        }
        if c.has(flag::SOLID) {
            match dig_cost(g, d, [bx, yy, bz]) {
                Some(k) => {
                    cost += k;
                    dig[n] = Some([bx, yy, bz]);
                    n += 1;
                }
                None => return false,
            }
        }
    }
    if n == 0 {
        return false;
    }
    let spot = Spot {
        kind: NodeKind::Ground,
        floor: f0,
        floor_flags: fl.flags,
        water: false,
        submerged: false,
        climb: false,
    };
    out.push(Edge {
        to: [bx, y, bz],
        spot,
        kind: MoveKind::Walk,
        cost,
        dig,
        place: None,
    });
    true
}

/// Dig out the full block under the feet at `p` and fall straight down onto the next full
/// floor, at most [`Config::max_fall`] below. Never into a liquid, onto a hazard or a fragile /
/// bouncy floor, or through unknown blocks; the dig itself follows [`dig_cost`] (no liquid next
/// to the block, nothing falling onto the player).
fn dig_down<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    d: &Digging<'_>,
    c: &Costs,
    p: [i32; 3],
    f0: f64,
    out: &mut Vec<Edge>,
) {
    let [x, y, z] = p;
    if (f0 - f64::from(y)).abs() > 1e-6 {
        return;
    }
    let below = [x, y - 1, z];
    let fl = g.class(x, y - 1, z);
    if !fl.has(flag::SUPPORT) || fl.has(flag::IRREGULAR) || fl.top < 1.0 - 1e-6 {
        return;
    }
    let Some(k) = dig_cost(g, d, below) else {
        return;
    };
    // Fall through the dug cell (feet there first) until a full floor carries the player.
    let lowest = (y - fall_blocks(cfg.max_fall.floor())).max(g.y_range().0 + 1);
    let mut yt = y - 1;
    while yt >= lowest {
        if yt < y - 1 {
            // The cell the feet fall into (the dug cell itself needs no check).
            let c0 = g.class(x, yt, z);
            if c0.has(flag::SOLID | flag::WATER | flag::LAVA | flag::AVOID | flag::CLIMB) {
                return;
            }
        }
        let cb = g.class(x, yt - 1, z);
        if cb.has(flag::WATER | flag::LAVA | flag::AVOID | flag::CLIMB) {
            return;
        }
        if cb.has(flag::SOLID) {
            if !cb.has(flag::SUPPORT)
                || cb.has(flag::IRREGULAR | flag::AVOID_FLOOR | flag::FRAGILE | flag::BOUNCY)
                || cb.top < 1.0 - 1e-6
                || cb.top_any > 1.0 + 1e-6
            {
                return;
            }
            let drop = f64::from(y - yt);
            out.push(Edge {
                to: [x, yt, z],
                spot: Spot {
                    kind: NodeKind::Ground,
                    floor: f64::from(yt),
                    floor_flags: cb.flags,
                    water: false,
                    submerged: false,
                    climb: false,
                },
                kind: MoveKind::DigDown,
                // Centring over the block, the dig, the fall and landing.
                cost: k + c.fall_ticks(drop) + 4.0,
                dig: [Some(below), None, None],
                place: None,
            });
            return;
        }
        yt -= 1;
    }
}

/// Staircase down: dig what is in the way in the neighbour column (the cell the head passes,
/// then the body's two cells one lower) and step down one block onto its floor. No fall
/// damage at any depth; every dig follows [`dig_cost`]. A [`MoveKind::Descend`] with digs.
#[allow(clippy::too_many_arguments)]
fn dig_stair<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    d: &Digging<'_>,
    c: &Costs,
    per_block: f64,
    p: [i32; 3],
    f0: f64,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) -> bool {
    let [x, y, z] = p;
    if (f0 - f64::from(y)).abs() > 1e-6 || y - 1 <= g.y_range().0 {
        return false;
    }
    let (bx, bz) = (x + dx, z + dz);
    let fl = g.class(bx, y - 2, bz);
    if !fl.has(flag::SUPPORT)
        || fl.has(flag::IRREGULAR | flag::AVOID_FLOOR | flag::FRAGILE | flag::BOUNCY | flag::WATER)
        || fl.top < 1.0 - 1e-6
        || fl.top_any > 1.0 + 1e-6
    {
        return false;
    }
    let mut cost = per_block + c.fall_ticks(1.0) + 2.0;
    let mut dig = [None; 3];
    let mut n = 0;
    for yy in [y + 1, y, y - 1] {
        let q = [bx, yy, bz];
        let cl = g.class(q[0], q[1], q[2]);
        if g.unknown(q[0], q[1], q[2]) || cl.has(flag::AVOID | flag::LAVA | flag::WATER) {
            return false;
        }
        if cl.has(flag::SOLID) {
            match dig_cost(g, d, q) {
                Some(k) => {
                    cost += k;
                    dig[n] = Some(q);
                    n += 1;
                }
                None => return false,
            }
        }
    }
    if n == 0 {
        return false;
    }
    out.push(Edge {
        to: [bx, y - 1, bz],
        spot: Spot {
            kind: NodeKind::Ground,
            floor: f0 - 1.0,
            floor_flags: fl.flags,
            water: false,
            submerged: false,
            climb: false,
        },
        kind: MoveKind::Descend,
        cost,
        dig,
        place: None,
    });
    true
}

/// Jump up into the neighbour one block higher after digging what is in the way.
fn dig_up<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    d: &Digging<'_>,
    c: &Costs,
    p: [i32; 3],
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) -> bool {
    let [x, y, z] = p;
    let (bx, bz) = (x + dx, z + dz);
    let fl = g.class(bx, y, bz);
    if !(fl.has(flag::SUPPORT) && fl.top >= 1.0 - 1e-6 && fl.top_any <= 1.0 + 1e-6)
        || fl.has(flag::AVOID_FLOOR | flag::IRREGULAR)
    {
        return false;
    }
    // Needs: (x, y+2) above the origin (the jump), (bx, y+1), (bx, y+2) for the body.
    let cells = [[x, y + 2, z], [bx, y + 2, bz], [bx, y + 1, bz]];
    let mut cost = c.jump_up;
    let mut dig = [None; 3];
    let mut n = 0;
    for q in cells {
        let cl = g.class(q[0], q[1], q[2]);
        if g.unknown(q[0], q[1], q[2]) || cl.has(flag::AVOID | flag::LAVA | flag::WATER) {
            return false;
        }
        if cl.has(flag::SOLID) {
            match dig_cost(g, d, q) {
                Some(k) => {
                    cost += k;
                    dig[n] = Some(q);
                    n += 1;
                }
                None => return false,
            }
        }
    }
    if n == 0 {
        return false;
    }
    // Headroom above the dug space for the jump arc (y + 3 at the origin and target).
    let f0 = f64::from(y);
    let t_floor = f0 + 1.0;
    let arc = (f0 + HEIGHT + JUMP_APEX - (f0 + 3.0)) as f32;
    if g.class(x, y + 3, z).blocks_between(0.0, arc)
        || g.class(bx, y + 3, bz).blocks_between(0.0, arc)
    {
        return false;
    }
    let spot = Spot {
        kind: NodeKind::Ground,
        floor: t_floor,
        floor_flags: fl.flags,
        water: false,
        submerged: false,
        climb: false,
    };
    out.push(Edge {
        to: [bx, y + 1, bz],
        spot,
        kind: MoveKind::Ascend,
        cost,
        dig,
        place: None,
    });
    true
}

/// Walk over a one-deep hole after placing a block into it.
fn fill_hole<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cost: f64,
    per_block: f64,
    p: [i32; 3],
    f0: f64,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) -> bool {
    let [x, y, z] = p;
    if (f0 - f64::from(y)).abs() > 1e-6 {
        return false;
    }
    let (bx, bz) = (x + dx, z + dz);
    let hole = g.class(bx, y - 1, bz);
    let under = g.class(bx, y - 2, bz);
    if !hole.has(flag::REPLACEABLE)
        || g.unknown(bx, y - 1, bz)
        || !(under.has(flag::SUPPORT) && under.top >= 1.0 - 1e-6 && under.top_any <= 1.0 + 1e-6)
        || under.has(flag::IRREGULAR | flag::AVOID_FLOOR | flag::ACTIVATES)
    {
        return false;
    }
    if !clear(g, bx, bz, f0, f0 + HEIGHT) {
        return false;
    }
    let spot = Spot {
        kind: NodeKind::Ground,
        floor: f0,
        floor_flags: flag::PLACED,
        water: false,
        submerged: false,
        climb: false,
    };
    out.push(Edge {
        to: [bx, y, bz],
        spot,
        kind: MoveKind::Walk,
        cost: per_block + cost,
        dig: [None; 3],
        place: Some(Place {
            pos: [bx, y - 1, bz],
            against: [bx, y - 2, bz],
        }),
    });
    true
}

/// Extra ticks of a bridging step: turning round, sneaking back to the edge, turning again.
const BRIDGE_TICKS: f64 = 16.0;

/// Whether the floor of a step at `p` standing as `s` is a full cube whose faces can be
/// clicked (or one the path places itself).
fn full_floor<S: BlockSource + ?Sized>(g: &mut Grid<'_, S>, p: [i32; 3], s: &Spot) -> bool {
    if (s.floor - f64::from(p[1])).abs() > 1e-6 {
        return false;
    }
    if s.floor_flags & flag::PLACED != 0 {
        return true;
    }
    let fl = g.class(p[0], p[1] - 1, p[2]);
    fl.has(flag::SUPPORT)
        && !fl.has(flag::IRREGULAR | flag::THIN)
        && fl.bottom <= 1e-6
        && fl.top >= 1.0 - 1e-6
        && fl.top_any <= 1.0 + 1e-6
}

/// Bridge: walk over a gap to the neighbour at the same level after placing its floor block
/// against the side of this step's floor block (sneaking at the edge).
fn bridge<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cost: f64,
    per_block: f64,
    p: [i32; 3],
    s: &Spot,
    (dx, dz): (i32, i32),
    out: &mut Vec<Edge>,
) -> bool {
    let [x, y, z] = p;
    if s.water || !full_floor(g, p, s) {
        return false;
    }
    let (bx, bz) = (x + dx, z + dz);
    if !g.class(bx, y - 1, bz).has(flag::REPLACEABLE) || g.unknown(bx, y - 1, bz) {
        return false;
    }
    if !clear(g, bx, bz, s.floor, s.floor + HEIGHT) {
        return false;
    }
    out.push(Edge {
        to: [bx, y, bz],
        spot: Spot {
            kind: NodeKind::Ground,
            floor: s.floor,
            floor_flags: flag::PLACED,
            water: false,
            submerged: false,
            climb: false,
        },
        kind: MoveKind::Walk,
        cost: per_block + cost + BRIDGE_TICKS,
        dig: [None; 3],
        place: Some(Place {
            pos: [bx, y - 1, bz],
            against: [x, y - 1, z],
        }),
    });
    true
}

/// Tower up: jump and place a block into the feet cell, landing on it one block higher.
fn pillar<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cost: f64,
    c: &Costs,
    p: [i32; 3],
    s: &Spot,
    out: &mut Vec<Edge>,
) {
    let [x, y, z] = p;
    if y + 1 >= g.y_range().1 - 1 || !full_floor(g, p, s) {
        return;
    }
    if !g.class(x, y, z).has(flag::REPLACEABLE)
        || (s.floor_flags & flag::PLACED == 0 && g.class(x, y - 1, z).has(flag::ACTIVATES))
    {
        return;
    }
    // Room for the body one higher and for the jump's arc above it.
    if !clear(g, x, z, s.floor + HEIGHT, s.floor + HEIGHT + JUMP_APEX) {
        return;
    }
    out.push(Edge {
        to: [x, y + 1, z],
        spot: Spot {
            kind: NodeKind::Ground,
            floor: s.floor + 1.0,
            floor_flags: flag::PLACED,
            water: false,
            submerged: false,
            climb: false,
        },
        kind: MoveKind::Pillar,
        cost: c.jump_up + cost + 4.0,
        dig: [None; 3],
        place: Some(Place {
            pos: [x, y, z],
            against: [x, y - 1, z],
        }),
    });
}

/// 1.16.5 and 26.1 climb a ladder or vine without a block behind it; the older versions need
/// one.
fn climbs_without_wall(version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => true,
        #[cfg(feature = "v26_1")]
        Version::V26_1 => true,
        #[cfg(feature = "v26_2")]
        Version::V26_2 => true,
        #[cfg(feature = "v26_3")]
        Version::V26_3 => true,
        #[cfg(feature = "v26_4")]
        Version::V26_4 => true,
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

#[cfg(test)]
mod pack_tests {
    use super::NodeIndex;

    #[test]
    fn node_keys_are_unique_over_any_build_height() {
        let mut seen = std::collections::HashSet::new();
        for y in -2048..2048 {
            for (x, z) in [(-3, 5), (-17, 16), (33_554_000, -33_554_000)] {
                assert!(seen.insert(NodeIndex::locate([x, y, z])), "{x} {y} {z}");
            }
        }
        let mut ix = NodeIndex::new();
        for (i, p) in [
            [0, 64, 0],
            [-1, -64, -1],
            [15, 67, 15],
            [16, 64, 0],
            [0, 2047, -1],
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(ix.get(p), None);
            ix.insert(p, i as u32);
        }
        assert_eq!(ix.get([15, 67, 15]), Some(2));
        assert_eq!(ix.get([-1, -64, -1]), Some(1));
        assert_eq!(ix.get([0, 2047, -1]), Some(4));
        assert_eq!(ix.get([1, 64, 0]), None);
    }

    /// What lies one block past a landing: lava within the fall's reach forbids the move, a
    /// drop deeper than a jump's fall may take costs a margin, a wall, a near floor or water
    /// cost nothing.
    #[cfg(feature = "v1_8")]
    #[test]
    fn overshoot_past_a_landing() {
        use super::{Config, Grid, OVERSHOOT_TICKS, overshoot};
        let stone = 1 << 4;
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-1, -1, 1, 1);
        w.fill_raw([-8, 63, -8], [8, 63, 8], stone);
        let cfg = Config::default();
        let to = [0, 64, 0];
        let run = |w: &ghast_physics::v1_8::MemoryWorld| {
            let mut g = Grid::new(w, crate::Version::V1_8);
            overshoot(&mut g, &cfg, to, 64.0, (1, 0))
        };
        assert_eq!(run(&w), Some(0.0), "flat");
        let mut wall = w.clone();
        wall.fill_raw([1, 64, 0], [1, 65, 0], stone);
        assert_eq!(run(&wall), Some(0.0), "wall");
        let mut pit = w.clone();
        pit.fill_raw([1, 55, 0], [1, 63, 0], 0);
        pit.set_raw(1, 54, 0, stone);
        assert_eq!(run(&pit), Some(OVERSHOOT_TICKS), "deep pit");
        let mut step = w.clone();
        step.set_raw(1, 63, 0, 0);
        step.set_raw(1, 62, 0, stone);
        assert_eq!(run(&step), Some(0.0), "one down");
        let mut three = w.clone();
        three.fill_raw([1, 61, 0], [1, 63, 0], 0);
        three.set_raw(1, 60, 0, stone);
        assert_eq!(run(&three), Some(OVERSHOOT_TICKS), "three down");
        let mut lava = w.clone();
        lava.set_raw(1, 63, 0, 11 << 4);
        assert_eq!(run(&lava), None, "lava");
        // Lava or fire on the same floor past the landing is no wall.
        let mut feet_lava = w.clone();
        feet_lava.set_raw(1, 64, 0, 11 << 4);
        assert_eq!(run(&feet_lava), None, "lava at the feet");
        let mut fire = w.clone();
        fire.set_raw(1, 64, 0, 51 << 4);
        assert_eq!(run(&fire), None, "fire at the feet");
        let mut water = pit.clone();
        water.set_raw(1, 60, 0, 9 << 4);
        assert_eq!(run(&water), Some(0.0), "water in the pit");
    }

    /// The estimate never exceeds the cost of a walked step-up from a bottom slab onto a full
    /// block (one block up and one across for a walk), on every version.
    #[cfg(all(feature = "v1_8", feature = "v26_4"))]
    #[test]
    fn estimate_of_a_slab_step_up_is_admissible() {
        use crate::{Config, Goal, MoveKind, Pathfinder, Version};
        let check = |v: Version, w: &dyn crate::world::BlockSource| {
            let pf = Pathfinder::new(Config::default());
            let p = pf.plan(v, w, [0, 64, 0], &Goal::Block([1, 65, 0])).unwrap();
            assert_eq!(p.steps.len(), 2, "{v:?}: {p:?}");
            assert_eq!(p.steps[1].kind, MoveKind::Walk, "{v:?}: {p:?}");
            let h = pf.heuristic(crate::cost::Costs::of(v));
            let est = h.between(p.steps[0].pos, p.steps[1].pos);
            assert!(
                est <= p.cost + 1e-9,
                "{v:?}: estimate {est} > cost {}",
                p.cost
            );
        };
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-1, -1, 1, 1);
        w.fill_raw([-8, 63, -8], [8, 63, 8], 1 << 4);
        w.set_raw(0, 64, 0, 44 << 4); // a bottom stone slab
        w.set_raw(1, 64, 0, 1 << 4);
        check(Version::V1_8, &w);
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-1, -1, 1, 1);
        m.fill_raw([-8, 63, -8], [8, 63, 8], id("stone"));
        m.set_raw(0, 64, 0, id("stone_slab[type=bottom]"));
        m.set_raw(1, 64, 0, id("stone"));
        check(Version::V26_4, &m);
    }

    /// Honey halves the jump: no jump-up from it (a slab-high step-up still walks).
    #[cfg(feature = "v26_1")]
    #[test]
    fn no_jump_up_from_honey() {
        use crate::{Config, Goal, MoveKind, Pathfinder, Version};
        let id = |s: &str| ghast_data::v26_1::BlockState::parse(s).unwrap().id();
        let mut w = ghast_physics::modern::memory_world_26_1();
        w.load_chunks(-1, -1, 1, 1);
        // A honey block (15/16 high) on the stone east of the start: a jump-up of 15/16.
        w.fill_raw([-8, 63, -8], [8, 63, 8], id("stone"));
        w.set_raw(1, 64, 0, id("honey_block"));
        let pf = Pathfinder::new(Config::default());
        let plan = |w: &ghast_physics::modern::MemoryWorld26, from: [i32; 3]| {
            pf.plan(Version::V26_1, w, from, &Goal::Block([1, 64, 0]))
                .unwrap()
        };
        let p = plan(&w, [0, 64, 0]);
        assert_eq!(p.steps[1].kind, MoveKind::Ascend, "{p:?}");
        // Taking off from honey (feet in the honey's own block, floor 15/16 up): a rise of
        // exactly one block, which the halved jump cannot make.
        w.set_raw(0, 63, 0, id("honey_block"));
        let p = plan(&w, [0, 63, 0]);
        assert!(
            !p.steps
                .windows(2)
                .any(|s| s[0].pos == [0, 63, 0] && s[1].kind == MoveKind::Ascend),
            "{p:?}"
        );
        assert!(!p.partial);
        // Nor a jump-up into a tunnel dug through a wall: dirt fills the way east and over
        // the honey's neighbours, the goal on top of it.
        let mut w = ghast_physics::modern::memory_world_26_1();
        w.load_chunks(-1, -1, 1, 1);
        w.fill_raw([-8, 63, -8], [8, 63, 8], id("stone"));
        w.fill_raw([1, 63, -8], [8, 66, 8], id("dirt"));
        w.set_raw(0, 63, 0, id("honey_block"));
        let pf = Pathfinder::new(Config::default().with_dig(Some(crate::DigCost::default())));
        let p = pf
            .plan(Version::V26_1, &w, [0, 63, 0], &Goal::Block([3, 67, 0]))
            .unwrap();
        assert!(
            !p.steps
                .windows(2)
                .any(|s| s[0].pos == [0, 63, 0] && s[1].kind == MoveKind::Ascend),
            "{p:?}"
        );
    }

    /// A `Near` goal reaches into every chunk column its sphere touches: it is outside the
    /// loaded terrain only when none of them is loaded.
    #[test]
    fn near_goal_columns() {
        let cols: Vec<_> = super::near_columns([20, 64, 15], 5.0).collect();
        assert_eq!(cols, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        let cols: Vec<_> = super::near_columns([20, 64, 8], 2.0).collect();
        assert_eq!(cols, [(1, 0)]);
        // Huge radii look at the centre's column only.
        assert_eq!(super::near_columns([0, 0, 0], 1e9).count(), 1);
    }
}

#[cfg(all(test, ghast_modern))]
mod limits_tests {
    use super::Limits;
    use ghast_physics::modern::{ModifierId, PlayerState, SPRINT_AMOUNT, sprinting_id};

    /// 26.x: a `max_fall` left at 3 follows `safe_fall_distance` (slow falling: 16); a value
    /// the user chose stays.
    #[cfg(feature = "v26_4")]
    #[test]
    fn max_fall_follows_safe_fall_distance() {
        use crate::{Config, Goal, Pathfinder, Version};
        let search = |cfg: Config, p: &PlayerState| {
            Pathfinder::new(cfg)
                .search(
                    Version::V26_4,
                    [0, 64, 0],
                    Goal::Block([3, 61, 0]),
                    Default::default(),
                )
                .with_modern_player(p)
        };
        let mut p = PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        assert_eq!(search(Config::default(), &p).cfg.max_fall, 3.0);
        p.attributes.safe_fall_distance.set_base(1.0);
        assert_eq!(search(Config::default(), &p).cfg.max_fall, 1.0);
        let mine = Config::default().with_max_fall(5.0);
        assert_eq!(search(mine.clone(), &p).cfg.max_fall, 5.0);
        p.effects.slow_falling = true;
        assert_eq!(search(Config::default(), &p).cfg.max_fall, 16.0);
        assert_eq!(search(mine, &p).cfg.max_fall, 5.0);
        // A 3-block step down on a stone floor: dropped with the vanilla distance, not with 1.
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-1, -1, 1, 1);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        w.fill_raw([-4, 63, -4], [0, 63, 4], stone);
        w.fill_raw([1, 60, -4], [6, 60, 4], stone);
        let mut q = PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        let run = |q: &PlayerState| {
            search(Config::default(), q)
                .step(&w, crate::Budget::UNLIMITED)
                .unwrap()
        };
        assert!(run(&q).is_ok_and(|p| !p.partial));
        q.attributes.safe_fall_distance.set_base(1.0);
        assert!(
            run(&q).is_err_and(|e| e == crate::PlanError::NoPath)
                || run(&q).is_ok_and(|p| p.partial)
        );
    }

    /// The gap-jump table needs the vanilla walking speed: sprinting keeps it, a speed or
    /// slowness effect (a modifier on the attribute, its base unchanged) does not.
    #[test]
    fn jump_table_follows_the_speed_value() {
        let mut p = PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        assert!(Limits::of(&p).parkour);
        p.attributes
            .movement_speed
            .add(sprinting_id(), SPRINT_AMOUNT, 2);
        assert!(Limits::of(&p).parkour, "sprinting");
        for amount in [0.4, -0.3] {
            let mut q = p;
            let id = ModifierId::new(if amount > 0.0 {
                "minecraft:speed"
            } else {
                "minecraft:slowness"
            });
            q.attributes.movement_speed.add(id, amount, 2);
            assert!(!Limits::of(&q).parkour, "{amount}");
        }
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
mod place_budget_tests {
    use super::{Budget, Config, Goal, Pathfinder, Rec, Search, placed_on_way};
    use crate::Version;

    /// Bridges over a void gap with a place budget; the per-node count of placed blocks
    /// equals the count along each node's parent chain, for every node of the search.
    fn check(search: &mut Search, world: &dyn crate::BlockSource, v: Version) {
        let r = search.step(world, Budget::UNLIMITED).expect("unlimited");
        assert!(r.is_ok_and(|p| !p.partial), "{v:?}");
        let st = search.state.as_ref().expect("searched");
        assert_eq!(st.placed.len(), st.recs.len(), "{v:?}");
        let mut most = 0;
        for i in 0..st.recs.len() {
            let n = placed_on_way(&st.recs, &st.work, i as u32);
            assert_eq!(u32::from(st.placed[i]), n, "{v:?} node {i}");
            most = most.max(n);
        }
        assert!(most >= 5, "{v:?}: {most}");
    }

    #[test]
    fn placed_counts_follow_the_parent_chain() {
        eprintln!("size_of::<Rec>() = {}", std::mem::size_of::<Rec>());
        let pf = Pathfinder::new(Config::default().with_place(Some(20.0)));
        let goal = Goal::Block([9, 64, 0]);
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-8, 63, -8], [1, 63, 8], 1 << 4);
        w.fill_raw([7, 63, -8], [14, 63, 8], 1 << 4);
        let mut s = pf
            .search(Version::V1_8, [0, 64, 0], goal.clone(), Default::default())
            .with_place_budget(Some(8));
        check(&mut s, &w, Version::V1_8);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        m.fill_raw([-8, 63, -8], [1, 63, 8], stone);
        m.fill_raw([7, 63, -8], [14, 63, 8], stone);
        let mut s = pf
            .search(Version::V26_4, [0, 64, 0], goal, Default::default())
            .with_place_budget(Some(8));
        check(&mut s, &m, Version::V26_4);
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_16_5"))]
mod legacy_limits_tests {
    use super::Limits;
    use ghast_physics::attribute::{SPRINT_AMOUNT, SPRINT_UUID};

    /// 1.8 – 1.16: the gap-jump table needs the vanilla walking speed (sprinting keeps it, a
    /// speed or slowness modifier does not), no jump boost and vanilla gravity; jump boost
    /// keeps the 1-block jump, a negative one takes it away.
    #[test]
    fn legacy_limits_follow_the_live_player() {
        let mut p = ghast_physics::v1_8::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        assert_eq!(Limits::of_v18(&p), Limits::default());
        p.speed_modifiers.insert(SPRINT_UUID, SPRINT_AMOUNT, 2);
        assert_eq!(Limits::of_v18(&p), Limits::default(), "sprinting");
        for amount in [0.4, -0.3] {
            let mut q = p;
            q.speed_modifiers.insert(1, amount, 2);
            assert!(!Limits::of_v18(&q).parkour, "{amount}");
        }
        let mut q = p;
        q.effects.jump_boost = Some(1);
        let l = Limits::of_v18(&q);
        assert!(!l.parkour && l.jump_up == Limits::default().jump_up);
        q.effects.jump_boost = Some(-3);
        assert!(Limits::of_v18(&q).jump_up < 1.0);
        let mut r = ghast_physics::v1_16_5::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
        assert_eq!(Limits::of_v16(&r), Limits::default());
        r.effects.slow_falling = true;
        assert!(!Limits::of_v16(&r).parkour);
        // Slow falling: no drop hurts; a `max_fall` left at 3 becomes 16, the user's stays.
        let mut cfg = crate::Config::default();
        Limits::of_v16(&r).apply(&mut cfg);
        assert_eq!(cfg.max_fall, 16.0);
        let mut cfg = crate::Config::default().with_max_fall(5.0);
        Limits::of_v16(&r).apply(&mut cfg);
        assert_eq!(cfg.max_fall, 5.0);
    }
}

#[cfg(all(test, feature = "v1_8"))]
mod estimate_tests {
    use super::{Config, Pathfinder};
    use crate::Version;
    use crate::cost::Costs;

    /// However deep a fall the limits allow, the estimate of its blocks is not above its cost:
    /// only then is the path found the cheapest one.
    #[test]
    fn a_fall_is_never_estimated_above_its_cost() {
        let c = Costs::of(Version::V1_8);
        for limit in [3.0, 16.0, 24.0, 40.0, 80.0, 250.0] {
            let cfg = Config {
                max_water_fall: limit,
                ..Config::default()
            };
            let h = Pathfinder::new(cfg).heuristic(c);
            for d in 1..=limit as i32 {
                let d = f64::from(d);
                let (est, cost) = (d * h.per_down, c.fall_ticks(d));
                assert!(
                    est <= cost + 1e-9,
                    "limit {limit}, fall {d}: {est} > {cost}"
                );
            }
        }
    }
}
