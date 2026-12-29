//! Following a path from a `ghast_client::Behavior`: plan, follow, replan.

mod body;
mod config;
mod hands;
mod io;
mod live;
mod planning;
mod splice;
mod state;
mod watch;

use std::collections::HashSet;
use std::time::Duration;

use ghast_client::TickContext;
use ghast_physics::Keys;

use self::body::{
    Body, REST_SPEED, ceiling_crouches, class_at, rest_is_safe, standing_fits, touches_hazard,
};
pub use self::config::{FollowConfig, FollowError, FollowStats, FollowStatus};
use self::hands::Hands;
pub(crate) use self::io::{Busy, Io, ToolCache};
use self::io::{Kit, world_of};
use self::live::{legacy_limits, new_sim, with_player};
use self::planning::{Plan, Stage};
use self::splice::{OFFER_DROP, plain_from, plain_move, same_node, splice, under_way};
use self::state::{Hold, Leg, Trip};
use self::watch::{WATCH_CELLS, index_at, snapshot, watched};
use crate::Version;
use crate::class::{flag, table};
use crate::clock::Clock;
use crate::control::{Controller, Progress};
use crate::goal::Goal;
use crate::moves::MoveKind;
use crate::physics::Observation;
use crate::plan::{Budget, Path, Pathfinder, PlanError, Search, move_holds};
use crate::sim::{SimOutcome, Simulation};
use crate::world::BlockSource;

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
    /// The path being walked.
    leg: Option<Leg>,
    status: FollowStatus,
    /// What was counted and learned on the way to the goal.
    trip: Trip,
    /// The dig, place or click under way.
    hands: Hands,
    /// What the plans may use from the hotbar (read at each plan's start).
    kit: Kit,
    /// The last break-time table of the hotbar's tools.
    tools: ToolCache,
    plans: u64,
    /// [`Follower::path_changes`].
    path_changes: u64,
    /// The plan in progress.
    plan: Plan,
    /// Ticks the current (or last) plan took.
    plan_ticks: u32,
    /// Whether the goal lay in loaded terrain when the current plan started.
    goal_loaded: Option<bool>,
    /// The last tick set the aim.
    aimed: bool,
    /// Where the player is held or falls.
    body: Body,
    /// [`Follower::step`] calls (wrapping).
    ticks: u32,
    /// A large finished search, freed on the next tick that walks (not in a planning tick).
    spent: Option<Box<Search>>,
    /// Time the controller took on the last tick that drove it (kept off the planning budget).
    ctrl_cost: Duration,
    /// Paused, or asked to brake.
    hold: Hold,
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

impl Follower {
    /// A follower without a goal.
    #[must_use]
    pub fn new(pathfinder: Pathfinder, cfg: FollowConfig) -> Self {
        Follower {
            pf: pathfinder,
            cfg,
            goal: None,
            leg: None,
            status: FollowStatus::Idle,
            trip: Trip::default(),
            hands: Hands::default(),
            kit: Kit::default(),
            tools: ToolCache::default(),
            plans: 0,
            path_changes: 0,
            plan: Plan::default(),
            plan_ticks: 0,
            goal_loaded: None,
            aimed: false,
            body: Body::default(),
            ticks: 0,
            spent: None,
            ctrl_cost: Duration::ZERO,
            hold: Hold::default(),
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
            && self.ctrl().is_some_and(|c| {
                if !under_way(c) {
                    return false;
                }
                let steps = &c.path().steps;
                let (a, b) = (&steps[c.reached()], &steps[c.reached() + 1]);
                !self.body.held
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
        self.goal = Some(goal);
        self.status = FollowStatus::Moving;
        self.trip = Trip::default();
        self.drop_plan();
        if !keep {
            self.leg = None;
        }
        if let Some(c) = self.ctrl() {
            let k = (c.reached() + 1).min(c.path().steps.len() - 1);
            self.cut_leg(k);
            // Planned from the end of the move under way on the next tick; the fall so far
            // still counts.
            self.plan.anchor = Some(k);
        } else {
            self.body.forget_fall();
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
                && self.ctrl().is_some_and(|c| {
                    c.progress() == Progress::Moving && plain_from(c.path(), c.reached())
                }));
        let trip = self.trip.retargeted();
        self.set_goal(goal, keep);
        self.trip = trip;
    }

    /// Plans, replans, nodes expanded, planning ticks and path steps for the current (or
    /// last) goal, reset by [`Follower::goto`]. The failure reason is in
    /// [`Follower::status`].
    #[must_use]
    pub fn stats(&self) -> FollowStats {
        FollowStats {
            replans: self.trip.replans,
            world_replans: self.trip.world_replans,
            ..self.trip.stats
        }
    }

    /// Drops the goal and releases the keys and buttons (in this tick).
    pub fn stop(&mut self, ctx: &mut TickContext<'_>) {
        self.stop_io(ctx);
    }

    /// [`Follower::stop`] over any [`Io`].
    pub(crate) fn stop_io<I: Io + ?Sized>(&mut self, ctx: &mut I) {
        self.goal = None;
        self.leg = None;
        self.drop_plan();
        self.status = FollowStatus::Idle;
        self.hold = Hold::default();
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
        if self.hold.paused || self.goal.is_none() || !matches!(self.status, FollowStatus::Moving) {
            return true;
        }
        if ctx.is_dead() || ctx.busy().is_some() {
            // Released already (or nothing to hold).
            return true;
        }
        if self.committed()
            || self.hands.digging
            || self.hands.dig_at.is_some()
            || self.hands.place_wait > 0
            || self
                .ctrl()
                .is_some_and(|c| c.progress() == Progress::Working)
            || (self.trip.worked && ctx.predictions_pending())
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
        if !self.hold.paused {
            self.release(ctx);
            self.pause_released();
        }
    }

    /// [`Follower::pause`] for controls that were already taken from the follower (a forced
    /// hand-over that released them itself): the same pause, but nothing is written to the
    /// client. The left button counts as released.
    pub fn pause_released(&mut self) {
        if self.hold.paused {
            return;
        }
        self.hold = Hold {
            paused: true,
            ..Hold::default()
        };
        self.leg = None;
        self.drop_plan();
        self.hands.let_go();
        self.aimed = false;
    }

    /// Ends a [`Follower::pause`]: the next [`Follower::tick`] plans again from where the
    /// player stands (after its landing, if it is in the air), with the bans, the blocks the
    /// server put back, the refused moves and the replan count kept. Whatever happened
    /// meanwhile (the player moved, teleported or pushed, blocks changed) is read afresh. A
    /// no-op unless paused.
    pub fn resume(&mut self) {
        if !self.hold.paused {
            return;
        }
        self.unhold();
    }

    /// Whether the follower is [`Follower::pause`]d.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.hold.paused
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
            self.hold.braking = true;
        } else if self.hold.braked {
            self.unhold();
        } else {
            // Not stopped yet: the path goes on as it was.
            self.hold.braking = false;
        }
    }

    /// Whether [`Follower::set_braking`] is on.
    #[must_use]
    pub fn braking(&self) -> bool {
        self.hold.braking
    }

    /// Ends a pause or a brake that held the player: a fresh plan from where it stands on the
    /// next tick.
    fn unhold(&mut self) {
        self.hold = Hold::default();
        self.leg = None;
        self.drop_plan();
        self.body.forget_fall();
        self.trip.air_wait = 0;
        self.hands.let_go();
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
        self.ctrl().map(Controller::path)
    }

    /// How many steps of [`Follower::path`] the player has reached, its first (where the player
    /// stood) included: `1` at the start, all of them at the end, `0` without a path. It goes
    /// back a step or two when the player slips off one.
    #[must_use]
    pub fn steps_done(&self) -> usize {
        self.ctrl().map_or(0, |c| c.reached() + 1)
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
        self.ctrl().and_then(Controller::waypoint)
    }

    /// The move (`from`, `to` feet blocks) being followed.
    #[must_use]
    pub fn current_move(&self) -> Option<([i32; 3], [i32; 3])> {
        self.ctrl().and_then(Controller::current_move)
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
        self.plan.stage.is_some()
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
        if self.hands.digging || ctx.left_button() {
            ctx.set_left_button(false);
        }
        self.hands.digging = false;
    }

    /// What the left button did last tick: a block it broke counts against that block's
    /// tries ([`MAX_WORK_TRIES`], whatever the controller asks next: a block the server puts
    /// back while the controller still wants it, or that a held button breaks again and again
    /// without a new start on 1.16.5 / 26.x, is caught too), and a break that set the hit
    /// delay starts the wait before the next fresh press ([`HIT_DELAY`]).
    fn watch_digs<I: Io + ?Sized>(&mut self, ctx: &I) {
        let broken = ctx.broken();
        let delay = ctx.hit_delay();
        let fresh_break = broken != self.hands.broken_seen;
        // A survival break under the held button set the delay from 0 (the dig went on only
        // with none left); an instant break on a fresh press leaves what was there; every
        // creative dig sets it.
        if fresh_break && delay >= HIT_DELAY && (self.hands.hit_seen < HIT_DELAY || ctx.creative())
        {
            self.hands.dig_rest = HIT_DELAY;
        } else {
            self.hands.dig_rest = self.hands.dig_rest.saturating_sub(1);
        }
        if fresh_break
            && let Some(d) = self.hands.dig_at
            && !self.hands.dig_under_falling
        {
            *self.trip.undone.entry(d).or_insert(0) += 1;
        }
        self.hands.broken_seen = broken;
        self.hands.hit_seen = delay;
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
        let m = self.ctrl().and_then(Controller::current_move);
        log::debug!("pathfinder: the {what} at {block:?} is refused, avoiding {m:?}");
        if let Some(m) = m {
            self.trip.banned.insert(m);
            self.trip.refused_moves.insert(m);
        }
        self.trip.stats.refused += 1;
        self.leg = None;
        self.drop_plan();
        self.trip.replans += 1;
        self.release(ctx);
        if self.trip.replans > self.cfg.max_replans {
            return self.fail(ctx, FollowError::GaveUp);
        }
        self.status
    }

    fn fail<I: Io + ?Sized>(&mut self, ctx: &mut I, e: FollowError) -> FollowStatus {
        self.leg = None;
        self.drop_plan();
        self.status = FollowStatus::Failed(e);
        self.release(ctx);
        self.status
    }

    /// The error for a failed plan: [`FollowError::CannotCentre`] for a `NoPath` right after a
    /// centring at the end gave up (the end was there, the player could not stand in it).
    fn plan_failed(&self, e: PlanError) -> FollowError {
        if e == PlanError::NoPath && self.trip.centre_missed {
            FollowError::CannotCentre
        } else {
            FollowError::Plan(e)
        }
    }

    /// Drops the plan in progress and everything walked or checked for it.
    fn drop_plan(&mut self) {
        self.plan = Plan::default();
    }

    /// The controller of the leg being walked.
    fn ctrl(&self) -> Option<&Controller> {
        self.leg.as_ref().map(|leg| &leg.ctrl)
    }

    /// Whether the player may walk while a plan is in progress.
    fn walking_allowed(&self) -> bool {
        self.cfg.walk_while_planning && self.cfg.verify
    }

    /// Ends the leg being walked at its step `k` (a plan goes on from there).
    fn cut_leg(&mut self, k: usize) {
        if let Some(leg) = &mut self.leg {
            let steps = leg.ctrl.path().steps.len();
            leg.ctrl.end_at(k);
            let left = leg.ctrl.path().steps.len();
            self.path_changes += u64::from(left != steps);
            leg.watch.truncate(left * WATCH_CELLS);
            leg.provisional = true;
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
        self.trip.stats.plans += 1;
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
        self.refresh_kit(ctx, version);
        let mut search = with_player(
            ctx,
            self.pf
                .search(version, start, goal, self.trip.banned.clone()),
            &self.kit,
        );
        if join.is_none() {
            // A plan from where the player stands: its goal test at the start is the
            // arrival's (from the real feet).
            search = search.with_start_feet(ctx.observation().pos);
        }
        self.plan = Plan {
            stage: Some(Stage::Search {
                search: Box::new(search),
                bans: HashSet::new(),
                attempt: 0,
                last: None,
                join,
            }),
            ..Plan::default()
        };
    }

    /// The finished `path` (its search exhausted or not) goes another way than the leg being
    /// walked: the leg ends after the move under way, and a small search looks for the way
    /// from there onto the path (the player walks on meanwhile). A path too long for that is
    /// planned anew from there.
    fn join<I: Io + ?Sized>(&mut self, ctx: &I, path: Path, exhausted: bool) {
        self.drop_plan();
        let Some(c) = self.ctrl() else {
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
            self.leg = None;
            return;
        }
        self.cut_leg(k);
        let start = self.ctrl().expect("checked above").path().steps[k].pos;
        log::debug!("pathfinder: the plan went another way than the walk, joining it");
        self.trip.stats.joins += 1;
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
    /// walk (checked in the simulation first, see [`Follower::trial_step`]): the moves its last two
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
            agreed(&next, &self.plan.expected),
            agreed(&closest, &self.plan.expected_closest),
        );
        self.plan.expected = next.steps.iter().map(|s| s.pos).collect();
        self.plan.expected_closest = closest.steps.iter().map(|s| s.pos).collect();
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
    /// simulation first ([`Follower::trial_step`]).
    fn offer<I: Io + ?Sized>(&mut self, ctx: &I, exp: Path, n: usize) {
        if self.plan.trial.is_some() || self.plan.pending.is_some() || !self.body.held {
            return;
        }
        let (leg_left, leg) = match self.ctrl() {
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
                .plan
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
        self.plan.trial = Some(Box::new(new_sim(ctx, &leg_path, &self.cfg.controller)));
    }

    /// Runs the check of an offered leg ([`Follower::propose`]) for at most `time` (what is left
    /// of the tick's `budget`): a leg the
    /// simulated player walks to its end is walked (on a tick the player stands, swims or
    /// climbs); a failed move is not offered again for this search.
    fn trial_step<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        time: Option<Duration>,
        budget: Option<Duration>,
    ) {
        let Some(sim) = &mut self.plan.trial else {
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
        let sim = self.plan.trial.take().expect("checked above");
        let path = sim.path();
        if outcome == SimOutcome::Arrived {
            self.plan.pending = Some((path.clone(), false));
        } else {
            let k = (reached + 1).min(path.steps.len() - 1);
            if k > 0 {
                log::debug!(
                    "pathfinder: walk while planning: {outcome:?} on move {:?}",
                    (path.steps[k - 1].pos, path.steps[k].pos)
                );
                self.plan
                    .trial_bans
                    .insert((path.steps[k - 1].pos, path.steps[k].pos));
            }
        }
    }

    /// Plans the next leg of a partial path (the goal beyond the loaded terrain, or the node
    /// budget) from its end while the player walks its last moves, so it walks on without
    /// stopping there. Counted like a plan at the leg's end: against the replan budget unless
    /// the end is closer to the goal than any partial path's before.
    fn preplan<I: Io + ?Sized>(&mut self, ctx: &I) -> Result<(), FollowError> {
        let Some(leg) = &self.leg else {
            return Ok(());
        };
        let c = &leg.ctrl;
        let path = c.path();
        let left = path.steps.len() - 1 - c.reached();
        if !self.walking_allowed()
            || leg.provisional
            || self.trip.unreachable
            || !path.partial
            || left > PREPLAN_AT
            || c.progress() != Progress::Moving
            || !self.body.held
            // A leg that digs, places or opens on its way ends with the checks of its end.
            || self.trip.worked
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
        if d < self.trip.partial_best - 0.5 {
            self.trip.partial_best = d;
        } else {
            self.trip.replans += 1;
            if self.trip.replans > self.cfg.max_replans {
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
        if let Some(c) = self.ctrl() {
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
        let escaping = hit && self.leg.as_ref().map_or(way_out, |leg| leg.escaping);
        let c =
            Controller::new(path, self.cfg.controller.clone()).with_dig_ticks(self.kit.dig.clone());
        self.leg = Some(Leg {
            watch: snapshot(&c, &world_of(ctx)),
            ctrl: c,
            recheck: self.plan_ticks > 1,
            provisional: !last,
            escaping,
            hurt: false,
            confirm_wait: 0,
            settle: 0,
            settle_wait: 0,
            slid: false,
        });
        self.path_changes += 1;
        if last {
            self.trip.centre_missed = false;
            self.drop_plan();
        }
        Ok(())
    }

    /// This tick's share of the plan in progress (for at most `time`, what is left of the tick's
    /// `budget`): the path once it is ready.
    fn work<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        time: Option<Duration>,
        budget: Option<Duration>,
    ) -> Result<Work, PlanError> {
        self.plan_ticks += 1;
        self.trip.stats.planning_ticks += 1;
        let t0 = Clock::now();
        let left = |budget: Option<Duration>| budget.map(|b| b.saturating_sub(t0.elapsed()));
        // No planning time left at all after the controller's share and the reserve (a time
        // budget no larger than those): the first slice of the tick runs anyway (a search
        // slice checks its clock every 64 nodes, a simulation runs its first tick), so the
        // plan still goes on.
        let starved = budget.is_some_and(|b| b.is_zero());
        let mut more = false;
        loop {
            let first = starved && !std::mem::replace(&mut more, true);
            if !first
                && let Some(max) = time
                && t0.elapsed() >= max
            {
                return Ok(Work::Busy);
            }
            let Some(phase) = self.plan.stage.take() else {
                return Ok(Work::Busy);
            };
            match phase {
                Stage::Search {
                    mut search,
                    bans,
                    attempt,
                    last,
                    join,
                } => {
                    let slice = Budget {
                        nodes: self.cfg.budget.nodes,
                        time: left(time),
                    };
                    let result = search.step(&world_of(ctx), slice);
                    let exhausted = search.exhausted();
                    let from = search.from();
                    if result.is_some() {
                        self.trip.stats.expanded += search.expanded() as u64;
                        // Freed on a later tick (a large search takes milliseconds to free).
                        if search.expanded() >= SPENT_NODES {
                            self.spent = Some(search);
                        }
                    } else {
                        if self.walking_allowed() {
                            self.propose(ctx, &search);
                        }
                        self.plan.stage = Some(Stage::Search {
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
                                self.plan.stage = Some(Stage::Found {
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
                            self.plan.stage = Some(Stage::Found {
                                path,
                                bans,
                                attempt,
                                exhausted,
                            });
                        }
                    }
                }
                Stage::Found {
                    path,
                    bans,
                    attempt,
                    exhausted,
                } => {
                    // Joined onto the leg being walked (from a place the player holds, so the
                    // check starts where the follower will).
                    let path = match self.ctrl() {
                        None => path,
                        Some(_) if !self.body.held => {
                            self.plan.stage = Some(Stage::Found {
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
                    self.plan.stage = Some(Stage::Verify {
                        sim: Box::new(sim),
                        bans,
                        attempt,
                        exhausted,
                    });
                }
                Stage::Verify {
                    mut sim,
                    mut bans,
                    attempt,
                    exhausted,
                } => {
                    if !first && !fits(&sim, left(time), budget) {
                        self.plan.stage = Some(Stage::Verify {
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
                        self.plan.stage = Some(Stage::Verify {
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
                    let mut all = self.trip.banned.clone();
                    all.extend(bans.iter().copied());
                    let search = with_player(
                        ctx,
                        self.pf.search(path.version, path.steps[0].pos, goal, all),
                        &self.kit,
                    );
                    self.plan.expected.clear();
                    self.plan.expected_closest.clear();
                    self.plan.stage = Some(Stage::Search {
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
        let leg = self.leg.as_mut()?;
        let ctrl = &leg.ctrl;
        let steps = &ctrl.path().steps;
        if self.trip.world_replans >= MAX_WORLD_REPLANS
            || leg.watch.len() != steps.len() * WATCH_CELLS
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
        let recheck = std::mem::take(&mut leg.recheck);
        let mut changed = [usize::MAX; WATCH_STEPS + 1];
        let mut n = 0;
        for k in first..last {
            let mut moved = recheck;
            let (cells, m) = watched(version, k.checked_sub(1).map(|j| &steps[j]), &steps[k]);
            for (i, p) in cells[..m].iter().enumerate() {
                let now = index_at(t, &world, *p);
                let seen = &mut leg.watch[WATCH_CELLS * k + i];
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
        if !path.partial || self.trip.unreachable || self.goal_loaded != Some(true) {
            return false;
        }
        let Some(goal) = &self.goal else {
            return false;
        };
        let (Some(first), Some(last)) = (path.steps.first(), path.steps.last()) else {
            return false;
        };
        let start = goal.distance(first.pos);
        start <= self.trip.partial_best + 0.5 && goal.distance(last.pos) >= start - 0.5
    }

    /// Whether the player touches lava or a hazard block (see [`touches_hazard`]).
    /// Not while the leg is [`Leg::escaping`].
    fn in_hazard<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> bool {
        let Some(leg) = &mut self.leg else {
            return false;
        };
        let version = leg.ctrl.path().version;
        let hit = touches_hazard(table(version), &world_of(ctx), obs.pos);
        if leg.escaping {
            // Out of the hazard the leg started in: from now on one counts again.
            leg.escaping = hit;
            return false;
        }
        hit
    }

    /// Records a server move (a teleport or an anticheat setback) during the current move:
    /// the second one on the same move bans it. `true` when it counts as a replan (a move
    /// banned, or [`MAX_LOOSE_SETBACKS`] server moves while no move was followed).
    fn count_setback(&mut self, to: [f64; 3]) -> bool {
        self.trip.stats.setbacks += 1;
        // The controller counts a step reached as soon as the body's centre is in its block:
        // a setback to the previous step's block undoes the move into the step just reached.
        let back = Pathfinder::start_block(to);
        let m = self.ctrl().and_then(|c| {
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
                let n = self.trip.setbacks.entry(m).or_insert(0);
                *n += 1;
                if *n >= MAX_SETBACKS {
                    log::debug!("pathfinder: set back {n} times on move {m:?}, avoiding it");
                    self.trip.setbacks.remove(&m);
                    self.trip.banned.insert(m);
                    return true;
                }
                false
            }
            None => {
                self.trip.loose_setbacks += 1;
                if self.trip.loose_setbacks >= MAX_LOOSE_SETBACKS {
                    self.trip.loose_setbacks = 0;
                    return true;
                }
                false
            }
        }
    }

    fn ready(&mut self, path: Path, exhausted: bool) -> Path {
        // An exhausted search knows every block reachable through the loaded terrain: if the
        // goal lies in loaded terrain too, its partial path is as close as one gets.
        self.trip.unreachable = path.partial && exhausted && self.goal_loaded.unwrap_or(false);
        self.trip.stats.steps += path.steps.len() as u32;
        self.trip.stats.partial_paths += u32::from(path.partial);
        log::debug!(
            "pathfinder: {} steps, cost {:.0} ticks, {} nodes{}, planned in {} ticks",
            path.steps.len(),
            path.cost,
            path.expanded,
            if self.trip.unreachable {
                ", partial (goal unreachable)"
            } else if path.partial {
                ", partial"
            } else {
                ""
            },
            self.plan_ticks
        );
        self.plan.stage = None;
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
        if self.hold.paused
            && self.goal.is_some()
            && matches!(self.status, FollowStatus::Moving)
            && (ctx.is_dead() || ctx.respawned())
        {
            // The controls belong to someone else: nothing is released.
            self.status = FollowStatus::Failed(FollowError::Interrupted);
        }
        if self.hold.paused || self.goal.is_none() || !matches!(self.status, FollowStatus::Moving) {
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
            self.trip.last_push = Some(self.ticks);
        }
        let tick0 = Clock::now();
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
            self.trip.busy_ticks += 1;
            if self.trip.busy_ticks == 1 {
                log::debug!("follower: busy ({busy:?}), waiting");
            }
            if busy == Busy::Vehicle || ctx.moved_by_server() {
                self.leg = None;
                self.drop_plan();
                self.body.forget_fall();
            }
            if self
                .cfg
                .max_busy_ticks
                .is_some_and(|m| self.trip.busy_ticks > m)
            {
                return self.fail(ctx, FollowError::Busy);
            }
            return self.status;
        }
        self.trip.busy_ticks = 0;
        if ctx.moved_by_server() {
            let counted = self.count_setback(ctx.observation().pos);
            self.leg = None;
            self.drop_plan();
            self.body.forget_fall();
            if counted {
                self.trip.replans += 1;
                if self.trip.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
            }
        }
        let obs = ctx.observation();
        // The fall counts only for a leg that was under way (not one planned this tick).
        let fall = self.body.track(ctx, &obs);
        let under_way = self.leg.is_some();
        let fall = if under_way { fall } else { 0.0 };
        if self.hold.braking && !self.hold.braked && !under_way && obs.on_ground {
            // Standing for a plan: stop planning too.
            self.hold.braked = true;
            self.drop_plan();
        }
        if self.hold.braked {
            self.hold_brake(ctx, &obs);
            return self.status;
        }
        if self.plan.stage.is_none()
            && self.plan.pending.is_none()
            && self.plan.fail_after.is_none()
        {
            if let Some(leg) = &self.leg {
                let path = leg.ctrl.path();
                let version = path.version;
                if let Some(k) = self.plan.anchor.take() {
                    // Plan on from the end of the leg (a retarget).
                    let start = path.steps[k.min(path.steps.len() - 1)].pos;
                    self.start_plan(ctx, version, start);
                } else if let Err(e) = self.preplan(ctx) {
                    return self.fail(ctx, e);
                }
            } else {
                let Some(version) = ctx.version() else {
                    return self.fail(ctx, FollowError::UnsupportedVersion);
                };
                if !self.body.held && self.trip.air_wait < MAX_AIR_WAIT {
                    // In the air (fell, knocked back, set back): a plan from here would start
                    // as if standing in a block the player only passes through. Wait for the
                    // landing (or water, a ladder).
                    self.trip.air_wait += 1;
                    self.release(ctx);
                    return self.status;
                }
                self.trip.air_wait = 0;
                let start = Pathfinder::start_block_in(version, &world_of(ctx), obs.pos);
                self.start_plan(ctx, version, start);
            }
        }
        if self.plan.stage.is_some() || self.plan.trial.is_some() {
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
            let ctrl_cost = if self.leg.is_some() {
                self.ctrl_cost
            } else {
                Duration::ZERO
            };
            let budget = self
                .cfg
                .budget
                .time
                .map(|b| b.saturating_sub(ctrl_cost + reserve));
            let left = || budget.map(|b| b.saturating_sub(tick0.elapsed()));
            self.trial_step(ctx, left(), budget);
            if self.plan.stage.is_some() {
                match self.work(ctx, left(), budget) {
                    Ok(Work::Busy) => {}
                    Ok(Work::Ready(p)) => {
                        self.plan.trial = None;
                        self.plan.pending = Some((p, true));
                    }
                    Ok(Work::Diverged(p, exhausted)) => self.join(ctx, p, exhausted),
                    // Mid-jump (or in the air): the move is finished first.
                    Err(e) if self.committed() => {
                        self.plan.stage = None;
                        self.plan.fail_after = Some(self.plan_failed(e));
                    }
                    Err(e) => {
                        let e = self.plan_failed(e);
                        return self.fail(ctx, e);
                    }
                }
            }
            // A leg offered this tick.
            self.trial_step(ctx, left(), budget);
        }
        if self.plan.fail_after.is_some() && !self.committed() {
            let e = self.plan.fail_after.take().expect("checked above");
            return self.fail(ctx, e);
        }
        // A checked path replaces the leg being walked where the player holds its place.
        if let Some((p, last)) = self.plan.pending.take() {
            if self.leg.is_some() && !self.body.held {
                self.plan.pending = Some((p, last));
            } else if let Err(p) = self.adopt(ctx, p, last)
                && last
            {
                // The player walked on past where the path joins its leg: join it again.
                let exhausted = self.trip.unreachable;
                self.join(ctx, p, exhausted);
            }
        }
        let Some(leg) = &mut self.leg else {
            // Still planning: stand still; the movement packet goes out as usual.
            self.trip.stats.standing_ticks += 1;
            self.release(ctx);
            return self.status;
        };
        leg.hurt |= ctx.hurt();
        // The fall allowed: the planned drop of the move under way (a dive into deep water
        // may be far deeper than `max_fall`), at least `max_fall`; an unplanned fall is caught.
        let planned = self.ctrl().map_or(0.0, |c| {
            let (s, r) = (&c.path().steps, c.reached());
            s.get(r + 1).map_or(0.0, |n| s[r].feet_y - n.feet_y)
        });
        let max_fall = self.pf.config().max_fall.max(planned);
        if fall > max_fall + FALL_MARGIN || self.in_hazard(ctx, &obs) {
            // Off the plan into danger: stop pushing on, avoid the move, plan again.
            let m = self.ctrl().and_then(Controller::current_move);
            log::debug!("pathfinder: hazard on move {m:?} (fell {fall:.2}), replanning");
            if let Some(m) = m {
                self.trip.banned.insert(m);
            }
            self.trip.stats.hazards += 1;
            self.leg = None;
            self.drop_plan();
            self.trip.replans += 1;
            self.release(ctx);
            if self.trip.replans > self.cfg.max_replans {
                return self.fail(ctx, FollowError::GaveUp);
            }
            return self.status;
        }
        // Watched on the ground and while swimming or climbing (a replan there starts from a
        // place the player holds); not in mid-air, and from the tick after the snapshot.
        if under_way
            && self.body.held
            && let Some(k) = self.path_broken(ctx)
        {
            // A block on the way ahead changed: plan again before running into it, from the
            // end of the move under way if the way still leads there, else from here.
            self.trip.world_replans += 1;
            let committed = self.committed();
            self.drop_plan();
            let c = self.ctrl().expect("under way");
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
                let c = self.ctrl().expect("under way");
                let (version, start) = (c.path().version, c.path().steps[k].pos);
                self.start_plan(ctx, version, start);
            } else {
                self.leg = None;
                self.release(ctx);
                return self.status;
            }
        }
        if self.hold.braking
            && obs.on_ground
            && !self.committed()
            && !self.hands.digging
            && self.hands.place_wait == 0
            && self
                .ctrl()
                .is_some_and(|c| c.progress() != Progress::Working)
        {
            // A moment to stop at: hold the player here; the way is planned again after it.
            self.hold.braked = true;
            self.leg = None;
            self.drop_plan();
            self.hold_brake(ctx, &obs);
            self.hands.let_go();
            return self.status;
        }
        let t_ctrl = Clock::now();
        let leg = self.leg.as_mut().expect("planned above");
        let ctrl = &mut leg.ctrl;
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
                if leg.provisional
                    || self.plan.stage.is_some()
                    || self.plan.trial.is_some()
                    || self.plan.pending.is_some() =>
            {
                // The end of a leg walked while planning: wait there for the plan.
                if self.plan.stage.is_none()
                    && self.plan.trial.is_none()
                    && self.plan.pending.is_none()
                {
                    // Nothing planned on from here (cannot happen): plan from here.
                    self.leg = None;
                }
                self.trip.stats.standing_ticks += 1;
                self.release(ctx);
                return self.status;
            }
            Progress::Arrived => {
                if self.trip.worked {
                    // The end may stand on the client's prediction of its own digs / places:
                    // wait for the server's answer, then check it kept them.
                    if ctx.predictions_pending() && leg.confirm_wait < MAX_CONFIRM_TICKS {
                        leg.confirm_wait += 1;
                        self.release(ctx);
                        return self.status;
                    }
                    if !ctrl.end_holds(&obs, &world_of(ctx)) {
                        log::debug!("pathfinder: the server undid a dig / place, replanning");
                        self.trip.worked = false;
                        self.leg = None;
                        self.trip.replans += 1;
                        self.release(ctx);
                        if self.trip.replans > self.cfg.max_replans {
                            return self.fail(ctx, FollowError::GaveUp);
                        }
                        return self.status;
                    }
                }
                if leg.hurt {
                    // Hurt on the way: the end may not be where it seems (knocked off, fell);
                    // check with a fresh plan from here before reporting arrival.
                    log::debug!("pathfinder: hurt during the leg, planning again");
                    self.leg = None;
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
                let (miss, centre_sees) = if !path.partial && (goal.needs_world() || leg.slid) {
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
                    && leg.settle_wait < MAX_REST_TICKS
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
                    leg.slid = true;
                    leg.settle_wait += 1;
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
                    && leg.settle < MAX_SETTLE_TICKS
                    && leg.settle_wait < MAX_REST_TICKS
                    && let Some(keys) = ctrl.centre_end(&obs, look, &world_of(ctx))
                {
                    // In sight from the end's centre, where the planner judged it: get there
                    // (key taps from rest) before reporting arrival. Only the taps count
                    // against their budget: on ice, coming to rest takes longer than a tap.
                    if keys == Keys::NONE {
                        leg.settle_wait += 1;
                    } else {
                        leg.settle += 1;
                        leg.settle_wait = 0;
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
                    self.trip.centre_missed = centre_sees;
                    self.leg = None;
                    self.trip.replans += 1;
                    self.release(ctx);
                    if self.trip.replans > self.cfg.max_replans {
                        return self.fail(ctx, FollowError::GaveUp);
                    }
                    return self.status;
                }
                if !path.partial {
                    self.release(ctx);
                    self.status = FollowStatus::Arrived;
                    return self.status;
                }
                if self.trip.unreachable {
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
                if d < self.trip.partial_best - 0.5 {
                    self.trip.partial_best = d;
                } else {
                    self.trip.replans += 1;
                }
                self.leg = None;
                self.release(ctx);
                if self.trip.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
                return self.status;
            }
            Progress::Stuck | Progress::OffPath => {
                // Pushed or hurt shortly before (knockback, an explosion, water, a piston):
                // the move may be fine; it is avoided only when it fails again.
                let excused = self
                    .trip
                    .last_push
                    .is_some_and(|t| self.ticks.wrapping_sub(t) <= PUSH_GRACE);
                if let Some(m) = ctrl.current_move() {
                    log::debug!(
                        "pathfinder: {:?} on move {m:?}{}, replanning",
                        ctrl.progress(),
                        if excused { " after a push" } else { "" }
                    );
                    let n = self.trip.fails.entry(m).or_insert(0);
                    *n += 1;
                    if !excused || *n >= 2 {
                        self.trip.banned.insert(m);
                    }
                }
                self.leg = None;
                self.drop_plan();
                if excused && self.trip.stats.pushed_replans < MAX_PUSHED_REPLANS {
                    self.trip.stats.pushed_replans += 1;
                } else {
                    self.trip.replans += 1;
                }
                self.release(ctx);
                if self.trip.replans > self.cfg.max_replans {
                    return self.fail(ctx, FollowError::GaveUp);
                }
                return self.status;
            }
            Progress::Moving | Progress::Working => {}
        }
        ctx.set_keys(cmd.keys);
        // Walking ticks have time to spare: free the last large search here, a part per tick.
        if under_way
            && self.plan.stage.is_none()
            && let Some(s) = &mut self.spent
            && s.free_part()
        {
            self.spent = None;
        }
        if let Some(d) = cmd.dig {
            // Broken twice already (counted by `watch_digs`) and wanted again: the server
            // keeps putting it back.
            if self
                .trip
                .undone
                .get(&d)
                .is_some_and(|&n| n >= MAX_WORK_TRIES)
            {
                return self.refused_work(ctx, "dig", d);
            }
            // A new dig (not one under way): the best tool first, the dig from the next tick
            // (the slot packet goes before this tick's movement packet, like a hotbar key).
            let held = ctx.left_button();
            let fresh = self.hands.dig_at != Some(d) || !held;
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
                self.hands.dig_at = None;
            } else if fresh && !held && self.hands.dig_rest > 0 {
                // A press now would start this block sooner after the last one than a held
                // button would: wait.
                self.hands.dig_at = None;
            } else {
                let on = ctx.targets(d);
                ctx.set_left_button(on || waiting);
                if on && self.hands.dig_at != Some(d) {
                    self.hands.dig_under_falling =
                        class_at(table(ctrl_version), &world_of(ctx), [d[0], d[1] + 1, d[2]])
                            .is_some_and(|c| c.has(flag::FALLING));
                }
                self.hands.dig_at = on.then_some(d);
                self.trip.worked |= on;
            }
            self.hands.digging = true;
        } else if self.hands.digging {
            ctx.set_left_button(false);
            self.hands.digging = false;
            self.hands.dig_at = None;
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
                        self.leg = None;
                        self.drop_plan();
                        self.trip.replans += 1;
                        self.release(ctx);
                        if self.trip.replans > self.cfg.max_replans {
                            return self.fail(ctx, FollowError::GaveUp);
                        }
                        return self.status;
                    }
                }
            } else if self.hands.place_wait > 0 {
                self.hands.place_wait -= 1;
            } else if self
                .trip
                .undone
                .get(&p.pos)
                .is_some_and(|&n| n >= MAX_WORK_TRIES)
            {
                // Sent twice already (this path or an earlier one), and the block is not there.
                return self.refused_work(ctx, "place", p.pos);
            } else if ctx.place_against(p.against, p.face()) {
                self.hands.place_wait = 10;
                self.trip.worked = true;
                *self.trip.undone.entry(p.pos).or_insert(0) += 1;
            }
        } else if let Some(b) = cmd.interact {
            // A second click would close the door again: wait for the server's answer.
            if self.hands.place_wait > 0 {
                self.hands.place_wait -= 1;
            } else if ctx.activate(b) {
                self.hands.place_wait = 20;
                self.trip.worked = true;
            }
        } else {
            self.hands.place_wait = 0;
        }
        self.status
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
pub(crate) mod sim_io;

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod tests;

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod safety_tests;

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod limit_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1"
))]
mod walk_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_3"
))]
mod blocks_26_3_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod air_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod commit_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod cost_bench;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod edge_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod ends_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod escape_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod jump_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod live_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod pause_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod review_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tools_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod trigger_tests;
