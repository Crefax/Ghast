//! The follower's options, errors, counters and status.

use std::time::Duration;

#[cfg(doc)]
use ghast_client::TickContext;

#[cfg(doc)]
use super::Follower;
use crate::control::ControllerConfig;
#[cfg(doc)]
use crate::plan::Pathfinder;
use crate::plan::{Budget, PlanError};

/// Options of the [`Follower`]. Build with [`FollowConfig::default`] and the `with_*`
/// methods.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct FollowConfig {
    /// The controller's options.
    pub controller: ControllerConfig,
    /// Replans after a stuck / off-path move or a blocked partial path before giving up.
    /// Default 8. At the edge of the loaded terrain, with the goal beyond it, the follower waits
    /// for more to load: it plans on at once when some has, else again every ten ticks, and
    /// those plans count (so by default it gives up after 4.5 seconds there). A teleport
    /// replans without counting, unless the server sets the player back on the same move a
    /// second time (the move is then avoided and the replan counts; see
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
    /// (on ice, blue ice). The follower turns the look for its taps there and gets into nearly
    /// every band; one a few hundredths of a block wide can still end here, and with
    /// [`FollowConfig::movement_only`], which leaves the look alone, wider ones too. Before
    /// this variant, the same outcome was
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
    /// Plans after a stuck or off-path move or the end of a partial path that came no closer,
    /// and those made every ten ticks of waiting at the edge of the loaded terrain (counted
    /// against [`FollowConfig::max_replans`]).
    pub replans: u32,
    /// Plans because a block on the path ahead changed (or the world border came over it, or the
    /// player no longer takes a drop on it unhurt).
    pub world_replans: u32,
    /// Partial paths followed (the goal beyond the loaded terrain, or unreachable).
    pub partial_paths: u32,
    /// Nodes the searches expanded, verification repairs included.
    pub expanded: u64,
    /// Ticks spent planning and verifying (standing still, or walking a checked part of the
    /// way meanwhile: see [`FollowConfig::with_walk_while_planning`]).
    pub planning_ticks: u32,
    /// Ticks the player stood still waiting for a plan, or at the edge of the loaded terrain for
    /// more of it.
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
