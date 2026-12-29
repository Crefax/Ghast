//! What a player on plain ground does with every key released, or with the same keys held on,
//! followed without running the physics.
//!
//! The look-ahead of the [`Controller`](crate::Controller) tries many key sequences that all end
//! the same way: the keys are let go, and the player slides to rest on its floor or falls past an
//! edge onto the next one. Over plain ground ([`flag::FIRM`] floors, nothing else in reach) that
//! motion is a handful of multiplications a tick. [`Cells::glide`] does those, so the physics has
//! to run only for the sequences that can still be the best one.
//!
//! Keys held add the same acceleration every tick. How much depends on the version, the player's
//! speed, its effects and its look, so it is not computed but read off a tick the physics ran
//! ([`Pull`]); [`Cells::push`] then goes on with it.
//!
//! It is a forecast: a position is right to [`SLACK`] (rounding), and everything that is not plain
//! ground, or closer than the slack to an edge, is refused (not sure: run the physics). The keys
//! the look-ahead picks come from the physics, which runs every sequence that can be the best to
//! its end. But some of what a forecast says is taken as it is, so it has to be right wherever it
//! is sure:
//! - which sequences are not the best: key taps, landing steers and releases of a gap jump whose
//!   foreseen score is clearly worse, and those that surely hit a wall ([`Refused::Hit`]) or miss
//!   the step however long their keys are held;
//! - that a player comes to rest on its floor touching nothing (`stays` in the controller, asked by
//!   its `safe_run`).
//!
//! (The controller's `open_ground` and `level_ahead` stand in for the physics in the same way,
//! with bounds of their own instead of this model.)

use ghast_physics::Keys;

use crate::class::{Class, Table, flag, table};
use crate::physics::{Physics, SourceView};
use crate::world::BlockSource;

/// How far a forecast may be from the physics (blocks): the rounding of a player's box over a
/// few dozen ticks as far out as the world goes, with room to spare.
pub(crate) const SLACK: f64 = 1e-6;

/// Of sequences scored by the distance (blocks) of their ends from a spot, those foreseen this
/// close to the best one are left to the physics (far more than the error of a forecast).
pub(crate) const CLOSE: f64 = 1e-4;

/// How close to a limit a foreseen speed (blocks per tick) may be before it is not certain on which
/// side of it the real one is. The model's own rounding is far smaller, but the acceleration of two
/// keys at once is put together from those of single keys, and the game rounds each of them to
/// `f32`: up to 1e-8 at walking speeds, and below this for any speed under a block per tick.
pub(crate) const DRIFT: f64 = 1e-7;

/// Half a player's width.
const HALF: f64 = 0.3;
/// The same as the game has it, for faces that touch.
pub(crate) const HALF_EXACT: f64 = 0.6f32 as f64 / 2.0;
/// How far a face that rests against a block's may seem to be from it. A face this close is no
/// further in: a collision puts the one exactly onto the other, and a player rebuilt from what a
/// client shows may be off by rounding, but on 1.8 to 1.16 `snap_faces` puts every face within 1e-9
/// (more than this) back onto the block's, and newer versions do not notice an overlap below 1e-7.
pub(crate) const TOUCH: f64 = 5e-10;
/// A standing player's height.
const HEIGHT: f64 = 1.8;
/// How far a shape may reach out of its cell sideways ([`flag::JUTS`]).
const JUT: f64 = 0.25;

/// What a tick multiplies the horizontal speed by in the air and on an ordinary floor, and the
/// vertical one by.
const AIR: f64 = 0.91f32 as f64;
const FLOOR: f64 = (0.6f32 * 0.91f32) as f64;
const FALL: f64 = 0.98f32 as f64;
/// Blocks per tick a falling player gains each tick.
pub(crate) const GRAVITY: f64 = 0.08;

/// Below which speed a tick starts from rest instead.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Cut {
    /// Each axis on its own.
    #[cfg_attr(
        not(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5")),
        allow(dead_code)
    )]
    Axis(f64),
    /// The horizontal speed as a whole, and the vertical one.
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    Plane(f64),
}

/// The part of a player's state that matters with no keys pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glide {
    pub(crate) pos: [f64; 3],
    pub(crate) vel: [f64; 3],
    pub(crate) on_ground: bool,
    /// Fall distance.
    pub(crate) fall: f64,
}

impl Glide {
    /// The velocity the next tick starts with: the slowest motion is cut off first. `None`: too
    /// close to the limit to tell.
    fn cut<P: Physics>(&self) -> Option<[f64; 3]> {
        let [mut vx, mut vy, mut vz] = self.vel;
        let mut near = false;
        let mut slow = |v: f64, limit: f64| {
            near |= (v - limit).abs() < DRIFT;
            v < limit
        };
        match P::CUT {
            Cut::Axis(c) => {
                for v in [&mut vx, &mut vy, &mut vz] {
                    if slow(v.abs(), c) {
                        *v = 0.0;
                    }
                }
            }
            Cut::Plane(c) => {
                if slow(vx.hypot(vz), c) {
                    (vx, vz) = (0.0, 0.0);
                }
                if slow(vy.abs(), c) {
                    vy = 0.0;
                }
            }
        }
        (!near).then_some([vx, vy, vz])
    }

    /// What the next tick leaves of the horizontal velocity (the friction is that of its start).
    fn friction(&self) -> f64 {
        if self.on_ground { FLOOR } else { AIR }
    }

    /// The glide of `s` from now on; `None` for a player that moves by other rules (flying,
    /// levitating, ...).
    pub(crate) fn of<P: Physics>(s: &P::State) -> Option<Glide> {
        P::coasts(s).then(|| {
            let o = P::observe(s);
            Glide {
                pos: o.pos,
                vel: o.vel,
                on_ground: o.on_ground,
                fall: f64::from(P::fall_distance(s)),
            }
        })
    }
}

/// The acceleration of keys held for a while with the same look, as ticks of physics show it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Pull {
    /// In the air, and on the ground.
    by: [Option<[f64; 2]>; 2],
    /// Ticks seen.
    seen: u32,
}

impl Pull {
    /// Takes in a tick of physics from `a` to `b` with `keys`, the next one of those they are held
    /// for.
    pub(crate) fn see<P: Physics, S: BlockSource + ?Sized>(
        &mut self,
        cells: &mut Cells<'_, '_, P, S>,
        (a, b): (&P::State, &P::State),
        keys: Keys,
    ) {
        self.seen += 1;
        let now = cells.learn(a, b, keys.sneak);
        // A sprint speeds the player up in the air only from its second tick on, and a sprint key
        // held may start it at any time while it is not on. (Jumps are not foreseen.)
        if now.is_none() || (keys.sprint && !P::observe(b).sprinting) || keys.jump {
            self.by = [None; 2];
        } else if self.seen >= 2 {
            self.by[usize::from(P::observe(a).on_ground)] = now;
        }
    }

    /// The acceleration of the next tick of a player at `g`, once seen.
    pub(crate) fn at(&self, g: &Glide) -> Option<[f64; 2]> {
        self.by[usize::from(g.on_ground)]
    }
}

/// Columns of the window [`Cells`] looks at (a power of two), and cells of each.
const SIDE: i32 = 16;
const TALL: i32 = 16;

/// The cells of one column, a bit each from the window's bottom up.
#[derive(Clone, Copy, Default)]
struct Column {
    /// Read already.
    known: u16,
    /// Nothing in it that collides, holds, hurts or flows.
    open: u16,
    /// An ordinary floor up to exactly its top.
    firm: u16,
    /// An ordinary floor up to exactly half of it.
    half: u16,
    /// A shape that may reach out of it.
    juts: u16,
}

/// The cells round a player, each read once.
pub(crate) struct Cells<'a, 'v, P: Physics, S: ?Sized> {
    view: &'a SourceView<'v, P, S>,
    classes: &'static Table,
    /// The window's lowest corner.
    min: [i32; 3],
    columns: [Column; (SIDE * SIDE) as usize],
}

/// Whether a floor holds the box up.
#[derive(Clone, Copy, PartialEq)]
enum Hold {
    Yes,
    No,
    Unsure,
}

/// Why a tick was not followed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Refused {
    /// Whatever else it does, the player runs into a block sideways in it.
    Hit,
    /// Not sure: run the physics.
    Unsure,
}

/// `v.floor()` as a cell, without the library call.
#[inline]
fn cell(v: f64) -> i32 {
    let i = v as i32;
    i - i32::from(f64::from(i) > v)
}

/// The bits `lo..=hi` of a column.
#[inline]
fn bits(lo: i32, hi: i32) -> u16 {
    (((1u32 << (hi - lo + 1)) - 1) << lo) as u16
}

impl<'a, 'v, P: Physics, S: BlockSource + ?Sized> Cells<'a, 'v, P, S> {
    /// The cells round `centre`, from two below `floor` (the lowest feet height that matters) up.
    /// `None` near the world border.
    pub(crate) fn new(
        view: &'a SourceView<'v, P, S>,
        centre: [f64; 3],
        floor: f64,
    ) -> Option<Cells<'a, 'v, P, S>> {
        // (Written so that a NaN fails.)
        if !(centre[0].abs() < 2.9e7 && centre[2].abs() < 2.9e7 && floor.abs() < 1e4) {
            return None;
        }
        let min = [
            cell(centre[0]) - SIDE / 2,
            cell(floor) - 2,
            cell(centre[2]) - SIDE / 2,
        ];
        if let Some(b) = view.src.world_border() {
            let (x, z) = (f64::from(min[0]), f64::from(min[2]));
            let side = f64::from(SIDE);
            if !(x > b.west() + 1.0
                && x + side < b.east() - 1.0
                && z > b.north() + 1.0
                && z + side < b.south() - 1.0)
            {
                return None;
            }
        }
        Some(Cells {
            view,
            classes: table(P::VERSION),
            min,
            columns: [Column::default(); (SIDE * SIDE) as usize],
        })
    }

    /// The column at (`x`, `z`) with its cells `need` read; `None` outside the window.
    #[inline]
    fn column(&mut self, x: i32, z: i32, need: u16) -> Option<Column> {
        let (i, k) = (x - self.min[0], z - self.min[2]);
        if !(0..SIDE).contains(&i) || !(0..SIDE).contains(&k) {
            return None;
        }
        let at = (i * SIDE + k) as usize;
        let missing = need & !self.columns[at].known;
        if missing != 0 {
            self.read(at, x, z, missing);
        }
        Some(self.columns[at])
    }

    #[inline(never)]
    fn read(&mut self, at: usize, x: i32, z: i32, mut missing: u16) {
        let mut c = self.columns[at];
        c.known |= missing;
        while missing != 0 {
            let j = missing.trailing_zeros();
            let bit = 1u16 << j;
            missing &= missing - 1;
            // (Ground that is not loaded is neither.)
            let Some(raw) = self.view.raw(x, self.min[1] + j as i32, z) else {
                continue;
            };
            let k: &Class = &self.classes.classes[self.classes.index(raw) as usize];
            if k.is_open() {
                c.open |= bit;
            } else if k.has(flag::FIRM) {
                c.firm |= bit;
            } else if k.has(flag::FIRM_HALF) {
                c.half |= bit;
            }
            if k.has(flag::JUTS) {
                c.juts |= bit;
            }
        }
        self.columns[at] = c;
    }

    /// Whether the box at (`x`, `z`) stands on a floor whose top is the height `halves` / 2.
    fn hold(&mut self, x: f64, z: f64, halves: i32) -> Hold {
        let j = ((halves - 1) >> 1) - self.min[1];
        let whole = halves & 1 == 0;
        if !(0..TALL).contains(&j) {
            return Hold::Unsure;
        }
        let bit = 1u16 << j;
        // Surely under the box, and perhaps.
        let (r, q) = (HALF - SLACK, HALF + SLACK);
        let (sx, sz) = (cell(x - r)..=cell(x + r), cell(z - r)..=cell(z + r));
        let mut held = Hold::No;
        let mut edge = false;
        for cx in cell(x - q)..=cell(x + q) {
            for cz in cell(z - q)..=cell(z + q) {
                let Some(c) = self.column(cx, cz, bit) else {
                    return Hold::Unsure;
                };
                // (The top of a half one is below that of a whole one.)
                let (floor, below) = if whole {
                    (c.firm, c.open | c.half)
                } else {
                    (c.half, c.open)
                };
                if below & bit != 0 {
                    continue;
                }
                if floor & bit == 0 {
                    return Hold::Unsure;
                }
                if sx.contains(&cx) && sz.contains(&cz) {
                    held = Hold::Yes;
                } else {
                    edge = true;
                }
            }
        }
        // (A floor perhaps under the box's edge adds nothing to one surely under it.)
        if edge && held == Hold::No {
            return Hold::Unsure;
        }
        held
    }

    /// Whether the box is free of everything on its way from (`x`, `z`) to (`nx`, `nz`) with its
    /// feet between `lo` and `hi`. With no keys `held` it may rest against a full block, as long as
    /// it does not move along that axis at all.
    fn free(
        &mut self,
        (x, z): (f64, f64),
        (nx, nz): (f64, f64),
        (lo, hi): (f64, f64),
        held: bool,
    ) -> bool {
        let y0 = cell(lo + SLACK) - self.min[1];
        let y1 = cell(hi + HEIGHT + SLACK) - self.min[1];
        // One more below (a fence there reaches up) and above (an arm there reaches down).
        if y0 < 1 || y1 + 1 >= TALL {
            return false;
        }
        let (body, below, above) = (bits(y0, y1), 1u16 << (y0 - 1), 1u16 << (y1 + 1));
        // Feet in the upper half of their cells are above the half blocks there.
        let over = if lo + SLACK >= f64::from(self.min[1] + y0) + 0.5 {
            1u16 << y0
        } else {
            0
        };
        let (x0, x1) = (x.min(nx) - HALF - SLACK, x.max(nx) + HALF + SLACK);
        let (z0, z1) = (z.min(nz) - HALF - SLACK, z.max(nz) + HALF + SLACK);
        let (ix, iz) = (cell(x0)..=cell(x1), cell(z0)..=cell(z1));
        // The cells next to the box along an axis it does not move on, if their faces touch. (Keys
        // that push it there with 1e-17 would make that a collision and stop a sprint, and what the
        // physics shows of them can be a zero.)
        let beside = |a: f64, b: f64, c: i32| {
            let (low, high) = (a - HALF_EXACT, a + HALF_EXACT);
            !held
                && a == b
                && ((high - f64::from(c)).abs() < TOUCH || (low - f64::from(c + 1)).abs() < TOUCH)
        };
        for cx in cell(x0 - JUT)..=cell(x1 + JUT) {
            for cz in cell(z0 - JUT)..=cell(z1 + JUT) {
                let ok = match (ix.contains(&cx), iz.contains(&cz)) {
                    (true, true) => self.column(cx, cz, body | below | above).is_some_and(|c| {
                        ((c.open | (c.half & over)) & body == body
                            || ((c.open | c.firm) & body == body
                                && c.juts & body == 0
                                && (beside(x, nx, cx) || beside(z, nz, cz))))
                            && (c.open | c.firm | c.half) & below != 0
                            && c.juts & (below | above) == 0
                    }),
                    // Shapes reach out along one axis: not round a corner.
                    (false, false) => true,
                    _ => self
                        .column(cx, cz, body)
                        .is_some_and(|c| c.juts & body == 0),
                };
                if !ok {
                    return false;
                }
            }
        }
        true
    }

    /// Whether the box, falling in the air from (`x`, `z`) with its feet at `hi`, surely runs into
    /// a full block sideways on its way to `n`: there it would be inside one it is beside now, below
    /// the top. (Nothing is under it, so nothing lifts it over the edge.)
    fn hits(&mut self, (x, z): (f64, f64), n: [f64; 3], hi: f64) -> bool {
        // (Newer versions do not call a move cut short by less than 1e-5 a collision.)
        const DEEP: f64 = 1e-4;
        // Lower than any player that is not swimming or gliding.
        const LOW: f64 = 1.4;
        let y0 = cell(n[1] + SLACK) - self.min[1];
        let y1 = cell(hi + HEIGHT + SLACK) - self.min[1];
        if y0 < 1 || y1 + 1 >= TALL {
            return false;
        }
        let body = bits(y0 - 1, y1 + 1);
        let within = |v: f64, c: i32, by: f64| {
            v + HALF_EXACT > f64::from(c) + by && v - HALF_EXACT < f64::from(c + 1) - by
        };
        let mut hit = false;
        for cx in cell(x.min(n[0]) - HALF - JUT)..=cell(x.max(n[0]) + HALF + JUT) {
            for cz in cell(z.min(n[2]) - HALF - JUT)..=cell(z.max(n[2]) + HALF + JUT) {
                // (Whatever else it may touch is plain too.)
                let Some(c) = self
                    .column(cx, cz, body)
                    .filter(|c| (c.open | c.firm) & body == body && c.juts & body == 0)
                else {
                    return false;
                };
                let beside = !(within(x, cx, TOUCH) && within(z, cz, TOUCH));
                if beside && within(n[0], cx, DEEP) && within(n[2], cz, DEEP) {
                    hit |= (y0..=y1).any(|j| {
                        let top = f64::from(self.min[1] + j + 1);
                        c.firm & (1 << j) != 0 && n[1] < top - DEEP && n[1] + LOW > top
                    });
                }
            }
        }
        hit
    }

    /// One tick of `g` with no keys pressed. `false`: not sure (`g` is left as it was). A `true`
    /// also says that the box touched nothing sideways and no hazard, liquid or other effect.
    #[inline]
    pub(crate) fn glide(&mut self, g: &mut Glide) -> bool {
        self.push(g, [0.0; 2], false).is_ok()
    }

    /// The horizontal acceleration the keys gave (the sneak key among them if `sneak` says so) in
    /// the tick of physics from `a` to `b`: the velocity it moved with, less the one it had. (Read
    /// off the velocity that is left: far out, positions are rounded to some 1e-9.)
    /// `None` unless the forecast with it comes to `b` too: otherwise more was at work (the player
    /// ran into something, was pushed out of a block or slowed down, or the sprint changed).
    pub(crate) fn learn(&mut self, a: &P::State, b: &P::State, sneak: bool) -> Option<[f64; 2]> {
        if P::horizontal_collision(b) || P::observe(a).sprinting != P::observe(b).sprinting {
            return None;
        }
        let (mut g, to) = (Glide::of::<P>(a)?, Glide::of::<P>(b)?);
        let v = g.cut::<P>()?;
        let k = g.friction();
        let acc = [to.vel[0] / k - v[0], to.vel[2] / k - v[2]];
        self.push(&mut g, acc, sneak).ok()?;
        let near = |a: [f64; 3], b: [f64; 3], by| (0..3).all(|i| (a[i] - b[i]).abs() < by);
        // (A position is right to a few of its last digits: 4e-9 each at the end of the world.)
        (near(g.pos, to.pos, 2e-8) && near(g.vel, to.vel, 1e-9) && g.on_ground == to.on_ground)
            .then_some(acc)
    }

    /// [`Cells::glide`] with keys held that accelerate the player by `acc` ([`Pull`]), the
    /// sneak key among them if `sneak` says so, but not the jump key.
    pub(crate) fn push(
        &mut self,
        g: &mut Glide,
        acc: [f64; 2],
        sneak: bool,
    ) -> Result<(), Refused> {
        let [x, y, z] = g.pos;
        let [mut vx, vy, mut vz] = g.cut::<P>().ok_or(Refused::Unsure)?;
        vx += acc[0];
        vz += acc[1];
        // (1.16.5 and later: beside any block, an axis that moves by less than 1e-7 does not.)
        if [vx, vz]
            .into_iter()
            .any(|v| v != 0.0 && v.abs() < 1e-7 + DRIFT)
        {
            return Err(Refused::Unsure);
        }
        // (So that a NaN fails; faster falls look for blocks that break them.)
        if !(vx.abs() < 2.0 && vz.abs() < 2.0 && vy.abs() < 0.95) {
            return Err(Refused::Unsure);
        }
        // Down first, where the player is: onto the first floor in between.
        let mut ny = y + vy;
        let mut landed = false;
        if vy < 0.0 {
            for level in (cell(2.0 * (ny - SLACK)) + 1..=cell(2.0 * (y + SLACK))).rev() {
                let l = f64::from(level) / 2.0;
                // On a floor the feet are at exactly its height.
                let clear_of = |v: f64| (v - l).abs() > SLACK;
                match self.hold(x, z, level) {
                    Hold::No => {}
                    Hold::Yes if (y == l || clear_of(y)) && y >= l && clear_of(ny) => {
                        ny = l;
                        landed = true;
                        break;
                    }
                    _ => return Err(Refused::Unsure),
                }
            }
        }
        let (nx, nz) = (x + vx, z + vz);
        // (1.16.5 and later: a player that would move by less than about 3e-4 in all does not.)
        let far = vx * vx + vz * vz + (y - ny) * (y - ny);
        if far != 0.0 && far < 2e-7 {
            return Err(Refused::Unsure);
        }
        // (1.8.9 falls slowly in a chunk that is not loaded, and takes the chunk from the
        // coordinates cut off toward zero: not always the player's own.)
        let (tx, tz) = (nx as i32 >> 4, nz as i32 >> 4);
        if (tx, tz) != (cell(nx) >> 4, cell(nz) >> 4) && !self.view.src.is_column_loaded(tx, tz) {
            return Err(Refused::Unsure);
        }
        let held = acc != [0.0; 2];
        if !self.free((x, z), (nx, nz), (y.min(ny), y.max(ny)), held) {
            let falls = !g.on_ground && !landed && vy < 0.0;
            return Err(if falls && self.hits((x, z), [nx, ny, nz], y) {
                Refused::Hit
            } else {
                Refused::Unsure
            });
        }
        // A sneaking player stops at the edge of its floor: only where the floor goes on under it
        // whichever axis it moves along first.
        if sneak {
            let level = cell(2.0 * ny);
            let mut on = |(x, z)| self.hold(x, z, level) == Hold::Yes;
            if !(landed && on((nx, z)) && on((x, nz)) && on((nx, nz))) {
                return Err(Refused::Unsure);
            }
        }
        let k = g.friction();
        g.fall = if landed {
            0.0
        } else {
            g.fall + (y - ny).max(0.0)
        };
        g.vel = [
            vx * k,
            (if landed { 0.0 } else { vy } - GRAVITY) * FALL,
            vz * k,
        ];
        g.pos = [nx, ny, nz];
        g.on_ground = landed;
        Ok(())
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "glide_tests.rs"]
pub(crate) mod tests;
