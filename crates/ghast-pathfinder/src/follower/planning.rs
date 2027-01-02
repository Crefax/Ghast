//! Planning while the game goes on: a plan's stages and what is walked for it meanwhile.

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::time::Duration;

#[cfg(doc)]
use super::FollowConfig;
use super::io::{Io, world_of};
use super::live::{new_sim, with_player};
use super::splice::{same_node, splice, under_way};
use super::state::Move;
use super::{FollowError, Follower, Phase};
use crate::Version;
use crate::clock::Clock;
use crate::control::Progress;
use crate::goal::Goal;
use crate::moves::MoveKind;
use crate::physics::Observation;
use crate::plan::{Budget, Path, Pathfinder, PlanError, Search, at_frontier};
use crate::sim::{SimOutcome, Simulation};
use crate::world::BlockSource;

/// Most ticks a new plan waits for the player to land (a long fall, levitation, a boost) and for
/// the terrain round it to load (a far teleport).
const MAX_AIR_WAIT: u32 = 100;
/// Searches of at least this many nodes are freed on a later tick ([`Follower::spent`]).
pub(super) const SPENT_NODES: usize = 20_000;
/// Plans per goal and replan: the first one and two repairs after failed simulations.
const VERIFY_ATTEMPTS: u32 = 3;
/// Moves left on a partial path at which the follower plans the next leg from its end.
const PREPLAN_AT: usize = 8;
/// Time of a tick's planning budget kept back for the overrun of a search slice and the offer
/// of a part of the way after it (see [`Follower::propose`]).
const SLICE_RESERVE: Duration = Duration::from_micros(250);
/// Ticks between two plans at the edge of the loaded terrain while nothing loads there; each
/// counts against [`FollowConfig::max_replans`] (the default 8: 4.5 seconds in all).
const EDGE_TICKS: u32 = 10;
/// Steps of a finished path a join search may lead onto ([`Follower::join`]).
const JOIN_NODES: usize = 48;

/// The plan in progress and everything walked or checked for it. Dropped as a whole
/// ([`Follower::drop_plan`]).
#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    /// What is being worked on, spread over ticks; `None`: no plan in progress.
    pub(super) stage: Option<Stage>,
    /// The feet blocks of the way the running search expected after its last slice
    /// ([`Search::provisional`]): to the node it expands next, and to the node closest to the
    /// goal.
    pub(super) expected: Vec<[i32; 3]>,
    pub(super) expected_closest: Vec<[i32; 3]>,
    /// The check of a leg to walk while the search goes on (see [`Follower::propose`]).
    pub(super) trial: Option<Box<Simulation>>,
    /// Moves a trial failed in the simulation for the running search (not offered again).
    pub(super) trial_bans: HashSet<Move>,
    /// A checked path waiting for the player to stand, swim or climb to replace the leg being
    /// walked, and whether it is the plan's final path (else a trial leg).
    pub(super) pending: Option<(Path, bool)>,
    /// Plan on from this step of the leg being walked (on the next tick).
    pub(super) anchor: Option<usize>,
    /// The plan failed while the player was on a move it has to finish
    /// ([`Follower::committed`]): the failure is reported once that move is done.
    pub(super) fail_after: Option<FollowError>,
}

/// The stages of a plan: the search, then the simulated check.
#[derive(Clone, Debug)]
pub(super) enum Stage {
    Search(Searching),
    Found(Found),
    Verify(Verifying),
}

#[derive(Clone, Debug)]
pub(super) struct Searching {
    search: Box<Search>,
    /// Moves the verification failed (on top of the trip's bans).
    bans: HashSet<Move>,
    attempt: u32,
    /// The previous attempt's path (followed if a later search fails) and whether its search
    /// was exhausted.
    last: Option<(Path, bool)>,
    /// A search for the way from the leg's end onto this finished path (and whether its search
    /// was exhausted), which went another way than the leg.
    join: Option<Box<(Path, bool)>>,
}

/// The search's path, to be joined onto the leg being walked and checked.
#[derive(Clone, Debug)]
pub(super) struct Found {
    path: Path,
    bans: HashSet<Move>,
    attempt: u32,
    /// The search of the path was exhausted.
    exhausted: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Verifying {
    sim: Box<Simulation>,
    bans: HashSet<Move>,
    attempt: u32,
    /// The search of the path was exhausted.
    exhausted: bool,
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
    /// No way on from the leg's end until more terrain loads ([`Follower::at_edge`]).
    NoWayYet,
}

/// What a stage's slice comes to: on to the next stage in this tick, or what [`Follower::work`]
/// returns.
type Share = ControlFlow<Result<Work, PlanError>>;

/// `way`, which leads onto a step of `target`, and `target` from there on (`None`: it does not
/// lead there).
fn lead_onto(mut way: Path, target: &Path) -> Option<Path> {
    if way.partial {
        return None;
    }
    let end = way.steps.last().expect("non-empty path");
    let i = target.steps.iter().rposition(|s| same_node(s, end))?;
    way.steps.extend_from_slice(&target.steps[i + 1..]);
    way.cost += target.cost;
    way.partial = target.partial;
    Some(way)
}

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

/// The loaded ones of the eight chunk columns round the column of `p`, a bit each.
pub(super) fn columns_around<W: BlockSource + ?Sized>(world: &W, p: [i32; 3]) -> u8 {
    let (cx, cz) = (p[0] >> 4, p[2] >> 4);
    let mut out = 0;
    for (dx, dz) in [
        (-1, -1),
        (-1, 0),
        (-1, 1),
        (0, -1),
        (0, 1),
        (1, -1),
        (1, 0),
        (1, 1),
    ] {
        out = out << 1 | u8::from(world.is_column_loaded(cx + dx, cz + dz));
    }
    out
}

/// Whether a simulation step is worth starting with `left` of this tick's planning time
/// (`budget`): its first tick always runs, so not when that tick, expected to cost as much as
/// the simulation's last one, would overrun what is left, unless at least half the budget is
/// left (a tick dearer than that has to run some time; a later tick of the plan has no more).
pub(super) fn fits(sim: &Simulation, left: Option<Duration>, budget: Option<Duration>) -> bool {
    let Some(left) = left else {
        return true;
    };
    !left.is_zero() && (left >= sim.tick_cost() || budget.is_some_and(|b| left * 2 >= b))
}

impl Follower {
    /// Phase: without a plan, starts one: from the end of the leg being walked, or from where
    /// the player stands.
    #[inline(always)]
    pub(super) fn start_planning<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        obs: &Observation,
    ) -> Phase {
        if self.plan.stage.is_some()
            || self.plan.pending.is_some()
            || self.plan.fail_after.is_some()
        {
            return ControlFlow::Continue(());
        }
        if let Some(leg) = &self.leg {
            let path = leg.ctrl.path();
            let version = path.version;
            if let Some(k) = self.plan.anchor.take() {
                // Plan on from the end of the leg (a retarget).
                let start = path.steps[k.min(path.steps.len() - 1)].pos;
                self.start_plan(ctx, version, start);
            } else if let Err(e) = self.preplan(ctx, obs) {
                return ControlFlow::Break(self.fail(ctx, e));
            }
            return ControlFlow::Continue(());
        }
        let Some(version) = ctx.version() else {
            return ControlFlow::Break(self.fail(ctx, FollowError::UnsupportedVersion));
        };
        let start = Pathfinder::start_block_in(version, &world_of(ctx), obs.pos);
        // Teleported out of view: the position comes first, the chunks later (from 26.x on the
        // client ticks there meanwhile, `on_ground` still what it was).
        let unloaded = !ctx.world().is_column_loaded(start[0] >> 4, start[2] >> 4);
        if (!self.body.held || unloaded) && self.trip.air_wait < MAX_AIR_WAIT {
            // In the air (fell, knocked back, set back): a plan from here would start
            // as if standing in a block the player only passes through. Wait for the
            // landing (or water, a ladder).
            self.trip.air_wait += 1;
            self.release(ctx);
            return ControlFlow::Break(self.status);
        }
        self.trip.air_wait = 0;
        self.start_plan(ctx, version, start);
        ControlFlow::Continue(())
    }

    /// Phase: this tick's share of the plan in progress and of the check of a leg offered
    /// meanwhile. `start`: when the tick began.
    #[inline(always)]
    pub(super) fn go_on_planning<I: Io + ?Sized>(&mut self, ctx: &mut I, start: Clock) -> Phase {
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
            let time = self.cfg.budget.time;
            let budget = time.map(|b| b.saturating_sub(ctrl_cost + reserve));
            let left = || budget.map(|b| b.saturating_sub(start.elapsed()));
            self.trial_step(ctx, left(), budget);
            if self.plan.stage.is_some() {
                match self.work(ctx, left(), budget) {
                    Ok(Work::Busy) => {}
                    Ok(Work::Ready(p)) => {
                        self.plan.trial = None;
                        self.plan.pending = Some((p, true));
                    }
                    Ok(Work::Diverged(p, exhausted)) => self.join(ctx, p, exhausted),
                    Ok(Work::NoWayYet) => self.drop_plan(),
                    // Mid-jump (or in the air): the move is finished first.
                    Err(e) if self.committed() => {
                        self.plan.stage = None;
                        self.plan.fail_after = Some(self.plan_failed(e));
                    }
                    Err(e) => {
                        let e = self.plan_failed(e);
                        return ControlFlow::Break(self.fail(ctx, e));
                    }
                }
            }
            // A leg offered this tick.
            self.trial_step(ctx, left(), budget);
        }
        if let Some(e) = self.plan.fail_after
            && !self.committed()
        {
            return ControlFlow::Break(self.fail(ctx, e));
        }
        ControlFlow::Continue(())
    }

    /// Whether the player may walk while a plan is in progress.
    pub(super) fn walking_allowed(&self) -> bool {
        self.cfg.walk_while_planning && self.cfg.verify
    }

    /// Starts a plan from feet block `start` (the player's, or the end of the leg it walks).
    pub(super) fn start_plan<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        version: Version,
        start: [i32; 3],
    ) {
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
        if join.is_none() && self.leg.is_none() {
            // A plan from where the player stands (not from the end of a leg it still walks):
            // its goal test at the start is the arrival's (from the real feet).
            search = search.with_start_feet(ctx.observation().pos);
        }
        self.plan = Plan {
            stage: Some(Stage::Search(Searching {
                search: Box::new(search),
                bans: HashSet::new(),
                attempt: 0,
                last: None,
                join,
            })),
            ..Plan::default()
        };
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

    /// The finished `path` (its search exhausted or not) goes another way than the leg being
    /// walked: the leg ends after the move under way, and a small search looks for the way
    /// from there onto the path (the player walks on meanwhile). A path too long for that is
    /// planned anew from there.
    pub(super) fn join<I: Io + ?Sized>(&mut self, ctx: &I, path: Path, exhausted: bool) {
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

    /// Plans the next leg of a partial path (the goal beyond the loaded terrain, or the node
    /// budget) from its end while the player walks its last moves, so it walks on without
    /// stopping there. Counted like a plan at the leg's end ([`Follower::judge_end`]). Not from
    /// the edge of the loaded terrain while nothing more has loaded there: the way on from it is
    /// not known before.
    fn preplan<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> Result<(), FollowError> {
        let Some(leg) = &self.leg else {
            return Ok(());
        };
        if leg.waited > 0 {
            return self.ask_at_edge(ctx, obs);
        }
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
        if self.at_edge(ctx) && columns_around(&world_of(ctx), end) == leg.around {
            return Ok(());
        }
        self.judge_end()?;
        self.plan_from_end(ctx);
        Ok(())
    }

    /// While the player waits at the edge of the loaded terrain: a new plan at once when a chunk
    /// column round it has loaded, else every [`EDGE_TICKS`]; those count as replans, so the wait
    /// ends with them.
    fn ask_at_edge<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        obs: &Observation,
    ) -> Result<(), FollowError> {
        let leg = self.leg.as_mut().expect("a leg is walked");
        let end = leg.ctrl.path().steps.last().expect("non-empty path").pos;
        let here = Pathfinder::start_block(obs.pos);
        if [here[0], here[2]] != [end[0], end[2]] {
            // Pushed away: planned from there.
            self.leg = None;
            return Ok(());
        }
        let due = leg.waited.is_multiple_of(EDGE_TICKS);
        leg.waited += 1;
        let loaded = columns_around(&world_of(ctx), end) != leg.around;
        if due {
            self.count_replan()?;
        }
        if due || loaded {
            self.plan_from_end(ctx);
        }
        Ok(())
    }

    /// Starts a plan from the end of the leg.
    fn plan_from_end<I: Io + ?Sized>(&mut self, ctx: &I) {
        let leg = self.leg.as_mut().expect("a leg is walked");
        let path = leg.ctrl.path();
        let (version, end) = (path.version, path.steps.last().expect("non-empty path").pos);
        leg.around = columns_around(&world_of(ctx), end);
        self.start_plan(ctx, version, end);
    }

    /// Whether the leg ends at the edge of the loaded terrain as it is now, with the goal beyond
    /// it: the way goes on there once more has loaded.
    pub(super) fn at_edge<I: Io + ?Sized>(&self, ctx: &I) -> bool {
        self.goal_loaded == Some(false)
            && self.leg.as_ref().is_some_and(|leg| {
                let path = leg.ctrl.path();
                !leg.provisional
                    && path.partial
                    && path
                        .steps
                        .last()
                        .is_some_and(|end| at_frontier(&world_of(ctx), end.pos))
            })
    }

    /// Counts the end of the leg, a partial path, against the replan budget, once, unless it is
    /// closer to the goal than any partial path's before.
    pub(super) fn judge_end(&mut self) -> Result<(), FollowError> {
        let leg = self.leg.as_mut().expect("a leg is walked");
        let goal = self.goal.as_ref().expect("following without a goal");
        let end = leg.ctrl.path().steps.last().expect("non-empty path");
        if std::mem::replace(&mut leg.judged, true) || self.trip.closer(goal.distance(end.pos)) {
            return Ok(());
        }
        self.count_replan()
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
            let Some(stage) = self.plan.stage.take() else {
                return Ok(Work::Busy);
            };
            let left = time.map(|t| t.saturating_sub(t0.elapsed()));
            let share = match stage {
                Stage::Search(s) => self.search(ctx, s, left),
                Stage::Found(f) => self.found(ctx, f),
                Stage::Verify(v) if !first && !fits(&v.sim, left, budget) => {
                    self.put_off(Stage::Verify(v))
                }
                Stage::Verify(v) => self.verify(ctx, v, left),
            };
            if let ControlFlow::Break(work) = share {
                return work;
            }
        }
    }

    /// Goes on with `stage` next tick.
    fn put_off(&mut self, stage: Stage) -> Share {
        self.plan.stage = Some(stage);
        ControlFlow::Break(Ok(Work::Busy))
    }

    /// A slice of the search.
    fn search<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        mut s: Searching,
        left: Option<Duration>,
    ) -> Share {
        let slice = Budget {
            nodes: self.cfg.budget.nodes,
            time: left,
        };
        let Some(result) = s.search.step(&world_of(ctx), slice) else {
            // (Waiting for terrain at the leg's end, or on the way to do so, it stays there.)
            if self.walking_allowed() && !self.at_edge(ctx) {
                self.propose(ctx, &s.search);
            }
            return self.put_off(Stage::Search(s));
        };
        let exhausted = s.search.exhausted();
        let from = s.search.from();
        let result = match result {
            // Nowhere to go, but the terrain beyond the start is not loaded: stay and wait.
            Err(PlanError::NoPath)
                if s.last.is_none()
                    && self.goal_loaded == Some(false)
                    && at_frontier(&world_of(ctx), from) =>
            {
                s.search.start_alone().ok_or(PlanError::NoPath)
            }
            result => result,
        };
        self.trip.stats.expanded += s.search.expanded() as u64;
        // Freed on a later tick (a large search takes milliseconds to free).
        if s.search.expanded() >= SPENT_NODES {
            self.spent = Some(s.search);
        }
        if let Some(join) = s.join {
            // The way from the leg's end onto the finished path, then that path.
            let (target, exhausted) = *join;
            match result.ok().and_then(|way| lead_onto(way, &target)) {
                Some(path) => {
                    self.plan.stage = Some(Stage::Found(Found {
                        path,
                        bans: HashSet::new(),
                        attempt: 0,
                        exhausted,
                    }));
                }
                // No way onto it nearby: plan anew from the leg's end.
                None => self.start_plan(ctx, target.version, from),
            }
            return ControlFlow::Continue(());
        }
        let path = match (result, s.last) {
            // A repair failed: follow the previous path after all.
            (Err(_), Some((before, exhausted))) => {
                return ControlFlow::Break(Ok(Work::Ready(self.ready(before, exhausted))));
            }
            // A repair that no longer reaches the goal: the path before it, which does, after all.
            (Ok(path), Some((before, exhausted))) if path.partial && !before.partial => {
                return ControlFlow::Break(Ok(Work::Ready(self.ready(before, exhausted))));
            }
            (Err(e), None) => return ControlFlow::Break(Err(e)),
            (Ok(path), _) => path,
        };
        if path.partial && self.at_edge(ctx) && !self.leads_on(&path) {
            return ControlFlow::Break(Ok(Work::NoWayYet));
        }
        if self.capped_without_progress(&path) {
            log::debug!("pathfinder: the node budget ran out again with nothing closer, giving up");
            return ControlFlow::Break(Err(PlanError::NoPath));
        }
        self.plan.stage = Some(Stage::Found(Found {
            path,
            bans: s.bans,
            attempt: s.attempt,
            exhausted,
        }));
        ControlFlow::Continue(())
    }

    /// Joins the path onto the leg being walked (from a place the player holds, so the check
    /// starts where the follower will).
    fn found<I: Io + ?Sized>(&mut self, ctx: &I, mut f: Found) -> Share {
        if let Some(c) = self.ctrl() {
            if !self.body.held {
                return self.put_off(Stage::Found(f));
            }
            f.path = match splice(c.path(), c.reached(), &f.path, under_way(c)) {
                Some(path) => path,
                None => return ControlFlow::Break(Ok(Work::Diverged(f.path, f.exhausted))),
            };
        }
        if !self.cfg.verify {
            return ControlFlow::Break(Ok(Work::Ready(self.ready(f.path, f.exhausted))));
        }
        let sim = new_sim(ctx, &f.path, &self.cfg.controller);
        self.plan.stage = Some(Stage::Verify(Verifying {
            sim: Box::new(sim),
            bans: f.bans,
            attempt: f.attempt,
            exhausted: f.exhausted,
        }));
        ControlFlow::Continue(())
    }

    /// A slice of the simulated check; a path that fails it is planned again around the move it
    /// failed on, [`VERIFY_ATTEMPTS`] times in all.
    fn verify<I: Io + ?Sized>(
        &mut self,
        ctx: &I,
        mut v: Verifying,
        left: Option<Duration>,
    ) -> Share {
        let Some((outcome, reached)) = v
            .sim
            .step(&world_of(ctx), self.cfg.verify_ticks, left)
            .map(|r| (r.outcome, r.reached))
        else {
            if self.walking_allowed() {
                self.propose_checked(ctx, &v.sim);
            }
            return self.put_off(Stage::Verify(v));
        };
        let path = v.sim.path().clone();
        if outcome == SimOutcome::Arrived {
            return ControlFlow::Break(Ok(Work::Ready(self.ready(path, v.exhausted))));
        }
        let k = (reached + 1).min(path.steps.len() - 1);
        let m = (path.steps[k.saturating_sub(1)].pos, path.steps[k].pos);
        log::debug!("pathfinder: simulation {outcome:?} on move {m:?}");
        if k == 0 || v.attempt + 1 >= VERIFY_ATTEMPTS || !v.bans.insert(m) {
            return ControlFlow::Break(Ok(Work::Ready(self.ready(path, v.exhausted))));
        }
        let goal = self.goal.clone().expect("planning without a goal");
        let mut all = self.trip.banned.clone();
        all.extend(v.bans.iter().copied());
        let search = with_player(
            ctx,
            self.pf.search(path.version, path.steps[0].pos, goal, all),
            &self.kit,
        );
        self.plan.expected.clear();
        self.plan.expected_closest.clear();
        self.plan.stage = Some(Stage::Search(Searching {
            search: Box::new(search),
            bans: v.bans,
            attempt: v.attempt + 1,
            last: Some((path, v.exhausted)),
            join: None,
        }));
        ControlFlow::Continue(())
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

    /// Whether `path`, planned from the leg's end, ends closer to the goal than the leg.
    fn leads_on(&self, path: &Path) -> bool {
        let goal = self.goal.as_ref().expect("planning without a goal");
        let distance = |p: &Path| {
            p.steps
                .last()
                .map_or(f64::INFINITY, |s| goal.distance(s.pos))
        };
        let leg = self.ctrl().map_or(f64::INFINITY, |c| distance(c.path()));
        distance(path) < leg - 0.5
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

    /// Frees a part of the last large search (an unreachable goal's), if there is one.
    pub(super) fn free_spent(&mut self) {
        if let Some(s) = &mut self.spent
            && s.free_part()
        {
            self.spent = None;
        }
    }
}
