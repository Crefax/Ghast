//! The follower's state, grouped by how long it lives: each group begins anew as a whole.

use std::collections::{HashMap, HashSet};

use super::FollowStats;
use super::body::touches_hazard;
use super::io::{Io, world_of};
use crate::class::table;
use crate::control::{Controller, TurnedTap};
use crate::physics::Observation;
use crate::world::BorderCells;

/// A move of a path: the feet blocks it leads from and to.
pub(super) type Move = ([i32; 3], [i32; 3]);

/// The clicks on a door.
#[derive(Clone, Copy, Debug)]
pub(super) struct Clicks {
    /// How many in a row did not let the player through.
    pub(super) tries: u32,
    /// The [`Follower::ticks`] of the last one.
    ///
    /// [`Follower::ticks`]: super::Follower::ticks
    pub(super) at: u32,
    /// The player went through after it, and the server has not moved it since (where the client
    /// cannot tell that the answer is due, the player may be through a door the server kept shut).
    pub(super) through: bool,
}

/// What was counted and learned on the way to the current goal. A pause or a stop leaves it; a
/// new goal starts another ([`Trip::default`], or [`Trip::retargeted`]).
#[derive(Clone, Debug)]
pub(super) struct Trip {
    /// Replans that count against [`FollowConfig::max_replans`]. Only
    /// [`Follower::count_replan`] adds to them, and its error ends the goal: while the follower is
    /// moving they are never over the limit (a replan that does not count relies on that).
    ///
    /// [`FollowConfig::max_replans`]: super::FollowConfig::max_replans
    /// [`Follower::count_replan`]: super::Follower::count_replan
    pub(super) replans: u32,
    /// Replans because a block on the path changed.
    pub(super) world_replans: u32,
    /// The other counts (`replans` and `world_replans` in here stay 0).
    pub(super) stats: FollowStats,
    /// Moves the plans avoid.
    pub(super) banned: HashSet<Move>,
    /// The banned moves whose dig / place the server kept refusing (a retarget keeps these
    /// bans, unlike the others).
    pub(super) refused_moves: HashSet<Move>,
    /// Per block: digs that broke it, places sent into its cell (see [`MAX_WORK_TRIES`]).
    ///
    /// [`MAX_WORK_TRIES`]: super::hands::MAX_WORK_TRIES
    pub(super) undone: HashMap<[i32; 3], u32>,
    /// Per door: the clicks on it (see [`MAX_WORK_TRIES`]).
    ///
    /// [`MAX_WORK_TRIES`]: super::hands::MAX_WORK_TRIES
    pub(super) clicks: HashMap<[i32; 3], Clicks>,
    /// Stuck / off-path failures per move.
    pub(super) fails: HashMap<Move, u32>,
    /// Server moves per move.
    pub(super) setbacks: HashMap<Move, u32>,
    /// Server moves while no move was followed (planning, standing), since the last one that
    /// counted as a replan.
    pub(super) loose_setbacks: u32,
    /// Closest a partial path has come to the goal so far (no progress beyond it = blocked).
    pub(super) partial_best: f64,
    /// The path being followed is partial and final: no path to the goal exists through the
    /// loaded terrain (the search was exhausted), it ends as close to the goal as possible.
    pub(super) unreachable: bool,
    /// The last replan came from a centring that gave up where the end's centre satisfies the
    /// goal; until a final path is adopted, a `NoPath` is [`FollowError::CannotCentre`].
    ///
    /// [`FollowError::CannotCentre`]: super::FollowError::CannotCentre
    pub(super) centre_missed: bool,
    /// The follower dug, placed or clicked a block (the client may still show its prediction
    /// of it).
    pub(super) worked: bool,
    /// [`Follower::ticks`] of the last push or hurt.
    ///
    /// [`Follower::ticks`]: super::Follower::ticks
    pub(super) last_push: Option<u32>,
    /// Ticks a new plan has waited for the player to land or its terrain to load.
    pub(super) air_wait: u32,
    /// Ticks the last failed move had waited for the end of an item's use
    /// ([`Controller::use_wait`]).
    pub(super) use_wait: u32,
    /// Ticks in a row the player has been busy ([`Io::busy`]).
    pub(super) busy_ticks: u32,
}

impl Default for Trip {
    fn default() -> Trip {
        Trip {
            replans: 0,
            world_replans: 0,
            stats: FollowStats::default(),
            banned: HashSet::new(),
            refused_moves: HashSet::new(),
            undone: HashMap::new(),
            clicks: HashMap::new(),
            fails: HashMap::new(),
            setbacks: HashMap::new(),
            loose_setbacks: 0,
            partial_best: f64::INFINITY,
            unreachable: false,
            centre_missed: false,
            worked: false,
            last_push: None,
            air_wait: 0,
            use_wait: 0,
            busy_ticks: 0,
        }
    }
}

impl Trip {
    /// Whether a partial path that ends at the distance `d` from the goal gets closer to it than
    /// every one before (then it is the closest from now on).
    pub(super) fn closer(&mut self, d: f64) -> bool {
        let closer = d < self.partial_best - 0.5;
        if closer {
            self.partial_best = d;
        }
        closer
    }

    /// The trip to a goal that replaces this one's on the way. What the world showed stays true
    /// for it: the blocks the server put back and the moves that needed them (else a behaviour
    /// retargeting every few ticks digs a protected block forever), and the time spent busy
    /// (else it never fails with [`FollowError::Busy`]).
    ///
    /// [`FollowError::Busy`]: super::FollowError::Busy
    pub(super) fn retargeted(&mut self) -> Trip {
        Trip {
            banned: self.refused_moves.clone(),
            refused_moves: std::mem::take(&mut self.refused_moves),
            undone: std::mem::take(&mut self.undone),
            clicks: std::mem::take(&mut self.clicks),
            busy_ticks: self.busy_ticks,
            ..Trip::default()
        }
    }
}

/// The stretch of a path being walked, from its adoption until it is dropped; a new goal may
/// keep one until the move under way is finished.
#[derive(Clone, Debug)]
pub(super) struct Leg {
    pub(super) ctrl: Controller,
    /// Class indices of the blocks each step of the path needs ([`watched`]), as last seen:
    /// [`WATCH_CELLS`] per step, [`NO_BLOCK`] when unloaded.
    ///
    /// [`watched`]: super::watch::watched
    /// [`WATCH_CELLS`]: super::watch::WATCH_CELLS
    /// [`NO_BLOCK`]: super::watch::NO_BLOCK
    pub(super) watch: Vec<u16>,
    /// Check the moves ahead once against the world as it is now (the plan took more than
    /// one tick, see [`Follower::path_broken`]).
    ///
    /// [`Follower::path_broken`]: super::Follower::path_broken
    pub(super) recheck: bool,
    /// The highest drop the player could take unhurt when the steps were last looked at for it
    /// (see [`Leg::drops_checked`]): infinite at first, `-inf` on a path that leads down no more
    /// than a block at a time.
    pub(super) fall_limit: f64,
    /// The world border when the steps were last looked at for it, and its blocks (see
    /// [`Leg::border_checked`]).
    pub(super) border: Option<(ghast_physics::WorldBorder, BorderCells)>,
    /// Not (the start of) a finished plan of the goal: a part of the way a running search
    /// expects, or a leg cut short to plan on from its end. Its end is not the goal; the player
    /// waits there for the plan.
    pub(super) provisional: bool,
    /// The chunk columns round the end that were loaded when the way on from there was last
    /// planned ([`columns_around`]); 0 unless the path is partial.
    ///
    /// [`columns_around`]: super::planning::columns_around
    pub(super) around: u8,
    /// Ticks the player has waited at the end for the terrain beyond it to load.
    pub(super) waited: u32,
    /// The end was compared with the other partial paths' ends ([`Trip::closer`]).
    pub(super) judged: bool,
    /// The leg started with the player inside a hazard (planned its way out): hazards are not
    /// counted by [`Leg::in_hazard`] until the first tick out of every hazard.
    pub(super) escaping: bool,
    /// The player was hurt on the way.
    pub(super) hurt: bool,
    /// Ticks the end has waited for the server's answer to the predictions.
    pub(super) confirm_wait: u32,
    /// Ticks the end has pressed a centring tap for a `Reach` goal the planner judged at the
    /// end block's centre.
    pub(super) settle: u32,
    /// Ticks the end has waited, since the last centring tap (or since it was reached), for the
    /// player to come to rest before the next tap.
    pub(super) settle_wait: u32,
    /// No tap at the look the player arrived with gets nearer the end's centre: from then on the
    /// centring turns for its taps ([`Controller::turned_tap`]). Where the player should be when
    /// it is next at rest; elsewhere it was pushed, and the plain taps are tried first again.
    pub(super) turns: Option<[f64; 3]>,
    /// The tap being turned for.
    pub(super) tap: Option<TurnedTap>,
    /// The end braked a slide that would have carried the player out of the goal: from then on
    /// every goal is judged where the player stands.
    pub(super) slid: bool,
}

impl Leg {
    /// Whether the player touches lava or a hazard block (see [`touches_hazard`]). Not while
    /// the leg is [`Leg::escaping`].
    pub(super) fn in_hazard<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> bool {
        let version = self.ctrl.path().version;
        let hit = touches_hazard(table(version), &world_of(ctx), obs.pos);
        if self.escaping {
            // Out of the hazard the leg started in: from now on one counts again.
            self.escaping = hit;
            return false;
        }
        hit
    }
}

/// Whether someone holds the follower back: from [`Follower::pause`] to [`Follower::resume`],
/// from [`Follower::set_braking`] on to off; a new goal changes nothing here.
///
/// [`Follower::pause`]: super::Follower::pause
/// [`Follower::resume`]: super::Follower::resume
/// [`Follower::set_braking`]: super::Follower::set_braking
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Hold {
    /// Paused: ticks touch no control.
    pub(super) paused: bool,
    /// Asked to stop on the ground at the next moment it is allowed.
    pub(super) braking: bool,
    /// The brake holds the player (never while paused); the way is planned again after it.
    pub(super) braked: bool,
}
