//! Gap jumps (parkour), validated in the vanilla-exact physics.
//!
//! A gap jump is described relative to its take-off block: `gap` columns along one cardinal
//! axis, then a landing block `dy` higher or lower. Whether it lands is not guessed, at two
//! levels:
//!
//! 1. **Planning** uses a table ([`Jumps::of`], committed in `jump_table.rs`) measured with
//!    `ghast-physics` on canonical terrain: only the take-off and landing blocks exist (the
//!    landing is a 1×1 pillar in the void). Each run follows the exact key [policy](#policy)
//!    of the [`crate::Controller`], from a dense grid over the start envelope it guarantees
//!    (about 7,000 starts: position along and across the axis, yaw error). A mode is kept only
//!    if **every** start lands on the landing block and comes to rest on it, without touching
//!    anything else. The cells the body sweeps in any of those runs, widened by a small margin
//!    along the axis and in height (a start between grid points can slide a little further),
//!    are recorded: the planner offers the jump only
//!    where all of them are free (no collision, fluid, ladder or hazard), so along the jump the
//!    real world is, to the physics, the canonical terrain.
//! 2. **Before jumping**, standing still at the take-off, the controller runs the same policy
//!    in the physics from its actual state in the actual world ([`attempt`]) and jumps only if
//!    that run lands, replaying exactly its keys; otherwise it reports `Stuck` and the
//!    follower plans around the jump.
//!
//! A long jump (over 4) lands only when the run leaves the floor late enough in its last
//! ground tick, and where that tick falls depends on where the run starts: such a jump is kept
//! with the window of starts along the axis it lands from ([`Spec::window`]). The measurement
//! also tries run-ups of plain floor behind the take-off ([`Spec::run`]); the planner offers
//! such a jump as one move from the run-up's first block.
//!
//! # Policy
//! 1. stand still on the start block within the jump's window along the axis ([`ALONG`] for
//!    most) and [`LATERAL`] across it, facing the axis within [`YAW_ERR`];
//! 2. hold forward (and sprint, except in the walking modes) along the axis, the yaw fixed;
//! 3. press jump on the last tick on the ground (when one more tick would leave it), or in
//!    the [`Mode::JumpWalk`] / [`Mode::JumpSprint`] modes on the first tick;
//! 4. in the air keep the keys for `n` more ticks, then release them, with the `n` that lands
//!    closest to the landing block's centre;
//! 5. after landing, keys released: the player stops on the landing block.

use ghast_physics::Keys;

use crate::Version;
use crate::class::{Class, flag};
use crate::glide::{self, CLOSE, Cells, Glide, Refused};
use crate::physics::{Physics, SourceView};
use crate::world::BlockSource;

/// The measured tables, one generated file per version (`jump_table/<feature>.rs`, see
/// `jump_table_is_current`).
mod jump_table {
    // With no version enabled there is no table.
    #![allow(dead_code, unused_imports)]

    use super::{Cell, Mode, Spec};

    const fn c(along: i8, side: i8, up: i8, lo: f32, hi: f32) -> Cell {
        Cell {
            along,
            side,
            up,
            lo,
            hi,
            speed: false,
        }
    }

    const fn v(along: i8, side: i8, up: i8) -> Cell {
        Cell {
            along,
            side,
            up,
            lo: 0.0,
            hi: 0.0,
            speed: true,
        }
    }

    #[cfg(feature = "v1_8")]
    pub(super) static V1_8: &[Spec] = include!("jump_table/v1_8.rs");
    #[cfg(feature = "v1_12_2")]
    pub(super) static V1_12: &[Spec] = include!("jump_table/v1_12_2.rs");
    #[cfg(feature = "v1_16_5")]
    pub(super) static V1_16_5: &[Spec] = include!("jump_table/v1_16_5.rs");
    #[cfg(feature = "v26_1")]
    pub(super) static V26_1: &[Spec] = include!("jump_table/v26_1.rs");
    #[cfg(feature = "v26_2")]
    pub(super) static V26_2: &[Spec] = include!("jump_table/v26_2.rs");
    #[cfg(feature = "v26_3")]
    pub(super) static V26_3: &[Spec] = include!("jump_table/v26_3.rs");
    #[cfg(feature = "v26_4")]
    pub(super) static V26_4: &[Spec] = include!("jump_table/v26_4.rs");
}

/// Start envelope: largest distance from the take-off centre along the axis.
pub(crate) const ALONG: f64 = 0.2;
/// Start envelope: largest distance from the axis.
pub(crate) const LATERAL: f64 = 0.15;
/// Start envelope: largest yaw error (degrees).
pub(crate) const YAW_ERR: f32 = 0.5;
/// Horizontal speed (blocks per tick) below which the player counts as standing still.
pub(crate) const REST: f64 = 0.003;
/// Widest gap measured.
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
pub(crate) const MAX_GAP: u8 = 5;
/// Longest run-up measured (blocks behind the take-off block).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
pub(crate) const MAX_RUN: u8 = 3;
/// Diagonal jumps measured: landings up to this many blocks to the side of the axis.
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
pub(crate) const MAX_SIDE: u8 = 2;
/// Diagonal jumps measured: gaps up to this many columns along the axis.
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
pub(crate) const MAX_DIAGONAL_GAP: u8 = 4;
/// No jump of the tables lands further from its start block along an axis (the start of the
/// run-up).
pub(crate) const REACH: i32 = 5;
/// Height changes measured (landing floor minus take-off floor).
pub(crate) const DYS: [i8; 4] = [1, 0, -1, -2];

/// How a jump is run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Mode {
    /// Walk (no sprint), jump at the edge.
    Walk,
    /// Sprint, jump at the edge.
    Sprint,
    /// Walk and jump at once (from the take-off centre).
    JumpWalk,
    /// Sprint and jump at once.
    JumpSprint,
}

impl Mode {
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2"
    ))]
    pub(crate) const ALL: [Mode; 4] = [Mode::Walk, Mode::Sprint, Mode::JumpWalk, Mode::JumpSprint];

    /// Sprints (needs food > 6).
    pub(crate) fn sprint(self) -> bool {
        matches!(self, Mode::Sprint | Mode::JumpSprint)
    }

    /// Jumps on the first tick instead of at the edge.
    pub(crate) fn at_once(self) -> bool {
        matches!(self, Mode::JumpWalk | Mode::JumpSprint)
    }

    /// The run keys.
    pub(crate) fn keys(self) -> Keys {
        Keys {
            forward: true,
            sprint: self.sprint(),
            ..Keys::NONE
        }
    }
}

/// A cell the body passes through, relative to the take-off feet block: `along` the jump,
/// `side` to the right of it, `up`; with the cell-local height range the body occupies. A
/// `speed` cell is instead the block half a block under the feet (1.16 takes the velocity
/// multiplier of soul sand or honey from there, even in the air): it must not slow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) along: i8,
    pub(crate) side: i8,
    pub(crate) up: i8,
    pub(crate) lo: f32,
    pub(crate) hi: f32,
    pub(crate) speed: bool,
}

/// A validated jump.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spec {
    pub(crate) gap: u8,
    pub(crate) dy: i8,
    /// Run-up: plain floor blocks straight behind the take-off block. The jump starts at rest
    /// on the first of them (`run` blocks behind the take-off), and its cells are relative to
    /// that start block; 0 = a standing jump from the take-off block.
    pub(crate) run: u8,
    /// Diagonal jumps: the landing block lies `side` blocks to the right of the axis (or,
    /// mirrored, to the left; both are measured). The run heads straight for the landing
    /// block's centre ([`heading`]), and the start envelope is along and across that heading.
    /// 0 = along the axis.
    pub(crate) side: u8,
    pub(crate) mode: Mode,
    /// The start envelope along the axis, in steps of [`STEP`] from the start block's centre
    /// (`[-80, 80]` = the whole [`ALONG`] envelope). A long jump lands only when it leaves
    /// the floor late enough in its last ground tick, and where that tick falls depends on
    /// the start: such a jump lands from a narrower window only.
    pub(crate) window: [i8; 2],
    /// Ticks from the start at rest (at the window's centre) to the landing, plus settling
    /// (planner cost).
    pub(crate) cost: f32,
    /// Largest fall distance at the landing over all starts.
    pub(crate) fall: f32,
    /// Cells that must be free.
    pub(crate) cells: &'static [Cell],
}

/// The unit of [`Spec::window`]: the table's start grid step along the axis (blocks).
pub(crate) const STEP: f64 = ALONG / 80.0;

impl Spec {
    /// The start envelope along the axis: (centre, half width) in blocks from the start
    /// block's centre.
    pub(crate) fn along(&self) -> (f64, f64) {
        let [lo, hi] = self.window.map(|w| f64::from(w) * STEP);
        ((lo + hi) / 2.0, (hi - lo) / 2.0)
    }

    /// Where the jump goes.
    pub(crate) fn key(&self) -> Key {
        Key {
            gap: self.gap,
            dy: self.dy,
            run: self.run,
            side: self.side,
        }
    }
}

/// Where a jump goes, relative to its start block: over `gap` columns along the axis after a
/// run-up of `run` blocks, `side` blocks to the side, onto a block `dy` higher. The landing
/// block is `run + gap + 1` blocks along the axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) gap: u8,
    pub(crate) dy: i8,
    pub(crate) run: u8,
    pub(crate) side: u8,
}

impl Key {
    /// Blocks along the axis from the start block to the landing block.
    pub(crate) fn reach(self) -> i32 {
        i32::from(self.run) + i32::from(self.gap) + 1
    }
}

/// How a jump lies in the world: toward cardinal `dir`, its landing to the right of the axis
/// (`mirror` false) or to the left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Frame {
    pub(crate) dir: (i32, i32),
    pub(crate) mirror: bool,
}

impl Frame {
    /// The frame and the (along, side) distances of a jump from a start block to a landing
    /// block `(dx, dz)` away: the axis is the longer one (x on a tie), the side distance the
    /// other. `None` for no move.
    pub(crate) fn of((dx, dz): (i32, i32)) -> Option<(Frame, i32, i32)> {
        let (along, side, dir, s) = if dx.abs() >= dz.abs() {
            (dx.abs(), dz.abs(), (dx.signum(), 0), dz.signum())
        } else {
            (dz.abs(), dx.abs(), (0, dz.signum()), dx.signum())
        };
        if along == 0 {
            return None;
        }
        // The right-hand side of a run toward (dx, dz) is (-dz, dx).
        let right = (-dir.1, dir.0);
        let off = (
            if dir.0 == 0 { s } else { 0 },
            if dir.1 == 0 { s } else { 0 },
        );
        let mirror = side > 0 && off != right;
        Some((Frame { dir, mirror }, along, side))
    }

    /// The world position of a jump-relative cell (`side` to the right of the axis, mirrored
    /// to the left when the frame is).
    #[inline]
    pub(crate) fn at(self, p: [i32; 3], along: i8, side: i8, up: i8) -> [i32; 3] {
        at(
            p,
            self.dir,
            along,
            if self.mirror { -side } else { side },
            up,
        )
    }

    /// The yaw (degrees) of the run toward a landing `along` blocks along the axis and `side`
    /// to its side: straight at the landing block's centre.
    pub(crate) fn yaw(self, along: i32, side: i32) -> f32 {
        let s = if self.mirror { -side } else { side };
        let (dx, dz) = self.dir;
        // The landing centre's offset; yaw 0 runs toward +z, 90 toward -x.
        let ox = dx * along - dz * s;
        let oz = dz * along + dx * s;
        (-f64::from(ox)).atan2(f64::from(oz)).to_degrees() as f32
    }
}

/// The yaw (degrees, from the axis toward the right-hand side) of a run at a landing `along`
/// blocks ahead and `side` to the right: straight at its centre.
// Only the table's measurement (tests with several versions) uses the canonical heading.
#[allow(dead_code)]
pub(crate) fn heading(along: i32, side: i32) -> f32 {
    f64::from(side).atan2(f64::from(along)).to_degrees() as f32
}

/// The validated jumps of a version.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Jumps {
    /// Sorted by (gap, dy), then cost.
    specs: &'static [Spec],
    /// Lookups over `specs`, built once per version.
    index: &'static Index,
}

/// A cell of a [`Prepared`] spec: where it is and what it must be.
#[derive(Clone, Copy, Debug)]
struct Check {
    along: i8,
    side: i8,
    up: i8,
    /// [`Cell::speed`].
    speed: bool,
    lo: f32,
    hi: f32,
}

/// A spec's cells in the order [`usable`] checks them, split for one pass: `cells` (under
/// the take-off level first: on most terrain the ground there is what rules a jump out), then
/// the cells under them whose fence or wall would reach up into the body (`below`; only for a
/// swept cell low enough and not itself above another swept cell; `lo` is that swept cell's).
#[derive(Debug)]
struct Prepared {
    cells: Box<[Check]>,
    below: Box<[Check]>,
}

impl Prepared {
    fn of(spec: &Spec) -> Prepared {
        let cs = spec.cells;
        let check = |c: &Cell, up: i8| Check {
            along: c.along,
            side: c.side,
            up,
            speed: c.speed,
            lo: c.lo,
            hi: c.hi,
        };
        let low = cs.iter().filter(|c| c.up < 0);
        let high = cs.iter().filter(|c| c.up >= 0);
        let cells = low.chain(high).map(|c| check(c, c.up)).collect();
        let below = cs
            .iter()
            .enumerate()
            .filter(|&(i, c)| {
                // The cell before this one is the one under it when it is swept too (the list
                // is sorted by column, then height): its own check refuses such a block.
                let below_swept = i > 0 && {
                    let b = &cs[i - 1];
                    !b.speed && (b.along, b.side, b.up + 1) == (c.along, c.side, c.up)
                };
                !c.speed && c.lo < 0.5 && !below_swept
            })
            .map(|(_, c)| check(c, c.up - 1))
            .collect();
        Prepared { cells, below }
    }
}

/// O(1) lookups over a version's table, built once.
#[derive(Debug)]
struct Index {
    widest: u8,
    longest_run: u8,
    /// Smallest `dy` and the number of `dy` slots of [`Index::axis`].
    dy_lo: i8,
    dys: usize,
    /// Range of `specs` per jump along the axis (`side` 0), by `(run, gap, dy)` (the first
    /// group of a key, like a scan finds it).
    axis: Box<[(u16, u16)]>,
    /// Ranges of the diagonal jumps' groups (`side` > 0), in table order.
    diagonals: Box<[(u16, u16)]>,
    /// One per spec.
    prepared: Box<[Prepared]>,
}

impl Index {
    fn build(specs: &'static [Spec]) -> Index {
        let widest = specs
            .iter()
            .filter(|s| s.side == 0)
            .map(|s| s.gap)
            .max()
            .unwrap_or(0);
        let longest_run = specs.iter().map(|s| s.run).max().unwrap_or(0);
        let dy_lo = specs.iter().map(|s| s.dy).min().unwrap_or(0);
        let dy_hi = specs.iter().map(|s| s.dy).max().unwrap_or(0);
        let dys = (i32::from(dy_hi) - i32::from(dy_lo) + 1) as usize;
        let mut axis =
            vec![(0u16, 0u16); (usize::from(longest_run) + 1) * (usize::from(widest) + 1) * dys]
                .into_boxed_slice();
        let mut diagonals = Vec::new();
        let mut at = 0usize;
        for g in specs.chunk_by(|a, b| a.key() == b.key()) {
            let range = (at as u16, (at + g.len()) as u16);
            at += g.len();
            let k = g[0].key();
            if k.side > 0 {
                diagonals.push(range);
            } else if let Some(i) = Self::slot(longest_run, widest, dy_lo, dys, k) {
                // Keep the first group of a key.
                if axis[i].0 == axis[i].1 {
                    axis[i] = range;
                }
            }
        }
        Index {
            widest,
            longest_run,
            dy_lo,
            dys,
            axis,
            diagonals: diagonals.into_boxed_slice(),
            prepared: specs.iter().map(Prepared::of).collect(),
        }
    }

    #[inline]
    fn slot(longest_run: u8, widest: u8, dy_lo: i8, dys: usize, k: Key) -> Option<usize> {
        let d = i32::from(k.dy) - i32::from(dy_lo);
        if k.side != 0 || k.run > longest_run || k.gap > widest || d < 0 || d as usize >= dys {
            return None;
        }
        Some(
            (usize::from(k.run) * (usize::from(widest) + 1) + usize::from(k.gap)) * dys
                + d as usize,
        )
    }
}

/// The modes of one jump, cheapest first, with their prepared cells (see [`Jumps::lookup`]).
#[derive(Clone, Copy)]
pub(crate) struct Modes {
    specs: &'static [Spec],
    prepared: &'static [Prepared],
}

impl Modes {
    pub(crate) fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    /// The key of the modes (they share it); `None` when empty.
    pub(crate) fn key(&self) -> Option<Key> {
        self.specs.first().map(Spec::key)
    }
}

impl Jumps {
    /// The validated jumps of a version.
    pub(crate) fn of(version: Version) -> Jumps {
        use std::sync::OnceLock;
        // Unused without a version feature.
        #[allow(unused_macros)]
        macro_rules! table {
            ($t:expr) => {{
                static I: OnceLock<Index> = OnceLock::new();
                Jumps {
                    specs: $t,
                    index: I.get_or_init(|| Index::build($t)),
                }
            }};
        }
        match version {
            #[cfg(feature = "v1_8")]
            Version::V1_8 => table!(jump_table::V1_8),
            #[cfg(feature = "v1_12_2")]
            Version::V1_12 => table!(jump_table::V1_12),
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 => table!(jump_table::V1_16_5),
            #[cfg(feature = "v26_1")]
            Version::V26_1 => table!(jump_table::V26_1),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => table!(jump_table::V26_2),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => table!(jump_table::V26_3),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => table!(jump_table::V26_4),
        }
    }

    /// The modes that land jump `k`, cheapest first.
    pub(crate) fn get(&self, k: Key) -> impl Iterator<Item = &'static Spec> + use<> {
        self.specs.iter().filter(move |s| s.key() == k)
    }

    /// The widest gap with any jump along the axis.
    #[inline]
    pub(crate) fn widest(&self) -> u8 {
        self.index.widest
    }

    /// The longest run-up of any jump (0: standing jumps only).
    #[inline]
    pub(crate) fn longest_run(&self) -> u8 {
        self.index.longest_run
    }

    /// The modes that land jump `k`, cheapest first (empty: none).
    pub(crate) fn modes(&self, k: Key) -> &'static [Spec] {
        if k.side == 0 {
            return self.lookup(k).specs;
        }
        let s = self.specs;
        match s.iter().position(|x| x.key() == k) {
            Some(i) => {
                let n = s[i..].iter().take_while(|x| x.key() == k).count();
                &s[i..i + n]
            }
            None => &[],
        }
    }

    /// [`Jumps::modes`] of a jump along the axis (`k.side` 0) with their prepared cells, for
    /// [`select_modes`].
    #[inline]
    pub(crate) fn lookup(&self, k: Key) -> Modes {
        let ix = self.index;
        let (a, b) = Index::slot(ix.longest_run, ix.widest, ix.dy_lo, ix.dys, k)
            .map_or((0, 0), |i| ix.axis[i]);
        self.range(a, b)
    }

    #[inline]
    fn range(&self, a: u16, b: u16) -> Modes {
        let r = usize::from(a)..usize::from(b);
        Modes {
            specs: &self.specs[r.clone()],
            prepared: &self.index.prepared[r],
        }
    }

    /// Whether some mode lands jump `k`.
    #[cfg(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2"
    ))]
    pub(crate) fn has(&self, k: Key) -> bool {
        self.get(k).next().is_some()
    }

    /// The diagonal jumps (side > 0): the modes of each key, cheapest first (the table keeps
    /// the modes of a key together).
    pub(crate) fn diagonals(&self) -> impl Iterator<Item = Modes> + use<> {
        let j = *self;
        self.index
            .diagonals
            .iter()
            .map(move |&(a, b)| j.range(a, b))
    }

    /// Whether the table has diagonal jumps.
    #[inline]
    pub(crate) fn has_diagonals(&self) -> bool {
        !self.index.diagonals.is_empty()
    }
}

/// Whether a swept cell is free for the body: known, no collision in the swept height range,
/// no fluid, climbable or hazard.
#[inline]
pub(crate) fn cell_free(c: Class, lo: f32, hi: f32) -> bool {
    !c.has(flag::WATER | flag::LAVA | flag::AVOID | flag::CLIMB) && !c.blocks_between(lo, hi)
}

/// A floor a jump starts from or lands on: a full-height top with ordinary friction.
#[inline]
pub(crate) fn plain_floor(c: Class) -> bool {
    c.has(flag::SUPPORT)
        && !c.has(
            flag::IRREGULAR
                | flag::AVOID_FLOOR
                | flag::SLOW
                | flag::SLIPPERY
                | flag::BOUNCY
                | flag::FRAGILE
                | flag::WATER,
        )
        && (c.top - 1.0).abs() < 1e-6
        && c.top_any <= 1.0 + 1e-6
}

/// The world position of a jump-relative cell.
#[inline]
pub(crate) fn at(p: [i32; 3], (dx, dz): (i32, i32), along: i8, side: i8, up: i8) -> [i32; 3] {
    // The right-hand side of a run toward (dx, dz) is (-dz, dx).
    let (a, s) = (i32::from(along), i32::from(side));
    [
        p[0] + dx * a - dz * s,
        p[1] + i32::from(up),
        p[2] + dz * a + dx * s,
    ]
}

/// How to run jump `k` from start feet block `p` (the take-off block, or the first block of a
/// run-up `run` blocks behind it) in frame `f`: the cheapest validated mode (sprinting ones
/// only if `sprint`) whose cells are all free. `class` reads the world. The planner and the
/// controller call this with the same world, so they agree on the mode.
pub(crate) fn select(
    jumps: &Jumps,
    p: [i32; 3],
    f: Frame,
    k: Key,
    sprint: bool,
    class: impl FnMut([i32; 3]) -> Class,
) -> Option<&'static Spec> {
    select_in(jumps.get(k), p, f, sprint, class)
}

/// [`select`] among the modes `specs` of one jump.
pub(crate) fn select_in<'a>(
    mut specs: impl Iterator<Item = &'a Spec>,
    p: [i32; 3],
    f: Frame,
    sprint: bool,
    mut class: impl FnMut([i32; 3]) -> Class,
) -> Option<&'a Spec> {
    specs.find(|spec| usable(spec, p, f, sprint, &mut class))
}

/// [`select_in`] among `modes`, with their prepared cells: the same answer (the planner's
/// hot path; `jump_index_agrees` checks it).
#[inline]
pub(crate) fn select_modes(
    modes: Modes,
    p: [i32; 3],
    f: Frame,
    sprint: bool,
    mut class: impl FnMut([i32; 3]) -> Class,
) -> Option<&'static Spec> {
    modes
        .specs
        .iter()
        .zip(modes.prepared)
        .find(|(spec, prep)| {
            (sprint || !spec.mode.sprint()) && prepared_usable(prep, p, f, &mut class)
        })
        .map(|(spec, _)| spec)
}

/// [`usable`] over a [`Prepared`] spec (the sprint check aside): one pass over the cells,
/// then the cells under them.
#[inline]
fn prepared_usable(
    prep: &Prepared,
    p: [i32; 3],
    f: Frame,
    class: &mut impl FnMut([i32; 3]) -> Class,
) -> bool {
    prep.cells.iter().all(|c| {
        let k = class(f.at(p, c.along, c.side, c.up));
        if c.speed {
            !k.has(flag::SLOW)
        } else {
            cell_free(k, c.lo, c.hi)
        }
    }) && prep.below.iter().all(|c| {
        let b = class(f.at(p, c.along, c.side, c.up));
        !(b.has(flag::SOLID) && b.top_any > 1.0 + c.lo + 1e-4)
    })
}

/// Whether `spec` may run from start feet block `p` in frame `f`: sprinting only if
/// `sprint`, every cell free.
pub(crate) fn usable(
    spec: &Spec,
    p: [i32; 3],
    f: Frame,
    sprint: bool,
    mut class: impl FnMut([i32; 3]) -> Class,
) -> bool {
    let cells = spec.cells;
    let mut free = |(i, c): (usize, &Cell)| {
        let k = class(f.at(p, c.along, c.side, c.up));
        if c.speed {
            return !k.has(flag::SLOW);
        }
        // A fence or wall in the cell below reaches up to half a block into this one; when
        // that cell is swept too (the cell before this one: the list is sorted by column,
        // then height), its own check refuses such a block.
        let below_swept = i > 0 && {
            let b = &cells[i - 1];
            !b.speed && (b.along, b.side, b.up + 1) == (c.along, c.side, c.up)
        };
        cell_free(k, c.lo, c.hi)
            && (c.lo >= 0.5 || below_swept || {
                let b = class(f.at(p, c.along, c.side, c.up - 1));
                !(b.has(flag::SOLID) && b.top_any > 1.0 + c.lo + 1e-4)
            })
    };
    // The cells under the take-off level first: on most terrain the ground there is what
    // rules a jump out.
    (sprint || !spec.mode.sprint())
        && cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.up < 0)
            .all(&mut free)
        && cells
            .iter()
            .enumerate()
            .filter(|(_, c)| c.up >= 0)
            .all(&mut free)
}

/// A run of the policy that landed.
#[derive(Clone, Debug)]
#[cfg_attr(
    not(all(
        test,
        feature = "v1_8",
        feature = "v1_12_2",
        feature = "v1_16_5",
        feature = "v26_1",
        feature = "v26_2"
    )),
    allow(dead_code)
)]
pub(crate) struct Landed {
    /// Feet positions after every tick (until at rest on the landing block).
    pub(crate) trace: Vec<[f64; 3]>,
    /// Fall distance at the landing.
    pub(crate) fall: f32,
    /// Ticks from the start to the landing.
    pub(crate) ticks: u32,
    /// Ticks on the ground, the last of them with the jump pressed.
    pub(crate) run_ticks: u32,
    /// Air ticks the run keys stay held after the jump tick.
    pub(crate) release: u32,
    /// Where the player would have been one tick after the jump tick without jumping (the
    /// check that found it would leave the floor there): a floor under that spot would have
    /// kept it running instead.
    pub(crate) probe: Option<[f64; 3]>,
}

/// Most ticks of a flight.
const FLIGHT_LIMIT: u32 = 60;

/// A flight of [`attempt_onto`] after its jump tick, to its landing or its end.
#[derive(Clone)]
struct Air<St> {
    trace: Vec<[f64; 3]>,
    state: St,
    landed: bool,
    fall: f32,
    ticks: u32,
}

/// A release that may be the best one: the ticks the keys are held, its score, and its flight if
/// the physics ran it already.
type Close<St> = (u32, f64, Option<Air<St>>);

/// The flights of [`attempt_onto`]: the run keys held for some ticks, then nothing.
struct Flight<'a, 'v, P: Physics, S: ?Sized> {
    view: &'a SourceView<'v, P, S>,
    keys: Keys,
    yaw: f32,
    land: [i32; 3],
}

/// The best release of a flight: the ticks the keys stay held, and the flight.
type Release<St> = Option<(u32, Air<St>)>;

impl<P: Physics, S: BlockSource + ?Sized> Flight<'_, '_, P, S> {
    /// The flight from `s`, `limit` ticks at most, with the keys held for `n` ticks; `each` sees
    /// the state before every tick.
    fn air(
        &self,
        s: &P::State,
        limit: u32,
        n: u32,
        mut each: impl FnMut(&P::State),
    ) -> Air<P::State> {
        let land_y = f64::from(self.land[1]);
        let mut state = *s;
        let mut trace = Vec::with_capacity(24);
        let (mut landed, mut fall) = (false, 0.0);
        for i in 0..limit {
            each(&state);
            let k = if i < n { self.keys } else { Keys::NONE };
            let before = P::fall_distance(&state);
            P::tick(&mut state, k, self.yaw, 0.0, self.view);
            let o = P::observe(&state);
            trace.push(o.pos);
            if P::horizontal_collision(&state) || o.pos[1] < land_y - 3.0 {
                break;
            }
            if o.on_ground {
                (landed, fall) = (true, before);
                break;
            }
        }
        Air {
            ticks: trace.len() as u32,
            trace,
            state,
            landed,
            fall,
        }
    }

    /// The flight with the keys held for `n` ticks, from the states `held` of the flight `full`
    /// that holds them to its end.
    fn released(&self, full: &Air<P::State>, held: &[P::State], n: u32) -> Air<P::State> {
        if n == full.ticks {
            return full.clone();
        }
        let mut r = self.air(&held[n as usize], FLIGHT_LIMIT - n, 0, |_| {});
        r.trace
            .splice(0..0, full.trace[..n as usize].iter().copied());
        r.ticks += n;
        r
    }

    /// How far from the landing block's centre a landing at `p` is; 1000 and more off the block.
    fn score(&self, landed: bool, p: [f64; 3]) -> f64 {
        let l = self.land;
        let d = (p[0] - (f64::from(l[0]) + 0.5)).hypot(p[2] - (f64::from(l[2]) + 0.5));
        let in_col = p[0].floor() as i32 == l[0] && p[2].floor() as i32 == l[2];
        if landed && in_col && (p[1] - f64::from(l[1])).abs() < 0.3 {
            d
        } else {
            1000.0 + d
        }
    }

    /// The release whose landing is nearest the block's centre (the longest hold of equals), by
    /// running each in the physics; `None` when none lands on it.
    fn best_run(&self, full: &Air<P::State>, held: &[P::State]) -> Release<P::State> {
        let mut best: Option<(f64, u32, Air<P::State>)> = None;
        for n in (0..=full.ticks).rev() {
            let r = self.released(full, held, n);
            let Some(&end) = r.trace.last() else { continue };
            let score = self.score(r.landed, end);
            if score < 1000.0 && best.as_ref().is_none_or(|b| score < b.0) {
                best = Some((score, n, r));
            }
        }
        best.map(|(_, n, r)| (n, r))
    }

    /// [`Flight::score`] of the flight that lets go at `s`, without the physics: to
    /// [`glide::SLACK`] below 1000, else some score of 1000 and more. `None`: not sure.
    fn foresee(&self, cells: &mut Cells<'_, '_, P, S>, s: &P::State, ticks: u32) -> Option<f64> {
        let mut g = Glide::of::<P>(s)?;
        for _ in 0..ticks {
            match cells.push(&mut g, [0.0; 2], false) {
                Ok(()) => {}
                // (The flight ends there.)
                Err(Refused::Hit) => return Some(1000.0),
                Err(Refused::Unsure) => return None,
            }
            if g.on_ground {
                // (On the line between two columns: not sure.)
                return [0, 2]
                    .into_iter()
                    .all(|a| (g.pos[a] - g.pos[a].round()).abs() > glide::SLACK)
                    .then(|| self.score(true, g.pos));
            }
            if g.pos[1] < f64::from(self.land[1]) - 1.0 {
                // Below the block, out of reach of a step up.
                return Some(1000.0);
            }
        }
        Some(1000.0)
    }

    /// [`Flight::best_run`] with the physics only for the releases that can be the best: where
    /// the others land is foreseen ([`crate::glide`]). The outer `None`: not certain.
    fn best_foreseen(&self, full: &Air<P::State>, held: &[P::State]) -> Option<Release<P::State>> {
        let (a, l) = (P::observe(held.first()?).pos, self.land);
        let middle = [
            (a[0] + f64::from(l[0]) + 0.5) / 2.0,
            a[1],
            (a[2] + f64::from(l[2]) + 0.5) / 2.0,
        ];
        let mut cells = Cells::<P, S>::new(self.view, middle, f64::from(l[1]).min(a[1]))?;
        // The releases that can still win, longest hold first, with their scores (`best`: the
        // least so far, right to the slack).
        let mut best = f64::INFINITY;
        let mut close: Vec<Close<P::State>> = Vec::new();
        for n in (0..=full.ticks).rev() {
            let mut run = None;
            let foreseen = (n < full.ticks)
                .then(|| self.foresee(&mut cells, &held[n as usize], FLIGHT_LIMIT - n))
                .flatten();
            let sc = match foreseen {
                Some(sc) => sc,
                None => {
                    let r = self.released(full, held, n);
                    let sc = self.score(r.landed, *r.trace.last()?);
                    run = Some(r);
                    sc
                }
            };
            if sc < 1000.0 && sc <= best + CLOSE {
                best = best.min(sc);
                close.push((n, sc, run));
            }
        }
        let mut found: Option<(f64, u32, Air<P::State>)> = None;
        for (n, foreseen, run) in close {
            if foreseen > best + CLOSE {
                continue;
            }
            let r = run.unwrap_or_else(|| self.released(full, held, n));
            let sc = self.score(r.landed, *r.trace.last()?);
            if (sc - foreseen).abs() > CLOSE / 4.0 {
                if cfg!(test) {
                    panic!("{:?}: {sc}, foreseen {foreseen}", P::VERSION);
                }
                return None;
            }
            if found.as_ref().is_none_or(|b| sc < b.0) {
                found = Some((sc, n, r));
            }
        }
        Some(found.map(|(_, n, r)| (n, r)))
    }
}

/// Runs the [policy](self#policy) in the physics: from `start` (standing on the take-off
/// block), toward (`dx`, `dz`) with the yaw fixed at `yaw`, onto the landing block whose feet
/// block is `land` (floor at its bottom). `Some` only when the run lands on that block
/// without a horizontal collision and comes to rest on it.
// Only the table's measurement (tests with several versions) runs the plain policy.
#[allow(dead_code)]
pub(crate) fn attempt<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    start: P::State,
    mode: Mode,
    yaw: f32,
    land: [i32; 3],
) -> Option<Landed> {
    attempt_onto(view, start, mode, yaw, land, None)
}

/// [`attempt`], where after landing the player may also run on onto `then` (a feet block and
/// feet height the path walks to next, straight on) instead of stopping on the landing block.
pub(crate) fn attempt_onto<P: Physics, S: BlockSource + ?Sized>(
    view: &SourceView<'_, P, S>,
    start: P::State,
    mode: Mode,
    yaw: f32,
    land: [i32; 3],
    then: Option<([i32; 3], f64)>,
) -> Option<Landed> {
    let land_y = f64::from(land[1]);
    let in_col = |p: &[f64; 3]| p[0].floor() as i32 == land[0] && p[2].floor() as i32 == land[2];
    let keys = mode.keys();
    let mut s = start;
    let mut trace = Vec::with_capacity(48);
    // Run until the jump tick.
    let mut ticks = 0u32;
    let mut probe_at = None;
    loop {
        if ticks > 40 || !P::observe(&s).on_ground {
            return None;
        }
        // The tick without a jump: when it leaves the floor, the jump is pressed instead.
        let mut leave = mode.at_once();
        if !leave {
            let mut probe = s;
            P::tick(&mut probe, keys, yaw, 0.0, view);
            let o = P::observe(&probe);
            probe_at = Some(o.pos);
            leave = !o.on_ground;
            if !leave {
                s = probe;
            }
        }
        if leave {
            P::tick(&mut s, Keys { jump: true, ..keys }, yaw, 0.0, view);
        }
        ticks += 1;
        if P::horizontal_collision(&s) {
            return None;
        }
        trace.push(P::observe(&s).pos);
        if leave {
            break;
        }
    }
    // In the air: the keys for `n` more ticks, then none.
    let fly = Flight::<P, S> {
        view,
        keys,
        yaw,
        land,
    };
    // Keys held for the whole flight first: no later release changes anything. The other
    // flights go on from it where they let go.
    let mut held = Vec::with_capacity(16);
    let full = fly.air(&s, FLIGHT_LIMIT, FLIGHT_LIMIT, |st| held.push(*st));
    let (n, r) = fly
        .best_foreseen(&full, &held)
        .unwrap_or_else(|| fly.best_run(&full, &held))?;
    let run_ticks = ticks;
    let mut st = r.state;
    if (P::observe(&st).pos[1] - land_y).abs() > 1e-6 {
        return None;
    }
    trace.extend(r.trace);
    ticks += r.ticks;
    // Come to rest on the landing block, keys released (or run on onto `then`).
    let onto = |p: &[f64; 3]| {
        then.is_some_and(|(b, y)| {
            let (x0, z0) = (f64::from(b[0]), f64::from(b[2]));
            p[0] + 0.3 > x0
                && p[0] - 0.3 < x0 + 1.0
                && p[2] + 0.3 > z0
                && p[2] - 0.3 < z0 + 1.0
                && (p[1] - y).abs() < 1e-6
        })
    };
    let mut on = false;
    for _ in 0..30 {
        P::tick(&mut st, Keys::NONE, yaw, 0.0, view);
        let o = P::observe(&st);
        trace.push(o.pos);
        if o.on_ground && onto(&o.pos) && !P::horizontal_collision(&st) {
            on = true;
            break;
        }
        if !o.on_ground || (o.pos[1] - land_y).abs() > 1e-6 || P::horizontal_collision(&st) {
            return None;
        }
        if o.vel[0].hypot(o.vel[2]) < REST {
            break;
        }
    }
    if !on && !in_col(&P::observe(&st).pos) {
        return None;
    }
    Some(Landed {
        trace,
        fall: r.fall,
        ticks,
        run_ticks,
        release: n,
        probe: if mode.at_once() { None } else { probe_at },
    })
}

/// Measuring the table (tests only: `jump_table.rs` is generated from it).
#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
pub(crate) mod measure {
    use std::collections::HashMap;
    use std::fmt::Write as _;

    use super::*;
    #[cfg(feature = "v26_3")]
    use crate::physics::P263;
    #[cfg(feature = "v26_4")]
    use crate::physics::P264;
    use crate::physics::{P12, P16, P18, P26, P262};

    /// Stone blocks at the given positions, air elsewhere.
    pub(crate) struct Pillars {
        pub(crate) blocks: Vec<[i32; 3]>,
        pub(crate) stone: u32,
    }

    impl BlockSource for Pillars {
        fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
            if !(0..256).contains(&y) {
                return None;
            }
            Some(if self.blocks.contains(&[x, y, z]) {
                self.stone
            } else {
                0
            })
        }

        fn is_column_loaded(&self, _: i32, _: i32) -> bool {
            true
        }
    }

    pub(crate) fn stone(version: Version) -> u32 {
        match version {
            Version::V1_8 | Version::V1_12 => 1 << 4,
            Version::V1_16_5 => u32::from(ghast_data::v1_16_5::Block::STONE.default_state().id()),
            Version::V26_1 => u32::from(ghast_data::v26_1::Block::STONE.default_state().id()),
            Version::V26_2 => u32::from(ghast_data::v26_2::Block::STONE.default_state().id()),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => u32::from(ghast_data::v26_3::Block::STONE.default_state().id()),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => u32::from(ghast_data::v26_4::Block::STONE.default_state().id()),
        }
    }

    /// How far below the body nothing may be until the landing (blocks).
    pub(crate) const BELOW: f64 = 0.3;

    /// A measured mode (owned cells).
    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Measured {
        pub(crate) gap: u8,
        pub(crate) dy: i8,
        pub(crate) run: u8,
        pub(crate) side: u8,
        pub(crate) mode: Mode,
        pub(crate) window: [i8; 2],
        pub(crate) cost: f32,
        pub(crate) fall: f32,
        pub(crate) cells: Vec<Cell>,
    }

    impl Measured {
        pub(crate) fn key(&self) -> Key {
            Key {
                gap: self.gap,
                dy: self.dy,
                run: self.run,
                side: self.side,
            }
        }
    }

    /// The start grid of the table: `n` steps each way from the centre of the envelope along
    /// the axis (every 0.0025), across it (every 0.0375) and in yaw (every 0.25°).
    pub(crate) const GRID: (i32, i32, i32) = (80, 4, 2);

    /// How far (blocks) the swept body is widened along the axis and upward when its cells
    /// are recorded. Where a run passes or stops depends continuously on the start, so a start
    /// between two grid points can reach slightly further than both (a slide after the
    /// landing that ends against the next block's face): the margin covers that.
    pub(crate) const MARGIN: f64 = 1.0 / 64.0;

    /// Starts: (along, side, yaw error) on a grid of `2n + 1` points per axis.
    pub(crate) fn starts((na, ns, ny): (i32, i32, i32)) -> Vec<(f64, f64, f32)> {
        let grid = |n: i32, max: f64| -> Vec<f64> {
            (-n..=n)
                .map(|i| f64::from(i) * max / f64::from(n))
                .collect()
        };
        let mut v = vec![(0.0, 0.0, 0.0)];
        for &a in &grid(na, ALONG) {
            for &s in &grid(ns, LATERAL) {
                for &y in &grid(ny, f64::from(YAW_ERR)) {
                    let y = y as f32;
                    if (a, s, y) != (0.0, 0.0, 0.0) {
                        v.push((a, s, y));
                    }
                }
            }
        }
        v
    }

    /// The canonical run toward +z (yaw 0) from feet block (0, 64, 0) over a run-up of `run`
    /// floor blocks (z = 1 ..= run; the take-off block is z = run) onto (-side, 64 + dy,
    /// run + gap + 1) (yaw 0 runs toward +z, its right-hand side is -x), heading straight at
    /// the landing block's centre, started at rest at offset (along, side) from the start
    /// block's centre along and across that heading, with a yaw error. `mirror`: the same run
    /// mirrored to the left (landing at +side, every offset and angle negated); its trace is
    /// mirrored back into the right-hand frame.
    pub(crate) fn canonical<P: Physics>(
        k: Key,
        mode: Mode,
        (along, side, dyaw): (f64, f64, f32),
        mirror: bool,
    ) -> Option<Landed> {
        let sgn = if mirror { -1 } else { 1 };
        let land = [-sgn * i32::from(k.side), 64 + i32::from(k.dy), k.reach()];
        let mut blocks: Vec<[i32; 3]> = (0..=i32::from(k.run)).map(|z| [0, 63, z]).collect();
        blocks.push([land[0], land[1] - 1, land[2]]);
        let world = Pillars {
            blocks,
            stone: stone(P::VERSION),
        };
        let view = SourceView::<P, Pillars>::new(&world);
        let (side, dyaw) = if mirror { (-side, -dyaw) } else { (side, dyaw) };
        let theta = heading(k.reach(), sgn * i32::from(k.side));
        let yaw = theta + dyaw;
        let pos = if k.side == 0 {
            [0.5 - side, 64.0, 0.5 + along]
        } else {
            // Along the heading (-sin, cos) and to its right (-cos, -sin).
            let (sn, cs) = f64::from(theta).to_radians().sin_cos();
            [
                0.5 - along * sn - side * cs,
                64.0,
                0.5 + along * cs - side * sn,
            ]
        };
        let mut s = P::new_state(pos, yaw, 0.0);
        for _ in 0..3 {
            P::tick(&mut s, Keys::NONE, yaw, 0.0, &view);
        }
        let mut r = attempt::<P, Pillars>(&view, s, mode, yaw, land)?;
        if mirror {
            for p in r.trace.iter_mut().chain(r.probe.as_mut()) {
                p[0] = 1.0 - p[0];
            }
        }
        Some(r)
    }

    /// Narrowest start window along the axis a jump may need (blocks): the controller lines
    /// up within it by key taps (a sneaking tap moves about 0.07).
    pub(crate) const MIN_WINDOW: f64 = 0.1;

    /// The full start envelope along the axis, in [`STEP`]s.
    pub(crate) const FULL: [i8; 2] = [-80, 80];

    /// The nominal start along the axis (its cost is the table's): the grid's along value
    /// at (or just behind) the window's centre.
    pub(crate) fn nominal_along([lo, hi]: [i8; 2]) -> f64 {
        f64::from(i32::from(lo) + i32::from(hi)).div_euclid(2.0) * STEP
    }

    /// [`measure_mode`] of the jump of `m` (its gap, dy, run, mode and window) in `version`.
    pub(crate) fn mode_with(
        version: Version,
        starts: &[(f64, f64, f32)],
        margin: f64,
        m: &Measured,
    ) -> Option<Measured> {
        let (k, mo, w) = (m.key(), m.mode, m.window);
        match version {
            Version::V1_8 => measure_mode::<P18>(starts, margin, k, mo, w),
            Version::V1_12 => measure_mode::<P12>(starts, margin, k, mo, w),
            Version::V1_16_5 => measure_mode::<P16>(starts, margin, k, mo, w),
            Version::V26_1 => measure_mode::<P26>(starts, margin, k, mo, w),
            Version::V26_2 => measure_mode::<P262>(starts, margin, k, mo, w),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => measure_mode::<P263>(starts, margin, k, mo, w),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => measure_mode::<P264>(starts, margin, k, mo, w),
        }
    }

    /// The sides a jump is measured on: a diagonal one on both.
    fn mirrors(k: Key) -> &'static [bool] {
        if k.side > 0 { &[false, true] } else { &[false] }
    }

    /// Whether start `st` lies in `window`.
    pub(crate) fn in_window(st: (f64, f64, f32), [lo, hi]: [i8; 2]) -> bool {
        st.0 >= f64::from(lo) * STEP - 1e-9 && st.0 <= f64::from(hi) * STEP + 1e-9
    }

    /// One mode of a jump measured from the starts in `window` (`None` when one of them
    /// does not land; a diagonal jump on either side).
    pub(crate) fn measure_mode<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        k: Key,
        mode: Mode,
        window: [i8; 2],
    ) -> Option<Measured> {
        let mut traces = Vec::new();
        let mut fall = 0.0f32;
        let mid = nominal_along(window);
        let mut nominal = None;
        for &mirror in mirrors(k) {
            for &st in starts.iter().filter(|&&st| in_window(st, window)) {
                let r = canonical::<P>(k, mode, st, mirror)?;
                fall = fall.max(r.fall);
                if !mirror && (st.0 - mid).abs() < 1e-9 && st.1 == 0.0 && st.2 == 0.0 {
                    nominal = Some(r.ticks);
                }
                // Nothing may hold the player up where the run left the floor: the spot one
                // more ground tick would have reached counts as in the air.
                if let Some(p) = r.probe {
                    traces.push((vec![p], 1));
                }
                traces.push((r.trace, r.ticks));
            }
        }
        let nominal = match nominal {
            Some(n) => n,
            None => canonical::<P>(k, mode, (mid, 0.0, 0.0), false)?.ticks,
        };
        Some(Measured {
            gap: k.gap,
            dy: k.dy,
            run: k.run,
            side: k.side,
            mode,
            window,
            cost: nominal as f32 + 4.0,
            fall,
            cells: sweep(&traces, k, margin),
        })
    }

    /// The widest window (in [`STEP`]s, at least [`MIN_WINDOW`] wide) of along values from
    /// which every start (any side offset and yaw error) lands; the whole envelope when all do.
    fn window_of<P: Physics>(starts: &[(f64, f64, f32)], k: Key, mode: Mode) -> Option<[i8; 2]> {
        let w = widest_window::<P>(starts, k, mode)?;
        (width(w) >= MIN_WINDOW - 1e-9).then_some(w)
    }

    /// The width of a window (blocks).
    pub(crate) fn width([lo, hi]: [i8; 2]) -> f64 {
        f64::from(i32::from(hi) - i32::from(lo)) * STEP
    }

    /// The widest window of along values (in [`STEP`]s) from which every start lands, of
    /// any width (`None`: no along value lands from every side offset and yaw error).
    pub(crate) fn widest_window<P: Physics>(
        starts: &[(f64, f64, f32)],
        k: Key,
        mode: Mode,
    ) -> Option<[i8; 2]> {
        let mut bad = [false; 161];
        let mut any = false;
        for &mirror in mirrors(k) {
            for &st in starts {
                let i = (st.0 / STEP).round() as i32 + 80;
                let i = usize::try_from(i).expect("start in the envelope");
                if bad[i] {
                    continue;
                }
                if canonical::<P>(k, mode, st, mirror).is_none() {
                    bad[i] = true;
                    any = true;
                }
            }
        }
        if !any {
            return Some(FULL);
        }
        // The longest stretch of good along values; of equal ones the closest to the centre.
        let mut best: Option<(usize, usize)> = None;
        let mut i = 0;
        while i < bad.len() {
            if bad[i] {
                i += 1;
                continue;
            }
            let s = i;
            while i < bad.len() && !bad[i] {
                i += 1;
            }
            let e = i - 1;
            let better = best.is_none_or(|(bs, be)| {
                (e - s, std::cmp::Reverse((s + e).abs_diff(160)))
                    > (be - bs, std::cmp::Reverse((bs + be).abs_diff(160)))
            });
            if better {
                best = Some((s, e));
            }
        }
        let (s, e) = best?;
        Some([s as i32 - 80, e as i32 - 80].map(|v| i8::try_from(v).expect("in range")))
    }

    /// [`widest_window`] for a version.
    pub(crate) fn widest_window_with(
        version: Version,
        starts: &[(f64, f64, f32)],
        k: Key,
        mode: Mode,
    ) -> Option<[i8; 2]> {
        match version {
            Version::V1_8 => widest_window::<P18>(starts, k, mode),
            Version::V1_12 => widest_window::<P12>(starts, k, mode),
            Version::V1_16_5 => widest_window::<P16>(starts, k, mode),
            Version::V26_1 => widest_window::<P26>(starts, k, mode),
            Version::V26_2 => widest_window::<P262>(starts, k, mode),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => widest_window::<P263>(starts, k, mode),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => widest_window::<P264>(starts, k, mode),
        }
    }

    /// The modes of jump `k`, cheapest first: each from the widest window of starts that all
    /// land (`windowed`) or only from the whole envelope.
    pub(crate) fn measure_one<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        k: Key,
        windowed: bool,
    ) -> Vec<Measured> {
        let mut specs = Vec::new();
        for mode in Mode::ALL {
            // A run-up ends in a jump at the edge (jumping at once would not use it).
            if k.run > 0 && mode.at_once() {
                continue;
            }
            let window = if windowed {
                match window_of::<P>(starts, k, mode) {
                    Some(w) => w,
                    None => continue,
                }
            } else {
                FULL
            };
            if let Some(m) = measure_mode::<P>(starts, margin, k, mode, window) {
                specs.push(m);
            }
        }
        specs.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(a.mode.cmp(&b.mode)));
        specs
    }

    /// The table's rows of one (gap, dy, side): the standing modes that land from the whole
    /// envelope; when there are none, the modes of the shortest run-up (0 ..= [`MAX_RUN`];
    /// diagonal jumps: none) that land from a window of starts.
    fn measure<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        gap: u8,
        dy: i8,
        side: u8,
    ) -> Vec<Measured> {
        let k = |run| Key { gap, dy, run, side };
        let standing = measure_one::<P>(starts, margin, k(0), false);
        if !standing.is_empty() {
            return standing;
        }
        let runs = if side > 0 { 0 } else { MAX_RUN };
        for run in 0..=runs {
            let specs = measure_one::<P>(starts, margin, k(run), true);
            if !specs.is_empty() {
                return specs;
            }
        }
        Vec::new()
    }

    /// The (gap, side) pairs of the table, in its order: along the axis gaps 1 ..=
    /// [`MAX_GAP`]; diagonal ones `side` 1 ..= [`MAX_SIDE`] blocks to the side, landing at
    /// least as far along the axis as to the side, up to [`MAX_DIAGONAL_GAP`].
    pub(crate) fn shapes() -> Vec<(u8, u8)> {
        (1..=MAX_GAP)
            .map(|g| (g, 0))
            .chain((1..=MAX_SIDE).flat_map(|s| (s - 1..=MAX_DIAGONAL_GAP).map(move |g| (g, s))))
            .collect()
    }

    /// Measures a version's table rows of one (gap, dy, side) from `starts` (the table:
    /// [`starts`]`(`[`GRID`]`)`), the swept body widened by `margin` (the table: [`MARGIN`]).
    /// The table is these rows over [`shapes`], then [`DYS`] in order.
    pub(crate) fn rows_with(
        version: Version,
        starts: &[(f64, f64, f32)],
        margin: f64,
        (gap, dy, side): (u8, i8, u8),
    ) -> Vec<Measured> {
        match version {
            Version::V1_8 => measure::<P18>(starts, margin, gap, dy, side),
            Version::V1_12 => measure::<P12>(starts, margin, gap, dy, side),
            Version::V1_16_5 => measure::<P16>(starts, margin, gap, dy, side),
            Version::V26_1 => measure::<P26>(starts, margin, gap, dy, side),
            Version::V26_2 => measure::<P262>(starts, margin, gap, dy, side),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => measure::<P263>(starts, margin, gap, dy, side),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => measure::<P264>(starts, margin, gap, dy, side),
        }
    }

    /// The cells the body overlaps in any trace (canonical coordinates), without the floors.
    /// Up to the landing, the body is taken [`BELOW`] deeper than it is: nothing may be
    /// close enough under it to catch it before the landing block does (the canonical terrain
    /// has nothing there). The body is widened by `margin` along the axis and upward (and
    /// downward in the air); across the axis the grid's corners already bound it, except for a
    /// diagonal jump, whose run crosses the axis: there it is widened across the axis too.
    fn sweep(traces: &[(Vec<[f64; 3]>, u32)], k: Key, margin: f64) -> Vec<Cell> {
        const E: f64 = 1e-6;
        let floors: Vec<(i32, i32, i32)> = (0..=i32::from(k.run))
            .map(|z| (z, 0, -1))
            .chain([(k.reach(), i32::from(k.side), i32::from(k.dy) - 1)])
            .collect();
        let across = if k.side > 0 { margin } else { 0.0 };
        let mut cells: HashMap<(i32, i32, i32), (f32, f32)> = HashMap::new();
        let mut speed: Vec<(i32, i32, i32)> = Vec::new();
        let positions = traces.iter().flat_map(|(t, landing)| {
            t.iter()
                .enumerate()
                .map(move |(i, p)| (p, (i as u32) < *landing))
        });
        for (p, flying) in positions {
            // The block whose velocity multiplier applies (1.16: half a block under the feet).
            let key = (
                p[2].floor() as i32,
                -(p[0].floor() as i32),
                (p[1] - 0.500_000_1).floor() as i32 - 64,
            );
            if !floors.contains(&key) && !speed.contains(&key) {
                speed.push(key);
            }
            let (x0, x1) = (p[0] - 0.3 - across + E, p[0] + 0.3 + across - E);
            let w = 0.3 + margin - E;
            let (z0, z1) = (p[2] - w, p[2] + w);
            let below = if flying { BELOW + margin } else { -E };
            let (y0, y1) = (p[1] - below, p[1] + 1.8 + margin - E);
            for cx in x0.floor() as i32..=x1.floor() as i32 {
                for cz in z0.floor() as i32..=z1.floor() as i32 {
                    for cy in y0.floor() as i32..=y1.floor() as i32 {
                        // along = z, side = -x, up = y - 64.
                        let key = (cz, -cx, cy - 64);
                        if floors.contains(&key) {
                            continue;
                        }
                        // Rounded outward to 1/64 so the table is stable and conservative.
                        let lo = ((y0 - f64::from(cy)).max(0.0) * 64.0).floor() / 64.0;
                        let hi = ((y1 - f64::from(cy)).min(1.0) * 64.0).ceil() / 64.0;
                        let e = cells.entry(key).or_insert((lo as f32, hi as f32));
                        e.0 = e.0.min(lo as f32);
                        e.1 = e.1.max(hi as f32);
                    }
                }
            }
        }
        let mut v: Vec<Cell> = cells
            .into_iter()
            .map(|((a, s, u), (lo, hi))| Cell {
                along: a as i8,
                side: s as i8,
                up: u as i8,
                lo,
                hi,
                speed: false,
            })
            .chain(speed.into_iter().map(|(a, s, u)| Cell {
                along: a as i8,
                side: s as i8,
                up: u as i8,
                lo: 0.0,
                hi: 0.0,
                speed: true,
            }))
            .collect();
        v.sort_by_key(|c| (c.speed, c.along, c.side, c.up));
        v
    }

    /// The source of `jump_table.rs`: one table per `(static name, feature, rows)`.
    /// The source of one version's `jump_table/<feature>.rs` (an expression `include!`d by
    /// `jump.rs`).
    pub(crate) fn source(t: &[Measured]) -> String {
        let mut s = String::from(
            "// Generated by `GHAST_UPDATE_JUMPS=1 cargo test --release -p ghast-pathfinder \
             --all-features --lib -- --ignored jump_table`\n// from the physics (see `jump.rs`); \
             do not edit.\n&[\n",
        );
        {
            for m in t {
                let _ = write!(
                    s,
                    "    Spec {{\n        gap: {},\n        dy: {},\n        run: {},\n        \
                     side: {},\n        mode: Mode::{:?},\n        window: {:?},\n        \
                     cost: {:?},\n        fall: {:?},\n        cells: &[\n",
                    m.gap, m.dy, m.run, m.side, m.mode, m.window, m.cost, m.fall
                );
                for c in &m.cells {
                    let _ = if c.speed {
                        writeln!(s, "            v({}, {}, {}),", c.along, c.side, c.up)
                    } else {
                        writeln!(
                            s,
                            "            c({}, {}, {}, {:?}, {:?}),",
                            c.along, c.side, c.up, c.lo, c.hi
                        )
                    };
                }
                s.push_str("        ],\n    },\n");
            }
            s.push_str("]\n");
        }
        s
    }

    /// The committed table as measured rows.
    pub(crate) fn committed(version: Version) -> Vec<Measured> {
        Jumps::of(version)
            .specs
            .iter()
            .map(|s| Measured {
                gap: s.gap,
                dy: s.dy,
                run: s.run,
                side: s.side,
                mode: s.mode,
                window: s.window,
                cost: s.cost,
                fall: s.fall,
                cells: s.cells.to_vec(),
            })
            .collect()
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]
mod tests {
    use super::measure::*;
    use super::*;
    #[cfg(feature = "v26_3")]
    use crate::physics::P263;
    #[cfg(feature = "v26_4")]
    use crate::physics::P264;
    use crate::physics::{P12, P16, P18, P26, P262};

    /// The committed table is the measurement of the current physics and policy.
    /// Regenerate with `GHAST_UPDATE_JUMPS=1 cargo test --release -p ghast-pathfinder
    /// --all-features --lib -- --ignored jump_table` (`GHAST_JUMP_VERSIONS=1.8,26.4`:
    /// measure and rewrite only those versions' tables, keep the others as committed).
    #[test]
    #[ignore = "measures ~7,000 starts per jump (six threads, a few minutes per version); run in release on demand"]
    fn jump_table_is_current() {
        let starts = starts(GRID);
        let chosen = chosen_versions();
        // One job per (version, gap, side, dy), six threads.
        let work: Vec<(Version, (u8, i8, u8))> = chosen
            .iter()
            .flat_map(|&v| {
                shapes()
                    .into_iter()
                    .flat_map(move |(g, s)| DYS.map(|d| (v, (g, d, s))))
            })
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let mut rows: Vec<(usize, Vec<Measured>)> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..6)
                .map(|_| {
                    let (starts, work, next) = (&starts, &work, &next);
                    sc.spawn(move || {
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(v, shape)) = work.get(i) else {
                                break;
                            };
                            out.push((i, rows_with(v, starts, MARGIN, shape)));
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        rows.sort_by_key(|r| r.0);
        let table = |v: Version| -> Vec<Measured> {
            if !chosen.contains(&v) {
                return committed(v);
            }
            rows.iter()
                .filter(|(i, _)| work[*i].0 == v)
                .flat_map(|(_, r)| r.iter().cloned())
                .collect()
        };
        if std::env::var_os("GHAST_UPDATE_JUMPS").is_some() {
            // One file per version: only the measured ones are rewritten.
            for v in chosen.iter().copied() {
                let feature = match v {
                    Version::V1_8 => "v1_8",
                    Version::V1_12 => "v1_12_2",
                    Version::V1_16_5 => "v1_16_5",
                    Version::V26_1 => "v26_1",
                    Version::V26_2 => "v26_2",
                    #[cfg(feature = "v26_3")]
                    Version::V26_3 => "v26_3",
                    #[cfg(feature = "v26_4")]
                    Version::V26_4 => "v26_4",
                };
                let path = format!("{}/src/jump_table/{feature}.rs", env!("CARGO_MANIFEST_DIR"));
                std::fs::write(&path, source(&table(v))).expect("write the jump table");
            }
            return;
        }
        for v in chosen.iter().copied() {
            assert_eq!(table(v), committed(v), "{v:?} table out of date");
        }
    }

    /// [`canonical`] for a version.
    fn canon(v: Version, m: &Measured, st: (f64, f64, f32), mirror: bool) -> Option<Landed> {
        let (k, mo) = (m.key(), m.mode);
        match v {
            Version::V1_8 => canonical::<P18>(k, mo, st, mirror),
            Version::V1_12 => canonical::<P12>(k, mo, st, mirror),
            Version::V1_16_5 => canonical::<P16>(k, mo, st, mirror),
            Version::V26_1 => canonical::<P26>(k, mo, st, mirror),
            Version::V26_2 => canonical::<P262>(k, mo, st, mirror),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => canonical::<P263>(k, mo, st, mirror),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => canonical::<P264>(k, mo, st, mirror),
        }
    }

    /// The versions to measure: `GHAST_JUMP_VERSIONS` (comma separated: 1.8, 1.12, 1.16,
    /// 26.1, 26.2, 26.3, 26.4) or every enabled one.
    fn chosen_versions() -> Vec<Version> {
        let all = crate::tests_util::versions();
        let Ok(list) = std::env::var("GHAST_JUMP_VERSIONS") else {
            return all.to_vec();
        };
        let name = |v: Version| match v {
            Version::V1_8 => "1.8",
            Version::V1_12 => "1.12",
            Version::V1_16_5 => "1.16",
            Version::V26_1 => "26.1",
            Version::V26_2 => "26.2",
            #[cfg(feature = "v26_3")]
            Version::V26_3 => "26.3",
            #[cfg(feature = "v26_4")]
            Version::V26_4 => "26.4",
        };
        all.iter()
            .copied()
            .filter(|&v| list.split(',').any(|s| s.trim() == name(v)))
            .collect()
    }

    /// Every committed jump still lands from the nominal start and the corners of its
    /// envelope, at the committed cost (cheap enough for every test run).
    #[test]
    fn committed_jumps_land() {
        assert_eq!(GRID.0, 80, "Spec::window counts steps of the grid");
        for v in crate::tests_util::versions() {
            let rows = committed(v);
            assert!(!rows.is_empty());
            for m in rows {
                let [lo, hi] = m.window.map(|w| f64::from(w) * STEP);
                let mid = nominal_along(m.window);
                for st in [
                    (mid, 0.0, 0.0),
                    (lo, -LATERAL, -YAW_ERR),
                    (hi, LATERAL, YAW_ERR),
                    (lo, LATERAL, YAW_ERR),
                    (hi, -LATERAL, -YAW_ERR),
                ] {
                    for &mirror in if m.side > 0 {
                        &[false, true][..]
                    } else {
                        &[false]
                    } {
                        let r = canon(v, &m, st, mirror).unwrap_or_else(|| {
                            panic!("{v:?} {m:?} from {st:?} (mirror {mirror}) does not land")
                        });
                        if st == (mid, 0.0, 0.0) && !mirror {
                            assert_eq!(r.ticks as f32 + 4.0, m.cost, "{v:?} {m:?}");
                        }
                        assert!(r.fall <= m.fall + 1e-6);
                    }
                }
            }
        }
    }

    /// Jump `m` in frame `f` of the real world (the start block's feet at (0, 64, 0)), from
    /// start `st` as the controller lines up for it: along and across the run's heading, with
    /// a yaw error (both mirrored in a mirrored frame, like the measurement).
    fn oriented<P: Physics>(m: &Measured, f: Frame, (along, side, dyaw): (f64, f64, f32)) -> bool {
        let k = m.key();
        let reach = i8::try_from(k.reach()).unwrap();
        let p = [0, 64, 0];
        let land = f.at(p, reach, k.side as i8, k.dy);
        let mut blocks: Vec<[i32; 3]> = (0..=k.run as i8).map(|a| f.at(p, a, 0, -1)).collect();
        blocks.push([land[0], land[1] - 1, land[2]]);
        let world = Pillars {
            blocks,
            stone: stone(P::VERSION),
        };
        let view = SourceView::<P, Pillars>::new(&world);
        let (side, dyaw) = if f.mirror {
            (-side, -dyaw)
        } else {
            (side, dyaw)
        };
        let axis = f.yaw(k.reach(), i32::from(k.side));
        let yaw = axis + dyaw;
        let (sn, cs) = f64::from(axis).to_radians().sin_cos();
        let pos = [
            0.5 - along * sn - side * cs,
            64.0,
            0.5 + along * cs - side * sn,
        ];
        let mut s = P::new_state(pos, yaw, 0.0);
        for _ in 0..3 {
            P::tick(&mut s, Keys::NONE, yaw, 0.0, &view);
        }
        attempt::<P, Pillars>(&view, s, m.mode, yaw, land).is_some()
    }

    /// Every committed jump lands in every orientation of the world (the four axes, both
    /// sides) from the nominal start and the corners of its envelope, as the controller runs
    /// it; the table is measured toward +z only (and to both sides).
    #[test]
    fn committed_jumps_land_in_every_orientation() {
        fn run<P: Physics>(bad: &mut Vec<String>) {
            for m in committed(P::VERSION) {
                let [lo, hi] = m.window.map(|w| f64::from(w) * STEP);
                let mid = nominal_along(m.window);
                for dir in [(0, 1), (1, 0), (0, -1), (-1, 0)] {
                    for mirror in [false, true] {
                        if mirror && m.side == 0 {
                            continue;
                        }
                        let f = Frame { dir, mirror };
                        for st in [
                            (mid, 0.0, 0.0),
                            (lo, -LATERAL, -YAW_ERR),
                            (hi, LATERAL, YAW_ERR),
                        ] {
                            if !oriented::<P>(&m, f, st) {
                                bad.push(format!(
                                    "{:?} gap {} dy {} run {} side {} {:?} {f:?} from {st:?}",
                                    P::VERSION,
                                    m.gap,
                                    m.dy,
                                    m.run,
                                    m.side,
                                    m.mode
                                ));
                            }
                        }
                    }
                }
            }
        }
        let mut bad = Vec::new();
        run::<P18>(&mut bad);
        run::<P12>(&mut bad);
        run::<P16>(&mut bad);
        run::<P26>(&mut bad);
        run::<P262>(&mut bad);
        #[cfg(feature = "v26_3")]
        run::<P263>(&mut bad);
        #[cfg(feature = "v26_4")]
        run::<P264>(&mut bad);
        assert!(
            bad.is_empty(),
            "{} failures:\n{}",
            bad.len(),
            bad.join("\n")
        );
    }

    /// A jump's frame from the move it makes, and the world cells of its frame.
    #[test]
    fn frames() {
        let f = |d| Frame::of(d).unwrap();
        // Along the axis.
        assert_eq!(
            f((0, 3)),
            (
                Frame {
                    dir: (0, 1),
                    mirror: false
                },
                3,
                0
            )
        );
        assert_eq!(
            f((-4, 0)),
            (
                Frame {
                    dir: (-1, 0),
                    mirror: false
                },
                4,
                0
            )
        );
        // Toward +z the right-hand side is -x; toward +x it is +z.
        assert_eq!(
            f((-1, 3)),
            (
                Frame {
                    dir: (0, 1),
                    mirror: false
                },
                3,
                1
            )
        );
        assert_eq!(
            f((1, 3)),
            (
                Frame {
                    dir: (0, 1),
                    mirror: true
                },
                3,
                1
            )
        );
        assert_eq!(
            f((3, 2)),
            (
                Frame {
                    dir: (1, 0),
                    mirror: false
                },
                3,
                2
            )
        );
        assert_eq!(
            f((3, -2)),
            (
                Frame {
                    dir: (1, 0),
                    mirror: true
                },
                3,
                2
            )
        );
        // A tie takes the x axis.
        assert_eq!(
            f((-2, -2)),
            (
                Frame {
                    dir: (-1, 0),
                    mirror: false
                },
                2,
                2
            )
        );
        assert_eq!(Frame::of((0, 0)), None);
        // The landing cell of every frame is the move's end.
        for d in [
            (-1, 3),
            (1, 3),
            (3, 2),
            (3, -2),
            (-2, -2),
            (2, -2),
            (-3, 1),
            (0, -2),
        ] {
            let (fr, a, s) = f(d);
            assert_eq!(
                fr.at([0, 64, 0], a as i8, s as i8, 0),
                [d.0, 64, d.1],
                "{d:?}"
            );
            // The heading points at the landing centre.
            let y = f64::from(fr.yaw(a, s)).to_radians();
            let (hx, hz) = (-y.sin(), y.cos());
            let n = f64::from(d.0 * d.0 + d.1 * d.1).sqrt();
            assert!((hx - f64::from(d.0) / n).abs() < 1e-6, "{d:?}");
            assert!((hz - f64::from(d.1) / n).abs() < 1e-6, "{d:?}");
        }
        assert_eq!(heading(3, 0), 0.0);
        assert!((heading(2, 1) - 26.565_05).abs() < 1e-4);
    }

    #[test]
    fn coverage() {
        // What the tests and the README promise.
        for v in crate::tests_util::versions() {
            let j = Jumps::of(v);
            for (gap, dy) in [
                (1, 0),
                (2, 0),
                (3, 0),
                (1, 1),
                (2, 1),
                (1, -1),
                (2, -1),
                (3, -1),
                (4, 0),
                (4, -1),
                (4, -2),
            ] {
                let k = Key {
                    gap,
                    dy,
                    run: 0,
                    side: 0,
                };
                assert!(j.has(k), "{v:?}: no jump over {gap} dy {dy}");
            }
            // Refused by the physics (see `refused_jumps_report`), with any run-up.
            for (gap, dy) in [(4, 1), (5, 1), (5, 0), (5, -1), (5, -2)] {
                for run in 0..=MAX_RUN {
                    let k = Key {
                        gap,
                        dy,
                        run,
                        side: 0,
                    };
                    assert!(!j.has(k), "{v:?}: jump over {gap} dy {dy} run-up {run}");
                }
            }
            // A level jump over 4 lands only from part of the start envelope.
            let k = Key {
                gap: 4,
                dy: 0,
                run: 0,
                side: 0,
            };
            assert!(j.get(k).all(|s| s.window != FULL));
            assert!(j.widest() <= MAX_GAP);
        }
    }

    /// The committed table also holds on a denser grid of starts (along every 0.00125, across
    /// every 0.025, yaw every 1/6°) measured without the margin: every committed mode lands
    /// from all of them, its cells cover theirs and its fall is not exceeded.
    #[test]
    #[ignore = "measures ~29,000 starts per jump (one thread per version, about 9 min on six cores); run in release on demand"]
    fn jumps_hold_on_a_denser_grid() {
        let dense = starts((2 * GRID.0, 6, 3));
        // One thread per committed jump (in its version), at most six at a time;
        // `GHAST_JUMP_SIDES=axis` or `diagonal` checks only those.
        let sides = std::env::var("GHAST_JUMP_SIDES").unwrap_or_default();
        let work: Vec<(Version, Measured)> = chosen_versions()
            .into_iter()
            .flat_map(|v| committed(v).into_iter().map(move |m| (v, m)))
            .filter(|(_, m)| match sides.as_str() {
                "axis" => m.side == 0,
                "diagonal" => m.side > 0,
                _ => true,
            })
            .collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let measured: Vec<(Version, Measured, Option<Measured>)> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..6)
                .map(|_| {
                    let (dense, work, next) = (&dense, &work, &next);
                    sc.spawn(move || {
                        let mut out = Vec::new();
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some((v, m)) = work.get(i) else { break };
                            let d = mode_with(*v, dense, 0.0, m);
                            out.push((*v, m.clone(), d));
                        }
                        out
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        let mut bad = Vec::new();
        for (v, m, d) in measured {
            {
                let what = format!(
                    "{v:?} gap {} dy {} run {} side {} {:?}",
                    m.gap, m.dy, m.run, m.side, m.mode
                );
                let Some(d) = d else {
                    bad.push(format!("{what}: does not land from every start"));
                    continue;
                };
                for c in &d.cells {
                    let covered = m.cells.iter().any(|k| {
                        (k.along, k.side, k.up, k.speed) == (c.along, c.side, c.up, c.speed)
                            && k.lo <= c.lo
                            && k.hi >= c.hi
                    });
                    if !covered {
                        bad.push(format!("{what}: cell {c:?} not covered"));
                    }
                }
                if d.fall > m.fall {
                    bad.push(format!("{what}: fall {} > {}", d.fall, m.fall));
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// 1.8 – 1.16: a player rebuilt each tick from the observation and what the controller
    /// carries (the sprint double-tap timer, the last movement input) runs every tick like the
    /// client, double taps of forward included; rebuilt without it, it misses the sprint.
    #[test]
    fn rebuilt_player_carries_the_double_tap() {
        fn run<P: Physics>(carry: bool) -> Result<(), usize> {
            let world = Pillars {
                blocks: (-2..40).map(|z| [0, 63, z]).collect(),
                stone: stone(P::VERSION),
            };
            let view = SourceView::<P, Pillars>::new(&world);
            let mut real = P::new_state([0.5, 64.0, 0.5], 0.0, 0.0);
            for _ in 0..3 {
                P::tick(&mut real, Keys::NONE, 0.0, 0.0, &view);
            }
            let mut live = crate::physics::Live::default();
            // A tap, a second press within 7 ticks (sprints), release, presses later on.
            let presses = [
                1, 0, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 1, 1, 1, 0, 1,
            ];
            let mut sprinted = false;
            for (i, &f) in presses.iter().enumerate() {
                let keys = Keys {
                    forward: f == 1,
                    ..Keys::NONE
                };
                let mut rebuilt = P::from_observation(&P::observe(&real), &live);
                P::tick(&mut rebuilt, keys, 0.0, 0.0, &view);
                P::tick(&mut real, keys, 0.0, 0.0, &view);
                if P::observe(&rebuilt) != P::observe(&real) {
                    return Err(i);
                }
                sprinted |= P::observe(&real).sprinting;
                if carry {
                    P::carry(&mut live, &rebuilt);
                }
            }
            assert!(sprinted, "{:?}: the double tap did not sprint", P::VERSION);
            Ok(())
        }
        for (v, with, without) in [
            (Version::V1_8, run::<P18>(true), run::<P18>(false)),
            (Version::V1_12, run::<P12>(true), run::<P12>(false)),
            (Version::V1_16_5, run::<P16>(true), run::<P16>(false)),
        ] {
            assert_eq!(
                with,
                Ok(()),
                "{v:?}: the rebuilt player differs at that press"
            );
            assert!(without.is_err(), "{v:?}: without carrying");
        }
    }

    /// What the physics refuses: for every jump up to gap 6 along the axis (3 down included)
    /// and every diagonal one up to 2 to the side and gap 5 without a row in the committed
    /// table, how many of the table's starts the best mode lands and its widest window, over
    /// run-ups of 0 ..= [`MAX_RUN`] blocks along the axis (`GHAST_JUMP_VERSIONS` picks
    /// versions).
    #[test]
    #[ignore = "report: prints the refused jumps and how close they come (minutes per version)"]
    fn refused_jumps_report() {
        let starts = starts(GRID);
        for v in chosen_versions() {
            let table = committed(v);
            let axial = (1..=6u8).flat_map(|g| [1i8, 0, -1, -2, -3].map(|d| (g, d, 0u8)));
            let diagonal =
                (1..=MAX_SIDE).flat_map(|s| (s - 1..=5).flat_map(move |g| DYS.map(|d| (g, d, s))));
            let classes: Vec<(u8, i8, u8)> = axial
                .chain(diagonal)
                .filter(|&(g, d, s)| !table.iter().any(|m| (m.gap, m.dy, m.side) == (g, d, s)))
                .collect();
            let next = std::sync::atomic::AtomicUsize::new(0);
            let mut lines: Vec<(usize, String)> = std::thread::scope(|sc| {
                let hs: Vec<_> = (0..6)
                    .map(|_| {
                        let (starts, classes, next) = (&starts, &classes, &next);
                        sc.spawn(move || {
                            let mut out = Vec::new();
                            loop {
                                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(&(gap, dy, side)) = classes.get(i) else {
                                    break;
                                };
                                let mut line =
                                    format!("{v:?} gap {gap} dy {dy} side {side}: refused;");
                                let runs = if side > 0 { 0 } else { MAX_RUN };
                                for run in 0..=runs {
                                    let k = Key { gap, dy, run, side };
                                    let (mut n, mut w) = (0, -1.0f64);
                                    for mode in Mode::ALL {
                                        let m = Measured {
                                            gap,
                                            dy,
                                            run,
                                            side,
                                            mode,
                                            window: FULL,
                                            cost: 0.0,
                                            fall: 0.0,
                                            cells: Vec::new(),
                                        };
                                        n = n.max(
                                            starts
                                                .iter()
                                                .filter(|&&st| canon(v, &m, st, false).is_some())
                                                .count(),
                                        );
                                        w = w.max(
                                            widest_window_with(v, starts, k, mode)
                                                .map_or(-1.0, width),
                                        );
                                    }
                                    line.push_str(&format!(
                                        " run-up {run}: lands {n}/{} starts, widest window {w:.4}",
                                        starts.len()
                                    ));
                                }
                                out.push((i, line));
                            }
                            out
                        })
                    })
                    .collect();
                hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
            });
            lines.sort_by_key(|l| l.0);
            let lines: Vec<String> = lines.into_iter().map(|l| l.1).collect();
            for l in lines {
                println!("{l}");
            }
        }
    }

    #[test]
    fn relative_cells() {
        // Toward +x the right-hand side is +z; toward +z it is -x.
        assert_eq!(at([0, 64, 0], (1, 0), 2, 1, 1), [2, 65, 1]);
        assert_eq!(at([0, 64, 0], (0, 1), 2, 1, 0), [-1, 64, 2]);
        assert_eq!(at([0, 64, 0], (-1, 0), 1, -1, 0), [-1, 64, 1]);
    }
}

#[cfg(test)]
mod index_tests {
    use super::*;

    /// A few block shapes that matter to the cell checks.
    fn palette() -> Vec<Class> {
        let c = |flags: u32, bottom: f32, top_any: f32| Class {
            flags,
            bottom,
            top: if flags & flag::SUPPORT != 0 {
                top_any
            } else {
                0.0
            },
            top_any,
            hardness: 1.0,
            wall: 0,
        };
        let solid = flag::SOLID | flag::SUPPORT;
        vec![
            c(0, 1.0, 0.0),
            c(0, 1.0, 0.0),
            c(0, 1.0, 0.0),
            c(0, 1.0, 0.0),
            c(solid, 0.0, 1.0),
            c(solid, 0.0, 0.5),
            c(solid, 0.5, 1.0),
            c(solid, 0.0, 1.5),
            c(solid, 0.0, 0.875),
            c(solid | flag::SLOW, 0.0, 0.875),
            c(flag::WATER, 1.0, 0.0),
            c(flag::LAVA, 1.0, 0.0),
            c(flag::SOLID | flag::THIN | flag::CLIMB, 0.0, 1.0),
            c(flag::AVOID, 1.0, 0.0),
            Class::UNKNOWN,
        ]
    }

    /// The index and the prepared cells give the answers of the plain scans.
    #[test]
    fn jump_index_agrees() {
        let pal = palette();
        for v in crate::tests_util::versions() {
            let j = Jumps::of(v);
            // Lookups.
            let mut keys = Vec::new();
            for s in j.specs {
                keys.push(s.key());
            }
            for run in 0..=j.longest_run() + 1 {
                for gap in 0..=j.widest() + 1 {
                    for dy in -3..=2 {
                        keys.push(Key {
                            gap,
                            dy,
                            run,
                            side: 0,
                        });
                    }
                }
            }
            for k in keys {
                let scan = match j.specs.iter().position(|x| x.key() == k) {
                    Some(i) => {
                        let n = j.specs[i..].iter().take_while(|x| x.key() == k).count();
                        &j.specs[i..i + n]
                    }
                    None => &[][..],
                };
                assert_eq!(j.modes(k), scan, "{v:?} {k:?}");
                if k.side == 0 {
                    assert_eq!(j.lookup(k).specs, scan, "{v:?} {k:?}");
                }
            }
            let diag: Vec<_> = j
                .specs
                .chunk_by(|a, b| a.key() == b.key())
                .filter(|g| g[0].side > 0)
                .collect();
            let ours: Vec<_> = j.diagonals().map(|m| m.specs).collect();
            assert_eq!(ours, diag, "{v:?}");
            assert_eq!(j.has_diagonals(), !diag.is_empty());
            assert_eq!(
                j.widest(),
                j.specs
                    .iter()
                    .filter(|s| s.side == 0)
                    .map(|s| s.gap)
                    .max()
                    .unwrap_or(0)
            );
            assert_eq!(
                j.longest_run(),
                j.specs.iter().map(|s| s.run).max().unwrap_or(0)
            );
            // Selection on random worlds, dense in cells that matter.
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut found = [0u32; 2];
            let mut groups: Vec<Modes> = j.diagonals().collect();
            for s in j.specs.iter().filter(|s| s.side == 0) {
                groups.push(j.lookup(s.key()));
            }
            for round in 0..400u64 {
                for m in &groups {
                    seed = seed
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(round | 1);
                    let world = seed;
                    let density = 1 + (seed >> 60) % 8;
                    let class = |q: [i32; 3]| {
                        let mut h = world
                            ^ (q[0] as u64).wrapping_mul(0x100_0000_01b3)
                            ^ (q[1] as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f)
                            ^ (q[2] as u64).wrapping_mul(0x1656_67b1_9e37_79f9);
                        h ^= h >> 29;
                        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
                        h ^= h >> 32;
                        if h % 16 >= density {
                            pal[0]
                        } else {
                            pal[((h >> 8) % pal.len() as u64) as usize]
                        }
                    };
                    for dir in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        for mirror in [false, true] {
                            let f = Frame { dir, mirror };
                            for sprint in [true, false] {
                                let p = [3, 64, -5];
                                let a = select_in(m.specs.iter(), p, f, sprint, class);
                                let b = select_modes(*m, p, f, sprint, class);
                                assert_eq!(
                                    a.map(|s| s as *const Spec),
                                    b.map(|s| s as *const Spec)
                                );
                                found[usize::from(a.is_some())] += 1;
                            }
                        }
                    }
                }
            }
            // Both answers occur often.
            assert!(found.iter().all(|&n| n > 1000), "{v:?} {found:?}");
        }
    }
}

/// Gap-jump releases foreseen ([`crate::glide`]) against running each in the physics.
#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod flight_tests {
    use super::*;
    use crate::control::open_tests::{Limited, Rng};
    use crate::glide::tests::{Hills, moving, per_version};
    #[cfg(feature = "v26_1")]
    use crate::physics::P26;
    #[cfg(feature = "v26_2")]
    use crate::physics::P262;
    #[cfg(feature = "v26_3")]
    use crate::physics::P263;
    #[cfg(feature = "v26_4")]
    use crate::physics::P264;
    use crate::physics::{Live, P12, P16, P18};

    /// Jumps from random places on random ground toward a block a few away.
    fn flights<P: Physics>(rounds: u64) {
        let v = P::VERSION;
        let (mut all, mut quick, mut lands) = (0u32, 0u32, 0u32);
        for round in 0..rounds {
            let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let hills = Hills::new(v, &mut r);
            let view = SourceView::<P, Limited>::new(&hills.world);
            for _ in 0..12 {
                let pos = hills.spot(&mut r, 3.0);
                let obs = moving(&mut r, pos);
                let yaw = obs.yaw;
                let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
                let far = r.range(1.0, 4.2);
                let to = [obs.pos[0] - sin * far, obs.pos[2] + cos * far];
                let land = [
                    to[0].floor() as i32,
                    hills.top(to[0], to[1]) as i32,
                    to[1].floor() as i32,
                ];
                let keys = Keys {
                    forward: true,
                    sprint: r.one_in(2),
                    ..Keys::NONE
                };
                let mut s = P::from_observation(&obs, &Live::default());
                for _ in 0..r.below(4) {
                    P::tick(&mut s, keys, yaw, 0.0, &view);
                }
                P::tick(&mut s, Keys { jump: true, ..keys }, yaw, 0.0, &view);
                let fly = Flight::<P, _> {
                    view: &view,
                    keys,
                    yaw,
                    land,
                };
                let mut held = Vec::new();
                let full = fly.air(&s, FLIGHT_LIMIT, FLIGHT_LIMIT, |st| held.push(*st));
                let slow = fly.best_run(&full, &held);
                all += 1;
                lands += u32::from(slow.is_some());
                let Some(fast) = fly.best_foreseen(&full, &held) else {
                    continue;
                };
                quick += 1;
                let bits = |r: &Release<P::State>| {
                    r.as_ref().map(|(n, a)| {
                        let o = P::observe(&a.state);
                        let trace: Vec<_> = a.trace.iter().map(|p| p.map(f64::to_bits)).collect();
                        let vel = o.vel.map(f64::to_bits);
                        (
                            *n,
                            trace,
                            vel,
                            o.on_ground,
                            a.landed,
                            a.fall.to_bits(),
                            a.ticks,
                        )
                    })
                };
                assert_eq!(
                    bits(&fast),
                    bits(&slow),
                    "{v:?} {round}: {land:?} from {obs:?}"
                );
            }
        }
        println!("{v:?}: {all} flights, {lands} land, {quick} foreseen");
        assert!(
            quick * 10 > all * 8 && lands * 8 > all,
            "{v:?}: {quick}, {lands} of {all}"
        );
    }

    per_version! { flights, 40, 2000;
        flights_1_8, flights_long_1_8: P18;
        flights_1_12, flights_long_1_12: P12;
        flights_1_16, flights_long_1_16: P16;
        #[cfg(feature = "v26_1")]
        flights_26_1, flights_long_26_1: P26;
        #[cfg(feature = "v26_2")]
        flights_26_2, flights_long_26_2: P262;
        #[cfg(feature = "v26_3")]
        flights_26_3, flights_long_26_3: P263;
        #[cfg(feature = "v26_4")]
        flights_26_4, flights_long_26_4: P264;
    }
}
