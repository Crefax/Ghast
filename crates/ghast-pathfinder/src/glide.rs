//! What a player does once every key is released, followed without running the physics.
//!
//! The look-ahead of the [`Controller`](crate::Controller) tries many key sequences that all end
//! the same way: the keys are let go, and the player slides to rest on its floor or falls past an
//! edge onto the next one. Over plain ground ([`flag::FIRM`] floors, nothing else in reach) that
//! motion is a handful of multiplications a tick. [`Cells::glide`] does those, so the physics has
//! to run only for the sequences that can still be the best one.
//!
//! It is a forecast, never the answer: a position is right to [`SLACK`] (rounding), a caller takes
//! its result only from the physics, and everything that is not plain ground, or closer than the
//! slack to an edge, is refused (`false`: not sure, run the physics).

use crate::class::{Class, Table, flag, table};
use crate::physics::{Physics, SourceView};
use crate::world::BlockSource;

/// How far a forecast may be from the physics (blocks): the rounding of a player's box over a
/// few dozen ticks as far out as the world goes, with room to spare.
pub(crate) const SLACK: f64 = 1e-6;

/// Of sequences scored by the distance (blocks) of their ends from a spot, those foreseen this
/// close to the best one are left to the physics (far more than the error of a forecast).
pub(crate) const CLOSE: f64 = 1e-4;

/// Half a player's width.
const HALF: f64 = 0.3;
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
            }
            if k.has(flag::JUTS) {
                c.juts |= bit;
            }
        }
        self.columns[at] = c;
    }

    /// Whether the box at (`x`, `z`) stands on a floor whose top is the height `level`.
    fn hold(&mut self, x: f64, z: f64, level: i32) -> Hold {
        let j = level - 1 - self.min[1];
        if !(0..TALL).contains(&j) {
            return Hold::Unsure;
        }
        let bit = 1u16 << j;
        // Surely under the box, and perhaps.
        let (r, q) = (HALF - SLACK, HALF + SLACK);
        let (sx, sz) = (cell(x - r)..=cell(x + r), cell(z - r)..=cell(z + r));
        let mut held = Hold::No;
        for cx in cell(x - q)..=cell(x + q) {
            for cz in cell(z - q)..=cell(z + q) {
                let Some(c) = self.column(cx, cz, bit) else {
                    return Hold::Unsure;
                };
                if c.open & bit != 0 {
                    continue;
                }
                if c.firm & bit == 0 || !(sx.contains(&cx) && sz.contains(&cz)) {
                    return Hold::Unsure;
                }
                held = Hold::Yes;
            }
        }
        held
    }

    /// Whether the box is free of everything on its way from (`x`, `z`) to (`nx`, `nz`) with its
    /// feet between `lo` and `hi`.
    fn free(&mut self, (x, z): (f64, f64), (nx, nz): (f64, f64), lo: f64, hi: f64) -> bool {
        let y0 = cell(lo + SLACK) - self.min[1];
        let y1 = cell(hi + HEIGHT + SLACK) - self.min[1];
        // One more below (a fence there reaches up) and above (an arm there reaches down).
        if y0 < 1 || y1 + 1 >= TALL {
            return false;
        }
        let (body, below, above) = (bits(y0, y1), 1u16 << (y0 - 1), 1u16 << (y1 + 1));
        let (x0, x1) = (x.min(nx) - HALF - SLACK, x.max(nx) + HALF + SLACK);
        let (z0, z1) = (z.min(nz) - HALF - SLACK, z.max(nz) + HALF + SLACK);
        let (ix, iz) = (cell(x0)..=cell(x1), cell(z0)..=cell(z1));
        for cx in cell(x0 - JUT)..=cell(x1 + JUT) {
            for cz in cell(z0 - JUT)..=cell(z1 + JUT) {
                let ok = match (ix.contains(&cx), iz.contains(&cz)) {
                    (true, true) => self.column(cx, cz, body | below | above).is_some_and(|c| {
                        c.open & body == body
                            && (c.open | c.firm) & below != 0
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

    /// One tick of `g` with no keys pressed. `false`: not sure (`g` is left as it was). A `true`
    /// also says that the box touched nothing sideways and no hazard, liquid or other effect.
    pub(crate) fn glide(&mut self, g: &mut Glide) -> bool {
        let [x, y, z] = g.pos;
        let [mut vx, mut vy, mut vz] = g.vel;
        // The slowest motion is cut off first. (Close to the limit: not sure.)
        let mut near = false;
        let mut slow = |v: f64, limit: f64| {
            near |= (v - limit).abs() < 1e-9;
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
        // (So that a NaN fails; faster falls look for blocks that break them.)
        if near || !(vx.abs() < 2.0 && vz.abs() < 2.0 && vy.abs() < 0.95) {
            return false;
        }
        // Down first, where the player is: onto the first floor in between.
        let mut ny = y + vy;
        let mut landed = false;
        if vy < 0.0 {
            for level in (cell(ny - SLACK) + 1..=cell(y + SLACK)).rev() {
                let l = f64::from(level);
                // On a floor the feet are at exactly its height.
                let clear_of = |v: f64| (v - l).abs() > SLACK;
                match self.hold(x, z, level) {
                    Hold::No => {}
                    Hold::Yes if (y == l || clear_of(y)) && y >= l && clear_of(ny) => {
                        ny = l;
                        landed = true;
                        break;
                    }
                    _ => return false,
                }
            }
        }
        let (nx, nz) = (x + vx, z + vz);
        // (1.16.5 and later: a player held up by a floor that close below does not move.)
        if landed && y != ny && vx * vx + vz * vz + (y - ny) * (y - ny) < 2e-7 {
            return false;
        }
        // (1.8.9 falls slowly in a chunk that is not loaded, and takes the chunk from the
        // coordinates cut off toward zero: not always the player's own.)
        let (tx, tz) = (nx as i32 >> 4, nz as i32 >> 4);
        if (tx, tz) != (cell(nx) >> 4, cell(nz) >> 4) && !self.view.src.is_column_loaded(tx, tz) {
            return false;
        }
        if !self.free((x, z), (nx, nz), y.min(ny), y.max(ny)) {
            return false;
        }
        // The friction is that of the tick's start.
        let k = if g.on_ground { FLOOR } else { AIR };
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
        true
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "glide_tests.rs"]
pub(crate) mod tests;
