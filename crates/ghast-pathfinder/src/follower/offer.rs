//! Walking while planning: parts of the way a running search expects are offered to the player,
//! each checked in the simulation first.

use std::time::Duration;

use super::Follower;
use super::body::class_at;
use super::io::{Io, world_of};
use super::live::new_sim;
use super::planning::fits;
use super::splice::{plain_move, splice, under_way};
use crate::class::{flag, table};
use crate::control::Progress;
use crate::plan::{Path, Pathfinder, Search};
use crate::sim::{SimOutcome, Simulation};

/// Moves left on a leg at which the follower offers the next part of the way a running search
/// expects (so the walk goes on without stopping at the leg's end).
const EXTEND_AT: usize = 4;
/// Most moves one offered part of the way adds.
const MAX_OFFER: usize = 12;
/// Fewest moves an offered part of the way adds (a shorter one waits for the next slice).
const MIN_OFFER: usize = 2;

impl Follower {
    /// While the search runs: offers the next part of the way it expects for the player to
    /// walk (checked in the simulation first, see [`Follower::trial_step`]): the moves its last two
    /// slices agree on (within a block), plain ones only ([`plain_move`]), joined onto the leg
    /// being walked when that is near its end (or from where the player stands). A finished
    /// path that goes another way is joined by a small search ([`Follower::join`]).
    pub(super) fn propose<I: Io + ?Sized>(&mut self, ctx: &I, search: &Search) {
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
    pub(super) fn propose_checked<I: Io + ?Sized>(&mut self, ctx: &I, sim: &Simulation) {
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
    pub(super) fn trial_step<I: Io + ?Sized>(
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
}
