//! The follower's hands: digging, placing and clicking.

use std::ops::ControlFlow;

use ghast_physics::Keys;

use super::body::class_at;
use super::io::{Io, world_of};
use super::state::Clicks;
use super::{FollowStatus, Follower, Phase};
use crate::Version;
use crate::class::{flag, table};
use crate::control::Controller;
use crate::moves::MoveKind;
use crate::plan::Place;
use crate::world::BlockSource;

/// Digs of one block that broke it, or places sent into one cell, per goal before a further
/// one is given up as refused (the server keeps putting the block back or keeps the cell
/// empty: a protected region): the move is avoided and the path planned again.
pub(super) const MAX_WORK_TRIES: u32 = 2;

/// Vanilla's hit delay (`blockHitDelay` / `destroyDelay`): after a block broke under the held
/// left button (and after every creative dig) the held button waits this many ticks, so the
/// next block's dig starts on the sixth tick after the finish. A fresh press would start it
/// at once (vanilla's click does not wait); anticheats flag starts that come sooner than a
/// held button allows, so the follower waits for it before each new press.
pub(super) const HIT_DELAY: u32 = 5;
/// What the left button and the last right click are doing. It outlives a leg, and but for
/// [`Hands::dig_at`] a goal: the client goes on with what was sent.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Hands {
    /// The path asked for a dig on the last tick: the left button is the follower's.
    pub(super) digging: bool,
    /// The block the left button was last held on (a dig under way: no slot change).
    pub(super) dig_at: Option<[i32; 3]>,
    /// The block (and its raw state) of the dig asked for that may be broken: the rules are asked
    /// again only for another ([`Follower::must_not_break`]).
    pub(super) may_break: Option<([i32; 3], u32)>,
    /// Ticks before a fresh press of the left button may start the next dig: a player
    /// holding the button waits out vanilla's hit delay after a block broke, a fresh press
    /// would not ([`HIT_DELAY`]).
    pub(super) dig_rest: u32,
    /// The block above the one being dug falls (sand, gravel): a break of it that comes
    /// back is the column falling in, not the server refusing it.
    pub(super) dig_under_falling: bool,
    /// The client's broken-block count and hit delay as the last tick saw them.
    pub(super) broken_seen: u64,
    pub(super) hit_seen: u32,
    /// Ticks to wait after a place or a click was sent. A new goal keeps it: a door clicked a
    /// moment ago must not be clicked again (and so shut) before the server has answered,
    /// whoever asks for it.
    pub(super) place_wait: u32,
    /// The door clicked last and the [`Follower::ticks`] of the click. The client shows it open at
    /// once; a server that refuses the click shuts it again, and it is not clicked anew before
    /// [`CLICK_WAIT`] is over.
    pub(super) clicked: Option<([i32; 3], u32)>,
}

/// Ticks between two clicks on one door: it has to answer the first, a second would shut it.
const CLICK_WAIT: u32 = 20;

/// Ticks after which a click on a door has nothing to do with the one before it: the door let the
/// player through, and somebody shut it since.
const CLICKS_IN_A_ROW: u32 = 100;

impl Hands {
    /// Forgets the dig and the place under way (the button is released already). What the
    /// client does with the button is tracked on.
    pub(super) fn let_go(&mut self) {
        self.digging = false;
        self.dig_at = None;
        self.may_break = None;
        self.place_wait = 0;
    }
}

impl Follower {
    /// What the left button did last tick: a block it broke counts against that block's
    /// tries ([`MAX_WORK_TRIES`], whatever the controller asks next: a block the server puts
    /// back while the controller still wants it, or that a held button breaks again and again
    /// without a new start on 1.16.5 / 26.x, is caught too), and a break that set the hit
    /// delay starts the wait before the next fresh press ([`HIT_DELAY`]).
    pub(super) fn watch_digs<I: Io + ?Sized>(&mut self, ctx: &I) {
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
        self.replan(ctx, true)
    }

    /// Phase: the dig the path asks for, if any: the left button held on `block`, or released.
    #[inline(always)]
    pub(super) fn dig<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        block: Option<[i32; 3]>,
        version: Version,
    ) -> Phase {
        let Some(d) = block else {
            if self.hands.digging {
                ctx.set_left_button(false);
                self.hands.digging = false;
            }
            // No dig is under way, whatever let go of the last one (a retarget in the middle of it
            // keeps `dig_at`): else `can_pause` waits for its end. A block it broke since the last
            // tick is counted already (`watch_digs` runs first).
            self.hands.dig_at = None;
            self.hands.may_break = None;
            return ControlFlow::Continue(());
        };
        // Another block than the plan saw, put there since (or while it was dug): one the plan
        // would not dig stays, and the way is planned again round it.
        if self.must_not_break(ctx, d, version) {
            log::debug!("pathfinder: a block at {d:?} that must not be broken, replanning");
            return ControlFlow::Break(self.replan(ctx, true));
        }
        // Broken twice already (counted by `watch_digs`) and wanted again: the server
        // keeps putting it back.
        if self.tried_enough(d) {
            return ControlFlow::Break(self.refused_work(ctx, "dig", d));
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
            return ControlFlow::Break(self.refused_work(ctx, "dig", d));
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
                    class_at(table(version), &world_of(ctx), [d[0], d[1] + 1, d[2]])
                        .is_some_and(|c| c.has(flag::FALLING));
            }
            self.hands.dig_at = on.then_some(d);
            self.trip.worked |= on;
        }
        self.hands.digging = true;
        ControlFlow::Continue(())
    }

    /// Whether the planner never digs the block at `d` as it is now: not diggable, harder than
    /// [`crate::DigCost::max_hardness`], or forbidden by the [`crate::Constraints`].
    fn must_not_break<I: Io + ?Sized>(&mut self, ctx: &I, d: [i32; 3], version: Version) -> bool {
        let cfg = self.pf.config();
        let (Some(dig), Some(raw)) = (&cfg.dig, world_of(ctx).raw_block(d[0], d[1], d[2])) else {
            return false;
        };
        if self.hands.may_break == Some((d, raw)) {
            return false;
        }
        let t = table(version);
        let c = t.classes[t.index(raw) as usize];
        let forbidden = !c.has(flag::DIGGABLE)
            || f64::from(c.hardness) > dig.max_hardness
            || cfg.constraints.forbids_break(version, raw, d);
        self.hands.may_break = (!forbidden).then_some((d, raw));
        forbidden
    }

    /// Phase: the place the path asks for, or else the block it asks to click, if any.
    #[inline(always)]
    pub(super) fn place_or_click<I: Io + ?Sized>(
        &mut self,
        ctx: &mut I,
        place: Option<Place>,
        click: Option<[i32; 3]>,
        version: Version,
    ) -> Phase {
        if let Some(p) = place {
            return self.place(ctx, p, version);
        }
        let Some(b) = click else {
            self.hands.place_wait = 0;
            return ControlFlow::Continue(());
        };
        // A second click would close the door again: wait for the server's answer.
        let now = self.ticks;
        let clicked = self.hands.clicked.filter(|c| c.0 == b);
        if self.hands.place_wait > 0 {
            self.hands.place_wait -= 1;
        } else if clicked.is_some_and(|(_, at)| now.wrapping_sub(at) <= CLICK_WAIT) {
            // It showed open meanwhile, and is shut again.
        } else {
            let tries = self.trip.clicks.get(&b);
            let tries = tries.filter(|c| !c.through && now.wrapping_sub(c.at) <= CLICKS_IN_A_ROW);
            let tries = tries.map_or(0, |c| c.tries);
            if tries >= MAX_WORK_TRIES {
                return ControlFlow::Break(self.refused_work(ctx, "click", b));
            }
            if ctx.activate(b) {
                self.hands.place_wait = CLICK_WAIT;
                self.hands.clicked = Some((b, now));
                let clicks = Clicks {
                    tries: tries + 1,
                    at: now,
                    through: false,
                };
                self.trip.clicks.insert(b, clicks);
                self.trip.worked = true;
            }
        }
        ControlFlow::Continue(())
    }

    /// Notes that the player went through the door clicked last, once its step is reached.
    #[inline(always)]
    pub(super) fn watch_door(&mut self) {
        let Some((b, _)) = self.hands.clicked else {
            return;
        };
        let Some(c) = self.trip.clicks.get_mut(&b).filter(|c| !c.through) else {
            return;
        };
        let door = MoveKind::Door { block: b };
        c.through = self.leg.as_ref().is_some_and(|leg| {
            let done = &leg.ctrl.path().steps[..=leg.ctrl.reached()];
            done.iter().any(|s| s.kind == door)
        });
    }

    /// Phase: the door ahead shows open, and the client knows that the server has not answered
    /// the click yet (26.x): the player waits in front of it, as long as it did when the door
    /// opened with the answer only, instead of walking into a door the server keeps shut. The
    /// older versions cannot tell: there it walks on.
    #[inline(always)]
    pub(super) fn door_answer<I: Io + ?Sized>(&mut self, ctx: &mut I) -> Phase {
        let Some((b, at)) = self.hands.clicked else {
            return ControlFlow::Continue(());
        };
        if self.ticks.wrapping_sub(at) > CLICK_WAIT {
            return ControlFlow::Continue(());
        }
        let ahead = self.ctrl().and_then(Controller::door_ahead) == Some(b);
        if !ahead || !self.body.held || !ctx.predictions_pending() {
            return ControlFlow::Continue(());
        }
        ctx.set_keys(Keys::NONE);
        ControlFlow::Break(self.status)
    }

    fn place<I: Io + ?Sized>(&mut self, ctx: &mut I, p: Place, version: Version) -> Phase {
        let slots = ctx.build_slots(version, &self.cfg.throwaway);
        let held = usize::from(ctx.held_slot());
        if slots.is_some_and(|s| s[held] == 0) {
            // Something else is held: the next slot with blocks, placed from the next tick;
            // none left: plan again without placing.
            match slots.and_then(|s| s.iter().position(|&n| n > 0)) {
                Some(k) => ctx.select_slot(k as u8),
                None => {
                    log::debug!("pathfinder: no blocks left to place, replanning");
                    return ControlFlow::Break(self.replan(ctx, true));
                }
            }
        } else if self.hands.place_wait > 0 {
            self.hands.place_wait -= 1;
        } else if self.tried_enough(p.pos) {
            // Sent twice already (this path or an earlier one), and the block is not there.
            return ControlFlow::Break(self.refused_work(ctx, "place", p.pos));
        } else if ctx.place_against(p.against, p.face()) {
            self.hands.place_wait = 10;
            self.trip.worked = true;
            *self.trip.undone.entry(p.pos).or_insert(0) += 1;
        }
        ControlFlow::Continue(())
    }

    /// Whether `block` was dug or placed [`MAX_WORK_TRIES`] times for this goal.
    fn tried_enough(&self, block: [i32; 3]) -> bool {
        let tries = self.trip.undone.get(&block);
        tries.is_some_and(|&n| n >= MAX_WORK_TRIES)
    }
}
