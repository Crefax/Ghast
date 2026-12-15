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
//! # Policy
//! 1. stand still on the take-off block within [`ALONG`] / [`LATERAL`] of its centre, facing
//!    the axis within [`YAW_ERR`];
//! 2. hold forward (and sprint, except in the walking modes) along the axis, the yaw fixed;
//! 3. press jump on the last tick on the ground (when one more tick would leave it), or in
//!    the [`Mode::JumpWalk`] / [`Mode::JumpSprint`] modes on the first tick;
//! 4. in the air keep the keys for `n` more ticks, then release them, with the `n` that lands
//!    closest to the landing block's centre;
//! 5. after landing, keys released: the player stops on the landing block.

use ghast_physics::Keys;

use crate::Version;
use crate::class::{Class, flag};
use crate::physics::{Physics, SourceView};
use crate::world::BlockSource;

#[path = "jump_table.rs"]
#[rustfmt::skip]
mod jump_table;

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
}

/// The validated jumps of a version.
#[derive(Debug)]
pub(crate) struct Jumps {
    /// Sorted by (gap, dy), then cost.
    specs: &'static [Spec],
}

impl Jumps {
    /// The validated jumps of a version.
    pub(crate) fn of(version: Version) -> Jumps {
        Jumps {
            specs: match version {
                #[cfg(feature = "v1_8")]
                Version::V1_8 => jump_table::V1_8,
                #[cfg(feature = "v1_12_2")]
                Version::V1_12 => jump_table::V1_12,
                #[cfg(feature = "v1_16_5")]
                Version::V1_16_5 => jump_table::V1_16_5,
                #[cfg(feature = "v26_1")]
                Version::V26_1 => jump_table::V26_1,
                #[cfg(feature = "v26_2")]
                Version::V26_2 => jump_table::V26_2,
                #[cfg(feature = "v26_3")]
                Version::V26_3 => jump_table::V26_3,
                #[cfg(feature = "v26_4")]
                Version::V26_4 => jump_table::V26_4,
            },
        }
    }

    /// The modes that land a jump over `gap` columns onto a block `dy` higher after a run-up
    /// of `run` blocks, cheapest first.
    pub(crate) fn get(
        &self,
        gap: u8,
        dy: i8,
        run: u8,
    ) -> impl Iterator<Item = &'static Spec> + use<> {
        self.specs
            .iter()
            .filter(move |s| s.gap == gap && s.dy == dy && s.run == run)
    }

    /// The widest gap with any jump.
    pub(crate) fn widest(&self) -> u8 {
        self.specs.iter().map(|s| s.gap).max().unwrap_or(0)
    }

    /// The longest run-up of any jump (0: standing jumps only).
    pub(crate) fn longest_run(&self) -> u8 {
        self.specs.iter().map(|s| s.run).max().unwrap_or(0)
    }

    /// Whether some jump over `gap` onto `dy` needs a run-up of exactly `run` blocks.
    pub(crate) fn has_run(&self, gap: u8, dy: i8, run: u8) -> bool {
        self.get(gap, dy, run).next().is_some()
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

/// How to run a jump from start feet block `p` (the take-off block, or the first block of a
/// run-up `run` blocks behind it) toward (`dx`, `dz`) over `gap` columns onto a block `dy`
/// higher: the cheapest validated mode (sprinting ones only if `sprint`) whose cells are all
/// free. `class` reads the world. The planner and the controller call this with the same
/// world, so they agree on the mode.
#[allow(clippy::too_many_arguments)]
pub(crate) fn select(
    jumps: &Jumps,
    p: [i32; 3],
    dir: (i32, i32),
    gap: u8,
    dy: i8,
    run: u8,
    sprint: bool,
    mut class: impl FnMut([i32; 3]) -> Class,
) -> Option<&'static Spec> {
    jumps
        .get(gap, dy, run)
        .find(|spec| usable(spec, p, dir, sprint, &mut class))
}

/// Whether `spec` may run from start feet block `p` toward `dir`: sprinting only if
/// `sprint`, every cell free.
pub(crate) fn usable(
    spec: &Spec,
    p: [i32; 3],
    dir: (i32, i32),
    sprint: bool,
    mut class: impl FnMut([i32; 3]) -> Class,
) -> bool {
    (sprint || !spec.mode.sprint())
        && spec.cells.iter().all(|c| {
            let k = class(at(p, dir, c.along, c.side, c.up));
            if c.speed {
                !k.has(flag::SLOW)
            } else {
                cell_free(k, c.lo, c.hi)
            }
        })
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
    let goal = [f64::from(land[0]) + 0.5, f64::from(land[2]) + 0.5];
    let in_col = |p: &[f64; 3]| p[0].floor() as i32 == land[0] && p[2].floor() as i32 == land[2];
    let keys = mode.keys();
    let mut s = start;
    let mut trace = Vec::with_capacity(48);
    // Run until the jump tick.
    let mut ticks = 0u32;
    loop {
        if ticks > 40 || !P::observe(&s).on_ground {
            return None;
        }
        let leave = mode.at_once() || {
            let mut probe = s;
            P::tick(&mut probe, keys, yaw, 0.0, view);
            !P::observe(&probe).on_ground
        };
        let k = if leave {
            Keys { jump: true, ..keys }
        } else {
            keys
        };
        P::tick(&mut s, k, yaw, 0.0, view);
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
    struct Air<St> {
        trace: Vec<[f64; 3]>,
        state: St,
        landed: bool,
        fall: f32,
        ticks: u32,
    }
    let air = |n: u32| {
        let mut st = s;
        let mut tr = Vec::with_capacity(24);
        for i in 0..60u32 {
            let k = if i < n { keys } else { Keys::NONE };
            let before = P::fall_distance(&st);
            P::tick(&mut st, k, yaw, 0.0, view);
            let o = P::observe(&st);
            tr.push(o.pos);
            if P::horizontal_collision(&st) || o.pos[1] < land_y - 3.0 {
                break;
            }
            if o.on_ground {
                return Air {
                    trace: tr,
                    state: st,
                    landed: true,
                    fall: before,
                    ticks: i + 1,
                };
            }
        }
        let ticks = tr.len() as u32;
        Air {
            trace: tr,
            state: st,
            landed: false,
            fall: 0.0,
            ticks,
        }
    };
    // Keys held for the whole flight first: no later release changes anything.
    let full = air(60);
    let mut best: Option<(f64, u32)> = None;
    for n in (0..=full.ticks).rev() {
        let r = if n == full.ticks { None } else { Some(air(n)) };
        let r = r.as_ref().unwrap_or(&full);
        let Some(end) = r.trace.last() else { continue };
        let d = (end[0] - goal[0]).hypot(end[2] - goal[1]);
        let score = if r.landed && in_col(end) && (end[1] - land_y).abs() < 0.3 {
            d
        } else {
            1000.0 + d
        };
        if best.is_none_or(|(b, _)| score < b) {
            best = Some((score, n));
        }
    }
    let (score, n) = best?;
    if score >= 1000.0 {
        return None;
    }
    let run_ticks = ticks;
    let r = if n == full.ticks { full } else { air(n) };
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
        pub(crate) mode: Mode,
        pub(crate) window: [i8; 2],
        pub(crate) cost: f32,
        pub(crate) fall: f32,
        pub(crate) cells: Vec<Cell>,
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
    /// floor blocks (z = 1 ..= run; the take-off block is z = run) onto (0, 64 + dy,
    /// run + gap + 1), started at rest at offset (along, side) from the start block's centre
    /// with a yaw error.
    pub(crate) fn canonical<P: Physics>(
        gap: u8,
        dy: i8,
        run: u8,
        mode: Mode,
        (along, side, dyaw): (f64, f64, f32),
    ) -> Option<Landed> {
        let land = [0, 64 + i32::from(dy), i32::from(run) + i32::from(gap) + 1];
        let mut blocks: Vec<[i32; 3]> = (0..=i32::from(run)).map(|z| [0, 63, z]).collect();
        blocks.push([land[0], land[1] - 1, land[2]]);
        let world = Pillars {
            blocks,
            stone: stone(P::VERSION),
        };
        let view = SourceView::<P, Pillars>::new(&world);
        // Yaw 0 runs toward +z; its right-hand side is -x.
        let mut s = P::new_state([0.5 - side, 64.0, 0.5 + along], dyaw, 0.0);
        for _ in 0..3 {
            P::tick(&mut s, Keys::NONE, dyaw, 0.0, &view);
        }
        attempt::<P, Pillars>(&view, s, mode, dyaw, land)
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
        let (g, d, r, mo, w) = (m.gap, m.dy, m.run, m.mode, m.window);
        match version {
            Version::V1_8 => measure_mode::<P18>(starts, margin, g, d, r, mo, w),
            Version::V1_12 => measure_mode::<P12>(starts, margin, g, d, r, mo, w),
            Version::V1_16_5 => measure_mode::<P16>(starts, margin, g, d, r, mo, w),
            Version::V26_1 => measure_mode::<P26>(starts, margin, g, d, r, mo, w),
            Version::V26_2 => measure_mode::<P262>(starts, margin, g, d, r, mo, w),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => measure_mode::<P263>(starts, margin, g, d, r, mo, w),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => measure_mode::<P264>(starts, margin, g, d, r, mo, w),
        }
    }

    /// Whether start `st` lies in `window`.
    pub(crate) fn in_window(st: (f64, f64, f32), [lo, hi]: [i8; 2]) -> bool {
        st.0 >= f64::from(lo) * STEP - 1e-9 && st.0 <= f64::from(hi) * STEP + 1e-9
    }

    /// One mode of a jump measured from the starts in `window` (`None` when one of them
    /// does not land).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn measure_mode<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        gap: u8,
        dy: i8,
        run: u8,
        mode: Mode,
        window: [i8; 2],
    ) -> Option<Measured> {
        let mut traces = Vec::new();
        let mut fall = 0.0f32;
        let mid = nominal_along(window);
        let mut nominal = None;
        for &st in starts.iter().filter(|&&st| in_window(st, window)) {
            let r = canonical::<P>(gap, dy, run, mode, st)?;
            fall = fall.max(r.fall);
            if (st.0 - mid).abs() < 1e-9 && st.1 == 0.0 && st.2 == 0.0 {
                nominal = Some(r.ticks);
            }
            traces.push((r.trace, r.ticks));
        }
        let nominal = match nominal {
            Some(n) => n,
            None => canonical::<P>(gap, dy, run, mode, (mid, 0.0, 0.0))?.ticks,
        };
        Some(Measured {
            gap,
            dy,
            run,
            mode,
            window,
            cost: nominal as f32 + 4.0,
            fall,
            cells: sweep(&traces, gap, dy, run, margin),
        })
    }

    /// The widest window (in [`STEP`]s, at least [`MIN_WINDOW`] wide) of along values from
    /// which every start (any side offset and yaw error) lands; the whole envelope when all do.
    fn window_of<P: Physics>(
        starts: &[(f64, f64, f32)],
        gap: u8,
        dy: i8,
        run: u8,
        mode: Mode,
    ) -> Option<[i8; 2]> {
        let w = widest_window::<P>(starts, gap, dy, run, mode)?;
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
        gap: u8,
        dy: i8,
        run: u8,
        mode: Mode,
    ) -> Option<[i8; 2]> {
        let mut bad = [false; 161];
        let mut any = false;
        for &st in starts {
            let i = (st.0 / STEP).round() as i32 + 80;
            let i = usize::try_from(i).expect("start in the envelope");
            if bad[i] {
                continue;
            }
            if canonical::<P>(gap, dy, run, mode, st).is_none() {
                bad[i] = true;
                any = true;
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
        (gap, dy, run, mode): (u8, i8, u8, Mode),
    ) -> Option<[i8; 2]> {
        match version {
            Version::V1_8 => widest_window::<P18>(starts, gap, dy, run, mode),
            Version::V1_12 => widest_window::<P12>(starts, gap, dy, run, mode),
            Version::V1_16_5 => widest_window::<P16>(starts, gap, dy, run, mode),
            Version::V26_1 => widest_window::<P26>(starts, gap, dy, run, mode),
            Version::V26_2 => widest_window::<P262>(starts, gap, dy, run, mode),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => widest_window::<P263>(starts, gap, dy, run, mode),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => widest_window::<P264>(starts, gap, dy, run, mode),
        }
    }

    /// The modes of one jump (gap, dy, run), cheapest first: each from the widest window of
    /// starts that all land (`windowed`) or only from the whole envelope.
    pub(crate) fn measure_one<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        gap: u8,
        dy: i8,
        run: u8,
        windowed: bool,
    ) -> Vec<Measured> {
        let mut specs = Vec::new();
        for mode in Mode::ALL {
            // A run-up ends in a jump at the edge (jumping at once would not use it).
            if run > 0 && mode.at_once() {
                continue;
            }
            let window = if windowed {
                match window_of::<P>(starts, gap, dy, run, mode) {
                    Some(w) => w,
                    None => continue,
                }
            } else {
                FULL
            };
            if let Some(m) = measure_mode::<P>(starts, margin, gap, dy, run, mode, window) {
                specs.push(m);
            }
        }
        specs.sort_by(|a, b| a.cost.total_cmp(&b.cost).then(a.mode.cmp(&b.mode)));
        specs
    }

    /// Every jump of the table: per (gap, dy) the standing modes that land from the whole
    /// envelope; when there are none, the modes of the shortest run-up (0 ..= [`MAX_RUN`])
    /// that land from a window of starts.
    fn measure<P: Physics>(
        starts: &[(f64, f64, f32)],
        margin: f64,
        gap: u8,
        dy: i8,
    ) -> Vec<Measured> {
        let standing = measure_one::<P>(starts, margin, gap, dy, 0, false);
        if !standing.is_empty() {
            return standing;
        }
        for run in 0..=MAX_RUN {
            let specs = measure_one::<P>(starts, margin, gap, dy, run, true);
            if !specs.is_empty() {
                return specs;
            }
        }
        Vec::new()
    }

    /// Measures a version's table rows of one (gap, dy) from `starts` (the table:
    /// [`starts`]`(`[`GRID`]`)`), the swept body widened by `margin` (the table: [`MARGIN`]).
    /// The table is these rows over gaps 1 ..= [`MAX_GAP`], then [`DYS`] in order.
    pub(crate) fn rows_with(
        version: Version,
        starts: &[(f64, f64, f32)],
        margin: f64,
        gap: u8,
        dy: i8,
    ) -> Vec<Measured> {
        match version {
            Version::V1_8 => measure::<P18>(starts, margin, gap, dy),
            Version::V1_12 => measure::<P12>(starts, margin, gap, dy),
            Version::V1_16_5 => measure::<P16>(starts, margin, gap, dy),
            Version::V26_1 => measure::<P26>(starts, margin, gap, dy),
            Version::V26_2 => measure::<P262>(starts, margin, gap, dy),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => measure::<P263>(starts, margin, gap, dy),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => measure::<P264>(starts, margin, gap, dy),
        }
    }

    /// The cells the body overlaps in any trace (canonical coordinates), without the floors.
    /// Up to the landing, the body is taken [`BELOW`] deeper than it is: nothing may be
    /// close enough under it to catch it before the landing block does (the canonical terrain
    /// has nothing there). The body is widened by `margin` along the axis and upward (and
    /// downward in the air); across the axis the grid's corners already bound it.
    fn sweep(
        traces: &[(Vec<[f64; 3]>, u32)],
        gap: u8,
        dy: i8,
        run: u8,
        margin: f64,
    ) -> Vec<Cell> {
        const E: f64 = 1e-6;
        let land = i32::from(run) + i32::from(gap) + 1;
        let floors: Vec<(i32, i32, i32)> = (0..=i32::from(run))
            .map(|z| (z, 0, -1))
            .chain([(land, 0, i32::from(dy) - 1)])
            .collect();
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
            let (x0, x1) = (p[0] - 0.3 + E, p[0] + 0.3 - E);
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
    pub(crate) fn source(tables: &[(&str, &str, &[Measured])]) -> String {
        let mut s = String::from(
            "//! Generated by `GHAST_UPDATE_JUMPS=1 cargo test --release -p ghast-pathfinder \
             --all-features --lib -- --ignored jump_table`\n//! from the physics (see `jump.rs`); do not edit.\n\n\
             use super::{Cell, Mode, Spec};\n\n\
             const fn c(along: i8, side: i8, up: i8, lo: f32, hi: f32) -> Cell {\n    \
             Cell { along, side, up, lo, hi, speed: false }\n}\n\n\
             const fn v(along: i8, side: i8, up: i8) -> Cell {\n    \
             Cell { along, side, up, lo: 0.0, hi: 0.0, speed: true }\n}\n",
        );
        for &(name, feature, t) in tables {
            let _ = write!(
                s,
                "\n#[cfg(feature = \"{feature}\")]\npub(super) static {name}: &[Spec] = &[\n"
            );
            for m in t {
                let _ = write!(
                    s,
                    "    Spec {{\n        gap: {},\n        dy: {},\n        run: {},\n        \
                     mode: Mode::{:?},\n        window: {:?},\n        cost: {:?},\n        \
                     fall: {:?},\n        cells: &[\n",
                    m.gap, m.dy, m.run, m.mode, m.window, m.cost, m.fall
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
            s.push_str("];\n");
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
        // One job per (version, gap, dy), six threads.
        let work: Vec<(Version, u8, i8)> = chosen
            .iter()
            .flat_map(|&v| (1..=MAX_GAP).flat_map(move |g| DYS.map(|d| (v, g, d))))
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
                            let Some(&(v, g, d)) = work.get(i) else { break };
                            out.push((i, rows_with(v, starts, MARGIN, g, d)));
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
            // The file holds every version's table: regenerating without one would drop it.
            #[cfg(not(all(feature = "v26_3", feature = "v26_4")))]
            panic!("regenerate with --all-features (every version's table is rewritten)");
            #[cfg(all(feature = "v26_3", feature = "v26_4"))]
            {
                let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/jump_table.rs");
                let t = [
                    Version::V1_8,
                    Version::V1_12,
                    Version::V1_16_5,
                    Version::V26_1,
                    Version::V26_2,
                    Version::V26_3,
                    Version::V26_4,
                ]
                .map(table);
                let tables: [(&str, &str, &[Measured]); 7] = [
                    ("V1_8", "v1_8", &t[0]),
                    ("V1_12", "v1_12_2", &t[1]),
                    ("V1_16_5", "v1_16_5", &t[2]),
                    ("V26_1", "v26_1", &t[3]),
                    ("V26_2", "v26_2", &t[4]),
                    ("V26_3", "v26_3", &t[5]),
                    ("V26_4", "v26_4", &t[6]),
                ];
                std::fs::write(path, source(&tables)).expect("write jump_table.rs");
                return;
            }
        }
        for v in chosen.iter().copied() {
            assert_eq!(table(v), committed(v), "{v:?} table out of date");
        }
    }

    /// [`canonical`] for a version.
    fn canon(v: Version, m: &Measured, st: (f64, f64, f32)) -> Option<Landed> {
        let (g, d, r, mo) = (m.gap, m.dy, m.run, m.mode);
        match v {
            Version::V1_8 => canonical::<P18>(g, d, r, mo, st),
            Version::V1_12 => canonical::<P12>(g, d, r, mo, st),
            Version::V1_16_5 => canonical::<P16>(g, d, r, mo, st),
            Version::V26_1 => canonical::<P26>(g, d, r, mo, st),
            Version::V26_2 => canonical::<P262>(g, d, r, mo, st),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => canonical::<P263>(g, d, r, mo, st),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => canonical::<P264>(g, d, r, mo, st),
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
                    let r = canon(v, &m, st)
                        .unwrap_or_else(|| panic!("{v:?} {m:?} from {st:?} does not land"));
                    if st == (mid, 0.0, 0.0) {
                        assert_eq!(r.ticks as f32 + 4.0, m.cost, "{v:?} {m:?}");
                    }
                    assert!(r.fall <= m.fall + 1e-6);
                }
            }
        }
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
                assert!(
                    j.get(gap, dy, 0).next().is_some(),
                    "{v:?}: no jump over {gap} dy {dy}"
                );
            }
            // Refused by the physics (see `refused_jumps_report`), with any run-up.
            for (gap, dy) in [(4, 1), (5, 1), (5, 0), (5, -1), (5, -2)] {
                for run in 0..=MAX_RUN {
                    assert!(
                        j.get(gap, dy, run).next().is_none(),
                        "{v:?}: jump over {gap} dy {dy} run-up {run}"
                    );
                }
            }
            // A level jump over 4 lands only from part of the start envelope.
            assert!(j.get(4, 0, 0).all(|s| s.window != FULL));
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
        // One thread per committed jump (in its version), at most six at a time.
        let work: Vec<(Version, Measured)> = chosen_versions()
            .into_iter()
            .flat_map(|v| committed(v).into_iter().map(move |m| (v, m)))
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
                let what = format!("{v:?} gap {} dy {} run {} {:?}", m.gap, m.dy, m.run, m.mode);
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

    /// What the physics refuses: for every (gap, dy) up to gap 6 and 3 down without a jump in
    /// the committed table, how many of the table's starts the sprinting run lands at best
    /// over run-ups of 0 ..= [`MAX_RUN`] blocks (`GHAST_JUMP_VERSIONS` picks versions).
    #[test]
    #[ignore = "report: prints the refused jumps and how close they come (about a minute per version)"]
    fn refused_jumps_report() {
        let starts = starts(GRID);
        for v in chosen_versions() {
            let table = committed(v);
            let classes: Vec<(u8, i8)> = (1..=6u8)
                .flat_map(|g| [1i8, 0, -1, -2, -3].map(|d| (g, d)))
                .filter(|&(g, d)| !table.iter().any(|m| (m.gap, m.dy) == (g, d)))
                .collect();
            let lines: Vec<String> = std::thread::scope(|sc| {
                let hs: Vec<_> = classes
                    .iter()
                    .map(|&(gap, dy)| {
                        let starts = &starts;
                        sc.spawn(move || {
                            let mut line = format!("{v:?} gap {gap} dy {dy}: refused;");
                            for run in 0..=MAX_RUN {
                                let m = Measured {
                                    gap,
                                    dy,
                                    run,
                                    mode: Mode::Sprint,
                                    window: FULL,
                                    cost: 0.0,
                                    fall: 0.0,
                                    cells: Vec::new(),
                                };
                                let n = starts
                                    .iter()
                                    .filter(|&&st| canon(v, &m, st).is_some())
                                    .count();
                                let w = widest_window_with(
                                    v,
                                    starts,
                                    (gap, dy, run, Mode::Sprint),
                                )
                                .map_or(-1.0, width);
                                line.push_str(&format!(
                                    " run-up {run}: sprint lands {n}/{} starts, widest window {w:.4}",
                                    starts.len()
                                ));
                            }
                            line
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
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
