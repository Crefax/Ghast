//! Following a path from a `ghast_client::Behavior`: plan, follow, replan.
//!
//! One tick is [`Follower::phases`]: a list of phases that each decide one thing and may end the
//! tick. What the follower keeps from tick to tick is grouped by how long it lives, and each
//! group begins anew as a whole:
//! - [`Trip`]: what was counted and learned on the way to one goal;
//! - [`Leg`]: the path being walked, until it is dropped or another replaces it;
//! - [`Plan`]: the plan in progress and what is walked for it meanwhile;
//! - [`Hands`]: the dig, place or click under way;
//! - [`Hold`]: a pause or a brake, whatever the goal;
//! - [`Body`]: the player's fall and foothold, whatever it follows.
//!
//! The larger phases have files of their own: `planning` and `offer` (walking while planning),
//! `watch` (blocks that change on the way), `arrival` (the end of a leg) and `hands`.

mod arrival;
mod body;
mod config;
mod hands;
mod io;
mod live;
mod offer;
mod planning;
mod splice;
mod state;
mod watch;

use std::ops::ControlFlow;
use std::time::Duration;

use ghast_client::TickContext;
use ghast_physics::Keys;

use self::body::{Body, rest_is_safe, touches_hazard};
pub use self::config::{FollowConfig, FollowError, FollowStats, FollowStatus};
use self::hands::Hands;
pub(crate) use self::io::{Busy, Io, ToolCache};
use self::io::{Kit, world_of};
use self::planning::{Plan, columns_around};
use self::splice::{OFFER_DROP, plain_from, same_node, under_way};
use self::state::{Hold, Leg, Trip};
use self::watch::{WATCH_CELLS, snapshot};
use crate::class::table;
use crate::clock::Clock;
use crate::control::{Command, Controller, Progress};
use crate::goal::Goal;
use crate::moves::MoveKind;
use crate::physics::Observation;
use crate::plan::{Path, Pathfinder, Search};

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
    status: FollowStatus,
    /// What was counted and learned on the way to the goal.
    trip: Trip,
    /// The path being walked.
    leg: Option<Leg>,
    /// The plan in progress.
    plan: Plan,
    /// The dig, place or click under way.
    hands: Hands,
    /// Paused, or asked to brake.
    hold: Hold,
    /// Where the player is held or falls.
    body: Body,

    /// Ticks the current (or last) plan took.
    plan_ticks: u32,
    /// Whether the goal lay in loaded terrain when the current (or last) plan started.
    goal_loaded: Option<bool>,
    /// What the plans may use from the hotbar (read at each plan's start).
    kit: Kit,
    /// The last break-time table of the hotbar's tools.
    tools: ToolCache,
    /// A large finished search, freed on the next tick that walks (not in a planning tick).
    spent: Option<Box<Search>>,

    /// [`Follower::plans`].
    plans: u64,
    /// [`Follower::path_changes`].
    path_changes: u64,
    /// [`Follower::step`] calls (wrapping), but for the busy ones.
    ticks: u32,
    /// The last tick set the aim.
    aimed: bool,
    /// Time the controller took on the last tick that drove it (kept off the planning budget).
    ctrl_cost: Duration,
}

/// Server moves on one move before the follower avoids the move (an anticheat that sets the
/// player back on it every time would otherwise make it replan the same path forever).
const MAX_SETBACKS: u32 = 2;
/// Server moves while no move is followed (planning, or standing at a path's start) that count
/// as one replan.
const MAX_LOOSE_SETBACKS: u32 = 4;

/// How much further than [`crate::Config::max_fall`] the player may fall (a jump's rise
/// before a planned drop) before the safety guard ends the leg.
const FALL_MARGIN: f64 = 0.5;

/// Ticks after a push or a hurt within which a stuck or off-path move is not blamed on the
/// move.
const PUSH_GRACE: u32 = 40;
/// Replans after pushes per goal that do not count against the replan budget.
const MAX_PUSHED_REPLANS: u32 = 16;

/// What a phase of the tick ([`Follower::phases`]) decides: on to the next one, or the tick ends
/// with this status.
type Phase = ControlFlow<FollowStatus>;

impl Follower {
    /// A follower without a goal.
    #[must_use]
    pub fn new(pathfinder: Pathfinder, cfg: FollowConfig) -> Self {
        Follower {
            pf: pathfinder,
            cfg,
            goal: None,
            status: FollowStatus::Idle,
            trip: Trip::default(),
            leg: None,
            plan: Plan::default(),
            hands: Hands::default(),
            hold: Hold::default(),
            body: Body::default(),
            plan_ticks: 0,
            goal_loaded: None,
            kit: Kit::default(),
            tools: ToolCache::default(),
            spent: None,
            plans: 0,
            path_changes: 0,
            ticks: 0,
            aimed: false,
            ctrl_cost: Duration::ZERO,
        }
    }

    /// One tick: plans when needed, then aims and sets the keys (and digs / places). Returns
    /// the status after this tick.
    pub fn tick(&mut self, ctx: &mut TickContext<'_>) -> FollowStatus {
        self.step(ctx)
    }

    /// [`Follower::tick`] over any [`Io`].
    pub(crate) fn step<I: Io + ?Sized>(&mut self, ctx: &mut I) -> FollowStatus {
        let status = match self.phases(ctx) {
            ControlFlow::Break(status) => status,
            ControlFlow::Continue(()) => self.status,
        };
        #[cfg(test)]
        ctx.stepped(self, status);
        status
    }

    /// The phases of a tick, in the order they decide and act; each may end the tick.
    ///
    /// Each phase of a walking tick is called from here only and inlined: as calls they cost some
    /// 230 instructions a tick (0.2 % on 1.8.9). [`Follower::arrived`] and
    /// [`Follower::move_failed`], which end a leg, are plain calls.
    #[inline]
    fn phases<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        self.idle(ctx)?;
        self.watch_client(ctx);
        let start = Clock::now();
        self.interrupted(ctx)?;
        self.moved_by_server(ctx)?;

        let obs = ctx.observation();
        let fall = self.body.track(ctx, &obs);
        // Whether a leg was under way before this tick's planning: one taken over below starts
        // without a fall, and its blocks are as they were a moment ago.
        let walking = self.leg.is_some();
        self.held_by_brake(ctx, &obs)?;

        self.start_planning(ctx, &obs)?;
        self.go_on_planning(ctx, start)?;
        self.take_over_leg(ctx)?;

        self.in_danger(ctx, &obs, if walking { fall } else { 0.0 })?;
        if walking {
            self.way_changed(ctx)?;
        }
        self.brake(ctx, &obs)?;
        self.door_answer(ctx)?;

        let (cmd, look) = self.steer(ctx, &obs);
        self.watch_door();
        let ctrl = self.ctrl().expect("a leg is walked");
        let version = ctrl.path().version;
        match ctrl.progress() {
            Progress::Moving | Progress::Working => {}
            Progress::Arrived => return self.arrived(ctx, &obs, look),
            Progress::Stuck | Progress::OffPath => return self.move_failed(ctx),
        }
        ctx.set_keys(cmd.keys);
        if walking && self.plan.stage.is_none() {
            // Walking ticks have time to spare.
            self.free_spent();
        }
        self.dig(ctx, cmd.dig, version)?;
        self.place_or_click(ctx, cmd.place, cmd.interact, version)
    }
}

// The phases, in the order of the tick.
impl Follower {
    /// Phase: paused, or no goal to follow.
    #[inline(always)]
    fn idle<I: Io + ?Sized>(&mut self, ctx: &I) -> Phase {
        let following = self.goal.is_some() && matches!(self.status, FollowStatus::Moving);
        if following && !self.hold.paused {
            return ControlFlow::Continue(());
        }
        if following && (ctx.is_dead() || ctx.respawned()) {
            // The controls belong to someone else: nothing is released.
            self.status = FollowStatus::Failed(FollowError::Interrupted);
        }
        self.free_spent();
        ControlFlow::Break(self.status)
    }

    /// Notes what happened to the player and its digs since the last tick.
    #[inline(always)]
    fn watch_client<I: Io + ?Sized>(&mut self, ctx: &I) {
        self.ticks = self.ticks.wrapping_add(1);
        self.watch_digs(ctx);
        if ctx.pushed() || ctx.hurt() {
            self.trip.last_push = Some(self.ticks);
        }
    }

    /// Phase: dead, or kept from walking.
    #[inline(always)]
    fn interrupted<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        if ctx.is_dead() || ctx.respawned() {
            // The goal was set in this life and dimension: never walk on to its coordinates
            // in another one.
            return ControlFlow::Break(self.fail(ctx, FollowError::Interrupted));
        }
        let Some(busy) = ctx.busy() else {
            self.trip.busy_ticks = 0;
            return ControlFlow::Continue(());
        };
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
            self.lose_place();
        }
        let limit = self.cfg.max_busy_ticks;
        if limit.is_some_and(|m| self.trip.busy_ticks > m) {
            return ControlFlow::Break(self.fail(ctx, FollowError::Busy));
        }
        ControlFlow::Break(self.status)
    }

    /// Phase: a teleport or an anticheat's setback; the way is planned again from there.
    #[inline(always)]
    fn moved_by_server<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        if ctx.moved_by_server() {
            // Perhaps back in front of a door the server kept shut.
            self.trip
                .clicks
                .values_mut()
                .for_each(|c| c.through = false);
            let counted = self.count_setback(ctx.observation().pos);
            self.lose_place();
            if counted && let Err(e) = self.count_replan() {
                return ControlFlow::Break(self.fail(ctx, e));
            }
        }
        ControlFlow::Continue(())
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

    /// The player is somewhere else than its own movement took it.
    fn lose_place(&mut self) {
        self.leg = None;
        self.drop_plan();
        self.body.forget_fall();
    }

    /// Phase: the brake holds the player.
    #[inline(always)]
    fn held_by_brake<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation) -> Phase {
        if self.hold.braking && !self.hold.braked && self.leg.is_none() && obs.on_ground {
            // Standing for a plan: stop planning too.
            self.hold.braked = true;
            self.drop_plan();
        }
        if self.hold.braked {
            self.hold_brake(ctx, obs);
            return ControlFlow::Break(self.status);
        }
        ControlFlow::Continue(())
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

    /// Phase: a checked path replaces the leg being walked where the player holds its place;
    /// without any, the player stands still.
    #[inline(always)]
    fn take_over_leg<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        if (self.leg.is_none() || self.body.held)
            && let Some((p, last)) = self.plan.pending.take()
            && let Err(p) = self.adopt(ctx, p, last)
            && last
        {
            // The player walked on past where the path joins its leg: join it again.
            let exhausted = self.trip.unreachable;
            self.join(ctx, p, exhausted);
        }
        if self.leg.is_none() {
            return self.stand(ctx);
        }
        ControlFlow::Continue(())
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
        let around = match path.steps.last() {
            Some(end) if last && path.partial => columns_around(&world_of(ctx), end.pos),
            _ => 0,
        };
        let drops = path
            .steps
            .windows(2)
            .any(|w| w[0].feet_y - w[1].feet_y > 1.0 + 1e-6);
        let c = Controller::new(path, self.cfg.controller.clone())
            .with_dig_ticks(self.kit.dig.clone())
            .with_use_wait(self.trip.use_wait);
        self.leg = Some(Leg {
            fall_limit: if drops {
                f64::INFINITY
            } else {
                f64::NEG_INFINITY
            },
            border: None,
            watch: snapshot(&c, &world_of(ctx)),
            ctrl: c,
            recheck: self.plan_ticks > 1,
            provisional: !last,
            around,
            waited: 0,
            judged: false,
            escaping,
            hurt: false,
            confirm_wait: 0,
            settle: 0,
            settle_wait: 0,
            turns: None,
            tap: None,
            slid: false,
        });
        self.path_changes += 1;
        if last {
            self.trip.centre_missed = false;
            self.drop_plan();
        }
        Ok(())
    }

    /// Still planning: the player stands still; the movement packet goes out as usual.
    fn stand<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        self.trip.stats.standing_ticks += 1;
        self.release(ctx);
        ControlFlow::Break(self.status)
    }

    /// Phase: off the plan into danger (a `fall` too deep, lava, a hazard block): stop pushing
    /// on, avoid the move, plan again.
    #[inline(always)]
    fn in_danger<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation, fall: f64) -> Phase {
        let leg = self.leg.as_mut().expect("a leg is walked");
        leg.hurt |= ctx.hurt();
        // The fall allowed: the planned drop of the move under way (a dive into deep water
        // may be far deeper than `max_fall`), at least `max_fall`; an unplanned fall is caught.
        let (steps, r) = (&leg.ctrl.path().steps, leg.ctrl.reached());
        let planned = steps.get(r + 1).map_or(0.0, |n| steps[r].feet_y - n.feet_y);
        let max_fall = self.pf.config().max_fall.max(planned);
        if fall <= max_fall + FALL_MARGIN && !leg.in_hazard(ctx, obs) {
            return ControlFlow::Continue(());
        }
        let m = leg.ctrl.current_move();
        log::debug!("pathfinder: hazard on move {m:?} (fell {fall:.2}), replanning");
        if let Some(m) = m {
            self.trip.banned.insert(m);
        }
        self.trip.stats.hazards += 1;
        ControlFlow::Break(self.replan(ctx, true))
    }

    /// Phase: asked to brake, at a moment to stop at: the player is held here; the way is
    /// planned again after it.
    #[inline(always)]
    fn brake<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation) -> Phase {
        if self.hold.braking
            && obs.on_ground
            && !self.committed()
            && !self.hands.digging
            && self.hands.place_wait == 0
            && self
                .ctrl()
                .is_some_and(|c| c.progress() != Progress::Working)
        {
            self.hold.braked = true;
            self.leg = None;
            self.drop_plan();
            self.hold_brake(ctx, obs);
            self.hands.let_go();
            return ControlFlow::Break(self.status);
        }
        ControlFlow::Continue(())
    }

    /// Phase: the controller's aim and keys for this tick, and the look they are meant for.
    #[inline(always)]
    fn steer<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation) -> (Command, (f32, f32)) {
        let start = Clock::now();
        let ctrl = &mut self.leg.as_mut().expect("a leg is walked").ctrl;
        #[cfg(ghast_modern)]
        if let Some(p) = ctx.modern_player() {
            ctrl.set_modern_player(p);
        }
        ctx.legacy_live(ctrl.live_mut());
        ctrl.set_using_item(ctx.using_item());
        let (yaw, pitch) = ctrl.aim(obs, &world_of(ctx));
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
            let mut cmd = ctrl.keys(obs, (yaw, look.1), &world_of(ctx));
            cmd.keys = ctrl.steer_keys(obs, cmd.keys, look, &world_of(ctx));
            ctrl.pressed(obs, look, cmd.keys, &world_of(ctx));
            cmd
        } else {
            ctrl.keys(obs, look, &world_of(ctx))
        };
        self.ctrl_cost = start.elapsed();
        (cmd, look)
    }

    /// Phase: the controller is stuck or off its path: the move is avoided and the way planned
    /// again.
    fn move_failed<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        // Pushed or hurt shortly before (knockback, an explosion, water, a piston):
        // the move may be fine; it is avoided only when it fails again.
        let last_push = self.trip.last_push;
        let excused = last_push.is_some_and(|t| self.ticks.wrapping_sub(t) <= PUSH_GRACE);
        // Waited out once (a shield held for good): not again at every jump tried instead.
        self.trip.use_wait = self.ctrl().map_or(0, Controller::use_wait);
        let ctrl = self.ctrl().expect("a leg is walked");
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
        let pushed = excused && self.trip.stats.pushed_replans < MAX_PUSHED_REPLANS;
        self.trip.stats.pushed_replans += u32::from(pushed);
        ControlFlow::Break(self.replan(ctx, !pushed))
    }
}

// Giving up and starting over.
impl Follower {
    /// Gives up the leg and any plan in progress: the way is planned again, from where the
    /// player is by then. `counted` against [`FollowConfig::max_replans`]; beyond them the goal
    /// fails.
    fn replan<I: Io + ?Sized>(&mut self, ctx: &mut I, counted: bool) -> FollowStatus {
        self.drop_plan();
        self.replan_from_end(ctx, counted)
    }

    /// [`Follower::replan`] at the end of a path. No plan is in progress there, but the next
    /// leg's may have failed already while the player finished its last move
    /// ([`Plan::fail_after`]): that failure stays, and ends the goal on the next tick.
    fn replan_from_end<I: Io + ?Sized>(&mut self, ctx: &mut I, counted: bool) -> FollowStatus {
        self.leg = None;
        self.release(ctx);
        if counted && let Err(e) = self.count_replan() {
            return self.fail(ctx, e);
        }
        self.status
    }

    /// Counts a replan against [`FollowConfig::max_replans`].
    fn count_replan(&mut self) -> Result<(), FollowError> {
        self.trip.replans += 1;
        if self.trip.replans > self.cfg.max_replans {
            return Err(FollowError::GaveUp);
        }
        Ok(())
    }

    fn fail<I: Io + ?Sized>(&mut self, ctx: &mut I, e: FollowError) -> FollowStatus {
        self.leg = None;
        self.drop_plan();
        self.status = FollowStatus::Failed(e);
        self.release(ctx);
        self.status
    }

    /// Lets go of the keys, and of the left button: not of one somebody else holds while the
    /// path leaves the hands alone ([`crate::Config::doors`]).
    fn release<I: Io + ?Sized>(&mut self, ctx: &mut I) {
        ctx.set_keys(Keys::NONE);
        let cfg = self.pf.config();
        let hands = cfg.doors || cfg.dig.is_some() || cfg.place.is_some();
        if self.hands.digging || (hands && ctx.left_button()) {
            ctx.set_left_button(false);
        }
        self.hands.digging = false;
    }

    /// Drops the plan in progress and everything walked or checked for it.
    fn drop_plan(&mut self) {
        self.plan = Plan::default();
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

    /// The controller of the leg being walked.
    fn ctrl(&self) -> Option<&Controller> {
        self.leg.as_ref().map(|leg| &leg.ctrl)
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
}

// What the behaviour asks for and sees.
impl Follower {
    /// Sets a new goal (planned on the next [`Follower::tick`]). A move under way that cannot
    /// be broken off safely (a gap jump, a deep drop, a jump up, any move while the player is
    /// in the air) is finished first: the new goal is planned from its end meanwhile.
    pub fn goto(&mut self, goal: Goal) {
        let keep = self.committed();
        self.set_goal(goal, keep);
        // A block the old goal's dig broke, seen only now, is no try of the new goal (a retarget
        // keeps the tries, and so this).
        self.hands.dig_at = None;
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
mod border_tests;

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

#[cfg(all(test, feature = "v1_8", feature = "v1_16_5", feature = "v26_4"))]
mod door_tests;

#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
mod hands_tests;

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod ice_tests;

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
mod load_tests;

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

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod use_tests;
