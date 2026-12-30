//! The end of the leg being walked: whether the player has arrived, and what else ends there.

use std::ops::ControlFlow;

use ghast_physics::Keys;

use super::body::{REST_SPEED, ceiling_crouches, standing_fits};
use super::io::{Io, world_of};
use super::state::Leg;
use super::{FollowError, FollowStatus, Follower, Phase};
use crate::Version;
use crate::class::table;
use crate::control::{Controller, TurnedTap, wrap};
use crate::goal::Goal;
use crate::moves::NodeKind;
use crate::physics::Observation;
use crate::plan::{Pathfinder, PlanError};
use crate::sight::EYE_HEIGHT;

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
/// How near (degrees) the look must be to a tap's yaw: the client turns in whole mouse counts,
/// of up to 0.61 degrees.
const TURNED: f32 = 0.35;
/// Farther (blocks) than this from where a turned tap should have left it, the player at rest was
/// pushed (a turn that ends up to [`TURNED`] off and the slide's last tick make less).
const PUSHED: f64 = 0.02;

/// Horizontal distance.
fn dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// Judges whether the goal is reached from a place the player stands at or may come to.
struct Judge<'a, I: ?Sized> {
    ctx: &'a I,
    goal: &'a Goal,
    version: Version,
    /// The live, lower eyes of a player that cannot stand up where it is.
    crouched_eyes: Option<f64>,
}

impl<'a, I: Io + ?Sized> Judge<'a, I> {
    /// Arrival needs the block in sight and range from where the player really stands. Judged
    /// from the standing eyes: the planner's, and the player's once [`Follower::release`] stands
    /// it up (so a live pose still sneaking after a centring tap cannot make the planner and the
    /// follower disagree and replan the same path again and again). The live, lower eyes count
    /// only where the player cannot stand up: a ceiling too low for the standing box keeps it
    /// crouched with the keys released (1.14+).
    fn new(ctx: &'a I, goal: &'a Goal, version: Version, obs: &Observation) -> Self {
        let live = ctx.eye_height();
        let stays_crouched = live < EYE_HEIGHT - 1e-9
            && ceiling_crouches(version)
            && !standing_fits(table(version), &world_of(ctx), obs.pos);
        Judge {
            ctx,
            goal,
            version,
            crouched_eyes: stays_crouched.then_some(live),
        }
    }

    /// Standing at `feet`.
    fn reached_from(&self, feet: [f64; 3]) -> bool {
        self.reached_in(Pathfinder::start_block(feet), feet)
    }

    /// Standing at `feet`, in the feet block `p` of a path.
    fn reached_in(&self, p: [i32; 3], feet: [f64; 3]) -> bool {
        let sees = |eye: f64| {
            let world = world_of(self.ctx);
            self.goal.reached_at(p, feet, eye, self.version, &world)
        };
        sees(EYE_HEIGHT) || self.crouched_eyes.is_some_and(sees)
    }
}

impl Leg {
    /// In the goal but still moving, and coasting from here would carry the player out of it
    /// (ice, blue ice): not arrived yet. The keys that brake against the motion (sneaking, when
    /// that is enough or overshoots less); judged again next tick, and once out of the goal at
    /// rest, the centring or a new plan takes over. `None` where the coast ends in the goal
    /// (every ordinary floor): arrived at once.
    fn brake_slide<I: Io + ?Sized>(
        &mut self,
        judge: &Judge<'_, I>,
        obs: &Observation,
        look: (f32, f32),
    ) -> Option<Keys> {
        let at_rest = obs.on_ground && obs.vel[0].hypot(obs.vel[2]) < REST_SPEED;
        if self.settle_wait >= MAX_REST_TICKS || at_rest || !judge.reached_from(obs.pos) {
            return None;
        }
        let world = world_of(judge.ctx);
        let rest = |keys: Keys| self.ctrl.coast_rest(obs, look, &world, keys);
        if rest(Keys::NONE).is_none_or(|r| judge.reached_from(r)) {
            return None;
        }
        let full = Controller::brake_keys(obs, look);
        let soft = Keys {
            sneak: true,
            ..full
        };
        let (rest_soft, rest_full) = (rest(soft), rest(full));
        let holds = |r: Option<[f64; 3]>| r.is_some_and(|r| judge.reached_from(r));
        let overshoot = |r: Option<[f64; 3]>| r.map_or(f64::INFINITY, |r| dist(r, obs.pos));
        let soft_does =
            holds(rest_soft) || (!holds(rest_full) && overshoot(rest_soft) <= overshoot(rest_full));
        self.slid = true;
        self.settle_wait += 1;
        let (keys, rest) = if soft_does {
            (soft, rest_soft)
        } else {
            (full, rest_full)
        };
        if self.turns.is_some() {
            // The slide of a turned tap ends here now: no push.
            self.turns = rest;
        }
        Some(keys)
    }

    /// The goal is in sight from the end's centre, where the planner judged it, not from where
    /// the player stands: the keys to get there (taps from rest). Only the taps count against
    /// their budget: on ice, coming to rest takes longer than a tap. `None`: given up.
    ///
    /// Where the taps at the present look get no nearer on ice, it turns for them (`may_turn`):
    /// [`Leg::tap`] is the next one, pressed once the look is there ([`Leg::turned`]).
    fn centre<I: Io + ?Sized>(
        &mut self,
        judge: &Judge<'_, I>,
        obs: &Observation,
        look: (f32, f32),
        may_turn: bool,
    ) -> Option<Keys> {
        if self.settle >= MAX_SETTLE_TICKS || self.settle_wait >= MAX_REST_TICKS {
            return None;
        }
        let world = world_of(judge.ctx);
        let at_rest = obs.on_ground && obs.vel[0].hypot(obs.vel[2]) < REST_SPEED;
        if at_rest && self.turns.is_some_and(|p| dist(p, obs.pos) > PUSHED) {
            // Pushed: it may be farther away than turned taps reach, so the plain ones first.
            self.turns = None;
            self.tap = None;
        }
        let keys = if at_rest && self.turns.is_some() {
            None
        } else {
            self.ctrl.centre_end(obs, look, &world)
        };
        let keys = match keys {
            Some(keys) => keys,
            None if !may_turn => return None,
            None => {
                if self.tap.is_none() {
                    let reached = |feet| judge.reached_from(feet);
                    self.tap = Some(self.ctrl.turned_tap(obs, look, &world, reached)?);
                    self.turns = Some(obs.pos);
                }
                Keys::NONE
            }
        };
        if !at_rest {
            // Pushed while it turned: another tap from the next rest.
            self.tap = None;
        }
        self.count_centring(keys);
        Some(keys)
    }

    /// A tick of the centring with `keys`, against the budgets.
    fn count_centring(&mut self, keys: Keys) {
        if keys == Keys::NONE {
            self.settle_wait += 1;
        } else {
            self.settle += 1;
            self.settle_wait = 0;
        }
    }

    /// The key of [`Leg::tap`], once `look` has turned to its yaw.
    fn turned(&mut self, look: (f32, f32)) -> Option<Keys> {
        let tap = self.tap?;
        if wrap(tap.yaw - look.0).abs() > TURNED {
            return None;
        }
        self.tap = None;
        self.turns = Some(tap.rest);
        self.count_centring(tap.keys);
        Some(tap.keys)
    }
}

impl Follower {
    /// Phase: the player stands at the end of the leg.
    pub(super) fn arrived<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        obs: &Observation,
        look: (f32, f32),
    ) -> Phase {
        self.wait_for_plan(ctx)?;
        self.confirm_work(ctx, obs)?;
        let leg = self.leg.as_ref().expect("a leg is walked");
        if leg.hurt {
            // Hurt on the way: the end may not be where it seems (knocked off, fell);
            // check with a fresh plan from here before reporting arrival.
            log::debug!("pathfinder: hurt during the leg, planning again");
            return ControlFlow::Break(self.replan_from_end(ctx, false));
        }
        ControlFlow::Break(if leg.ctrl.path().partial {
            self.partial_end(ctx)
        } else {
            self.goal_end(ctx, obs, look)
        })
    }

    /// The end of a leg walked while planning: the player waits there for the plan.
    fn wait_for_plan<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        let planning =
            self.plan.stage.is_some() || self.plan.trial.is_some() || self.plan.pending.is_some();
        if !planning {
            if !self.leg.as_ref().is_some_and(|leg| leg.provisional) {
                return ControlFlow::Continue(());
            }
            // The plan for the way on failed while the player finished the move to here (a new
            // goal set in mid-jump), and this is the tick it landed on: the next one reports the
            // failure ([`Plan::fail_after`]).
            self.leg = None;
        }
        self.stand(ctx)
    }

    /// The end may stand on the client's prediction of the follower's own digs / places: it
    /// waits for the server's answer, then checks that the server kept them.
    fn confirm_work<I: Io + ?Sized>(&mut self, ctx: &mut I, obs: &Observation) -> Phase {
        if !self.trip.worked {
            return ControlFlow::Continue(());
        }
        let leg = self.leg.as_mut().expect("a leg is walked");
        if ctx.predictions_pending() && leg.confirm_wait < MAX_CONFIRM_TICKS {
            leg.confirm_wait += 1;
            self.release(ctx);
            return ControlFlow::Break(self.status);
        }
        if !leg.ctrl.end_holds(obs, &world_of(ctx)) {
            log::debug!("pathfinder: the server undid a dig / place, replanning");
            self.trip.worked = false;
            return ControlFlow::Break(self.replan_from_end(ctx, true));
        }
        ControlFlow::Continue(())
    }

    /// The end of a path to the goal: arrived, once the goal is reached from where the player
    /// stands and stays so.
    fn goal_end<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        obs: &Observation,
        look: (f32, f32),
    ) -> FollowStatus {
        let goal = self.goal.as_ref().expect("following without a goal");
        let leg = self.leg.as_mut().expect("a leg is walked");
        let path = leg.ctrl.path();
        let judge = Judge::new(&*ctx, goal, path.version, obs);
        // Every goal is judged where the player stands once a slide out of it was braked for; a
        // `Reach` always.
        let miss = (goal.needs_world() || leg.slid) && !judge.reached_from(obs.pos);
        // The search judged the end of a path with moves at its block's centre; the controller
        // stops anywhere within its stop tolerance of it.
        let end = path.steps.last().expect("non-empty path");
        let centre_sees = miss && path.steps.len() > 1 && judge.reached_in(end.pos, end.target());
        let keys = if centre_sees {
            leg.centre(&judge, obs, look, !self.cfg.movement_only)
        } else {
            leg.tap = None;
            if miss {
                None
            } else {
                leg.brake_slide(&judge, obs, look)
            }
        };
        if let Some(mut keys) = keys {
            let mut look = look;
            if let Some(TurnedTap { yaw, .. }) = leg.tap {
                self.aimed = true;
                ctx.set_aim(yaw, obs.pitch);
                look = ctx.planned_look();
                keys = leg.turned(look).unwrap_or(keys);
            }
            leg.ctrl.pressed(obs, look, keys, &world_of(ctx));
            ctx.set_keys(keys);
            return self.status;
        }
        if miss {
            // At the end, but the block to reach is out of sight from where the player stands (a
            // block in the way now, a push, a centre the taps did not get near enough), or the
            // player slid out of the goal: plan again from here.
            log::debug!("pathfinder: the goal fails where the player stands, replanning");
            // The centring gave up where the end's centre would do: a replan that finds no other
            // end says so ([`FollowError::CannotCentre`]).
            self.trip.centre_missed = centre_sees;
            return self.replan_from_end(ctx, true);
        }
        self.release(ctx);
        self.status = FollowStatus::Arrived;
        self.status
    }

    /// The end of a partial path: the rest is planned from here, or once the terrain beyond has
    /// loaded.
    fn partial_end<I: Io + ?Sized>(&mut self, ctx: &mut I) -> FollowStatus {
        if self.trip.unreachable {
            // As close as it gets: no path exists through the loaded terrain.
            return self.fail(ctx, FollowError::Plan(PlanError::NoPath));
        }
        if self.at_edge(ctx) {
            return self.wait_at_edge(ctx);
        }
        match self.judge_end() {
            Ok(()) => self.replan_from_end(ctx, false),
            Err(e) => self.fail(ctx, e),
        }
    }

    /// The terrain beyond the end is not loaded: the player waits there, and
    /// [`Follower::ask_at_edge`] plans on. Swimming, it keeps itself afloat; on a ladder, it holds
    /// on.
    fn wait_at_edge<I: Io + ?Sized>(&mut self, ctx: &mut I) -> FollowStatus {
        if let Err(e) = self.judge_end() {
            return self.fail(ctx, e);
        }
        let leg = self.leg.as_mut().expect("a leg is walked");
        leg.waited = leg.waited.max(1);
        let node = leg.ctrl.path().steps.last().map(|s| s.node);
        self.trip.stats.standing_ticks += 1;
        self.release(ctx);
        let hold = Keys {
            jump: node == Some(NodeKind::Swim),
            sneak: node == Some(NodeKind::Climb),
            ..Keys::NONE
        };
        if hold != Keys::NONE {
            ctx.set_keys(hold);
        }
        self.status
    }
}
