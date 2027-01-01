//! The blocks of a path the follower watches for changes.

use std::ops::ControlFlow;

use super::io::{Io, world_of};
use super::live::legacy_limits;
use super::splice::plain_from;
use super::state::Leg;
use super::{Follower, Phase};
use crate::Version;
use crate::class::{Table, table};
use crate::control::Controller;
use crate::moves::MoveKind;
use crate::plan::move_holds;
use crate::world::{BlockSource, BorderCells};

/// Steps ahead of the player whose blocks the follower watches for changes.
const WATCH_STEPS: usize = 12;
/// Replans after a block on the path changed, per goal; beyond them the follower stops
/// watching (a block that keeps changing) and relies on noticing it is stuck.
const MAX_WORLD_REPLANS: u32 = 32;

/// [`Leg::watch`](super::state::Leg::watch) entry of an unloaded block.
pub(super) const NO_BLOCK: u16 = u16::MAX;

/// Blocks watched per step at most ([`watched`]).
/// (A diagonal gap jump's modes sweep up to 24 cells at feet and head height.)
pub(super) const WATCH_CELLS: usize = 32;

/// Most blocks of a drop's column watched above the landing's head.
const WATCH_DROP: i32 = 4;

/// The blocks the move from `prev` into `s` needs as they were planned: the floor, feet and
/// head blocks of `s`, and by kind the side columns of a diagonal, the room above the head
/// at the take-off of a jump-up or a gap jump, the column a drop falls through and the cells
/// a gap jump flies over (of a diagonal one, those its measured modes sweep at the take-off's
/// feet and head height first). Returns them and how many there are.
pub(super) fn watched(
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
pub(super) fn index_at<W: BlockSource + ?Sized>(t: &Table, w: &W, p: [i32; 3]) -> u16 {
    w.raw_block(p[0], p[1], p[2])
        .map_or(NO_BLOCK, |raw| t.index(raw))
}

/// [`Leg::watch`](super::state::Leg::watch) for the path of `c` in `w` ([`WATCH_CELLS`] entries per step).
pub(super) fn snapshot<W: BlockSource + ?Sized>(c: &Controller, w: &W) -> Vec<u16> {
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

impl Leg {
    /// Has the moves `which` picks (from step, into step) checked again as if a block of theirs
    /// had changed, once they are among the next [`WATCH_STEPS`].
    fn look_again(&mut self, which: impl Fn(&crate::Step, &crate::Step) -> bool) {
        let steps = &self.ctrl.path().steps;
        for k in 1..steps.len() {
            if which(&steps[k - 1], &steps[k]) {
                self.watch[k * WATCH_CELLS] = NO_BLOCK;
            }
        }
    }

    /// The player takes drops of up to `limit` unhurt now: when that has become less than the
    /// path was planned for (slow falling ended), the deeper drops are checked again.
    fn drops_checked(&mut self, limit: f64) {
        if limit < self.fall_limit {
            self.fall_limit = limit;
            self.look_again(|a, b| a.feet_y - b.feet_y > limit + 1e-6);
        }
    }

    /// The world border is at `now`: when it lies in other blocks than before (or the path is
    /// new), the steps that are not wholly inside it are checked again.
    fn border_checked(&mut self, now: ghast_physics::WorldBorder) {
        if self.border.is_some_and(|(b, _)| b == now) {
            return;
        }
        let cells = BorderCells::of(&now);
        let moved = self.border.is_none_or(|(_, c)| c != cells);
        self.border = Some((now, cells));
        if moved {
            self.look_again(|_, s| !cells.contains(s.pos[0], s.pos[2]));
        }
    }
}

impl Follower {
    /// Phase: a block on the way ahead changed: plan again before running into it, from the
    /// end of the move under way if the way still leads there, else from here. Watched on the
    /// ground and while swimming or climbing (a replan there starts from a place the player
    /// holds), not in mid-air.
    #[inline(always)]
    pub(super) fn way_changed<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        if !self.body.held {
            return ControlFlow::Continue(());
        }
        let Some(k) = self.path_broken(ctx) else {
            return ControlFlow::Continue(());
        };
        self.trip.world_replans += 1;
        let committed = self.committed();
        self.drop_plan();
        let c = self.ctrl().expect("a leg is walked");
        let reached = c.reached();
        // A dig, place or door move under way is not finished first: its step stands in a
        // block that is not open yet, no plan could start there.
        let plain = plain_from(c.path(), reached);
        if k <= reached || !(committed || (self.walking_allowed() && plain)) {
            return ControlFlow::Break(self.replan(ctx, false));
        }
        // The move under way is finished (not the whole way up to the change: the new
        // path may turn off well before it; a gap jump or a deep drop under way is
        // finished even when walking while planning is off).
        let k = k.min(reached + 1);
        self.cut_leg(k);
        let path = self.ctrl().expect("a leg is walked").path();
        let (version, start) = (path.version, path.steps[k].pos);
        self.start_plan(ctx, version, start);
        ControlFlow::Continue(())
    }

    /// Whether a block of the next [`WATCH_STEPS`] steps changed since the path was planned
    /// so that the planner no longer makes a move into or out of its step (a wall filled into
    /// the way, a gate shut, a floor dug away). Reads the blocks of [`watched`] per watched
    /// step (three for a plain walk); the moves are checked again only when one of them
    /// changed, or all of them once after a plan that took more than one tick (a block that
    /// changed after the search read it is in the snapshot already). Moves the follower
    /// changes blocks for itself (digs, places, doors) are left to the controller.
    /// A deep drop counts as changed when the player no longer takes it unhurt
    /// ([`Leg::drops_checked`]), a step when the world border has come over it
    /// ([`Leg::border_checked`]).
    /// Returns the step the first move no longer made starts from (the player may walk on up
    /// to it), `None` while the way ahead holds.
    fn path_broken<I: Io + ?Sized>(&mut self, ctx: &I) -> Option<usize> {
        let leg = self.leg.as_mut()?;
        if self.trip.world_replans >= MAX_WORLD_REPLANS
            || leg.watch.len() != leg.ctrl.path().steps.len() * WATCH_CELLS
        {
            return None;
        }
        if leg.fall_limit > f64::NEG_INFINITY {
            leg.drops_checked(self.pf.config().fall_limit(ctx.safe_drop()));
        }
        if let Some(b) = ctx.world().world_border() {
            leg.border_checked(b);
        }
        let ctrl = &leg.ctrl;
        let steps = &ctrl.path().steps;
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
            if s.kind == MoveKind::DigDown && a.feet_y - s.feet_y > cfg.max_fall + 1e-6 {
                // Dug with slow falling: the fall behind the floor is too deep without.
                return false;
            }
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
}
