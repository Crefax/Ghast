//! Path following: per-tick aim and keys for a planned [`Path`].
//!
//! The controller is pure (no I/O, no clock): it reads an [`Observation`] of the player and
//! the world, and answers with an aim target and keys. Where a decision depends on the
//! physics (when to jump off an edge, when to let go of the keys to land on a block, whether
//! a step would leave the floor) it runs `ghast-physics` a few ticks ahead from the
//! observation, so a simulated run ([`crate::simulate`]) and a live run make the same
//! decisions.
//!
//! Each tick is two calls, because the client turns toward the aim in whole mouse counts and
//! the keys must be chosen for the look the movement step will really use:
//!
//! 1. [`Controller::aim`]: advances along the path and returns the look to aim at;
//! 2. the caller sets that aim and asks for the look this tick's movement will use
//!    (`TickContext::planned_look` in ghast-client);
//! 3. [`Controller::keys`]: the keys (and a dig / place job) for that look.

use ghast_physics::Keys;

use crate::Version;
use crate::class::{Class, Table, flag, table};
use crate::door;
use crate::glide::{self, CLOSE, Cells, Glide, Pull, Refused};
use crate::jump::{self, Frame, Jumps, Key, Mode};
use crate::moves::{MoveKind, NodeKind};
#[cfg(feature = "v1_12_2")]
use crate::physics::P12;
#[cfg(feature = "v1_16_5")]
use crate::physics::P16;
#[cfg(feature = "v1_8")]
use crate::physics::P18;
#[cfg(feature = "v26_1")]
use crate::physics::P26;
#[cfg(feature = "v26_2")]
use crate::physics::P262;
#[cfg(feature = "v26_3")]
use crate::physics::P263;
#[cfg(feature = "v26_4")]
use crate::physics::P264;
use crate::physics::{Carried, Live, Observation, Physics, SourceView};
use crate::plan::{Path, Pathfinder, Place, Step};
use crate::world::BlockSource;

/// Eye height of a standing player.
const EYES: f64 = 1.62;

/// Options of the [`Controller`]. Build with [`ControllerConfig::default`] and the `with_*`
/// methods.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ControllerConfig {
    /// Sprint on straight runs (needs food > 6). Default on.
    pub sprint: bool,
    /// The last step counts as reached within this horizontal distance of its centre.
    /// Default 0.35.
    pub arrive_radius: f64,
    /// Ticks without getting closer to the next step before [`Progress::Stuck`]. Default 60.
    pub stuck_ticks: u32,
    /// Ticks away from the path before [`Progress::OffPath`]. Default 10.
    pub off_path_ticks: u32,
    /// Ticks the dig and place jobs of one step may take before [`Progress::Stuck`]. Default
    /// 400. A step with digs gets more when they take longer: half as long again as the break
    /// ticks the plan priced them at (the `Follower`'s tool table; without one, a bare hand
    /// on a block it cannot harvest), plus a few ticks per block.
    pub work_ticks: u32,
}

impl Default for ControllerConfig {
    fn default() -> Self {
        ControllerConfig {
            sprint: true,
            arrive_radius: 0.35,
            stuck_ticks: 60,
            off_path_ticks: 10,
            work_ticks: 400,
        }
    }
}

impl ControllerConfig {
    /// Sprinting on or off.
    #[must_use]
    pub fn with_sprint(mut self, on: bool) -> Self {
        self.sprint = on;
        self
    }

    /// Arrival radius around the last step's centre.
    #[must_use]
    pub fn with_arrive_radius(mut self, blocks: f64) -> Self {
        self.arrive_radius = blocks.max(0.05);
        self
    }

    /// Ticks without progress before giving up.
    #[must_use]
    pub fn with_stuck_ticks(mut self, ticks: u32) -> Self {
        self.stuck_ticks = ticks;
        self
    }

    /// Ticks off the path before giving up.
    #[must_use]
    pub fn with_off_path_ticks(mut self, ticks: u32) -> Self {
        self.off_path_ticks = ticks;
        self
    }

    /// Time limit of one dig / place job.
    #[must_use]
    pub fn with_work_ticks(mut self, ticks: u32) -> Self {
        self.work_ticks = ticks;
        self
    }
}

/// What the controller wants this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Command {
    /// Movement keys.
    pub keys: Keys,
    /// Aim target yaw (degrees), as returned by [`Controller::aim`].
    pub yaw: f32,
    /// Aim target pitch (degrees).
    pub pitch: f32,
    /// Break this block (hold the left button while the crosshair is on it). The player
    /// stands still meanwhile.
    pub dig: Option<[i32; 3]>,
    /// Place the held block: right-click the face [`Place::face`] of [`Place::against`]
    /// (only sent when the crosshair, from the pose the server has, is on that face).
    pub place: Option<Place>,
    /// Right-click this block (open a door or fence gate) when the crosshair is on it.
    pub interact: Option<[i32; 3]>,
}

impl Command {
    fn idle(yaw: f32, pitch: f32) -> Self {
        Command {
            keys: Keys::NONE,
            yaw,
            pitch,
            dig: None,
            place: None,
            interact: None,
        }
    }
}

/// Where the controller is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Progress {
    /// Moving toward the next step.
    Moving,
    /// Digging or placing before the next move.
    Working,
    /// The last step is reached (keys released).
    Arrived,
    /// No progress toward the next step for [`ControllerConfig::stuck_ticks`] (or a job ran
    /// out of time).
    Stuck,
    /// The player left the path (fell, was pushed) for [`ControllerConfig::off_path_ticks`].
    OffPath,
}

/// A dig / place / door job before a move.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Job {
    Dig([i32; 3]),
    Place(Place),
    Open([i32; 3]),
}

/// A gap jump in progress (see [`crate::jump`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Leap {
    /// Lining up and coming to rest on the take-off block; ticks since the last key.
    /// The keys of a two-tick tap's second tick, for the next tick.
    Settle(&'static jump::Spec, u32, Option<Keys>),
    /// Running with the yaw fixed, replaying the checked run: ground ticks before the jump
    /// tick and air ticks with the keys held after it, ground ticks done so far.
    Run(Mode, f32, (u32, u32), u32),
    /// The jump was pressed: in the air; (air ticks with the keys held, air ticks so far),
    /// or `None` (the run went differently than checked) to steer the landing instead.
    Air(Mode, f32, Option<(u32, u32)>),
}

/// A checked jump-up under way ([`Controller::hop_check`]): the keys the check ran are pressed
/// again tick by tick with the look held, while the player is where the check had it.
#[derive(Clone, Debug)]
struct Hop {
    /// The step reached before the jump: the player is back at it when the jump comes down
    /// short of its step.
    from: usize,
    /// The step the checked landing stands on (the jump-up's, or the walk after it).
    land: usize,
    /// The look the check ran with, held for the flight.
    look: (f32, f32),
    /// Per tick after the jump tick: the feet position the check had before it, and its keys.
    ticks: [([f64; 3], Keys); HOP_TICKS],
    /// Ticks to replay, and how many of them are done.
    len: usize,
    done: usize,
    /// The player has been where the check had it so far (else the flight is steered from the
    /// observation, like a jump that was not checked).
    live: bool,
}

/// A key sequence of the landing steer ([`Controller::steer_scored`]) run so far: the
/// physics state and what happened on the way.
#[derive(Clone, Copy)]
struct Landing<T: Copy> {
    s: T,
    m: Mark,
}

/// Where a key sequence of the landing steer has come to, and what happened on the way.
#[derive(Clone, Copy, Debug)]
struct Mark {
    o: Observation,
    /// Left the floor (or is in the water it swims into).
    left: bool,
    /// Came to rest without leaving the floor.
    rested: bool,
    /// Took fall damage, stepped up above both floors or touched a hazard beside the path.
    hurt: bool,
    /// Touched a block sideways (counted only for a clean landing).
    touched: bool,
}

/// What a tick of a landing steer's sequence did, besides where it went.
#[derive(Clone, Copy)]
struct Tick {
    /// Fall distance before it.
    fall: f32,
    /// The box is in a hazard cell beside the path.
    hazard: bool,
    /// Ran into something sideways.
    collided: bool,
    /// The sequence's keys are let go by now.
    released: bool,
}

/// What a landing steer aims for ([`Controller::steer_scored`]).
struct Aim<'a> {
    /// The step to land on, and the one the player comes from.
    t: &'a Step,
    from: &'a Step,
    clean: bool,
    far: Option<[f64; 3]>,
    /// Largest fall distance a landing may have.
    fall_limit: f32,
    /// Feet higher than this on a floor have stepped up above both floors.
    top_y: f64,
    /// The step is higher than the take-off floor.
    up: bool,
}

impl Aim<'_> {
    /// Takes in the tick `k` that ended at `o`; `true` once the sequence has ended, landed or at
    /// rest.
    fn follow(&self, m: &mut Mark, o: Observation, k: Tick) -> bool {
        let (t, from_y) = (self.t, self.from.feet_y);
        m.o = o;
        m.hurt |= o.on_ground && (k.fall > self.fall_limit || o.pos[1] > self.top_y);
        // The box in a hazard cell beside the path (a cactus by the landing) hurts too.
        m.hurt |= k.hazard;
        m.touched |= self.clean && k.collided;
        let swim_in = t.node == NodeKind::Swim && o.pos[1] < f64::from(t.pos[1]) + 0.9;
        let on_target = (o.pos[1] - t.feet_y).abs() < 0.02;
        if !o.on_ground && !swim_in {
            m.left = true;
        } else if m.left && !swim_in && !on_target && (o.pos[1] - from_y).abs() < 0.02 {
            // Back on the take-off floor (stepped down onto it): keep going.
            m.left = false;
        } else if m.left || swim_in {
            m.left = true;
            return true;
        } else if k.released && o.vel[0].hypot(o.vel[2]) < 0.003 {
            m.rested = true;
            return true;
        }
        false
    }

    /// The score of a sequence that ended at `m` (less is better): below 100 it lands on the step
    /// cleanly, below 1000 it has not left the floor.
    fn score(&self, m: &Mark) -> f64 {
        let (o, t, from) = (&m.o, self.t, self.from);
        let fb = Pathfinder::start_block(o.pos);
        let d = hdist(o.pos, t.target());
        let in_col = fb[0] == t.pos[0] && fb[2] == t.pos[2];
        // Up onto the step with the centre still over the take-off column: the box stands
        // on the step's floor (a head bump under a low ceiling cuts the jump short before
        // the centre gets over), and the step counts as reached (`at`).
        let edge = self.up
            && o.on_ground
            && (o.pos[1] - t.feet_y).abs() < 0.02
            && fb[0] == from.pos[0]
            && fb[2] == from.pos[2]
            && over(o.pos, t.pos, 0.3 - MIN_STEP_OVERLAP);
        if m.hurt || (m.touched && m.left && !m.rested) {
            1000.0 + d
        } else if !m.left || m.rested {
            100.0 + d
        } else if edge
            || (in_col && (t.node != NodeKind::Ground || (o.pos[1] - t.feet_y).abs() < 0.3))
        {
            self.far.map_or(d, |q| hdist(o.pos, q))
        } else {
            1000.0 + d
        }
    }

    /// Foresees a tick of the sequence at `m` (fall distance and motion in `g`): its keys held,
    /// which accelerate the player by `acc`, or let go. With `clean`, only a clean landing counts.
    fn ahead<P: Physics, S: BlockSource + ?Sized>(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        m: &mut Mark,
        g: &mut Glide,
        acc: Option<[f64; 2]>,
        clean: bool,
    ) -> Ahead {
        let fall = g.fall;
        match cells.push(g, acc.unwrap_or_default(), false) {
            Ok(()) => {}
            Err(Refused::Hit) if clean && self.clean => return Ahead::Miss,
            Err(_) => return Ahead::Unsure,
        }
        let released = acc.is_none();
        // Where the fall damage or the end of the slide is decided by a hair: not sure.
        let speed = g.vel[0].hypot(g.vel[2]);
        if (g.on_ground && (fall - f64::from(self.fall_limit)).abs() < 1e-3)
            || (released && (speed - 0.003).abs() < glide::DRIFT)
        {
            return Ahead::Unsure;
        }
        if g.pos[1] < self.t.feet_y - 1.0 && !g.on_ground {
            // Below the step, out of reach of a step up.
            return Ahead::Miss;
        }
        let o = Observation {
            pos: g.pos,
            vel: g.vel,
            on_ground: g.on_ground,
            ..m.o
        };
        let k = Tick {
            fall: fall as f32,
            hazard: false,
            collided: false,
            released,
        };
        if self.follow(m, o, k) {
            Ahead::End
        } else {
            Ahead::On
        }
    }

    /// The score the sequence at `m` (fall distance and motion in `g`) ends with when its keys
    /// are let go for the `ticks` ticks it has left, without the physics: to [`glide::SLACK`] when
    /// it is below 1000, else some score of 1000 and more. With `clean`, a sequence that lands on
    /// the step no longer cleanly may get such a score too. `None`: not sure.
    fn foresee<P: Physics, S: BlockSource + ?Sized>(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        mut m: Mark,
        mut g: Glide,
        ticks: u32,
        clean: bool,
    ) -> Option<f64> {
        for _ in 0..ticks {
            match self.ahead(cells, &mut m, &mut g, None, clean) {
                Ahead::On => {}
                Ahead::End => break,
                Ahead::Miss => return Some(1000.0),
                Ahead::Unsure => return None,
            }
        }
        // The column under the player, unless it stands on the line between two.
        [0, 2]
            .into_iter()
            .all(|a| (g.pos[a] - g.pos[a].round()).abs() > glide::SLACK)
            .then(|| self.score(&m))
    }
}

/// What a foreseen tick of a landing steer's sequence comes to ([`Aim::ahead`]).
#[derive(Clone, Copy, PartialEq)]
enum Ahead {
    /// The sequence goes on.
    On,
    /// It has ended.
    End,
    /// It hurts or misses the step, now or later, also with its keys held on.
    Miss,
    /// Not sure: run the physics.
    Unsure,
}

/// The keys of a landing steer held for some ticks: run in the physics, and foreseen from there
/// once a tick of physics has shown what the keys do.
struct Held<T: Copy> {
    /// Where the physics ran to, and after how many ticks.
    real: Landing<T>,
    ran: u32,
    /// Where the forecast goes on to from there, if it does.
    ahead: Option<(Glide, Mark)>,
    /// The ticks the keys were held in all, and whether the sequence has ended.
    ticks: u32,
    ended: bool,
    /// What the keys do.
    pull: Pull,
}

/// A sequence of a landing steer that may be the best one: its keys, held for `hold` ticks from
/// `from` and then let go for `left`, and the score foreseen for it.
struct Close<T: Copy> {
    keys: Keys,
    from: Landing<T>,
    hold: u32,
    left: u32,
    score: f64,
}

/// The key taps of [`Controller::inch`]: one tick of keys (or a tick of sneaking and one of
/// keys), then nothing until at rest.
struct Taps<'a, 'v, P: Physics, S: ?Sized> {
    view: &'a SourceView<'v, P, S>,
    look: (f32, f32),
    /// The floor to stay on.
    y: f64,
    /// How far from the wanted spot a resting point is (less is better).
    score: &'a dyn Fn([f64; 3]) -> f64,
    /// The distance (blocks) that makes a score of 1, the shorter one of the two axes.
    half: f64,
}

/// A tap: the keys of its first tick, and of its second if it has one.
type Tap = (Keys, Option<Keys>);

/// Most ticks of a tap until at rest.
const TAP_TICKS: u32 = 20;

/// The crouch before a sneaking tap.
const CROUCH: Keys = Keys {
    sneak: true,
    ..Keys::NONE
};

impl<P: Physics, S: BlockSource + ?Sized> Taps<'_, '_, P, S> {
    /// Every tap, in order: nothing, sneaking (at once, and after a tick of crouching), walking.
    fn all() -> impl Iterator<Item = Tap> {
        let dirs = |sneak: bool| {
            [
                (true, false, false, false),
                (false, true, false, false),
                (false, false, true, false),
                (false, false, false, true),
                (true, false, true, false),
                (true, false, false, true),
                (false, true, true, false),
                (false, true, false, true),
            ]
            .into_iter()
            .map(move |(forward, back, left, right)| Keys {
                forward,
                back,
                left,
                right,
                sneak,
                ..Keys::NONE
            })
        };
        std::iter::once((Keys::NONE, None))
            .chain(dirs(true).flat_map(|k| [(k, None), (CROUCH, Some(k))]))
            .chain(dirs(false).map(|k| (k, None)))
    }

    /// Tick `i` of a tap with `keys`, from `s`: whether it goes on (`true`), or has come to rest
    /// (`false`); `None` once it leaves the floor.
    fn tick(&self, s: &mut P::State, keys: Keys, i: u32) -> Option<bool> {
        P::tick(s, keys, self.look.0, self.look.1, self.view);
        let o = P::observe(s);
        if !o.on_ground || (o.pos[1] - self.y).abs() > 1e-6 {
            return None;
        }
        Some(!(i > 0 && o.vel[0].hypot(o.vel[2]) < jump::REST))
    }

    /// The score of the resting point of the player `s` with nothing pressed from tick `i` on;
    /// `None` when it leaves the floor.
    fn rest(&self, mut s: P::State, i: u32) -> Option<f64> {
        for i in i..TAP_TICKS {
            if !self.tick(&mut s, Keys::NONE, i)? {
                break;
            }
        }
        Some((self.score)(P::observe(&s).pos))
    }

    /// The score of the resting point of the player `start` after a tap; `None` when it leaves the
    /// floor.
    fn end(&self, start: &P::State, (first, then): Tap) -> Option<f64> {
        let mut s = *start;
        self.tick(&mut s, first, 0)?;
        match then {
            // (Slow enough after the second tick is at rest too.)
            Some(k) if !self.tick(&mut s, k, 1)? => Some((self.score)(P::observe(&s).pos)),
            Some(_) => self.rest(s, 2),
            None => self.rest(s, 1),
        }
    }

    /// [`Taps::rest`] without the physics, to [`Taps::slack`]; `Err`: not sure.
    fn foresee(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        s: &P::State,
        i: u32,
    ) -> Result<Option<f64>, ()> {
        self.foresee_from(cells, Glide::of::<P>(s).ok_or(())?, i)
    }

    /// [`Taps::foresee`] of the player at `g`.
    fn foresee_from(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        mut g: Glide,
        i: u32,
    ) -> Result<Option<f64>, ()> {
        for i in i..TAP_TICKS {
            if !cells.glide(&mut g) {
                return Err(());
            }
            if !g.on_ground || (g.pos[1] - self.y).abs() > 1e-6 {
                return Ok(None);
            }
            let speed = g.vel[0].hypot(g.vel[2]);
            if (speed - jump::REST).abs() < glide::DRIFT {
                return Err(());
            }
            if i > 0 && speed < jump::REST {
                break;
            }
        }
        Ok(Some((self.score)(g.pos)))
    }

    /// How far a foreseen score near `score` may be from the real one, many times over.
    fn slack(&self, score: f64) -> f64 {
        1e-5 * (1.0 + score.sqrt() / self.half)
    }

    /// The best tap by running every one in the physics: its first keys, and those of its
    /// second tick.
    fn run(&self, start: &P::State) -> Tap {
        let mut best = (f64::INFINITY, (Keys::NONE, None));
        for (first, then) in Self::all() {
            if let Some(sc) = self.end(start, (first, then))
                && sc < best.0 - 1e-9
            {
                best = (sc, (first, then));
            }
        }
        best.1
    }

    /// What the movement keys do to the player `s` in tick `i`, sneaking or not, from three ticks of
    /// physics. `None`: more than that happens (a sprint starts, a step off the edge).
    fn learn(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        s: &P::State,
        sneak: bool,
        i: u32,
    ) -> Option<Pulls> {
        let from = Glide::of::<P>(s)?;
        let mut one = |forward: bool, left: bool| {
            let mut to = *s;
            let keys = Keys {
                forward,
                left,
                sneak,
                ..Keys::NONE
            };
            self.tick(&mut to, keys, i)?;
            cells.learn(s, &to, sneak)
        };
        let (forward, left, both) = (one(true, false)?, one(false, true)?, one(true, true)?);
        let sum = [forward[0] + left[0], forward[1] + left[1]];
        let share = both[0].hypot(both[1]) / sum[0].hypot(sum[1]);
        // (Written so that a NaN fails.)
        (0..2)
            .all(|a| (both[a] - share * sum[a]).abs() < 1e-8)
            .then_some(Pulls {
                from,
                forward,
                left,
                share,
            })
    }

    /// The score of a tap whose last tick of keys `k` is tick `i`, from where `pull` was learnt,
    /// all of it foreseen; `Err`: not sure.
    fn foresee_keys(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        pull: &Pulls,
        k: Keys,
        i: u32,
    ) -> Result<Option<f64>, ()> {
        let mut g = pull.from;
        cells
            .push(&mut g, pull.of(k), k.sneak)
            .map_err(|_: Refused| ())?;
        if !g.on_ground || (g.pos[1] - self.y).abs() > 1e-6 {
            return Ok(None);
        }
        let speed = g.vel[0].hypot(g.vel[2]);
        if (speed - jump::REST).abs() < glide::DRIFT {
            return Err(());
        }
        if i > 0 && speed < jump::REST {
            return Ok(Some((self.score)(g.pos)));
        }
        self.foresee_from(cells, g, i + 1)
    }

    /// The score of the resting point of the player `s` after a last tick of `keys` (tick `i`), that
    /// one run in the physics: what follows is foreseen if it can be. And whether all of it is from
    /// the physics.
    fn rest_after(
        &self,
        cells: &mut Cells<'_, '_, P, S>,
        mut s: P::State,
        keys: Keys,
        i: u32,
    ) -> (Option<f64>, bool) {
        match self.tick(&mut s, keys, i) {
            None => (None, true),
            Some(false) => (Some((self.score)(P::observe(&s).pos)), true),
            Some(true) => match self.foresee(cells, &s, i + 1) {
                Ok(sc) => (sc, false),
                Err(()) => (self.rest(s, i + 1), true),
            },
        }
    }

    /// [`Taps::run`] with the physics only for what the keys do ([`Taps::learn`]) and for the taps
    /// that can be the best: where the others come to rest is foreseen ([`crate::glide`]). `None`
    /// where that is not certain.
    fn foreseen(&self, start: &P::State) -> Option<Tap> {
        // (Written so that a NaN fails.)
        if !(self.half > 1e-3 && P::coasts(start)) {
            return None;
        }
        let mut cells = Cells::<P, S>::new(self.view, P::observe(start).pos, self.y)?;
        // The taps that can still win, in order, with their scores: foreseen, or from the physics
        // where the forecast was not sure (`best`: the least so far, right to the slack).
        let mut best = f64::INFINITY;
        let mut close: Vec<(Tap, f64, bool)> = Vec::new();
        let apart = |more: f64, less: f64| more - self.slack(more) > less + self.slack(less);
        // The keys' pull when walking, sneaking at once, and sneaking after the tick of crouching
        // that every tap of two ticks starts with.
        let (mut walk, mut sneak, mut after) = (None, None, None);
        let mut crouched = None;
        for tap @ (first, then) in Self::all() {
            let (from, keys, i, pull) = match then {
                None => {
                    let pull = if first.sneak { &mut sneak } else { &mut walk };
                    (start, first, 0, pull)
                }
                Some(k) => {
                    let crouch = || {
                        let mut s = *start;
                        self.tick(&mut s, CROUCH, 0).map(|_| s)
                    };
                    let Some(s) = &*crouched.get_or_insert_with(crouch) else {
                        continue;
                    };
                    (s, k, 1, &mut after)
                }
            };
            let sure = if keys == Keys::NONE {
                self.foresee(&mut cells, from, 0)
            } else {
                pull.get_or_insert_with(|| self.learn(&mut cells, from, keys.sneak, i))
                    .as_ref()
                    .ok_or(())
                    .and_then(|p| self.foresee_keys(&mut cells, p, keys, i))
            };
            let (sc, real) = match sure {
                Ok(sc) => (sc, false),
                Err(()) => self.rest_after(&mut cells, *from, keys, i),
            };
            let Some(sc) = sc else { continue };
            if best.is_finite() && apart(sc, best) {
                continue;
            }
            if best.is_finite() && apart(best, sc) {
                close.clear();
            }
            best = best.min(sc);
            close.push((tap, sc, real));
        }
        let mut found = (f64::INFINITY, (Keys::NONE, None));
        for (tap, foreseen, real) in close {
            if apart(foreseen, best) {
                continue;
            }
            let sc = if real {
                Some(foreseen)
            } else {
                self.end(start, tap)
            };
            if sc.is_none_or(|sc| (sc - foreseen).abs() > self.slack(foreseen)) {
                if cfg!(test) {
                    panic!("{:?}: {sc:?}, foreseen {foreseen}", P::VERSION);
                }
                return None;
            }
            if let Some(sc) = sc
                && sc < found.0 - 1e-9
            {
                found = (sc, tap);
            }
        }
        Some(found.1)
    }
}

/// What each movement key does to a player in its next tick ([`Taps::learn`]). Right to the
/// game's rounding only: it adds the keys up in `f32`, for each direction anew ([`glide::DRIFT`]).
struct Pulls {
    /// The player before it.
    from: Glide,
    /// The acceleration of the forward and of the left key; the keys opposite pull the other way.
    forward: [f64; 2],
    left: [f64; 2],
    /// The share of their sum two keys at once give.
    share: f64,
}

impl Pulls {
    /// The acceleration of the movement keys in `k`.
    fn of(&self, k: Keys) -> [f64; 2] {
        let axis = |a: bool, b: bool| f64::from(i8::from(a) - i8::from(b));
        let (f, l) = (axis(k.forward, k.back), axis(k.left, k.right));
        let share = if f != 0.0 && l != 0.0 {
            self.share
        } else {
            1.0
        };
        [0, 1].map(|a| share * (f * self.forward[a] + l * self.left[a]))
    }
}

/// Result of running the physics ahead with fixed keys.
#[derive(Clone, Copy, Debug)]
struct Roll {
    pos: [f64; 3],
    on_ground: bool,
    /// A horizontal collision happened.
    collided: bool,
}

/// Follows a [`Path`] tick by tick.
///
/// Pure (no I/O, no clock): it reads an [`Observation`] of the player and the world, and
/// answers with an aim target and keys. Where a decision depends on the physics (when to
/// jump off an edge, when to let go of the keys to land on a block, whether a step would
/// leave the floor) it runs `ghast-physics` a few ticks ahead from the observation, so a
/// simulated run ([`crate::simulate`]) and a live run make the same decisions.
///
/// Each tick is two calls, because the client turns toward the aim in whole mouse counts
/// and the keys must be chosen for the look the movement step will really use:
///
/// 1. [`Controller::aim`]: advances along the path and returns the look to aim at;
/// 2. the caller sets that aim and asks for the look this tick's movement will use
///    (`TickContext::planned_look` in ghast-client);
/// 3. [`Controller::keys`]: the keys (and a dig / place job) for that look.
///
/// It never gives up silently: [`Controller::progress`] turns [`Progress::Stuck`] or
/// [`Progress::OffPath`] and [`Controller::current_move`] names the move, to plan around.
///
/// ```
/// use ghast_pathfinder::{Config, Controller, ControllerConfig, Goal, MemorySource, Pathfinder, Progress, Version};
///
/// for &v in Version::ALL {
///     let mut world = MemorySource::new();
///     world.fill([-10, 63, -10], [10, 63, 10], v.block_state("stone").unwrap());
///     let path = Pathfinder::new(Config::default())
///         .plan(v, &world, [0, 64, 0], &Goal::Block([5, 64, 0]))
///         .unwrap();
///     let mut c = Controller::new(path, ControllerConfig::default());
///     // Each tick, with `obs` the player's observation:
/// #   let obs = ghast_pathfinder::Observation { pos: [0.5, 64.0, 0.5], vel: [0.0; 3],
/// #       on_ground: true, yaw: 0.0, pitch: 0.0, sprinting: false, food: 20 };
///     let (yaw, pitch) = c.aim(&obs, &world);
///     // ... the client turns toward (yaw, pitch); `look` is what this tick's movement uses.
///     let look = (yaw, pitch);
///     let cmd = c.keys(&obs, look, &world);
///     assert_eq!(c.progress(), Progress::Moving);
///     assert!(cmd.keys.forward || cmd.keys == ghast_physics::Keys::NONE);
/// }
/// ```
#[derive(Clone, Debug)]
pub struct Controller {
    path: Path,
    cfg: ControllerConfig,
    /// Index of the last step reached.
    reached: usize,
    progress: Progress,
    /// Best distance to the next step so far, and ticks since it improved.
    best: f64,
    idle: u32,
    off: u32,
    work: u32,
    /// This tick's aim target and the distance to the point it looks at.
    want: (f32, f32),
    aim_dist: f64,
    /// Length of the straight run ahead over plain walks with half steps at most.
    run_dist: f64,
    /// The gap jump of the current move.
    leap: Option<Leap>,
    /// The checked jump-up under way.
    hop: Option<Box<Hop>>,
    /// The move's keys would have left the floor: back to the centre of the last step first.
    recover: bool,
    /// This tick walks toward the last step's centre to line up for the move.
    aligning: bool,
    /// A drop found no clean way off the edge from where the player stood: line up on the
    /// take-off block's centre first (until the next step is reached).
    descend_align: bool,
    /// Times the player went back to an earlier step ([`MAX_REWINDS`] at most).
    rewinds: u32,
    /// Ticks since the keys last held forward.
    forward_ago: u32,
    /// Gap jumps the pre-jump check refused from this take-off so far.
    leap_tries: u32,
    /// Ticks the player has waited at this take-off for the end of an item's use.
    use_wait: u32,
    /// Gap jumps whose planned mode the pre-jump check refused (whole path).
    jump_refusals: u32,
    /// [`Live::carried`] before this tick's [`Controller::keys`] tracked it.
    carried_before: Carried,
    /// The live player beyond the observation (26.1 attributes, effects, level).
    live: Live,
    /// The break ticks the plan priced the digs at (the follower's tool table), for the
    /// work limit of a step.
    dig_ticks: Option<crate::plan::DigTicks>,
    /// Ticks the jobs of the current step may take ([`Controller::work_limit`]).
    work_limit: u32,
}

impl Controller {
    /// A controller at the start of `path`.
    #[must_use]
    pub fn new(path: Path, cfg: ControllerConfig) -> Self {
        let cfg_work_ticks = cfg.work_ticks;
        let progress = if path.steps.len() <= 1 {
            Progress::Arrived
        } else {
            Progress::Moving
        };
        Controller {
            path,
            cfg,
            reached: 0,
            progress,
            best: f64::INFINITY,
            idle: 0,
            off: 0,
            work: 0,
            want: (0.0, 0.0),
            aim_dist: 0.0,
            run_dist: 0.0,
            leap: None,
            hop: None,
            recover: false,
            aligning: false,
            descend_align: false,
            rewinds: 0,
            forward_ago: u32::MAX,
            leap_tries: 0,
            use_wait: 0,
            jump_refusals: 0,
            carried_before: Carried::None,
            live: Live::default(),
            dig_ticks: None,
            work_limit: cfg_work_ticks,
        }
    }

    /// The break ticks the path's digs were priced at (the follower's tool table): the work
    /// limit of a step with digs follows them.
    pub(crate) fn with_dig_ticks(mut self, ticks: Option<crate::plan::DigTicks>) -> Self {
        self.dig_ticks = ticks;
        self
    }

    /// Ticks the jobs of the next step may take: [`ControllerConfig::work_ticks`], or more
    /// for its digs: half as long again as their break ticks (the tool table's, else a bare
    /// hand on a block it cannot harvest, `100 × hardness`) plus a hit delay and a slot change
    /// each, and the turns between them.
    fn work_limit<S: BlockSource + ?Sized>(&self, w: &S) -> u32 {
        let step = &self.path.steps[self.reached + 1];
        if step.dig.is_empty() {
            return self.cfg.work_ticks;
        }
        let t = table(self.path.version);
        let mut sum = 40.0;
        for &p in &step.dig {
            let Some(raw) = w.raw_block(p[0], p[1], p[2]) else {
                continue;
            };
            let ticks = self
                .dig_ticks
                .as_ref()
                .and_then(|d| (d.0)(raw))
                .unwrap_or_else(|| {
                    f64::from(t.classes[t.index(raw) as usize].hardness.max(0.0)) * 100.0
                });
            sum += 1.5 * ticks + 12.0;
        }
        // (Saturating: an unbreakable block's infinite ticks.)
        self.cfg.work_ticks.max(sum.min(f64::from(u32::MAX)) as u32)
    }

    /// 26.1: the live client player (`ghast_client::TickContext::modern_player`), whose
    /// attributes (movement speed, step height, jump strength, scale, ...), effects, abilities,
    /// input timers and build height the one-tick look-ahead and the pre-jump check simulate
    /// with. Set it every tick before [`Controller::aim`] (the `Follower` does). Without it the
    /// look-ahead uses vanilla defaults rebuilt from the [`Observation`].
    #[cfg(ghast_modern)]
    pub fn set_modern_player(&mut self, player: &ghast_physics::modern::PlayerState) {
        self.live.set_modern(player);
    }

    /// Whether the player uses an item now (eats, draws a bow, holds a shield up:
    /// `ghast_client::TickContext::using_item`): it then walks at a fifth of its speed and does not
    /// sprint. The controller starts no gap jump meanwhile, breaks off the run to one, and its
    /// look-ahead counts with it. Set it every tick before [`Controller::aim`] (the `Follower`
    /// does).
    pub fn set_using_item(&mut self, on: bool) {
        self.live.using_item = on;
    }

    /// The world as the look-ahead of this tick ticks the player in it.
    fn view<'w, P: Physics, S: BlockSource + ?Sized>(&self, world: &'w S) -> SourceView<'w, P, S> {
        let mut view = SourceView::new(world);
        view.using_item = self.live.using_item;
        view
    }

    /// Ticks spent waiting at the current take-off for the end of an item's use, of the
    /// [`USE_WAIT`] that do not count as being stuck.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn use_wait(&self) -> u32 {
        self.use_wait
    }

    /// Goes on from the [`Controller::use_wait`] of an earlier path.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn with_use_wait(mut self, ticks: u32) -> Self {
        self.use_wait = ticks;
        self
    }

    /// The live player for the simulation that drives this controller.
    pub(crate) fn live_mut(&mut self) -> &mut Live {
        &mut self.live
    }

    /// The path being followed.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Index (into [`Path::steps`]) of the last step reached.
    #[must_use]
    pub fn reached(&self) -> usize {
        self.reached
    }

    /// Ends the path at step `k` (not before the step reached): the steps after it are
    /// dropped and the player stops there (the follower plans on from it).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn end_at(&mut self, k: usize) {
        // Not before the step a jump-up under way lands on.
        let k = k
            .max(self.reached)
            .max(self.hop.as_ref().map_or(0, |h| h.land));
        if k + 1 < self.path.steps.len() {
            self.path.steps.truncate(k + 1);
        }
    }

    /// The current state.
    #[must_use]
    pub fn progress(&self) -> Progress {
        self.progress
    }

    /// Gap jumps whose planned mode the pre-jump check refused so far.
    pub(crate) fn jump_refusals(&self) -> u32 {
        self.jump_refusals
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &ControllerConfig {
        &self.cfg
    }

    /// The point the controller walks to now: the centre of the next step's feet block at its
    /// feet height (`None` once the last step is reached).
    #[must_use]
    pub fn waypoint(&self) -> Option<[f64; 3]> {
        self.path.steps.get(self.reached + 1).map(Step::target)
    }

    /// Whether this tick's move needs the controller's own look: a dig / place / door job, a
    /// gap jump, a ladder, a pillar or a dig down (the movement-only mode of the follower aims
    /// for these).
    #[must_use]
    pub(crate) fn needs_look(&self) -> bool {
        self.progress == Progress::Working
            || self.leap.is_some()
            || self.path.steps.get(self.reached + 1).is_some_and(|s| {
                matches!(
                    s.kind,
                    MoveKind::Parkour { .. }
                        | MoveKind::ClimbUp
                        | MoveKind::ClimbDown
                        | MoveKind::ClimbExit
                        | MoveKind::Pillar
                        | MoveKind::DigDown
                        | MoveKind::Door { .. }
                )
            })
    }

    /// Movement only: `planned` (this tick's keys for the controller's own look) pressed for
    /// the look `look` instead: of the eight key directions, the one whose next ticks end
    /// closest to the next step, without leaving the floor where the path does not go (jump
    /// and sneak kept; the sprint key only with forward).
    pub(crate) fn steer_keys<S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        planned: Keys,
        look: (f32, f32),
        world: &S,
    ) -> Keys {
        match self.path.version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => self.steer_as::<P18, S>(obs, planned, look, world),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => self.steer_as::<P12, S>(obs, planned, look, world),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => self.steer_as::<P16, S>(obs, planned, look, world),
            #[cfg(feature = "v26_1")]
            Version::V26_1 => self.steer_as::<P26, S>(obs, planned, look, world),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => self.steer_as::<P262, S>(obs, planned, look, world),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => self.steer_as::<P263, S>(obs, planned, look, world),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => self.steer_as::<P264, S>(obs, planned, look, world),
        }
    }

    fn steer_as<P: Physics, S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        planned: Keys,
        look: (f32, f32),
        world: &S,
    ) -> Keys {
        if !(planned.forward || planned.back || planned.left || planned.right) {
            return planned;
        }
        let view = self.view::<P, S>(world);
        let Some(goal) = self.waypoint() else {
            return planned;
        };
        let mut best = (f64::INFINITY, planned);
        for (f, s) in [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ] {
            let k = Keys {
                forward: f > 0,
                back: f < 0,
                left: s > 0,
                right: s < 0,
                sprint: planned.sprint && f > 0,
                ..planned
            };
            let (end, floor) = self.ahead::<P, S>(&view, obs, k, look);
            let d = hdist(end, goal) + (end[1] - goal[1]).abs() + if floor { 0.0 } else { 100.0 };
            if d < best.0 {
                best = (d, k);
            }
        }
        best.1
    }

    /// Where `keys` held for [`STEER_TICKS`] ticks at `look` take the player, and whether it
    /// stayed on a floor or over the path.
    fn ahead<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        keys: Keys,
        look: (f32, f32),
    ) -> ([f64; 3], bool) {
        let mut s = P::from_observation(obs, &self.live);
        let mut floor = true;
        for _ in 0..STEER_TICKS {
            P::tick(&mut s, keys, look.0, look.1, view);
            let o = P::observe(&s);
            floor &= o.on_ground || self.allowed_column(o.pos);
        }
        (P::observe(&s).pos, floor)
    }

    /// The move (`from`, `to` feet blocks) the controller is on: after [`Progress::Stuck`] /
    /// [`Progress::OffPath`] the move that failed, for [`Pathfinder::plan_avoiding`].
    #[must_use]
    pub fn current_move(&self) -> Option<([i32; 3], [i32; 3])> {
        let s = &self.path.steps;
        (self.reached + 1 < s.len()).then(|| (s[self.reached].pos, s[self.reached + 1].pos))
    }

    /// The door, gate or trapdoor the next step leads through.
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn door_ahead(&self) -> Option<[i32; 3]> {
        match self.path.steps.get(self.reached + 1)?.kind {
            MoveKind::Door { block } => Some(block),
            _ => None,
        }
    }

    fn class<S: BlockSource + ?Sized>(&self, w: &S, p: [i32; 3]) -> Class {
        let t: &Table = table(self.path.version);
        match w.raw_block(p[0], p[1], p[2]) {
            Some(raw) => t.classes[t.index(raw) as usize],
            None => Class::UNKNOWN,
        }
    }

    /// Whether a body standing at step `s` has its feet or its head in water.
    fn wet<S: BlockSource + ?Sized>(&self, w: &S, s: &Step) -> bool {
        let head = (s.feet_y + EYES).floor() as i32;
        self.class(w, s.pos).has(flag::WATER)
            || self.class(w, [s.pos[0], head, s.pos[2]]).has(flag::WATER)
    }

    /// The pending dig / place job of the next step.
    fn job<S: BlockSource + ?Sized>(&self, w: &S) -> Option<Job> {
        let t = self.path.steps.get(self.reached + 1)?;
        for &d in &t.dig {
            if self.class(w, d).has(flag::SOLID) {
                return Some(Job::Dig(d));
            }
        }
        if let Some(p) = t.place
            && !self.class(w, p.pos).has(flag::SUPPORT)
        {
            return Some(Job::Place(p));
        }
        if let MoveKind::Door { block } = t.kind
            && self.door_in_way(w, self.reached + 1, block)
        {
            return Some(Job::Open(block));
        }
        None
    }

    /// Whether the door or gate at `b` (as the world has it now) blocks the move to step `k`.
    fn door_in_way<S: BlockSource + ?Sized>(&self, w: &S, k: usize, b: [i32; 3]) -> bool {
        let (f, t) = (&self.path.steps[k - 1], &self.path.steps[k]);
        let c = door::class_at(self.path.version, w, b);
        if !c.has(flag::SOLID) {
            return false;
        }
        if !c.has(flag::PANEL) {
            // A closed fence gate or trapdoor.
            return c.has(flag::OPENABLE);
        }
        let (dx, dz) = (t.pos[0] - f.pos[0], t.pos[2] - f.pos[2]);
        if b[0] == f.pos[0] && b[2] == f.pos[2] {
            c.wall == door::wall_of(dx, dz)
        } else {
            c.wall == door::wall_of(-dx, -dz)
        }
    }

    /// Advances along the path from `obs` and returns the look (yaw, pitch) to aim at this
    /// tick. Call once per tick, before [`Controller::keys`].
    pub fn aim<S: BlockSource + ?Sized>(&mut self, obs: &Observation, world: &S) -> (f32, f32) {
        self.update(obs, world);
        if matches!(
            self.progress,
            Progress::Arrived | Progress::Stuck | Progress::OffPath
        ) {
            self.want = (obs.yaw, obs.pitch);
            return self.want;
        }
        if let Some(h) = &self.hop
            && h.live
        {
            // A checked jump-up in flight: the look the check ran with.
            self.want = h.look;
            return self.want;
        }
        if let Some(job) = self.job(world) {
            if self.progress != Progress::Working
                && self.path.steps[self.reached + 1].kind == MoveKind::DigDown
                && !self.over_centre(obs)
            {
                // Digging the floor away only drops a player whose box is inside the block's
                // column: get there first (looking down at the block meanwhile).
                self.progress = Progress::Moving;
                let eyes = [obs.pos[0], obs.pos[1] + EYES, obs.pos[2]];
                let d = self.path.steps[self.reached + 1].dig[0];
                self.want = look_at(eyes, centre(d));
                return self.want;
            }
            if self.progress != Progress::Working {
                self.work = 0;
                self.work_limit = self.work_limit(world);
            }
            self.progress = Progress::Working;
            let p = match job {
                Job::Dig(d) => centre(d),
                Job::Place(_) if self.path.steps[self.reached + 1].kind == MoveKind::Pillar => {
                    // Straight down at the floor.
                    self.want = (obs.yaw, 90.0);
                    return self.want;
                }
                Job::Place(pl) if pl.face()[1] == 0 => {
                    // Facing back over the edge, down at the side face of the floor block.
                    let [fx, _, fz] = pl.face();
                    let c = place_point(pl);
                    let eyes = [obs.pos[0], obs.pos[1] + EYES, obs.pos[2]];
                    let along = (eyes[0] - c[0]) * f64::from(fx) + (eyes[2] - c[2]) * f64::from(fz);
                    let pitch = (eyes[1] - c[1]).atan2(along.max(0.05)).to_degrees();
                    self.want = (dir_yaw(-fx, -fz), pitch as f32);
                    return self.want;
                }
                Job::Place(pl) => place_point(pl),
                Job::Open(b) => {
                    // The middle of the door's slab (or of the gate).
                    let mut q = centre(b);
                    let c = door::class_at(self.path.version, world, b);
                    if c.has(flag::PANEL) {
                        let (sx, sz) = wall_dir(c.wall);
                        q[0] += f64::from(sx) * (0.5 - DOOR_HALF_THICKNESS);
                        q[2] += f64::from(sz) * (0.5 - DOOR_HALF_THICKNESS);
                    } else if c.has(flag::SOLID) {
                        // A gate's bars, a closed trapdoor's flat slab: the middle of its height.
                        q[1] = f64::from(b[1]) + f64::from(c.bottom + c.top_any) / 2.0;
                    }
                    q
                }
            };
            let eyes = [obs.pos[0], obs.pos[1] + EYES, obs.pos[2]];
            self.want = look_at(eyes, p);
            return self.want;
        }
        if self.progress == Progress::Working {
            // The job is done: measure progress afresh.
            self.best = f64::INFINITY;
            self.idle = 0;
        }
        self.progress = Progress::Moving;
        let yaw = self.move_yaw(obs, world);
        self.want = (yaw, obs.pitch.clamp(-25.0, 25.0));
        self.want
    }

    /// The keys (and dig / place job) for this tick, given the look the movement step will
    /// use (`look`, after the client's turn toward [`Controller::aim`]'s target).
    pub fn keys<S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Command {
        match self.path.version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => self.keys_as::<P18, S>(obs, look, world),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => self.keys_as::<P12, S>(obs, look, world),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => self.keys_as::<P16, S>(obs, look, world),
            #[cfg(feature = "v26_1")]
            Version::V26_1 => self.keys_as::<P26, S>(obs, look, world),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => self.keys_as::<P262, S>(obs, look, world),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => self.keys_as::<P263, S>(obs, look, world),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => self.keys_as::<P264, S>(obs, look, world),
        }
    }

    /// [`Controller::keys`] with the path's version known at compile time (`P::VERSION` must be
    /// the path's version). The simulation, which already runs one version's body, calls this
    /// directly: matching on the version again would compile the controller once per pair of
    /// body and path versions, of which only the equal pairs can run.
    pub(crate) fn keys_as<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Command {
        debug_assert_eq!(P::VERSION, self.path.version);
        let c = self.keys_now::<P, S>(obs, look, world);
        self.forward_ago = if c.keys.forward {
            0
        } else {
            self.forward_ago.saturating_add(1)
        };
        self.carried_before = self.live.carried;
        if tracks(P::VERSION) {
            self.track_as::<P, S>(obs, look, c.keys, world);
        }
        c
    }

    /// The keys and look actually pressed this tick when they differ from what
    /// [`Controller::keys`] returned (the follower's movement-only steering).
    pub(crate) fn pressed<S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        keys: Keys,
        world: &S,
    ) {
        self.live.carried = self.carried_before;
        self.track(obs, look, keys, world);
    }

    /// 1.8 – 1.16: what the client carries into the next tick (the sprint double-tap timer,
    /// this tick's movement input), from this tick's keys run once in the physics: the
    /// look-ahead and the pre-jump check rebuild the player with it.
    fn track<S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        keys: Keys,
        world: &S,
    ) {
        match self.path.version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => self.track_as::<P18, S>(obs, look, keys, world),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => self.track_as::<P12, S>(obs, look, keys, world),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => self.track_as::<P16, S>(obs, look, keys, world),
            // 26.x: the client's live player state carries it.
            #[allow(unreachable_patterns)]
            _ => {
                let _ = (obs, look, keys, world);
            }
        }
    }

    // Never inlined: the legacy physics tick would otherwise be copied into every caller.
    #[inline(never)]
    fn track_as<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        keys: Keys,
        world: &S,
    ) {
        let view = self.view::<P, S>(world);
        let mut s = P::from_observation(obs, &self.live);
        P::tick(&mut s, keys, look.0, look.1, &view);
        P::carry(&mut self.live, &s);
    }

    fn keys_now<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Command {
        let (yaw, pitch) = self.want;
        match self.progress {
            Progress::Arrived | Progress::Stuck | Progress::OffPath => {
                return Command::idle(yaw, pitch);
            }
            Progress::Working => {
                self.work += 1;
                if self.work > self.work_limit {
                    self.progress = Progress::Stuck;
                    return Command::idle(yaw, pitch);
                }
                let mut c = Command::idle(yaw, pitch);
                match self.job(world) {
                    Some(Job::Dig(d)) => c.dig = Some(d),
                    Some(Job::Place(p)) if self.moving_place(p) => {
                        let (keys, ready) = self.place_keys::<P, S>(obs, look, world, p);
                        c.keys = keys;
                        if ready {
                            c.place = Some(p);
                        }
                    }
                    Some(Job::Place(p)) => c.place = Some(p),
                    Some(Job::Open(b)) => c.interact = Some(b),
                    None => {}
                }
                return c;
            }
            Progress::Moving => {}
        }
        let keys = self.move_keys::<P, S>(obs, look, world);
        Command {
            keys,
            yaw,
            pitch,
            dig: None,
            place: None,
            interact: None,
        }
    }

    /// `true` when the player stands at step `k` the way the planner expects.
    fn at(&self, k: usize, obs: &Observation) -> bool {
        let steps = &self.path.steps;
        let s = &steps[k];
        let fb = Pathfinder::start_block(obs.pos);
        let in_col = fb[0] == s.pos[0] && fb[2] == s.pos[2];
        match s.node {
            NodeKind::Ground => {
                if !obs.on_ground || (obs.pos[1] - s.feet_y).abs() >= 0.02 {
                    return false;
                }
                if in_col {
                    return true;
                }
                // Standing on this step's floor with the centre still over the previous step
                // (at another height) or already over the next one: the box is 0.6 wide.
                // Over the previous step, a sliver of the box on this step's floor is not
                // enough: the next move may turn and carry the box back off it.
                let col = |n: &Step| n.pos[0] == fb[0] && n.pos[2] == fb[2];
                (over(obs.pos, s.pos, 0.3) && steps.get(k + 1).is_some_and(col))
                    || (k > 0
                        && col(&steps[k - 1])
                        && (steps[k - 1].feet_y - s.feet_y).abs() > 0.02
                        && over(obs.pos, s.pos, 0.3 - MIN_STEP_OVERLAP))
            }
            // In the water column: from two blocks under the cell (sinking after a fall) up
            // to floating with the feet just under its top.
            NodeKind::Swim => {
                in_col
                    && obs.pos[1] < f64::from(s.pos[1]) + 0.9
                    && obs.pos[1] > f64::from(s.pos[1]) - 2.5
            }
            NodeKind::Climb => in_col && (fb[1] == s.pos[1] || (obs.pos[1] - s.feet_y).abs() < 0.5),
        }
    }

    /// `true` when the player stands on the floor of step `k`, with any part of the box.
    fn on_floor(&self, k: usize, obs: &Observation) -> bool {
        let s = &self.path.steps[k];
        obs.on_ground && (obs.pos[1] - s.feet_y).abs() < 0.02 && over(obs.pos, s.pos, 0.3)
    }

    fn update<S: BlockSource + ?Sized>(&mut self, obs: &Observation, world: &S) {
        if matches!(
            self.progress,
            Progress::Arrived | Progress::Stuck | Progress::OffPath
        ) {
            return;
        }
        let last = self.path.steps.len() - 1;
        let hi = (self.reached + 3).min(last);
        if obs.on_ground
            && let Some(h) = self.hop.take()
            && !(self.reached + 1..=hi).any(|k| self.at(k, obs))
            && !self.on_floor(self.reached + 1, obs)
        {
            // A jump-up that came down short of its step: from the step it started at again.
            self.reached = h.from;
        }
        let hi = (self.reached + 3).min(last);
        for k in (self.reached + 1..=hi).rev() {
            if self.at(k, obs) && (k < last || (self.arrived_at_end(obs) && self.in_end_block(obs)))
            {
                // Never skip a step whose dig / place is still pending.
                let skipped_job = (self.reached + 1..=k).any(|j| {
                    let s = &self.path.steps[j];
                    s.dig.iter().any(|&d| self.class(world, d).has(flag::SOLID))
                        || s.place
                            .is_some_and(|p| !self.class(world, p.pos).has(flag::SUPPORT))
                        || matches!(s.kind, MoveKind::Door { block } if self.door_in_way(world, j, block))
                });
                if skipped_job {
                    continue;
                }
                self.reached = k;
                self.best = f64::INFINITY;
                self.idle = 0;
                self.off = 0;
                self.leap = None;
                self.use_wait = 0;
                self.hop = None;
                self.recover = false;
                self.descend_align = false;
                break;
            }
        }
        if self.reached == last {
            self.progress = Progress::Arrived;
            return;
        }
        if self.progress == Progress::Working {
            // The work itself takes its time (`work_limit`), but a player knocked or carried
            // away from it cannot reach it any more.
            self.track_off_path(obs);
            return;
        }
        self.rewind(obs);
        let t = self.path.steps[self.reached + 1].target();
        let d = hdist(obs.pos, t) + (obs.pos[1] - t[1]).abs();
        if d < self.best - 0.05 {
            self.best = d;
            self.idle = 0;
        } else if self.live.using_item
            && matches!(self.leap, Some(Leap::Settle(..)))
            && self.use_wait < USE_WAIT
        {
            // At a take-off until the meal is eaten: nothing is wrong with the jump.
            self.use_wait += 1;
        } else {
            self.idle += 1;
            if self.idle > self.cfg.stuck_ticks {
                self.progress = Progress::Stuck;
                return;
            }
        }
        if self.hop.as_ref().is_some_and(|h| h.live) {
            // On the checked trajectory of a jump-up (it starts a step or two before its step).
            self.off = 0;
        } else {
            self.track_off_path(obs);
        }
    }

    /// Counts the ticks in a row the player is off its path; too many end the walk.
    fn track_off_path(&mut self, obs: &Observation) {
        if self.off_path(obs) {
            self.off += 1;
            if self.off > self.cfg.off_path_ticks {
                self.progress = Progress::OffPath;
            }
        } else {
            self.off = 0;
        }
    }

    /// Back to an earlier step the player stands on again (slid or dropped back off the
    /// floor it had reached, e.g. off the edge of a block it stepped up onto): its move is
    /// tried again from there instead of pushing on toward a step out of reach. Only over
    /// plain walks, steps up and down, and a few times per path.
    fn rewind(&mut self, obs: &Observation) {
        if self.rewinds >= MAX_REWINDS || !obs.on_ground || self.at(self.reached, obs) {
            return;
        }
        let fb = Pathfinder::start_block(obs.pos);
        for k in (self.reached.saturating_sub(2)..self.reached).rev() {
            let s = &self.path.steps[k];
            let ok = fb[0] == s.pos[0]
                && fb[2] == s.pos[2]
                && (obs.pos[1] - s.feet_y).abs() < 0.02
                && self.can_rewind_to(k);
            if ok {
                self.reached = k;
                self.rewinds += 1;
                self.best = f64::INFINITY;
                self.off = 0;
                self.leap = None;
                self.hop = None;
                self.recover = false;
                self.descend_align = false;
                return;
            }
        }
    }

    fn arrived_at_end(&self, obs: &Observation) -> bool {
        let s = self.path.steps.last().expect("non-empty path");
        hdist(obs.pos, s.target()) <= self.cfg.arrive_radius
    }

    /// Swimming or climbing to the path's end: the feet are in its block ([`Controller::at`]
    /// takes a swimmer up to 2.5 blocks below a step, enough to go on from it, not to end on
    /// it). `true` for an end on a floor.
    fn in_end_block(&self, obs: &Observation) -> bool {
        let s = self.path.steps.last().expect("non-empty path");
        s.node == NodeKind::Ground || Pathfinder::start_block(obs.pos)[1] == s.pos[1]
    }

    /// After the server answered the client's block predictions: the player still stands at
    /// the path's end, with the last step's digs still open and its placed block still there
    /// (a refused dig puts the block back and may move the player back to where it was dug;
    /// a refused place takes the block away and the player falls).
    pub(crate) fn end_holds<S: BlockSource + ?Sized>(&self, obs: &Observation, world: &S) -> bool {
        let steps = &self.path.steps;
        let last = steps.len() - 1;
        let s = &steps[last];
        (last == 0 || (self.at(last, obs) && self.arrived_at_end(obs)))
            && s.dig
                .iter()
                .all(|&d| !self.class(world, d).has(flag::SOLID))
            && s.place
                .is_none_or(|p| self.class(world, p.pos).has(flag::SUPPORT))
    }

    /// At the path's end, arrived inside the stop tolerance: this tick's keys toward the end
    /// block's centre, for a follower that needs the player there (the planner judged a
    /// [`crate::Goal::Reach`] at the centre). Nothing while the player still moves or is in the
    /// air; from rest, the one-tick key tap whose resting point is nearest the centre without
    /// leaving the floor. `None` at rest when no tap gets nearer than standing still.
    pub(crate) fn centre_end<S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Option<Keys> {
        match self.path.version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => self.centre_end_as::<P18, S>(obs, look, world),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => self.centre_end_as::<P12, S>(obs, look, world),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => self.centre_end_as::<P16, S>(obs, look, world),
            #[cfg(feature = "v26_1")]
            Version::V26_1 => self.centre_end_as::<P26, S>(obs, look, world),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => self.centre_end_as::<P262, S>(obs, look, world),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => self.centre_end_as::<P263, S>(obs, look, world),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => self.centre_end_as::<P264, S>(obs, look, world),
        }
    }

    // Never inlined: one copy per version, called only at a `Reach` path's end.
    #[inline(never)]
    fn centre_end_as<P: Physics, S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Option<Keys> {
        if !obs.on_ground || obs.vel[0].hypot(obs.vel[2]) >= 0.003 {
            return Some(Keys::NONE);
        }
        let view = self.view::<P, S>(world);
        let end = self.path.steps.last().expect("non-empty path");
        let k = self.centre_tap::<P, S>(&view, obs, look, end);
        (k != Keys::NONE).then_some(k)
    }

    /// At the path's end: the feet where the player comes to rest on the ground with `first`
    /// pressed this tick and every key released after it (on ice, blue ice or after a landing
    /// that can be far from here). `None` when it does not come to rest on the ground within
    /// [`COAST_TICKS`] (a slide off an edge into a long fall), and on a path that ends swimming
    /// or climbing: the player sinks or slides down there once the keys are released, so there
    /// is no resting point to judge.
    pub(crate) fn coast_rest<S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
        first: Keys,
    ) -> Option<[f64; 3]> {
        if self
            .path
            .steps
            .last()
            .is_some_and(|s| s.node != NodeKind::Ground)
        {
            return None;
        }
        match self.path.version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => self.coast_rest_as::<P18, S>(obs, look, world, first),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => self.coast_rest_as::<P12, S>(obs, look, world, first),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => self.coast_rest_as::<P16, S>(obs, look, world, first),
            #[cfg(feature = "v26_1")]
            Version::V26_1 => self.coast_rest_as::<P26, S>(obs, look, world, first),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => self.coast_rest_as::<P262, S>(obs, look, world, first),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => self.coast_rest_as::<P263, S>(obs, look, world, first),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => self.coast_rest_as::<P264, S>(obs, look, world, first),
        }
    }

    // Never inlined: one copy per version, called only at a path's end.
    #[inline(never)]
    fn coast_rest_as<P: Physics, S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
        first: Keys,
    ) -> Option<[f64; 3]> {
        let view = self.view::<P, S>(world);
        let mut s = P::from_observation(obs, &self.live);
        let mut last = obs.pos;
        for i in 0..COAST_TICKS {
            let k = if i == 0 { first } else { Keys::NONE };
            P::tick(&mut s, k, look.0, look.1, &view);
            let o = P::observe(&s);
            // At rest: on the ground and no longer moving at all (the physics zeroes the
            // last small speed), so a slow slide's last few hundredths count too.
            if o.on_ground
                && o.vel[0].hypot(o.vel[2]) < 0.003
                && hdist(o.pos, last) < 1e-6
                && (o.pos[1] - last[1]).abs() < 1e-6
            {
                return Some(o.pos);
            }
            last = o.pos;
        }
        None
    }

    /// At rest at the path's end on a slippery floor, where no key tap at the present look gets
    /// nearer the end's centre ([`Controller::centre_end`]): the tap to turn for. Every tap slides
    /// the player about as far, so one lands on the centre only from that far away; from nearer,
    /// two do, the first of them off to the side (the two and the way to the centre make a
    /// triangle with two equal sides). Asked again from where the first came to rest, this finds
    /// the second.
    ///
    /// `None`: no tap found that comes to rest where `reached` holds, nor one that another could
    /// follow there. At most 11 taps are run to rest in the physics, about 20 ticks each on ice
    /// and blue ice.
    pub(crate) fn turned_tap<S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
        reached: impl Fn([f64; 3]) -> bool,
    ) -> Option<TurnedTap> {
        let below = Pathfinder::start_block(obs.pos);
        let floor = self.class(world, [below[0], below[1] - 1, below[2]]);
        if !floor.has(flag::SLIPPERY) {
            return None;
        }
        let c = self.path.steps.last().expect("non-empty path").target();
        // The tap that moves the player from `from` along `bearing`: its yaw, its key (the
        // straight one that needs the least turn) and where the player comes to rest, on the same
        // floor.
        let tap = |from: [f64; 3], bearing: f32| {
            let turn = |off: f32| wrap(bearing - off - look.0);
            let straight = DIRS.iter().step_by(2);
            let &(forward, back, left, right, off) = straight
                .min_by(|a, b| turn(a.4).abs().total_cmp(&turn(b.4).abs()))
                .expect("four keys");
            let keys = Keys {
                forward,
                back,
                left,
                right,
                sneak: true,
                ..Keys::NONE
            };
            let still = Observation {
                pos: from,
                vel: [0.0; 3],
                ..*obs
            };
            let yaw = look.0 + turn(off);
            let rest = self.coast_rest(&still, (yaw, look.1), world, keys)?;
            ((rest[1] - from[1]).abs() < 1e-6).then_some(TurnedTap { yaw, keys, rest })
        };
        // The tap from `from` toward the centre that ends in the goal. A slide's slow end is cut
        // off per axis, which bends it: the bearing is corrected by what the last try was off.
        // Without one: how far the last try went.
        let hit = |from: [f64; 3]| {
            let want = yaw_to(from, c);
            let (mut bearing, mut far) = (want, 0.0);
            for _ in 0..TURNED_AIMS {
                let Some(t) = tap(from, bearing) else {
                    break;
                };
                if reached(t.rest) {
                    return Ok(t);
                }
                bearing += wrap(want - yaw_to(from, t.rest));
                far = hdist(from, t.rest);
            }
            Err(far)
        };
        let far = match hit(obs.pos) {
            Ok(t) => return Some(t),
            Err(far) => far,
        };
        let apart = (hdist(obs.pos, c) / (2.0 * far))
            .min(1.0)
            .acos()
            .to_degrees() as f32;
        let bearing = yaw_to(obs.pos, c);
        [1.0, -1.0].into_iter().find_map(|side| {
            let t = tap(obs.pos, bearing + side * apart)?;
            (reached(t.rest) || hit(t.rest).is_ok()).then_some(t)
        })
    }

    /// On the ground on a slippery floor (ice, blue ice), walking the move to step `t` (from
    /// `f`, direction `d`) of a straight, level run of plain walks that ends the path, at most
    /// [`SLIDE_RANGE`] from its end.
    fn slide_run<S: BlockSource + ?Sized>(
        &self,
        world: &S,
        obs: &Observation,
        f: &Step,
        t: &Step,
        d: (i32, i32),
    ) -> bool {
        let steps = &self.path.steps;
        let fb = Pathfinder::start_block(obs.pos);
        let level = |s: &Step, p: &Step| {
            s.kind == MoveKind::Walk
                && plain(s)
                && (s.pos[0] - p.pos[0], s.pos[2] - p.pos[2]) == d
                && (s.feet_y - p.feet_y).abs() < 0.02
        };
        obs.on_ground
            && level(t, f)
            && hdist(obs.pos, steps[steps.len() - 1].target()) <= SLIDE_RANGE
            && self
                .class(world, [fb[0], fb[1] - 1, fb[2]])
                .has(flag::SLIPPERY)
            && (self.reached + 2..steps.len()).all(|j| level(&steps[j], &steps[j - 1]))
    }

    /// On a [`Controller::slide_run`]: this tick's keys when it is time to let go, `None` to
    /// walk on with `keys`. Of this tick's candidates (nothing, `keys` sneaking, a sneaking or
    /// a full brake against the motion; each one tick, then a slide with the keys released),
    /// the one whose slide ends nearest the end block's centre, when it ends on that block,
    /// level, within 0.8 of the stop tolerance of the centre, and no farther from it than the
    /// slide after one more tick of `keys`. Taken again every tick of the slide, it steers the
    /// player to rest near the centre.
    fn slide_release<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        keys: Keys,
    ) -> Option<Keys> {
        let e = self.path.steps.last().expect("non-empty path");
        let c = e.target();
        let ends = |first: Keys| -> Option<f64> {
            let mut s = P::from_observation(obs, &self.live);
            let mut last = obs.pos;
            for i in 0..COAST_TICKS {
                let k = if i == 0 { first } else { Keys::NONE };
                P::tick(&mut s, k, look.0, look.1, view);
                let o = P::observe(&s);
                if !o.on_ground || (o.pos[1] - e.feet_y).abs() > 0.02 {
                    return None;
                }
                if o.vel[0].hypot(o.vel[2]) < 0.003 && hdist(o.pos, last) < 1e-6 {
                    let fb = Pathfinder::start_block(o.pos);
                    return (fb[0] == e.pos[0] && fb[2] == e.pos[2]).then(|| hdist(o.pos, c));
                }
                last = o.pos;
            }
            None
        };
        let brake = Self::brake_keys(obs, look);
        let soft = |k: Keys| Keys {
            sneak: true,
            sprint: false,
            ..k
        };
        let mut best: Option<(f64, Keys)> = None;
        for k in [Keys::NONE, soft(keys), soft(brake), brake] {
            if let Some(d) = ends(k)
                && best.is_none_or(|b| d < b.0 - 1e-9)
            {
                best = Some((d, k));
            }
        }
        let (d, k) = best?;
        (d <= self.cfg.arrive_radius * 0.8 && ends(keys).is_none_or(|d1| d <= d1)).then_some(k)
    }

    /// The keys that brake a horizontal slide hardest: the direction against the motion,
    /// relative to `look`'s yaw. Nothing when the player does not move.
    pub(crate) fn brake_keys(obs: &Observation, look: (f32, f32)) -> Keys {
        if obs.vel[0].hypot(obs.vel[2]) < 1e-9 {
            return Keys::NONE;
        }
        let against = [obs.pos[0] - obs.vel[0], obs.pos[1], obs.pos[2] - obs.vel[2]];
        dir_keys(look.0, yaw_to(obs.pos, against)).0
    }

    fn off_path(&self, obs: &Observation) -> bool {
        let a = self.path.steps[self.reached].target();
        let b = self.path.steps[self.reached + 1].target();
        let swim = self.path.steps[self.reached].node == NodeKind::Swim
            || self.path.steps[self.reached + 1].node == NodeKind::Swim;
        if obs.pos[1] < a[1].min(b[1]) - if swim { 3.0 } else { 1.0 } {
            return true;
        }
        segment_dist(obs.pos, a, b) > 1.0
    }

    /// The yaw to move with toward the next step.
    fn move_yaw<S: BlockSource + ?Sized>(&mut self, obs: &Observation, world: &S) -> f32 {
        let steps = &self.path.steps;
        let last = steps.len() - 1;
        let f = &steps[self.reached];
        let t = &steps[self.reached + 1];
        let (dx, dz) = (t.pos[0] - f.pos[0], t.pos[2] - f.pos[2]);
        self.aim_dist = hdist(obs.pos, t.target());
        self.run_dist = 0.0;
        self.aligning = false;
        if self.recover {
            let fc = f.target();
            let d = hdist(obs.pos, fc);
            if d < 0.2 || !obs.on_ground {
                self.recover = false;
            } else {
                self.aim_dist = d;
                return yaw_to(obs.pos, fc);
            }
        }
        match t.kind {
            MoveKind::ClimbUp => {
                if let Some((wx, wz)) = self.climb_wall(world, f.pos) {
                    return dir_yaw(wx, wz);
                }
            }
            MoveKind::Descend if dx == 0 || dz == 0 => {
                if !self.descend_align {
                    // Facing along the move; the keys pick the way off the edge (strafing
                    // included) whose landing the physics finds clean.
                    self.aim_dist = hdist(obs.pos, t.target());
                    return dir_yaw(dx.signum(), dz.signum());
                }
                // Walk off straight: a box sticking out sideways can catch a neighbouring
                // block (or step up onto it).
                let fc = f.target();
                if obs.on_ground
                    && over(obs.pos, f.pos, 0.3)
                    && lateral(obs.pos, fc, dx.signum(), dz.signum()) > 0.15
                    && hdist(obs.pos, fc) > 0.05
                {
                    self.aligning = true;
                    self.aim_dist = hdist(obs.pos, fc);
                    return yaw_to(obs.pos, fc);
                }
            }
            MoveKind::ClimbDown => {
                // A fixed yaw: the keys keep the player over the ladder.
                if dx != 0 || dz != 0 {
                    return dir_yaw(dx.signum(), dz.signum());
                }
                return obs.yaw;
            }
            MoveKind::Parkour { .. } => {
                // Facing along the run (along the axis, or a diagonal jump straight at the
                // landing's centre); once running, the yaw stays where the run began.
                return match self.leap {
                    Some(Leap::Run(_, yaw, ..) | Leap::Air(_, yaw, _)) => yaw,
                    _ => {
                        Frame::of((dx, dz)).map_or(obs.yaw, |(fr, along, side)| fr.yaw(along, side))
                    }
                };
            }
            _ => {}
        }
        // How far the path runs straight on from here over plain walks whose floors differ by
        // half steps at most (slabs, soul sand): sprinting is fine along it even where the aim
        // stops short at a half step.
        self.run_dist = 0.0;
        if matches!(t.kind, MoveKind::Walk | MoveKind::Diagonal) && plain(t) {
            let mut end = self.reached + 1;
            for j in self.reached + 2..=(self.reached + 6).min(last) {
                let (s, p) = (&steps[j], &steps[j - 1]);
                if matches!(s.kind, MoveKind::Walk | MoveKind::Diagonal)
                    && plain(s)
                    && (s.pos[0] - p.pos[0], s.pos[2] - p.pos[2]) == (dx, dz)
                    && (s.feet_y - p.feet_y).abs() <= 0.6
                {
                    end = j;
                } else {
                    break;
                }
            }
            self.run_dist = hdist(obs.pos, steps[end].target());
        }
        // Look ahead along a straight run of plain walks on one level.
        let mut k = self.reached + 1;
        // Well off the axis of a straight run (landed off-centre after a drop), a far aim point
        // lines up too slowly: the box would ride along a neighbouring column (and step up onto
        // it). Aim at the next step first.
        let off_axis =
            (dx == 0) != (dz == 0) && lateral(obs.pos, t.target(), dx, dz) > LOOK_AHEAD_LATERAL;
        if matches!(t.kind, MoveKind::Walk | MoveKind::Diagonal) && plain(t) && !off_axis {
            for j in self.reached + 2..=(self.reached + 4).min(last) {
                let s = &steps[j];
                let p = &steps[j - 1];
                // One level means one floor height, not one block row: a walk down from a
                // block onto a slab and on off its other side is two half drops, and aiming
                // past the slab carries the player beyond the next column.
                // Along one direction, or (a heading between the axis and the diagonal: walks
                // and diagonals taking turns) while the straight line to the step passes close
                // to every step centre before it.
                let along = (s.pos[0] - p.pos[0], s.pos[2] - p.pos[2]) == (dx, dz)
                    || (self.reached + 1..j).all(|m| {
                        segment_dist(steps[m].target(), obs.pos, s.target()) <= LOOK_AHEAD_LINE
                    });
                if matches!(s.kind, MoveKind::Walk | MoveKind::Diagonal)
                    && plain(s)
                    && s.pos[1] == t.pos[1]
                    && (s.feet_y - t.feet_y).abs() < 0.02
                    && along
                {
                    k = j;
                } else {
                    break;
                }
            }
        }
        let mut point = steps[k].target();
        if k == self.reached + 1 && (dx == 0) != (dz == 0) {
            // Along a door's slab: the middle of the free part of the cell, so the box clears
            // the slab's end.
            for y in [t.pos[1], t.pos[1] + 1] {
                let c = door::class_at(self.path.version, world, [t.pos[0], y, t.pos[2]]);
                if c.has(flag::PANEL) {
                    let (sx, sz) = wall_dir(c.wall);
                    if (sx, sz) != (dx, dz) && (sx, sz) != (-dx, -dz) {
                        point[0] -= f64::from(sx) * DOOR_HALF_THICKNESS;
                        point[2] -= f64::from(sz) * DOOR_HALF_THICKNESS;
                        break;
                    }
                }
            }
        }
        self.aim_dist = hdist(obs.pos, point);
        if self.aim_dist < 0.05 {
            return obs.yaw;
        }
        yaw_to(obs.pos, point)
    }

    /// The direction a climber at `p` pushes toward (the wall the ladder hangs on).
    fn climb_wall<S: BlockSource + ?Sized>(&self, w: &S, p: [i32; 3]) -> Option<(i32, i32)> {
        let c = self.class(w, p);
        match c.wall {
            1 => return Some((0, -1)),
            2 => return Some((0, 1)),
            3 => return Some((-1, 0)),
            4 => return Some((1, 0)),
            _ => {}
        }
        if !c.has(flag::CLIMB) {
            return None;
        }
        [(0, 1), (0, -1), (1, 0), (-1, 0)]
            .into_iter()
            .find(|&(dx, dz)| {
                let n = self.class(w, [p[0] + dx, p[1], p[2] + dz]);
                n.has(flag::SUPPORT) && n.top >= 1.0 && n.bottom <= 0.0
            })
    }

    fn move_keys<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
    ) -> Keys {
        if let Some(k) = self.hop_replay(obs, look) {
            return k;
        }
        let steps = &self.path.steps;
        let last = steps.len() - 1;
        let f = &steps[self.reached];
        let t = &steps[self.reached + 1];
        // Only a gap jump has to know that an item in use slows the player down. The other moves
        // look ahead at full speed: at a fifth of it no jump-up is seen to land on its step, while
        // the player pressed against the step does come down on its edge and walks on. A slow
        // player gets no further than foreseen, and every tick looks again.
        let view = if matches!(t.kind, MoveKind::Parkour { .. }) {
            self.view::<P, S>(world)
        } else {
            SourceView::new(world)
        };
        let err = wrap(self.want.0 - look.0).abs();
        let fwd = Keys {
            forward: true,
            ..Keys::NONE
        };
        let (dx, dz) = (t.pos[0] - f.pos[0], t.pos[2] - f.pos[2]);
        // The move after this one goes on in the same direction on the same floor: landing a
        // half drop beyond this step's column is still on the path.
        let goes_on = steps.get(self.reached + 2).is_some_and(|n| {
            matches!(n.kind, MoveKind::Walk | MoveKind::Diagonal)
                && plain(n)
                && (n.pos[0] - t.pos[0], n.pos[2] - t.pos[2]) == (dx, dz)
                && (n.feet_y - t.feet_y).abs() < 0.02
        });
        match t.kind {
            MoveKind::Walk | MoveKind::Diagonal
                if !obs.on_ground
                    && !goes_on
                    && t.node == NodeKind::Ground
                    && f.node == NodeKind::Ground
                    && t.feet_y < f.feet_y - 0.02
                    && obs.pos[1] > t.feet_y + 0.02 =>
            {
                // Dropping down a half step (off a block onto a slab, ...): land in the
                // step's column like a drop does, not beyond it (toward the step after it).
                let (prims, n) = toward(look.0, yaw_to(obs.pos, t.target()));
                let far = self.onward();
                self.steer_scored::<P, S>(&view, obs, look, t, &prims[..n], false, far)
                    .0
            }
            MoveKind::Start | MoveKind::Walk | MoveKind::Diagonal | MoveKind::Door { .. } => {
                // The key direction (strafing too) nearest the aim: a turn does not wait for
                // the look to come round.
                let (mut k, err) = dir_keys(look.0, self.want.0);
                // No sprinting through water, on its floor either: from 1.13 a sprinting player
                // whose head goes under starts to swim, and a swimmer (off the floor, level)
                // does not step up onto the half block at the water's edge.
                let in_water = f.node == NodeKind::Swim
                    || t.node == NodeKind::Swim
                    || self.wet(world, f)
                    || self.wet(world, t);
                k.sprint = k.forward
                    && self.cfg.sprint
                    && obs.food > 6
                    && err < 10.0
                    && (self.aim_dist > 2.5 || self.run_dist > RUN_SPRINT)
                    && !in_water;
                // A jump-up straight on after this level walk: jumped from the run, a step
                // early, when the physics lands it on the step (the run's speed carries over
                // the step's face instead of bumping into it). Its flight is the checked one,
                // key by key ([`Controller::hop_replay`]).
                if let Some(n) = steps.get(self.reached + 2)
                    && n.kind == MoveKind::Ascend
                    && t.kind == MoveKind::Walk
                    && obs.on_ground
                    && moves(k)
                    && plain(t)
                    && (t.feet_y - f.feet_y).abs() < 0.02
                    && (n.pos[0] - t.pos[0], n.pos[2] - t.pos[2]) == (dx, dz)
                    && obs.pos[1] < n.feet_y - 0.3
                    && !self.wet(world, n)
                    && let Some(hop) = self.hop_check::<P, S>(&view, obs, look, self.reached + 2, k)
                {
                    // In the air over this walk's step from here on: the move under way is
                    // the jump-up.
                    self.reached += 1;
                    self.best = f64::INFINITY;
                    self.idle = 0;
                    self.hop = Some(hop);
                    return Keys { jump: true, ..k };
                }
                if self.slide_run(world, obs, f, t, (dx, dz)) {
                    // On ice a released player slides on for blocks: let go once the slide ends
                    // near the end's centre, and steer the slide there tick by tick. Ordinary
                    // floors never take this branch.
                    if let Some(k) = self.slide_release::<P, S>(&view, obs, look, k) {
                        return k;
                    }
                    if self.reached + 1 == last {
                        k.sprint = k.sprint && hdist(obs.pos, t.target()) > 3.0;
                    }
                } else if self.reached + 1 == last {
                    let level = |p: [f64; 3]| (p[1] - t.feet_y).abs() < 0.02;
                    if hdist(obs.pos, t.target()) < 0.15 && level(obs.pos) {
                        return Keys::NONE;
                    }
                    let rest = rollout::<P, S>(&view, obs, &self.live, Keys::NONE, look, 40);
                    let fb = Pathfinder::start_block(rest.pos);
                    if fb[0] == t.pos[0]
                        && fb[2] == t.pos[2]
                        && rest.on_ground
                        && level(rest.pos)
                        && hdist(rest.pos, t.target()) <= self.cfg.arrive_radius * 0.8
                    {
                        return Keys::NONE;
                    }
                    k.sprint = k.sprint && hdist(obs.pos, t.target()) > 3.0;
                }
                if moves(k)
                    && obs.on_ground
                    && err > CLIMB_TURN_DEG
                    && self.idle < WEDGED_TICKS
                    && self.climbs::<P, S>(&view, obs, Keys { sprint: false, ..k }, look)
                {
                    // Walking on off the aim drifts sideways, here onto a higher neighbour
                    // beside the path: finish the turn first.
                    return Keys::NONE;
                }
                if moves(k) && obs.on_ground {
                    // Never step off the floor where the path does not go: this tick's keys,
                    // then braking, must keep the player on a floor or over the path. And
                    // brake before a wall rather than slide along it (corners of narrow
                    // corridors) when braking avoids it.
                    let back = Keys {
                        forward: k.back,
                        back: k.forward,
                        left: k.right,
                        right: k.left,
                        ..Keys::NONE
                    };
                    // Candidates: the keys, without sprint, the other key directions heading
                    // for the aim (round a wall's corner), then braking. Each is checked only
                    // when the ones before it do not do.
                    let mut cands = [Keys::NONE; 8];
                    let mut n = 0;
                    // Last of the movers, on a level move: back toward the reached step's centre
                    // (the box carried past a turn into the far row clears it before going on,
                    // rather than grazing the corner of the wall there).
                    let recentre = if (t.feet_y - f.feet_y).abs() < 0.02
                        && obs.vel[0].hypot(obs.vel[2]) < RECENTRE_SPEED
                        && self.box_off_path(obs.pos)
                        && self.safe::<P, S>(&view, obs, k, look) == (true, false)
                    {
                        dir_keys(look.0, yaw_to(obs.pos, f.target())).0
                    } else {
                        Keys::NONE
                    };
                    for c in [k, Keys { sprint: false, ..k }]
                        .into_iter()
                        .chain(toward(look.0, self.want.0).0)
                        .chain([recentre])
                    {
                        if moves(c) && !cands[..n].contains(&c) && n < 6 {
                            cands[n] = c;
                            n += 1;
                        }
                    }
                    let movers = n;
                    cands[n] = Keys::NONE;
                    cands[n + 1] = back;
                    n += 2;
                    let mut memo = [None; 8];
                    let mut check = |i: usize| -> (bool, bool) {
                        *memo[i]
                            .get_or_insert_with(|| self.safe::<P, S>(&view, obs, cands[i], look))
                    };
                    // Braking only helps when moving: slowly, a touch is unavoidable (a box
                    // grazing a wall), and standing still would never get anywhere.
                    let moving = obs.vel[0].hypot(obs.vel[2]) > 0.03;
                    // 26.1: braking that has made no progress for a while (forward and back
                    // taking turns at a corridor's mouth, off its axis; the exact look-ahead of
                    // the live player sees every graze coming) gives way to the graze: sliding
                    // along the wall lines the player up. The other versions keep 0.4.0's rule.
                    let wedged = self.idle >= WEDGED_TICKS && exact_look_ahead(self.path.version);
                    let mut pick = (0..movers).find(|&i| check(i) == (true, true));
                    if pick.is_none() {
                        pick = if moving && !wedged {
                            (movers..n).find(|&i| check(i) == (true, true))
                        } else {
                            (0..movers).find(|&i| check(i).0)
                        };
                    }
                    if pick.is_none() {
                        pick = (0..n).find(|&i| check(i).0);
                    }
                    let Some(i) = pick else {
                        return back;
                    };
                    if i >= movers
                        && !(0..movers).any(|j| check(j).0)
                        && !self.recover
                        && hdist(obs.pos, f.target()) > 0.3
                    {
                        // Only braking keeps to the floor here: go back to the last step's
                        // centre and try the move again from there.
                        self.recover = true;
                    }
                    return cands[i];
                }
                k
            }
            MoveKind::Ascend => {
                let (ux, uz) = (dx.signum(), dz.signum());
                let boundary = boundary_dist(obs.pos, f.pos, ux, uz);
                if !obs.on_ground && obs.pos[1] >= t.feet_y {
                    // Over the edge in a flight that is not a checked one (any more): land on
                    // the block, not beyond it.
                    return self.steer::<P, S>(&view, obs, look, t, fwd);
                }
                let ready = obs.on_ground && obs.pos[1] < t.feet_y - 0.3;
                let lined = Keys {
                    forward: true,
                    jump: true,
                    ..Keys::NONE
                };
                // A diagonal jump-up, or one into water (the body floats down onto the step's
                // floor), is not checked: jumped once close and facing it (lined up, for the
                // one into water: sideways drift can catch a neighbouring column's block),
                // unless the jump's drift carries the box into a hazard beside the path.
                let diagonal = ux != 0 && uz != 0;
                let checked = !diagonal && !self.wet(world, t);
                let side_speed = if ux != 0 { obs.vel[2] } else { obs.vel[0] }.abs();
                if !checked
                    && ready
                    && boundary < 0.9
                    && err < 20.0
                    && (diagonal
                        || (lateral(obs.pos, f.target(), ux, uz) < 0.2 && side_speed < 0.05))
                    && !self.jump_hazard::<P, S>(&view, obs, look, lined, JUMP_HAZARD_BOX)
                {
                    return lined;
                }
                // The key direction (strafing too) nearest the aim: a turn does not wait for
                // the look.
                // In the air (rising below the step's top, not on a checked flight): toward
                // the step's centre.
                // On the ground off the move's centre line (pressed against the step's face,
                // say): back onto the line first, where the jump goes.
                let along = if ux != 0 { obs.vel[0] } else { obs.vel[2] }.abs();
                let off_line = (ux == 0 || uz == 0)
                    && along < 0.05
                    && boundary < 0.3 + 0.02
                    && lateral(obs.pos, f.target(), ux, uz) >= 0.2;
                let bearing = if !obs.on_ground {
                    yaw_to(obs.pos, t.target())
                } else if off_line {
                    let c = f.target();
                    let on_line = if ux != 0 {
                        [obs.pos[0], obs.pos[1], c[2]]
                    } else {
                        [c[0], obs.pos[1], obs.pos[2]]
                    };
                    yaw_to(obs.pos, on_line)
                } else {
                    self.want.0
                };
                let (k, _) = dir_keys(look.0, bearing);
                if !obs.on_ground {
                    // Rising: of the key directions toward the step, the first whose flight
                    // keeps the box out of hazards beside the path (air control is weak, but
                    // a few ticks of it hold off a drift's last hundredths).
                    let (prims, n) = toward(look.0, bearing);
                    return [k]
                        .into_iter()
                        .chain(prims[..n].iter().copied())
                        .chain([Keys::NONE])
                        .find(|&c| !self.jump_hazard::<P, S>(&view, obs, look, c, 0.3))
                        .unwrap_or(k);
                }
                if ready && checked {
                    // Jump as soon as the physics lands a jump from here on the step and the
                    // player can stop there (lined up or not, at rest or from a run): with the
                    // keys straight at the step, else with the ones above. The flight is the
                    // checked one, key by key.
                    let direct = dir_keys(look.0, self.want.0).0;
                    for c in [Some(direct), (k != direct).then_some(k)]
                        .into_iter()
                        .flatten()
                    {
                        if let Some(hop) =
                            self.hop_check::<P, S>(&view, obs, look, self.reached + 1, c)
                        {
                            self.hop = Some(hop);
                            return Keys { jump: true, ..c };
                        }
                    }
                }
                if self.safe::<P, S>(&view, obs, k, look).0 {
                    return k;
                }
                // Walking on would carry the box into a hazard beside the path (the drift of
                // a turn) or off the floor: another key direction toward the step, else brake.
                let (prims, n) = toward(look.0, bearing);
                for c in prims[..n].iter().copied().chain([Keys::NONE]) {
                    if c != k && self.safe::<P, S>(&view, obs, c, look).0 {
                        return c;
                    }
                }
                Keys {
                    forward: k.back,
                    back: k.forward,
                    left: k.right,
                    right: k.left,
                    ..Keys::NONE
                }
            }
            MoveKind::Descend => {
                if !self.descend_align {
                    // Of the key directions heading for the landing (strafing too, so neither
                    // a turn nor a stop at the take-off block's centre waits), the sequence
                    // the physics lands cleanly on the step.
                    let (prims, n) = toward(look.0, yaw_to(obs.pos, t.target()));
                    let far = self.onward();
                    let (k, score) =
                        self.steer_scored::<P, S>(&view, obs, look, t, &prims[..n], true, far);
                    if score < 100.0 || !obs.on_ground || obs.vel[0].hypot(obs.vel[2]) > 0.03 {
                        return k;
                    }
                    // Standing, with no clean way off from here: line up first.
                    self.descend_align = true;
                    return Keys::NONE;
                }
                if err > 35.0 && obs.on_ground {
                    return Keys::NONE;
                }
                if self.aligning && err > ALIGN_TURN_DEG {
                    // The centre is close: walking while still turning circles around it.
                    return Keys::NONE;
                }
                if self.aligning {
                    let back = Keys {
                        back: true,
                        ..Keys::NONE
                    };
                    for c in [fwd, Keys::NONE, back] {
                        if self.safe::<P, S>(&view, obs, c, look).0 {
                            return c;
                        }
                    }
                    return back;
                }
                self.steer::<P, S>(&view, obs, look, t, fwd)
            }
            MoveKind::Parkour { gap } => self.leap_keys::<P, S>(&view, obs, look, world, gap),
            // Landing on the block placed in the air.
            MoveKind::Pillar => Keys::NONE,
            MoveKind::DigDown => {
                // Over the block's centre before the dig, then fall straight down.
                if obs.on_ground && (obs.pos[1] - f.feet_y).abs() < 0.02 && !self.over_centre(obs) {
                    self.centre_tap::<P, S>(&view, obs, look, f)
                } else {
                    Keys::NONE
                }
            }
            MoveKind::Swim
                if f.node == NodeKind::Ground
                    && t.node == NodeKind::Swim
                    && !(Pathfinder::start_block(obs.pos)[0] == t.pos[0]
                        && Pathfinder::start_block(obs.pos)[2] == t.pos[2]
                        && obs.pos[1] < f64::from(t.pos[1]) + 0.9) =>
            {
                // Into the water from land: no jump (a running jump clears a small pool and
                // lands beyond it), walked in and braked so the body drops into the column.
                let (prims, n) = toward(look.0, yaw_to(obs.pos, t.target()));
                self.steer_scored::<P, S>(&view, obs, look, t, &prims[..n], false, None)
                    .0
            }
            MoveKind::Swim
                if t.node == NodeKind::Ground
                    && f.node == NodeKind::Swim
                    && Pathfinder::start_block(obs.pos)[0] == t.pos[0]
                    && Pathfinder::start_block(obs.pos)[2] == t.pos[2]
                    && obs.pos[1] >= t.feet_y - 0.02 =>
            {
                // Out of the water over the landing column: land on it, no more jumping (a
                // jump held on a floor lower than the water's surface hops on it for ever).
                let (prims, n) = toward(look.0, yaw_to(obs.pos, t.target()));
                self.steer_scored::<P, S>(&view, obs, look, t, &prims[..n], false, None)
                    .0
            }
            MoveKind::Swim => {
                let horiz = dx != 0 || dz != 0;
                let down = t.pos[1] < f.pos[1] && t.node == NodeKind::Swim;
                // Wading through lava on its floor (a path out of a pool the leg started in): no
                // swimming up, which in lava never gets the feet back onto the step's floor, so
                // the step would never count as reached.
                let wade = f.node == NodeKind::Ground
                    && t.node == NodeKind::Ground
                    && t.feet_y <= f.feet_y + 0.02
                    && self.class(world, t.pos).has(flag::LAVA);
                Keys {
                    forward: horiz && err < 45.0,
                    jump: !down && !wade,
                    ..Keys::NONE
                }
            }
            MoveKind::ClimbUp | MoveKind::ClimbExit => Keys {
                forward: err < 35.0,
                jump: true,
                ..Keys::NONE
            },
            MoveKind::ClimbDown => {
                if obs.on_ground && (dx != 0 || dz != 0) && f.node == NodeKind::Ground {
                    // Onto a ladder from above: inch over the edge.
                    let slow = obs.vel[0].hypot(obs.vel[2]) < 0.08;
                    return Keys {
                        forward: slow && err < 35.0,
                        ..Keys::NONE
                    };
                }
                // On the ladder: stay over its column while sliding down, without pushing
                // into the wall (that would climb).
                let back = Keys {
                    back: true,
                    ..Keys::NONE
                };
                let goal = t.target();
                let mut best = (f64::INFINITY, Keys::NONE);
                for c in [Keys::NONE, fwd, back] {
                    let r = rollout::<P, S>(&view, obs, &self.live, c, look, 1);
                    let score = hdist(r.pos, goal) + if r.collided { 10.0 } else { 0.0 };
                    if score < best.0 {
                        best = (score, c);
                    }
                }
                best.1
            }
        }
    }

    /// The keys of a gap jump (see [`crate::jump`] for the policy): settle on the take-off
    /// block, check the jump in the physics from there, run, jump at the edge (or at once),
    /// steer the landing.
    fn leap_keys<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
        gap: u8,
    ) -> Keys {
        let f = self.path.steps[self.reached].clone();
        let t = self.path.steps[self.reached + 1].clone();
        // The jump's frame: its axis, and a diagonal jump's side.
        let Some((frame, span, side_d)) = Frame::of((t.pos[0] - f.pos[0], t.pos[2] - f.pos[2]))
        else {
            self.progress = Progress::Stuck;
            return Keys::NONE;
        };
        // A step that starts further back than `gap + 1` columns from the landing is a run-up
        // jump: the take-off block lies `run` blocks ahead of the step's start block.
        let key = Key {
            gap,
            dy: (t.feet_y - f.feet_y).round() as i8,
            run: u8::try_from(span - i32::from(gap) - 1).unwrap_or(0),
            side: u8::try_from(side_d).unwrap_or(0),
        };
        // Along and across the run's heading (straight at the landing's centre).
        let axis = frame.yaw(span, side_d);
        let offsets = |p: [f64; 3]| {
            if key.side == 0 {
                axis_offsets(p, f.target(), frame.dir)
            } else {
                heading_offsets(p, f.target(), axis)
            }
        };
        let leap = match self.leap {
            Some(l) => l,
            None => {
                let jumps = Jumps::of(self.path.version);
                // A sprinting run needs the sprint to last ([`SPRINT_JUMP_FOOD`]): a hungry
                // player takes a walking mode, if any.
                let sprint = self.cfg.sprint && obs.food > SPRINT_JUMP_FOOD;
                let spec =
                    jump::select(&jumps, f.pos, frame, key, sprint, |q| self.class(world, q));
                match spec {
                    Some(spec) => {
                        self.leap_tries = 0;
                        Leap::Settle(spec, 0, None)
                    }
                    None => {
                        // The world changed since planning: plan again.
                        self.progress = Progress::Stuck;
                        return Keys::NONE;
                    }
                }
            }
        };
        self.leap = Some(leap);
        match leap {
            Leap::Settle(spec, quiet, pending) => {
                let mode = spec.mode;
                // The start envelope along the axis: the whole one, or the window of a long
                // jump that lands only when it leaves the floor late in its last ground tick.
                let (mid, half) = spec.along();
                if mode.sprint() && obs.food <= SPRINT_JUMP_FOOD {
                    self.progress = Progress::Stuck;
                    return Keys::NONE;
                }
                if !obs.on_ground {
                    return Keys::NONE;
                }
                let (along, side) = offsets(obs.pos);
                // With an item in use no jump is as it was measured, and none as it was checked
                // once the use ends: wait for that.
                if self.leap_tries == 0
                    && !view.using_item
                    && quiet == 0
                    && (obs.pos[1] - f.feet_y).abs() < 1e-6
                    && side.abs() <= jump::LATERAL - 0.01
                    && wrap(look.0 - axis).abs() <= jump::YAW_ERR - 0.01
                    && obs.vel[0].hypot(obs.vel[2]) >= jump::REST
                {
                    // Coming in along the axis: a run from here, without stopping first, when
                    // the physics lands it (the pre-jump check of a settled start, from the
                    // moving one; any mode the cells allow).
                    let start = P::from_observation(obs, &self.live);
                    let then = self.walk_on();
                    let sprint = self.cfg.sprint && obs.food > SPRINT_JUMP_FOOD;
                    let jumps = Jumps::of(self.path.version);
                    let found = std::iter::once(mode)
                        .filter(|m| sprint || !m.sprint())
                        .chain(
                            jumps
                                .get(key)
                                .filter(|s| s.mode != mode)
                                .filter(|s| {
                                    jump::usable(s, f.pos, frame, sprint, |q| self.class(world, q))
                                })
                                .map(|s| s.mode),
                        )
                        .find_map(|m| {
                            jump::attempt_onto::<P, S>(view, start, m, look.0, t.pos, then)
                                .map(|r| (m, r))
                        });
                    if let Some((m, run)) = found {
                        return self.leap_run(m, look.0, (run.run_ticks, run.release), 0);
                    }
                }
                let ready = !view.using_item
                    && wrap(look.0 - axis).abs() <= jump::YAW_ERR - 0.01
                    && obs.vel[0].hypot(obs.vel[2]) < jump::REST
                    && (along - mid).abs() <= half - 0.01
                    && side.abs() <= jump::LATERAL - 0.01
                    && (obs.pos[1] - f.feet_y).abs() < 1e-6
                    && quiet >= 2
                    // Pressing forward again soon after a tap (the settling above) is a
                    // double tap, and the client starts sprinting: a walking run would
                    // sprint and overshoot (the check below sees it, the timer is carried,
                    // and would refuse the run). Sprinting runs sprint anyway.
                    && (mode.sprint() || self.forward_ago >= SPRINT_TAP_TICKS);
                if ready {
                    // The last word: the jump from exactly here, in the physics.
                    let start = P::from_observation(obs, &self.live);
                    let then = self.walk_on();
                    let mut found =
                        jump::attempt_onto::<P, S>(view, start, mode, look.0, t.pos, then)
                            .map(|run| (mode, run));
                    if found.is_none() {
                        self.jump_refusals += 1;
                        // The table is measured on a grid of starts in the envelope, not from
                        // every start: from here, another mode the cells allow may land.
                        let sprint = self.cfg.sprint && obs.food > SPRINT_JUMP_FOOD;
                        let walk_ok = self.forward_ago >= SPRINT_TAP_TICKS;
                        found = Jumps::of(self.path.version)
                            .get(key)
                            .filter(|s| s.mode != mode && (s.mode.sprint() || walk_ok))
                            .filter(|s| {
                                jump::usable(s, f.pos, frame, sprint, |q| self.class(world, q))
                            })
                            .find_map(|s| {
                                jump::attempt_onto::<P, S>(view, start, s.mode, look.0, t.pos, then)
                                    .map(|run| (s.mode, run))
                            });
                    }
                    let Some((mode, run)) = found else {
                        if self.leap_tries < LEAP_TRIES {
                            // Settle again from a slightly different spot: whether a run
                            // lands can change from one start to the next.
                            self.leap_tries += 1;
                            self.leap = Some(Leap::Settle(spec, 0, None));
                            return Keys {
                                back: true,
                                sneak: true,
                                ..Keys::NONE
                            };
                        }
                        self.progress = Progress::Stuck;
                        return Keys::NONE;
                    };
                    // Replay exactly the keys of the run that landed.
                    let plan = (run.run_ticks, run.release);
                    return self.leap_run(mode, look.0, plan, 0);
                }
                // Inside the start envelope and all but at rest: wait for the rest (and for the
                // double-tap window of a tap before) instead of tapping on toward the exact
                // centre, which can go back and forth for ever.
                let inside = (along - mid).abs() <= half - 0.01
                    && side.abs() <= jump::LATERAL - 0.01
                    && obs.vel[0].hypot(obs.vel[2]) < 0.02;
                let (k, next) = if let Some(k) = pending {
                    (k, None)
                } else if inside {
                    (Keys::NONE, None)
                } else {
                    self.inch::<P, S>(view, obs, look, &f, &offsets, (mid, half))
                };
                self.leap = Some(Leap::Settle(
                    spec,
                    if k == Keys::NONE { quiet + 1 } else { 0 },
                    next,
                ));
                k
            }
            Leap::Run(mode, yaw, plan, done) => {
                if !obs.on_ground {
                    // Left the floor early: steer the landing.
                    self.leap = Some(Leap::Air(mode, yaw, None));
                    return self.steer::<P, S>(view, obs, look, &t, mode.keys());
                }
                if view.using_item || (mode.sprint() && obs.food <= 6) {
                    // An item used from mid-run on, or too hungry to sprint all at once (the
                    // server took the food away): the run is not the checked one any more. Stop
                    // on the block (sneaking keeps the player on it) and settle again.
                    self.leap = None;
                    return Keys {
                        back: true,
                        sneak: true,
                        ..Keys::NONE
                    };
                }
                self.leap_run(mode, yaw, plan, done)
            }
            Leap::Air(mode, yaw, Some(_))
                if (view.using_item || (mode.sprint() && obs.food <= 6)) && !obs.on_ground =>
            {
                // The same in the air: the checked flight went on; steer the landing.
                self.leap = Some(Leap::Air(mode, yaw, None));
                self.steer::<P, S>(view, obs, look, &t, mode.keys())
            }
            Leap::Air(mode, yaw, replay) => {
                if obs.on_ground {
                    // Landed on the path's last block, but not near enough its centre to
                    // arrive (a diagonal jump lands where its box first finds the block):
                    // tap toward the centre.
                    if self.reached + 1 == self.path.steps.len() - 1
                        && self.at(self.reached + 1, obs)
                    {
                        return self.centre_tap::<P, S>(view, obs, look, &t);
                    }
                    // Landed short or elsewhere: off-path detection takes over.
                    return Keys::NONE;
                }
                match replay {
                    Some((hold, done)) => {
                        self.leap = Some(Leap::Air(mode, yaw, Some((hold, done + 1))));
                        if done < hold { mode.keys() } else { Keys::NONE }
                    }
                    None => self.steer::<P, S>(view, obs, look, &t, mode.keys()),
                }
            }
        }
    }

    /// One ground tick of the replayed run: the run keys, plus jump on its last ground tick
    /// (the one the check found would leave the floor, or the first one).
    fn leap_run(&mut self, mode: Mode, yaw: f32, (ground, hold): (u32, u32), done: u32) -> Keys {
        let keys = mode.keys();
        if done + 1 >= ground {
            self.leap = Some(Leap::Air(mode, yaw, Some((hold, 0))));
            return Keys { jump: true, ..keys };
        }
        self.leap = Some(Leap::Run(mode, yaw, (ground, hold), done + 1));
        keys
    }

    /// Lining up on the jump's start block: the key tap (one tick, then nothing until at rest)
    /// whose resting point is closest to the centre of the jump's start envelope (`mid` along
    /// the axis, `half` its half width there), never leaving the floor. `Keys::NONE` when no
    /// tap does better than coasting. A tap may also be a sneaking one after a tick of
    /// sneaking alone (from 1.14 the slower sneaking speed applies from the tick after the
    /// sneak key, so a sneaking tap from a stand moves as far as a walking one): then the keys
    /// of the second tick come back too, to press on the next tick.
    fn inch<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        f: &Step,
        offsets: &dyn Fn([f64; 3]) -> (f64, f64),
        (mid, half): (f64, f64),
    ) -> (Keys, Option<Keys>) {
        let score = |p: [f64; 3]| {
            let (a, l) = offsets(p);
            ((a - mid) / half).powi(2) + (l / jump::LATERAL).powi(2)
        };
        let start = P::from_observation(obs, &self.live);
        let tap = Taps::<P, S> {
            view,
            look,
            y: f.feet_y,
            score: &score,
            half: half.min(jump::LATERAL),
        };
        tap.foreseen(&start).unwrap_or_else(|| tap.run(&start))
    }

    /// A place that needs the player to move meanwhile: bridging (a side face) or towering.
    fn moving_place(&self, p: Place) -> bool {
        p.face()[1] == 0 || self.path.steps[self.reached + 1].kind == MoveKind::Pillar
    }

    /// The keys of a moving place and whether the place can be sent this tick (from the pose
    /// the server has: the observation's).
    ///
    /// - Bridging: sneaking (vanilla keeps a sneaking player on the floor), back to the edge
    ///   until the eyes are past the plane of the clicked side face, so the face is in sight.
    /// - Towering: looking straight down, jump; place once the feet are above the new block
    ///   (vanilla refuses a block that would overlap the player).
    fn place_keys<P: Physics, S: BlockSource + ?Sized>(
        &self,
        obs: &Observation,
        look: (f32, f32),
        world: &S,
        p: Place,
    ) -> (Keys, bool) {
        let f = &self.path.steps[self.reached];
        let looking =
            wrap(obs.yaw - self.want.0).abs() < 2.0 && (obs.pitch - self.want.1).abs() < 2.0;
        if self.path.steps[self.reached + 1].kind == MoveKind::Pillar {
            if obs.on_ground && (obs.pos[1] - f.feet_y).abs() < 0.02 && !self.over_centre(obs) {
                // The whole box over the column first: a ceiling over a neighbouring column
                // must not cut the jump short.
                let view = self.view::<P, S>(world);
                return (self.centre_tap::<P, S>(&view, obs, look, f), false);
            }
            if obs.on_ground {
                let jump = (obs.pos[1] - f.feet_y).abs() < 0.02 && obs.pitch > 85.0;
                return (Keys { jump, ..Keys::NONE }, false);
            }
            let above = obs.pos[1] > f64::from(p.pos[1]) + 1.0 + 1e-4;
            return (Keys::NONE, above && obs.pitch > 85.0);
        }
        let sneak = Keys {
            sneak: true,
            ..Keys::NONE
        };
        if !obs.on_ground {
            return (sneak, false);
        }
        let [fx, _, fz] = p.face();
        let c = place_point(p);
        let eyes = [obs.pos[0], obs.pos[1] + EYES, obs.pos[2]];
        let past = (eyes[0] - c[0]) * f64::from(fx) + (eyes[2] - c[2]) * f64::from(fz);
        // Where to stand: the box's back edge 0.05 over the floor block.
        let stand = [
            f64::from(p.against[0]) + 0.5 + 0.75 * f64::from(fx),
            f.feet_y,
            f64::from(p.against[2]) + 0.5 + 0.75 * f64::from(fz),
        ];
        let ready = past > 0.1 && looking;
        if hdist(obs.pos, stand) < 0.08 && obs.vel[0].hypot(obs.vel[2]) < 0.02 {
            return (sneak, ready);
        }
        let view = self.view::<P, S>(world);
        let rest = |keys: Keys| -> Option<f64> {
            let mut s = P::from_observation(obs, &self.live);
            let mut o = *obs;
            for i in 0..8 {
                P::tick(
                    &mut s,
                    if i == 0 { keys } else { sneak },
                    look.0,
                    look.1,
                    &view,
                );
                o = P::observe(&s);
                if !o.on_ground || (o.pos[1] - f.feet_y).abs() > 1e-6 {
                    return None;
                }
            }
            Some(hdist(o.pos, stand))
        };
        let mut best = (rest(sneak).unwrap_or(f64::INFINITY), sneak);
        for (fw, bk, lf, rt) in [
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, false, false, true),
            (true, false, true, false),
            (true, false, false, true),
            (false, true, true, false),
            (false, true, false, true),
        ] {
            let k = Keys {
                forward: fw,
                back: bk,
                left: lf,
                right: rt,
                sneak: true,
                ..Keys::NONE
            };
            if let Some(sc) = rest(k)
                && sc < best.0 - 1e-9
            {
                best = (sc, k);
            }
        }
        (best.1, ready)
    }

    /// Standing still with the whole box inside the current step's column (a dig-down drops
    /// the player).
    fn over_centre(&self, obs: &Observation) -> bool {
        let c = self.path.steps[self.reached].target();
        obs.on_ground
            && (obs.pos[0] - c[0]).abs() < 0.15
            && (obs.pos[2] - c[2]).abs() < 0.15
            && obs.vel[0].hypot(obs.vel[2]) < 0.01
    }

    /// The key tap (one tick, then nothing until at rest) whose resting point is nearest the
    /// centre of step `f`, never leaving its floor; `Keys::NONE` when coasting does as well.
    fn centre_tap<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        f: &Step,
    ) -> Keys {
        let fc = f.target();
        let rest = |keys: Keys| -> Option<f64> {
            let mut s = P::from_observation(obs, &self.live);
            let mut o = *obs;
            for i in 0..20 {
                let k = if i == 0 { keys } else { Keys::NONE };
                P::tick(&mut s, k, look.0, look.1, view);
                o = P::observe(&s);
                if !o.on_ground || (o.pos[1] - f.feet_y).abs() > 1e-6 {
                    return None;
                }
                if i > 0 && o.vel[0].hypot(o.vel[2]) < 0.003 {
                    break;
                }
            }
            Some((o.pos[0] - fc[0]).abs().max((o.pos[2] - fc[2]).abs()))
        };
        let mut best = (rest(Keys::NONE).unwrap_or(f64::INFINITY), Keys::NONE);
        for sneak in [true, false] {
            for (fw, bk, lf, rt) in [
                (true, false, false, false),
                (false, true, false, false),
                (false, false, true, false),
                (false, false, false, true),
                (true, false, true, false),
                (true, false, false, true),
                (false, true, true, false),
                (false, true, false, true),
            ] {
                let k = Keys {
                    forward: fw,
                    back: bk,
                    left: lf,
                    right: rt,
                    sneak,
                    ..Keys::NONE
                };
                if let Some(sc) = rest(k)
                    && sc < best.0 - 1e-9
                {
                    best = (sc, k);
                }
            }
        }
        best.1
    }

    /// Bang-bang landing control: tries "`primary` for n ticks, then nothing" (and, in the
    /// air, the same with the back key) in the physics and returns this tick's keys of the
    /// sequence that lands closest to `t`'s centre. Landing anywhere else (or with fall damage
    /// the plan did not drop into, or after stepping up above both floors) is worse than not
    /// having left the floor yet, which is worse than landing on `t`.
    fn steer<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        t: &Step,
        primary: Keys,
    ) -> Keys {
        self.steer_scored::<P, S>(view, obs, look, t, &[primary], false, None)
            .0
    }

    /// The step after the next one (feet block, feet height) when it is a plain walk or step
    /// onto a half block, straight on from the next step in the direction of the move: a gap
    /// jump's landing may run on onto it (the path goes there next anyway).
    fn walk_on(&self) -> Option<([i32; 3], f64)> {
        let f = self.path.steps.get(self.reached)?;
        let t = self.path.steps.get(self.reached + 1)?;
        let n = self.path.steps.get(self.reached + 2)?;
        let dir = |a: [i32; 3], b: [i32; 3]| ((b[0] - a[0]).signum(), (b[2] - a[2]).signum());
        (n.kind == MoveKind::Walk
            && plain(n)
            && dir(f.pos, t.pos) == dir(t.pos, n.pos)
            && n.feet_y >= t.feet_y - 0.02
            && n.feet_y <= t.feet_y + 0.5 + 0.02)
            .then_some((n.pos, n.feet_y))
    }

    /// The centre of the step after the next one when it is a plain walk on the next step's
    /// floor: a landing anywhere on the next step may as well land toward it.
    fn onward(&self) -> Option<[f64; 3]> {
        let t = self.path.steps.get(self.reached + 1)?;
        let n = self.path.steps.get(self.reached + 2)?;
        (matches!(n.kind, MoveKind::Walk | MoveKind::Diagonal)
            && plain(n)
            && (n.feet_y - t.feet_y).abs() < 0.02)
            .then(|| n.target())
    }

    /// [`Controller::steer`] over several primary keys (each "held for n ticks, then
    /// nothing"), with the score of the best sequence: below 100 it lands on `t`. With
    /// `clean`, a sequence that touches a block sideways before landing scores as a miss.
    /// With `far`, a landing on `t` is scored by its distance to `far` instead of to `t`'s
    /// centre (no braking to the centre of a step the path goes on from).
    #[allow(clippy::too_many_arguments)]
    fn steer_scored<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        t: &Step,
        primaries: &[Keys],
        clean: bool,
        far: Option<[f64; 3]>,
    ) -> (Keys, f64) {
        let aim = self.steer_aim(t, clean, far);
        let start = Landing {
            s: P::from_observation(obs, &self.live),
            m: Mark {
                o: *obs,
                left: !obs.on_ground,
                rested: false,
                hurt: false,
                touched: false,
            },
        };
        self.steer_foreseen::<P, S>(view, &start, look, &aim, primaries)
            .unwrap_or_else(|| self.steer_run::<P, S>(view, &start, look, &aim, primaries))
    }

    /// What [`Controller::steer_scored`] aims for.
    fn steer_aim<'a>(&'a self, t: &'a Step, clean: bool, far: Option<[f64; 3]>) -> Aim<'a> {
        let from = &self.path.steps[self.reached];
        let from_y = from.feet_y;
        Aim {
            t,
            from,
            clean,
            far,
            // A landing may fall as far as the plan drops, and never into fall damage (above 3)
            // otherwise; nor may the player step up above both floors: drifting sideways onto a
            // higher neighbour (a slab) turns a planned 3-block drop into a damaging one.
            fall_limit: ((from_y - t.feet_y).max(3.0) + 1e-3) as f32,
            top_y: from_y.max(t.feet_y) + 0.02,
            up: t.node == NodeKind::Ground && t.feet_y > from_y + 0.02,
        }
    }

    /// The key sequences of [`Controller::steer_scored`], in their order: keys to hold, for how
    /// many ticks at least and at most (then nothing).
    fn steer_families(
        primaries: &[Keys],
        air: bool,
    ) -> impl Iterator<Item = (Keys, std::ops::RangeInclusive<u32>)> {
        let back = Keys {
            back: true,
            ..Keys::NONE
        };
        std::iter::once((Keys::NONE, 0..=0))
            .chain(primaries.iter().map(|&k| (k, 1..=10)))
            .chain(air.then_some((back, 1..=6)))
    }

    /// One tick of a landing steer's sequence with `k` held; `true` once it has ended.
    fn steer_tick<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        aim: &Aim<'_>,
        r: &mut Landing<P::State>,
        k: Keys,
        look: (f32, f32),
        released: bool,
    ) -> bool {
        let fall = P::fall_distance(&r.s);
        P::tick(&mut r.s, k, look.0, look.1, view);
        let o = P::observe(&r.s);
        let tick = Tick {
            fall,
            hazard: self.beside_hazard(view, o.pos),
            collided: P::horizontal_collision(&r.s),
            released,
        };
        aim.follow(&mut r.m, o, tick)
    }

    /// [`Controller::steer_scored`] by running every sequence in the physics.
    fn steer_run<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        start: &Landing<P::State>,
        look: (f32, f32),
        aim: &Aim<'_>,
        primaries: &[Keys],
    ) -> (Keys, f64) {
        let mut best = (f64::INFINITY, Keys::NONE);
        // The held ticks are run once and every release goes on from them: tick for tick what
        // running each sequence from the start gives, for a third of the physics.
        for (first, holds) in Self::steer_families(primaries, !start.m.o.on_ground) {
            let mut held = *start;
            let (mut ticks, mut ended) = (0, false);
            for n in holds {
                while ticks < n && !ended {
                    ended = self.steer_tick::<P, S>(view, aim, &mut held, first, look, false);
                    ticks += 1;
                }
                let mut r = held;
                if !ended {
                    for _ in ticks..STEER_LIMIT {
                        if self.steer_tick::<P, S>(view, aim, &mut r, Keys::NONE, look, true) {
                            break;
                        }
                    }
                }
                let sc = aim.score(&r.m);
                if sc < best.0 {
                    best = (sc, first);
                }
                if ended {
                    // Landed while the keys were still held: a longer hold is this same run.
                    break;
                }
            }
        }
        (best.1, best.0)
    }

    /// [`Controller::steer_run`] with the physics only for the keys held and for the sequences
    /// that can be the best: the ends of the others are foreseen ([`crate::glide`]). The same
    /// keys and score. `None` where that is not certain, or where every sequence hurts or misses
    /// the step (their forecast scores are not exact, [`Aim::foresee`]).
    fn steer_foreseen<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        start: &Landing<P::State>,
        look: (f32, f32),
        aim: &Aim<'_>,
        primaries: &[Keys],
    ) -> Option<(Keys, f64)> {
        if aim.up || aim.t.node != NodeKind::Ground || !P::coasts(&start.s) {
            return None;
        }
        let mut cells = Cells::<P, S>::new(view, start.m.o.pos, aim.t.feet_y)?;
        // The sequences that can still win, in order: the least score known so far (`best`, right
        // to the slack) and those as close to it as makes no difference.
        let mut best = f64::INFINITY;
        let mut close: Vec<Close<P::State>> = Vec::new();
        for (keys, holds) in Self::steer_families(primaries, !start.m.o.on_ground) {
            let mut held = Held {
                real: *start,
                ran: 0,
                ahead: None,
                ticks: 0,
                ended: false,
                pull: Pull::default(),
            };
            for n in holds {
                // Once a sequence lands cleanly, only such landings count.
                let clean = best < 100.0;
                while held.ticks < n && !held.ended {
                    if !self.hold_on::<P, S>(view, aim, &mut cells, &mut held, keys, look, clean) {
                        break;
                    }
                }
                let m = held.ahead.map_or(held.real.m, |(_, m)| m);
                if held.ticks < n && !held.ended || m.hurt || (m.touched && clean) {
                    // No good landing any more, however long the keys are held.
                    break;
                }
                let left = if held.ended { 0 } else { STEER_LIMIT - n };
                let foreseen = held
                    .ahead
                    .and_then(|(g, m)| aim.foresee::<P, S>(&mut cells, m, g, left, clean));
                let next = match foreseen {
                    Some(score) => Close {
                        keys,
                        from: held.real,
                        hold: held.ticks - held.ran,
                        left,
                        score,
                    },
                    None => {
                        self.catch_up::<P, S>(view, aim, &mut held, keys, look);
                        self.let_go::<P, S>(view, aim, &mut cells, &held, keys, look, clean)
                    }
                };
                if next.score < 1000.0 && next.score <= best + CLOSE {
                    if next.score < best - CLOSE {
                        close.clear();
                    }
                    best = best.min(next.score);
                    close.push(next);
                }
                if held.ended {
                    break;
                }
            }
        }
        let mut found = None;
        for c in close {
            if c.score > best + CLOSE {
                continue;
            }
            let mut r = c.from;
            let ended = (0..c.hold)
                .any(|_| self.steer_tick::<P, S>(view, aim, &mut r, c.keys, look, false));
            if !ended {
                for _ in 0..c.left {
                    if self.steer_tick::<P, S>(view, aim, &mut r, Keys::NONE, look, true) {
                        break;
                    }
                }
            }
            let sc = aim.score(&r.m);
            if (sc - c.score).abs() > CLOSE / 4.0 {
                if cfg!(test) {
                    panic!("{:?}: {sc}, foreseen {}", P::VERSION, c.score);
                }
                return None;
            }
            if found.is_none_or(|(_, b)| sc < b) {
                found = Some((c.keys, sc));
            }
        }
        found
    }

    /// One more tick with the keys of `held` held: foreseen if it can be, else in the physics.
    /// `false`: it is foreseen that no sequence that holds them on is any good.
    #[allow(clippy::too_many_arguments)]
    fn hold_on<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        aim: &Aim<'_>,
        cells: &mut Cells<'_, '_, P, S>,
        held: &mut Held<P::State>,
        keys: Keys,
        look: (f32, f32),
        clean: bool,
    ) -> bool {
        let at = held
            .ahead
            .or_else(|| Some((Glide::of::<P>(&held.real.s)?, held.real.m)));
        if let Some((mut g, mut m)) = at
            && let Some(acc) = held.pull.at(&g)
        {
            match aim.ahead(cells, &mut m, &mut g, Some(acc), clean) {
                Ahead::Miss => return false,
                Ahead::Unsure => {}
                a => {
                    held.ahead = Some((g, m));
                    held.ticks += 1;
                    held.ended = a == Ahead::End;
                    return true;
                }
            }
        }
        self.catch_up::<P, S>(view, aim, held, keys, look);
        if held.ended {
            return true;
        }
        let before = held.real.s;
        held.ended = self.steer_tick::<P, S>(view, aim, &mut held.real, keys, look, false);
        held.ran += 1;
        held.ticks += 1;
        // (The edge a sneaking player stops at is not foreseen here.)
        if !keys.sneak {
            held.pull.see(cells, (&before, &held.real.s), keys);
        }
        true
    }

    /// Runs the ticks of `held` that were foreseen in the physics.
    fn catch_up<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        aim: &Aim<'_>,
        held: &mut Held<P::State>,
        keys: Keys,
        look: (f32, f32),
    ) {
        if held.ahead.take().is_some() {
            held.ended = false;
            while held.ran < held.ticks && !held.ended {
                held.ended = self.steer_tick::<P, S>(view, aim, &mut held.real, keys, look, false);
                held.ran += 1;
            }
            held.ticks = held.ran;
        }
    }

    /// The sequence that lets go of its keys where the physics has them ([`Held::real`]).
    #[allow(clippy::too_many_arguments)]
    fn let_go<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        aim: &Aim<'_>,
        cells: &mut Cells<'_, '_, P, S>,
        held: &Held<P::State>,
        keys: Keys,
        look: (f32, f32),
        clean: bool,
    ) -> Close<P::State> {
        let mut r = held.real;
        let mut left = if held.ended {
            0
        } else {
            STEER_LIMIT - held.ticks
        };
        let mut score = None;
        while left > 0 {
            score =
                Glide::of::<P>(&r.s).and_then(|g| aim.foresee::<P, S>(cells, r.m, g, left, clean));
            if score.is_some() {
                break;
            }
            // Not plain ground just here: a tick of physics, then look again.
            left -= 1;
            if self.steer_tick::<P, S>(view, aim, &mut r, Keys::NONE, look, true) {
                left = 0;
            }
            if r.m.hurt || (r.m.touched && clean) {
                score = Some(1000.0);
                break;
            }
        }
        Close {
            keys,
            hold: 0,
            left,
            score: score.unwrap_or_else(|| aim.score(&r.m)),
            from: r,
        }
    }

    /// Whether a feet position is in a column of the current move (or the next one).
    fn allowed_column(&self, pos: [f64; 3]) -> bool {
        self.allowed_column_at(self.reached, pos)
    }

    /// [`Controller::allowed_column`] for a player that has reached step `base`.
    fn allowed_column_at(&self, base: usize, pos: [f64; 3]) -> bool {
        let fb = Pathfinder::start_block(pos);
        let steps = &self.path.steps;
        let col = |p: [i32; 3]| p[0] == fb[0] && p[2] == fb[2];
        if steps[base..=(base + 2).min(steps.len() - 1)]
            .iter()
            .any(|s| col(s.pos))
        {
            return true;
        }
        // Back down onto the step before: the controller goes back to it.
        base == self.reached && base > 0 && col(steps[base - 1].pos) && self.can_rewind_to(base - 1)
    }

    /// Whether [`Controller::rewind`] may go back to step `k`.
    fn can_rewind_to(&self, k: usize) -> bool {
        let steps = &self.path.steps;
        self.rewinds < MAX_REWINDS
            && steps[k].node == NodeKind::Ground
            && steps[k + 1..=self.reached].iter().all(|n| {
                plain(n)
                    && matches!(
                        n.kind,
                        MoveKind::Walk | MoveKind::Diagonal | MoveKind::Ascend | MoveKind::Descend
                    )
            })
    }

    /// A jump-up onto step `j`, pressed now with movement `keys`, that the physics lands on the
    /// step and that the player can stop after: the keys of its flight, to press again tick by
    /// tick ([`Controller::hop_replay`]). The flight holds `keys` all the way, for three
    /// ticks, not at all, or holds the opposite keys (the first of these that does), with the
    /// look held at `look`. It must touch no hazard beside the path and come down near the
    /// move's centre line on the step (or on the walk straight on after it, level with it),
    /// and from the landing the player must come to rest in that column without leaving the
    /// path's floors.
    fn hop_check<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        j: usize,
        keys: Keys,
    ) -> Option<Box<Hop>> {
        let steps = &self.path.steps;
        let (p, t) = (&steps[j - 1], &steps[j]);
        let (ux, uz) = (
            (t.pos[0] - p.pos[0]).signum(),
            (t.pos[2] - p.pos[2]).signum(),
        );
        // (A step with blocks to dig is jumped onto once they are dug: the physics runs in the
        // world as it is.)
        if (ux != 0) == (uz != 0) || t.node != NodeKind::Ground {
            return None;
        }
        let onward = steps.get(j + 1).is_some_and(|m| {
            m.kind == MoveKind::Walk
                && plain(m)
                && (m.pos[0] - t.pos[0], m.pos[2] - t.pos[2]) == (ux, uz)
                && (m.feet_y - t.feet_y).abs() < 0.02
        });
        let c = t.target();
        let back = Keys {
            forward: keys.back,
            back: keys.forward,
            left: keys.right,
            right: keys.left,
            ..Keys::NONE
        };
        for program in 0..4 {
            let mut s = P::from_observation(obs, &self.live);
            let mut hop = Box::new(Hop {
                from: self.reached,
                land: j,
                look,
                ticks: [([0.0; 3], Keys::NONE); HOP_TICKS],
                len: 0,
                done: 0,
                live: true,
            });
            let mut before = obs.pos;
            let mut left = false;
            for i in 0..=HOP_TICKS {
                let k = match (i, program) {
                    (0, _) => Keys { jump: true, ..keys },
                    (_, 0) | (1..=3, 1) => keys,
                    (_, 3) => back,
                    _ => Keys::NONE,
                };
                if i > 0 {
                    hop.ticks[i - 1] = (before, k);
                }
                P::tick(&mut s, k, look.0, look.1, view);
                let o = P::observe(&s);
                before = o.pos;
                if self.beside_hazard_at(self.reached, view, o.pos, 0.3) {
                    break;
                }
                if !o.on_ground {
                    left = true;
                    continue;
                }
                if !left {
                    // The jump did not leave the floor.
                    return None;
                }
                // On the step, on the walk after it, or on the step's edge with the centre
                // still short of it (a head bump under a low ceiling cuts the jump short: the
                // walk goes on from there).
                let along = (o.pos[0] - c[0]) * f64::from(ux) + (o.pos[2] - c[2]) * f64::from(uz);
                let land = if self.at(j, &o) || self.on_floor(j, &o) {
                    j
                } else if onward && self.at(j + 1, &o) {
                    j + 1
                } else if along < 0.0 {
                    // Down again before the step: holding the keys for less gets no further.
                    return None;
                } else {
                    // Beyond it.
                    break;
                };
                // Near the move's centre line, and able to stop in the step's column (or,
                // where the path goes straight on, in the next one): the moves after it
                // expect the player there.
                let side = (o.pos[0] - c[0]) * f64::from(uz) - (o.pos[2] - c[2]) * f64::from(ux);
                let rests = |q: [f64; 3]| {
                    let fb = Pathfinder::start_block(q);
                    let col = |k: usize| steps[k].pos[0] == fb[0] && steps[k].pos[2] == fb[2];
                    col(j) || (onward && col(j + 1))
                };
                if side.abs() <= HOP_SIDE
                    && self.settles::<P, S>(view, s, land, look).is_some_and(rests)
                {
                    hop.len = i;
                    hop.land = land;
                    return Some(hop);
                }
                break;
            }
        }
        None
    }

    /// The next keys of the checked jump-up under way, while the player is where the check
    /// had it with the look the check held (else the flight goes on unchecked).
    fn hop_replay(&mut self, obs: &Observation, look: (f32, f32)) -> Option<Keys> {
        let h = self.hop.as_mut().filter(|h| h.live)?;
        let on = h.done < h.len
            && !obs.on_ground
            && wrap(look.0 - h.look.0).abs() < 1e-3
            && (0..3).all(|a| (obs.pos[a] - h.ticks[h.done].0[a]).abs() < HOP_TOLERANCE);
        if !on {
            h.live = false;
            return None;
        }
        h.done += 1;
        Some(h.ticks[h.done - 1].1)
    }

    /// A jump pressed now with movement `keys` held (in the air: the flight on with them) puts
    /// a box `r` wide either side into a hazard cell beside the path
    /// ([`Controller::beside_hazard`]) before it lands.
    fn jump_hazard<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        look: (f32, f32),
        keys: Keys,
        r: f64,
    ) -> bool {
        let mut s = P::from_observation(obs, &self.live);
        let mut left = false;
        for _ in 0..ASCEND_CHECK_TICKS {
            P::tick(
                &mut s,
                Keys {
                    jump: !left,
                    ..keys
                },
                look.0,
                look.1,
                view,
            );
            let o = P::observe(&s);
            if self.beside_hazard_within(view, o.pos, r) {
                return true;
            }
            if !o.on_ground {
                left = true;
            } else if left {
                break;
            }
        }
        false
    }

    /// Whether holding `keys` for a few ticks steps the player up onto a floor the path does
    /// not go over: above the floors of the move and the next one, or onto a neighbour beside
    /// them (the box over none of their columns whose floor is that high: a block beside the
    /// path as high as the step after the next one).
    fn climbs<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        keys: Keys,
        look: (f32, f32),
    ) -> bool {
        if level_ahead::<P, S>(view, obs, &self.live, keys, look) {
            return false;
        }
        let steps = &self.path.steps;
        let ahead = &steps[self.reached..=(self.reached + 2).min(steps.len() - 1)];
        let mut s = P::from_observation(obs, &self.live);
        for _ in 0..CLIMB_TICKS {
            P::tick(&mut s, keys, look.0, look.1, view);
            let o = P::observe(&s);
            if !o.on_ground {
                return false;
            }
            if o.pos[1] > obs.pos[1] + 0.02
                && !ahead
                    .iter()
                    .any(|n| n.feet_y >= o.pos[1] - 0.02 && over(o.pos, n.pos, 0.3))
            {
                return true;
            }
        }
        false
    }

    /// `keys` this tick, then braking until at rest (at most 12 ticks): (never leaves the
    /// floor outside the move's columns and never puts the box into a hazard beside the path
    /// (unless it is in one already), never collides horizontally).
    fn safe<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        keys: Keys,
        look: (f32, f32),
    ) -> (bool, bool) {
        if open_ground::<P, S>(view, obs, &self.live, keys, look) {
            return (true, true);
        }
        self.safe_run::<P, S>(view, obs, keys, look, true)
    }

    /// [`Controller::safe`] by running the physics, with `foresee` only until the rest is
    /// certain ([`stays`]).
    fn safe_run<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        obs: &Observation,
        keys: Keys,
        look: (f32, f32),
        foresee: bool,
    ) -> (bool, bool) {
        let mut s = P::from_observation(obs, &self.live);
        let mut clear = true;
        // In the air with the centre outside the move's columns: fine only if the box lands
        // on the floor of one of them (off a neighbour's corner onto the step's slab).
        let mut astray = false;
        // A hazard is no graze to give way to: a hard limit like leaving the floor.
        let watch = !self.beside_hazard(view, obs.pos);
        for i in 0..12 {
            if foresee && i == 1 && P::observe(&s).on_ground && stays::<P, S>(view, &s, 11) {
                // On plain floors to the end: nothing more can happen.
                break;
            }
            let k = if i == 0 { keys } else { Keys::NONE };
            P::tick(&mut s, k, look.0, look.1, view);
            let o = P::observe(&s);
            let hazard = self.beside_hazard(view, o.pos);
            if hazard && watch {
                return (false, false);
            }
            clear &= !P::horizontal_collision(&s) && !hazard;
            if !o.on_ground {
                astray |= !self.allowed_column(o.pos);
            } else if astray {
                if !self.allowed_column(o.pos) && !self.on_step_floor_at(self.reached, o.pos) {
                    return (false, clear);
                }
                astray = false;
            }
            if i > 0 && o.on_ground && o.vel[0].hypot(o.vel[2]) < 0.003 {
                break;
            }
        }
        (!astray, clear)
    }

    /// Where a player that has just landed on step `land` (physics state `s`) comes to rest
    /// when it lets go of the keys; `None` unless it stays on the path meanwhile: on the floor
    /// of that step or of the two after it, in the air only over their columns, in no hazard
    /// beside them.
    fn settles<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        mut s: P::State,
        land: usize,
        look: (f32, f32),
    ) -> Option<[f64; 3]> {
        for _ in 0..12 {
            P::tick(&mut s, Keys::NONE, look.0, look.1, view);
            let o = P::observe(&s);
            if self.beside_hazard_at(land, view, o.pos, 0.3) {
                return None;
            }
            if !o.on_ground {
                if !self.allowed_column_at(land, o.pos) {
                    return None;
                }
            } else if !self.on_step_floor_at(land, o.pos) {
                // Slid off the path's floors (up onto a neighbour's half block, say).
                return None;
            } else if o.vel[0].hypot(o.vel[2]) < 0.003 {
                break;
            }
        }
        Some(P::observe(&s).pos)
    }

    /// Whether a body with feet at `pos` overlaps a loaded lava or avoided cell (fire, cobweb,
    /// berry bush, wither rose, powder snow, ...) in a column off the move's (the planner keeps
    /// those free): a corner cut or a drift beside a straight run. Cell-level, like the
    /// damage (vanilla hurts on any overlap of the cell, a cactus's inset box too).
    fn beside_hazard<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        pos: [f64; 3],
    ) -> bool {
        self.beside_hazard_at(self.reached, view, pos, 0.3)
    }

    /// Whether the box at feet `pos` reaches into a column that is not the current move's or
    /// the next one's.
    fn box_off_path(&self, pos: [f64; 3]) -> bool {
        let steps = &self.path.steps;
        let e = 1e-7;
        let cols = |c: f64| (c - 0.3 + e).floor() as i32..=(c + 0.3 - e).floor() as i32;
        cols(pos[0]).any(|x| {
            cols(pos[2]).any(|z| {
                !steps[self.reached..=(self.reached + 2).min(steps.len() - 1)]
                    .iter()
                    .any(|s| s.pos[0] == x && s.pos[2] == z)
            })
        })
    }

    /// [`Controller::beside_hazard`] for a box `r` wide either side of the centre.
    fn beside_hazard_within<P: Physics, S: BlockSource + ?Sized>(
        &self,
        view: &SourceView<'_, P, S>,
        pos: [f64; 3],
        r: f64,
    ) -> bool {
        self.beside_hazard_at(self.reached, view, pos, r)
    }

    /// [`Controller::beside_hazard_within`] for a player that has reached step `base`.
    fn beside_hazard_at<P: Physics, S: BlockSource + ?Sized>(
        &self,
        base: usize,
        view: &SourceView<'_, P, S>,
        pos: [f64; 3],
        r: f64,
    ) -> bool {
        let steps = &self.path.steps;
        let path_col = |x: i32, z: i32| {
            steps[base..=(base + 2).min(steps.len() - 1)]
                .iter()
                .any(|s| s.pos[0] == x && s.pos[2] == z)
        };
        let e = 1e-7;
        let (x0, x1) = (
            (pos[0] - r + e).floor() as i32,
            (pos[0] + r - e).floor() as i32,
        );
        let (z0, z1) = (
            (pos[2] - r + e).floor() as i32,
            (pos[2] + r - e).floor() as i32,
        );
        let (y0, y1) = (
            (pos[1] + e).floor() as i32,
            (pos[1] + 1.8 - e).floor() as i32,
        );
        let tbl = table(self.path.version);
        for x in x0..=x1 {
            for z in z0..=z1 {
                if path_col(x, z) {
                    continue;
                }
                for y in y0..=y1 {
                    if let Some(r) = view.raw(x, y, z)
                        && tbl.classes[tbl.index(r) as usize].has(flag::LAVA | flag::AVOID)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Whether feet at `pos` stand on the floor of step `base` or one of the two after it, the
    /// box over its column.
    fn on_step_floor_at(&self, base: usize, pos: [f64; 3]) -> bool {
        let steps = &self.path.steps;
        steps[base..=(base + 2).min(steps.len() - 1)]
            .iter()
            .any(|s| {
                s.node == NodeKind::Ground
                    && (pos[1] - s.feet_y).abs() < 0.02
                    && over(pos, s.pos, 0.3)
            })
    }
}

/// Width of the box (blocks) that must stand over a step's column for the step to count as
/// reached while the centre is still over the previous step at another height.
const MIN_STEP_OVERLAP: f64 = 0.1;

/// Most ticks of a landing steer's sequence.
const STEER_LIMIT: u32 = 48;

/// Ticks the movement-only steering looks ahead per key direction.
const STEER_TICKS: u32 = 3;

/// Off the axis of a straight walk by more than this, the walk aims at the next step only.
const LOOK_AHEAD_LATERAL: f64 = 0.2;

/// A straight run over walks and half steps at least this long ahead is sprinted.
const RUN_SPRINT: f64 = 1.5;

/// The aim looks past steps of other directions while the line to it passes within this of
/// their centres.
const LOOK_AHEAD_LINE: f64 = 0.25;

/// Turn left (degrees) above which a walk that would step up onto a neighbour waits.
const CLIMB_TURN_DEG: f32 = 3.0;

/// Ticks [`Controller::climbs`] looks ahead.
const CLIMB_TICKS: u32 = 6;

/// Ticks [`Controller::jump_hazard`] runs a jump-up ahead (a jump is in the air about 8).
const ASCEND_CHECK_TICKS: u32 = 16;

/// Most ticks of a checked jump-up's flight ([`Controller::hop_check`]).
const HOP_TICKS: usize = 16;

/// Most sideways offset of the centre from the step's (blocks) at the landing of a checked
/// jump-up.
const HOP_SIDE: f64 = 0.3;

/// How far (blocks, per axis) the player may be from where the check of a jump-up had it for
/// the checked keys to go on (the rebuilt player of the look-ahead differs from the real one
/// by rounding at most).
const HOP_TOLERANCE: f64 = 1e-7;

/// Speed (blocks per tick) under which a walk carried off the path's columns past a turn may
/// step back toward the reached step's centre instead of grazing on (faster, braking does).
const RECENTRE_SPEED: f64 = 0.08;

/// Half width of the box an unchecked jump-up keeps out of hazards beside the path: the
/// player's 0.3 and a margin, since the live jump turns the look and steers on while its
/// look-ahead holds them.
const JUMP_HAZARD_BOX: f64 = 0.35;

/// Ticks after a forward press within which pressing forward again starts sprinting (the
/// client's double-tap window: a press starts a 7-tick timer, counted down before the next
/// press is checked).
const SPRINT_TAP_TICKS: u32 = 7;

/// A sprinting gap jump needs more food than this. Sprinting itself needs more than 6, but the
/// server takes food away as the player runs and jumps (a point for every 4 of exhaustion; a
/// run and its jump cost less than 2) and the client learns of it only when the level drops:
/// at 7 the sprint can stop in the middle of a run that was checked sprinting.
pub(crate) const SPRINT_JUMP_FOOD: i32 = 7;

/// Turn left (degrees) above which lining up for a drop turns in place.
const ALIGN_TURN_DEG: f32 = 10.0;

/// Times a gap jump's take-off is settled again after the pre-jump check refused it.
const LEAP_TRIES: u32 = 4;

/// Ticks at one gap jump's take-off for which waiting for the end of an item's use does not count
/// as being stuck: several meals in a row, not a shield held for good.
const USE_WAIT: u32 = 200;

/// Times per path the controller goes back to an earlier step ([`Controller::rewind`]).
const MAX_REWINDS: u32 = 4;

/// Ticks without progress after which the walk accepts grazing a wall instead of braking.
const WEDGED_TICKS: u32 = 10;

/// Most ticks [`Controller::coast_rest`] follows a slide with the keys released (blue ice
/// takes about 55 ticks to stop from a sprint-jump's speed).
const COAST_TICKS: u32 = 120;

/// A tap the look turns for ([`Controller::turned_tap`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TurnedTap {
    pub(crate) yaw: f32,
    /// Pressed for one tick at `yaw`.
    pub(crate) keys: Keys,
    /// The feet where the player then comes to rest.
    pub(crate) rest: [f64; 3],
}

/// Tries of [`Controller::turned_tap`] at one tap to the centre, each with its bearing corrected.
const TURNED_AIMS: usize = 3;

/// Farthest from the path's end (blocks) the walk on ice looks for the moment to let go
/// ([`Controller::slide_release`]): a sprint on blue ice slides about 2.5 blocks.
const SLIDE_RANGE: f64 = 6.0;

/// The look-ahead runs from the live player's exact state (26.1).
fn exact_look_ahead(version: Version) -> bool {
    match version {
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

/// 1.8 – 1.16: the controller carries the client's state into the next tick itself
/// ([`Controller::track`]); 26.x: the client's live player state carries it.
const fn tracks(version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => true,
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => true,
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => true,
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

/// A step without digs or places.
fn plain(s: &Step) -> bool {
    s.dig.is_empty() && s.place.is_none() && s.node == NodeKind::Ground
}

/// Runs the physics from `obs` with `keys` held for up to `max` ticks; stops on landing (after
/// having been in the air) or once at rest on the ground.
fn rollout<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    obs: &Observation,
    live: &Live,
    keys: Keys,
    look: (f32, f32),
    max: u32,
) -> Roll {
    let mut s = P::from_observation(obs, live);
    let mut left = !obs.on_ground;
    let mut collided = false;
    let mut o = *obs;
    for i in 0..max {
        P::tick(&mut s, keys, look.0, look.1, view);
        o = P::observe(&s);
        collided |= P::horizontal_collision(&s);
        if !o.on_ground {
            left = true;
        } else if left || (i > 0 && o.vel[0].hypot(o.vel[2]) < 0.003) {
            break;
        }
    }
    Roll {
        pos: o.pos,
        on_ground: o.on_ground,
        collided,
    }
}

/// Whether the player `s` with nothing pressed stays on its floor for `ticks` ticks, touching
/// nothing sideways and in no hazard ([`crate::glide`]). `false`: not sure.
fn stays<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    s: &P::State,
    ticks: u32,
) -> bool {
    let Some(mut g) = Glide::of::<P>(s) else {
        return false;
    };
    let Some(mut cells) = Cells::<P, S>::new(view, g.pos, g.pos[1]) else {
        return false;
    };
    for _ in 0..ticks {
        if !(cells.glide(&mut g) && g.on_ground) {
            return false;
        }
        if g.vel[0] == 0.0 && g.vel[2] == 0.0 {
            // At rest.
            break;
        }
    }
    true
}

/// Whether `keys` for a tick and then nothing keep an ordinary walker on flat open ground until
/// it has stopped: it stands on a whole height, and the box it can sweep (this tick's motion and
/// acceleration, then the slide over ordinary floors) is over [`flag::FIRM`] floors only, with
/// nothing in the two cells above them that collides, holds, hurts or flows. Such a player is on
/// the ground after every tick (it falls onto a floor that is there) and touches nothing, so the
/// physics need not be run. `false`: not sure.
fn open_ground<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    obs: &Observation,
    live: &Live,
    keys: Keys,
    look: (f32, f32),
) -> bool {
    let [x, y, z] = obs.pos;
    // Standing: a vertical speed that presses onto the floor (at rest it is that of one tick
    // of gravity, and one too small would be cut to nothing and leave the ground for a tick).
    if !(obs.on_ground
        && y.floor() == y
        && obs.vel[1] < -0.01
        && obs.vel[1] > -1.0
        && x.abs() < 2.9e7
        && z.abs() < 2.9e7
        && !keys.jump
        && !keys.sneak)
    {
        return false;
    }
    let Some(speed) = P::walker_speed(obs, live).filter(|v| *v < 1.0) else {
        return false;
    };
    let acc = pressed(keys, look.0, speed);
    // The first tick moves by the velocity plus none to all of the acceleration; every tick
    // after it by 0.6 * 0.91 of the one before: 1 / (1 - 0.546) = 2.2027 times the first in
    // all. The margin covers the client's sine table and rounding.
    let range = |p: f64, v: f64, a: f64| {
        let (lo, hi) = (v.min(v + a).min(0.0), v.max(v + a).max(0.0));
        (p - 0.302 + lo * 2.205, p + 0.302 + hi * 2.205)
    };
    let (x0, x1) = range(x, obs.vel[0], acc[0]);
    let (z0, z1) = range(z, obs.vel[2], acc[1]);
    // (Written so that a NaN fails.)
    if !(x1 - x0 < 4.0 && z1 - z0 < 4.0) {
        return false;
    }
    if let Some(b) = view.src.world_border()
        && !(x0 > b.west() + 1.0
            && x1 < b.east() - 1.0
            && z0 > b.north() + 1.0
            && z1 < b.south() - 1.0)
    {
        return false;
    }
    let tbl = table(P::VERSION);
    let class = |x: i32, y: i32, z: i32| {
        view.raw(x, y, z)
            .map(|r| &tbl.classes[tbl.index(r) as usize])
    };
    let y = y as i32;
    // The cells the box can be in, and those a shape reaching out of its cell (by a quarter
    // block at most) could touch it from.
    let cell = |v: f64| v.floor() as i32;
    let (cx, cz) = (cell(x0)..=cell(x1), cell(z0)..=cell(z1));
    (cell(x0 - 0.25)..=cell(x1 + 0.25)).all(|x| {
        (cell(z0 - 0.25)..=cell(z1 + 0.25)).all(|z| {
            let within = |c: &Class| !c.has(flag::JUTS);
            match (cx.contains(&x), cz.contains(&z)) {
                (true, true) => {
                    class(x, y - 1, z).is_some_and(|c| c.has(flag::FIRM))
                        && class(x, y, z).is_some_and(Class::is_open)
                        && class(x, y + 1, z).is_some_and(Class::is_open)
                        && class(x, y + 2, z).is_some_and(within)
                }
                // Shapes reach out along one axis: not round a corner.
                (false, false) => true,
                _ => class(x, y, z).is_some_and(within) && class(x, y + 1, z).is_some_and(within),
            }
        })
    })
}

/// The horizontal acceleration of the movement keys at look yaw `yaw`, for a player whose ground
/// speed is `speed` at most: no longer than that (vanilla's input is no longer than 1), along the
/// look, a strafe to its left.
fn pressed(keys: Keys, yaw: f32, speed: f64) -> [f64; 2] {
    let axis = |a: bool, b: bool| f64::from(i8::from(a) - i8::from(b));
    let (f, s) = (axis(keys.forward, keys.back), axis(keys.left, keys.right));
    let k = if f != 0.0 && s != 0.0 {
        speed * std::f64::consts::FRAC_1_SQRT_2
    } else {
        speed
    };
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    [(s * cos - f * sin) * k, (f * cos + s * sin) * k]
}

/// How far the box of a player at `p` with velocity `v` gets along one axis in [`CLIMB_TICKS`] on
/// ordinary ground, its keys held (acceleration `a`).
///
/// A tick on the ground adds `a` to the velocity, moves, and leaves 0.6 * 0.91 = 0.546 of it. In
/// six ticks `v` carries 1 + 0.546 + ... + 0.546^5 = 2.145 times itself, and `a`, added anew each
/// tick, the sum of the first one to six terms of that: 10.64 times. A collision keeps the player
/// from moving along the axis and takes its velocity there (or leaves it, in a corner on 1.16.5:
/// it then goes on fading as if the player had moved), so each part counts where it points and
/// never less than nothing. The half width and a margin for the client's sine table and rounding
/// come on top.
fn held_reach(p: f64, v: f64, a: f64) -> (f64, f64) {
    (
        p - 0.302 + v.min(0.0) * 2.15 + a.min(0.0) * 10.7,
        p + 0.302 + v.max(0.0) * 2.15 + a.max(0.0) * 10.7,
    )
}

/// Whether `keys` held for [`CLIMB_TICKS`] cannot lift an ordinary walker while it stays on the
/// ground: every cell within its reach at its feet, at its head and below is an ordinary full
/// block or open. `false`: not sure.
///
/// A step up puts the feet on a surface at most 0.6 above them. The surfaces in reach are those of
/// the cells at the feet and below (nothing is higher than one and a half blocks), and the tops
/// of [`flag::FIRM`] blocks there are a whole block up or no higher than the feet. The cells at
/// the head are looked at for the reach ([`held_reach`]) alone: no water or web in them changes the
/// motion. (Off the ground the reach is no longer right, but then the look-ahead is over.) The
/// world border needs no look: it is a wall without a top, it stops the player and lifts nobody.
fn level_ahead<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    obs: &Observation,
    live: &Live,
    keys: Keys,
    look: (f32, f32),
) -> bool {
    let [x, y, z] = obs.pos;
    if !(obs.on_ground
        && y.floor() == y
        && obs.vel[1] <= 0.0
        && x.abs() < 2.9e7
        && z.abs() < 2.9e7
        && !keys.jump)
    {
        return false;
    }
    let Some(speed) = P::walker_speed(obs, live).filter(|v| *v < 1.0) else {
        return false;
    };
    if !P::coasts(&P::from_observation(obs, live)) {
        return false;
    }
    let acc = pressed(keys, look.0, speed);
    let (x0, x1) = held_reach(x, obs.vel[0], acc[0]);
    let (z0, z1) = held_reach(z, obs.vel[2], acc[1]);
    // (Written so that a NaN fails.)
    if !(x1 - x0 < 5.0 && z1 - z0 < 5.0) {
        return false;
    }
    let tbl = table(P::VERSION);
    let class = |x: i32, y: i32, z: i32| {
        view.raw(x, y, z)
            .map(|r| &tbl.classes[tbl.index(r) as usize])
    };
    let y = y as i32;
    let cell = |v: f64| v.floor() as i32;
    // A player that overlaps a block, by however little, can go on into it and is then pushed out
    // again, on top of its own motion: not here, nor where it would overlap the next one along the
    // same line by less than newer versions notice. (A face on that line is fine.)
    let on_line = |v: f64| {
        let off = (v - v.round()).abs();
        (glide::TOUCH..glide::SLACK).contains(&off)
    };
    if [x, z]
        .into_iter()
        .any(|v| on_line(v - glide::HALF_EXACT) || on_line(v + glide::HALF_EXACT))
    {
        return false;
    }
    let half = glide::HALF_EXACT - glide::TOUCH;
    let free = (cell(x - half)..=cell(x + half)).all(|x| {
        (cell(z - half)..=cell(z + half))
            .all(|z| (y..=y + 1).all(|y| class(x, y, z).is_some_and(Class::is_open)))
    });
    // (A shape may reach a quarter block out of its cell.)
    free && (cell(x0 - 0.25)..=cell(x1 + 0.25)).all(|x| {
        (cell(z0 - 0.25)..=cell(z1 + 0.25)).all(|z| {
            (y - 1..=y + 1).all(|y| {
                class(x, y, z)
                    .is_some_and(|c| (c.is_open() || c.has(flag::FIRM)) && !c.has(flag::JUTS))
            })
        })
    })
}

/// `MathHelper.wrapDegrees` for `f32`.
pub(crate) fn wrap(a: f32) -> f32 {
    let mut v = a % 360.0;
    if v >= 180.0 {
        v -= 360.0;
    }
    if v < -180.0 {
        v += 360.0;
    }
    v
}

/// (forward, back, left, right) and the yaw of the motion relative to the look: left moves
/// toward the look - 90°.
const DIRS: [(bool, bool, bool, bool, f32); 8] = [
    (true, false, false, false, 0.0),
    (true, false, true, false, -45.0),
    (false, false, true, false, -90.0),
    (false, true, true, false, -135.0),
    (false, true, false, false, 180.0),
    (false, true, false, true, 135.0),
    (false, false, false, true, 90.0),
    (true, false, false, true, 45.0),
];

/// Whether `k` holds a movement key.
fn moves(k: Keys) -> bool {
    k.forward || k.back || k.left || k.right
}

/// The movement keys (no sprint) whose direction at look yaw `look` is nearest `bearing`,
/// and the angle (degrees) between the two.
fn dir_keys(look: f32, bearing: f32) -> (Keys, f32) {
    let mut best = (Keys::NONE, f32::INFINITY);
    for (forward, back, left, right, off) in DIRS {
        let e = wrap(look + off - bearing).abs();
        if e < best.1 {
            best = (
                Keys {
                    forward,
                    back,
                    left,
                    right,
                    ..Keys::NONE
                },
                e,
            );
        }
    }
    best
}

/// The movement keys (no sprint) whose direction at look yaw `look` is within 67.5° of
/// `bearing`: two or three of the eight.
fn toward(look: f32, bearing: f32) -> ([Keys; 3], usize) {
    let mut out = [Keys::NONE; 3];
    let mut n = 0;
    for (forward, back, left, right, off) in DIRS {
        if n < 3 && wrap(look + off - bearing).abs() <= 67.5 {
            out[n] = Keys {
                forward,
                back,
                left,
                right,
                ..Keys::NONE
            };
            n += 1;
        }
    }
    (out, n)
}

/// Horizontal distance.
fn hdist(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}

/// Yaw (vanilla convention: +Z is 0, -X is 90) from `from` toward `to`.
fn yaw_to(from: [f64; 3], to: [f64; 3]) -> f32 {
    (-(to[0] - from[0])).atan2(to[2] - from[2]).to_degrees() as f32
}

/// The yaw of a horizontal direction.
fn dir_yaw(dx: i32, dz: i32) -> f32 {
    (-f64::from(dx)).atan2(f64::from(dz)).to_degrees() as f32
}

/// The middle of the face a place clicks.
fn place_point(p: Place) -> [f64; 3] {
    let [fx, fy, fz] = p.face();
    let c = centre(p.against);
    [
        c[0] + 0.5 * f64::from(fx),
        c[1] + 0.5 * f64::from(fy),
        c[2] + 0.5 * f64::from(fz),
    ]
}

/// Half the thickness of a door's slab (3/16).
const DOOR_HALF_THICKNESS: f64 = 0.09375;

/// The unit offset toward a side given as a wall code (`Class::wall`).
fn wall_dir(wall: u8) -> (i32, i32) {
    match wall {
        1 => (0, -1),
        2 => (0, 1),
        3 => (-1, 0),
        4 => (1, 0),
        _ => (0, 0),
    }
}

/// The centre of a block.
fn centre(p: [i32; 3]) -> [f64; 3] {
    [
        f64::from(p[0]) + 0.5,
        f64::from(p[1]) + 0.5,
        f64::from(p[2]) + 0.5,
    ]
}

/// Yaw / pitch that look from `eyes` at `p`.
fn look_at(eyes: [f64; 3], p: [f64; 3]) -> (f32, f32) {
    let (dx, dy, dz) = (p[0] - eyes[0], p[1] - eyes[1], p[2] - eyes[2]);
    let yaw = (-dx).atan2(dz).to_degrees();
    let pitch = -(dy.atan2(dx.hypot(dz))).to_degrees();
    (yaw as f32, pitch as f32)
}

/// Horizontal distance of `p` from the segment `a`–`b`.
fn segment_dist(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let (ax, az, bx, bz) = (a[0], a[2], b[0], b[2]);
    let (vx, vz) = (bx - ax, bz - az);
    let len2 = vx * vx + vz * vz;
    let t = if len2 < 1e-12 {
        0.0
    } else {
        (((p[0] - ax) * vx + (p[2] - az) * vz) / len2).clamp(0.0, 1.0)
    };
    (p[0] - (ax + t * vx)).hypot(p[2] - (az + t * vz))
}

/// Offsets of `p` from `c` along a heading of `yaw` (degrees) and to its right.
fn heading_offsets(p: [f64; 3], c: [f64; 3], yaw: f32) -> (f64, f64) {
    let (ex, ez) = (p[0] - c[0], p[2] - c[2]);
    let (sn, cs) = f64::from(yaw).to_radians().sin_cos();
    // Along the heading (-sin, cos); its right-hand side (-cos, -sin).
    (-ex * sn + ez * cs, -ex * cs - ez * sn)
}

/// The offset of `p` from `c` along cardinal direction (dx, dz) and to its right.
fn axis_offsets(p: [f64; 3], c: [f64; 3], (dx, dz): (i32, i32)) -> (f64, f64) {
    let (ex, ez) = (p[0] - c[0], p[2] - c[2]);
    let (fx, fz) = (f64::from(dx), f64::from(dz));
    // Right-hand side of (dx, dz) is (-dz, dx).
    (ex * fx + ez * fz, -ex * fz + ez * fx)
}

/// Whether a box `r` either side of `p` overlaps block column `b`.
fn over(p: [f64; 3], b: [i32; 3], r: f64) -> bool {
    let (x0, z0) = (f64::from(b[0]), f64::from(b[2]));
    p[0] + r > x0 && p[0] - r < x0 + 1.0 && p[2] + r > z0 && p[2] - r < z0 + 1.0
}

/// Distance of `p` from the axis through `c` along (`dx`, `dz`).
fn lateral(p: [f64; 3], c: [f64; 3], dx: i32, dz: i32) -> f64 {
    if dx != 0 {
        (p[2] - c[2]).abs()
    } else if dz != 0 {
        (p[0] - c[0]).abs()
    } else {
        0.0
    }
}

/// Distance of `p` from the face of block column `from` toward (`dx`, `dz`).
fn boundary_dist(p: [f64; 3], from: [i32; 3], dx: i32, dz: i32) -> f64 {
    let mut d = f64::INFINITY;
    if dx > 0 {
        d = d.min(f64::from(from[0] + 1) - p[0]);
    } else if dx < 0 {
        d = d.min(p[0] - f64::from(from[0]));
    }
    if dz > 0 {
        d = d.min(f64::from(from[2] + 1) - p[2]);
    } else if dz < 0 {
        d = d.min(p[2] - f64::from(from[2]));
    }
    if d.is_infinite() { 0.0 } else { d }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "control_open_tests.rs"]
pub(crate) mod open_tests;

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "control_glide_tests.rs"]
mod glide_tests;

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod tests {
    use super::*;

    #[test]
    fn angles() {
        assert_eq!(dir_yaw(0, 1), 0.0);
        assert_eq!(dir_yaw(-1, 0), 90.0);
        assert_eq!(dir_yaw(1, 0), -90.0);
        assert_eq!(dir_yaw(0, -1).abs(), 180.0);
        assert_eq!(wrap(370.0), 10.0);
        assert_eq!(wrap(-190.0), 170.0);
        let (y, p) = look_at([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(y, 0.0);
        assert!((p - 45.0).abs() < 1e-4);
    }

    #[test]
    fn geometry() {
        let a = [0.5, 64.0, 0.5];
        let b = [4.5, 64.0, 0.5];
        assert!((segment_dist([2.0, 64.0, 1.5], a, b) - 1.0).abs() < 1e-9);
        assert!((segment_dist([6.5, 64.0, 0.5], a, b) - 2.0).abs() < 1e-9);
        assert!((boundary_dist([0.5, 64.0, 0.5], [0, 64, 0], 1, 0) - 0.5).abs() < 1e-9);
        assert!((boundary_dist([0.2, 64.0, 0.5], [0, 64, 0], -1, 0) - 0.2).abs() < 1e-9);
        assert!((lateral([0.7, 64.0, 3.0], a, 0, 1) - 0.2).abs() < 1e-9);
    }

    /// Runs the controller over `path` in the physics (turning in mouse counts like the
    /// simulation) and compares the flight of every checked jump-up with the trajectory its
    /// check had, tick by tick. Returns the jump-ups jumped from the run, a step early, and
    /// all checked ones.
    fn flown_as_checked<P: Physics, S: BlockSource>(path: &Path, world: &S) -> (u32, u32) {
        let view = SourceView::<P, S>::new(world);
        let start = path.steps[0].target();
        let mut state = P::new_state(start, yaw_to(start, path.steps[1].target()), 0.0);
        let mut turner = crate::sim::Turner::default();
        let mut ctrl = Controller::new(path.clone(), ControllerConfig::default());
        let (mut early, mut hops) = (0, 0);
        // The flight under way: the positions its check had, and how many were compared.
        let mut flight: Option<(Vec<[f64; 3]>, usize)> = None;
        for tick in 0..2000 {
            let obs = P::observe(&state);
            P::feed(ctrl.live_mut(), &state);
            let want = ctrl.aim(&obs, world);
            let look = turner.step(obs.yaw, obs.pitch, want);
            if let Some((checked, n)) = &mut flight {
                if let Some(c) = checked.get(*n) {
                    assert!(
                        !obs.on_ground,
                        "tick {tick}: down before the checked landing"
                    );
                    for a in 0..3 {
                        assert!(
                            (obs.pos[a] - c[a]).abs() < 1e-9,
                            "tick {tick}, flight tick {n}: at {:?}, checked {c:?}",
                            obs.pos
                        );
                    }
                    *n += 1;
                } else {
                    assert!(
                        obs.on_ground,
                        "tick {tick}: in the air after the checked landing"
                    );
                    flight = None;
                }
            }
            let (reached, flying) = (ctrl.reached(), ctrl.hop.is_some());
            let cmd = ctrl.keys_as::<P, S>(&obs, look, world);
            if ctrl.progress() != Progress::Moving {
                break;
            }
            if let Some(h) = &ctrl.hop {
                assert!(
                    h.live,
                    "tick {tick}: the flight left the checked trajectory"
                );
                if !flying {
                    hops += 1;
                    early += u32::from(ctrl.reached() == reached + 1);
                    assert!(cmd.keys.jump);
                    flight = Some((h.ticks[..h.len].iter().map(|t| t.0).collect(), 0));
                }
            }
            P::tick(&mut state, cmd.keys, look.0, look.1, &view);
        }
        assert_eq!(ctrl.progress(), Progress::Arrived);
        (early, hops)
    }

    /// A walled lane of jump-ups (stone `raw`): along z = 0 with steps up at x = 6 and x = 10
    /// (straight on after level runs), round a corner at x = 14 with a step right after the
    /// turn (z = 1), one after a run (z = 5) and one right after that (z = 6). Start and goal.
    fn steps_course(
        fill: &mut dyn FnMut([i32; 3], [i32; 3], u16),
        raw: u16,
    ) -> ([i32; 3], [i32; 3]) {
        fill([-4, 63, -2], [16, 63, 16], raw);
        // The walls of the two lanes.
        fill([-4, 64, -1], [16, 72, -1], raw);
        fill([-4, 64, 1], [13, 72, 16], raw);
        fill([15, 64, -1], [16, 72, 16], raw);
        // The steps.
        fill([6, 64, 0], [14, 64, 0], raw);
        fill([10, 65, 0], [14, 65, 0], raw);
        fill([14, 64, 1], [14, 66, 14], raw);
        fill([14, 67, 5], [14, 67, 14], raw);
        fill([14, 68, 6], [14, 68, 14], raw);
        ([0, 64, 0], [14, 69, 10])
    }

    #[test]
    fn jump_ups_fly_as_checked_1_8() {
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        let (from, to) = steps_course(&mut |a, b, r| w.fill_raw(a, b, r), 1 << 4);
        let path = Pathfinder::new(crate::Config::default())
            .plan(Version::V1_8, &w, from, &crate::Goal::Block(to))
            .unwrap();
        let ups = path
            .steps
            .iter()
            .filter(|s| s.kind == MoveKind::Ascend)
            .count();
        assert_eq!(ups, 5, "{path:?}");
        let (early, hops) = flown_as_checked::<P18, _>(&path, &w);
        assert_eq!(hops, 5, "every jump-up is a checked one");
        assert!(early >= 2, "{early} jump-ups from the run");
    }

    /// A 3-block gap needs a sprinting jump. It is taken at food 8, not at 7 (the run's own
    /// exhaustion can take the food to 6, and the sprint with it, in the middle of the run),
    /// and a run whose food drops to 6 on the way stops on the block instead of jumping.
    #[test]
    fn sprint_jumps_need_food_to_spare() {
        use crate::sim::{SimOutcome, Simulation};
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-20, 60, -20], [20, 60, 20], 11 << 4);
        w.fill_raw([0, 63, 0], [20, 63, 0], 1 << 4);
        w.fill_raw([8, 63, 0], [10, 63, 0], 0);
        let path = Pathfinder::new(crate::Config::default())
            .plan(
                Version::V1_8,
                &w,
                [2, 64, 0],
                &crate::Goal::Block([16, 64, 0]),
            )
            .unwrap();
        // Food `food` from the start, 6 from tick `hungry_at` on.
        let run = |food: i32, hungry_at: Option<usize>| {
            let mut sim = Simulation::new(&path, &ControllerConfig::default());
            sim.set_food(food);
            for tick in 0.. {
                if hungry_at == Some(tick) {
                    sim.set_food(6);
                }
                if let Some(r) = sim.step(&w, 1, None) {
                    return r.clone();
                }
            }
            unreachable!()
        };
        let fed = run(8, None);
        assert_eq!(fed.outcome, SimOutcome::Arrived, "{fed:?}");
        let on_block = |r: &crate::SimReport| {
            assert_eq!(r.outcome, SimOutcome::Stuck, "{r:?}");
            assert!(r.max_fall < 1.0 && r.end[1] >= 64.0, "{r:?}");
        };
        on_block(&run(7, None));
        let jump = fed.trace.iter().position(|p| p[1] > 64.0).expect("a jump");
        for before in 1..=3 {
            on_block(&run(8, Some(jump - before)));
        }
    }

    #[cfg(feature = "v26_4")]
    #[test]
    fn jump_ups_fly_as_checked_26_4() {
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        let stone = crate::sim::stone_raw(Version::V26_4) as u16;
        let (from, to) = steps_course(&mut |a, b, r| w.fill_raw(a, b, r), stone);
        let path = Pathfinder::new(crate::Config::default())
            .plan(Version::V26_4, &w, from, &crate::Goal::Block(to))
            .unwrap();
        let (early, hops) = flown_as_checked::<P264, _>(&path, &w);
        assert_eq!(hops, 5, "every jump-up is a checked one");
        assert!(early >= 2, "{early} jump-ups from the run");
    }
}
