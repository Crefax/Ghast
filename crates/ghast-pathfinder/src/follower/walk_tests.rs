//! Walking while planning: plans that take many ticks (small per-tick budgets here, so the
//! runs are the same on any machine) do not keep the player standing; each test runs the
//! same course with the switch off too, which stands.

use super::sim_io::{SimIo, flat, maze};
use super::{FollowConfig, FollowError, FollowStats, FollowStatus, Follower};
use crate::physics::{P18, P26, Physics};
use crate::plan::{Config, Pathfinder, PlanError};
use crate::world::BlockSource;
use crate::{Budget, Goal};
use ghast_physics::Keys;

const STONE18: u16 = 1 << 4;

#[derive(Debug)]
struct Run {
    status: FollowStatus,
    ticks: u32,
    /// The first tick the player moved.
    first_move: Option<u32>,
    /// Ticks with the movement keys released after tick `released_from` (to the end).
    released: u32,
    stats: FollowStats,
    end: [f64; 3],
}

/// Slow planning: a few nodes and simulated ticks per game tick.
fn slow(walk: bool) -> FollowConfig {
    FollowConfig::default()
        .with_budget(Budget::nodes(40))
        .with_verify_ticks(40)
        .with_walk_while_planning(walk)
}

/// [`Follower::path_changes`] and the steps after a tick, checked against those before it:
/// other steps never come under the same number, and the steps done are steps of the path.
fn path_told(f: &Follower, (changes, steps): (u64, Vec<crate::Step>)) -> (u64, Vec<crate::Step>) {
    let Some(path) = f.path() else {
        assert_eq!(f.steps_done(), 0);
        return (changes, steps);
    };
    assert!((1..=path.steps.len()).contains(&f.steps_done()));
    if f.path_changes() == changes {
        assert_eq!(path.steps, steps, "the same number, another path");
    }
    (f.path_changes(), path.steps.clone())
}

/// Drives a follower with `cfg` to `goal`; `each` runs before every tick. Counts the
/// ticks with the keys released after tick `released_from`.
#[allow(clippy::too_many_arguments)]
fn run<P: Physics, W: BlockSource>(
    w: &W,
    feet: [f64; 3],
    pf: Config,
    cfg: FollowConfig,
    goal: Goal,
    max: u32,
    released_from: u32,
    mut each: impl FnMut(u32, &mut SimIo<'_, P, W>, &mut Follower),
) -> Run {
    let mut io = SimIo::<P, W>::new(w, feet);
    let mut f = Follower::new(Pathfinder::new(pf), cfg);
    f.goto(goal);
    let mut r = Run {
        status: FollowStatus::Moving,
        ticks: 0,
        first_move: None,
        released: 0,
        stats: FollowStats::default(),
        end: feet,
    };
    let mut prev = io.feet();
    let mut told = (0, Vec::new());
    while r.ticks < max {
        each(r.ticks, &mut io, &mut f);
        r.status = f.step(&mut io);
        r.ticks += 1;
        told = path_told(&f, told);
        if r.status != FollowStatus::Moving {
            break;
        }
        if r.ticks > released_from && io.keys == Keys::NONE {
            r.released += 1;
        }
        io.advance();
        let q = io.feet();
        let moved = (q[0] - prev[0]).hypot(q[2] - prev[2]) > 1e-3 || (q[1] - prev[1]).abs() > 1e-3;
        if moved && r.first_move.is_none() {
            r.first_move = Some(r.ticks);
        }
        prev = q;
    }
    r.stats = f.stats();
    r.end = io.feet();
    r
}

fn block(p: [f64; 3]) -> [i32; 3] {
    Pathfinder::start_block(p)
}

/// A stone floor at y = 63 over chunks -r..=r of a 26.1 world.
fn flat26(r: i32) -> ghast_physics::modern::MemoryWorld26 {
    let mut w = ghast_physics::modern::memory_world_26_1();
    w.load_chunks(-r, -r, r, r);
    let stone = ghast_data::v26_1::Block::STONE.default_state().id();
    w.fill_raw(
        [-16 * r, 63, -16 * r],
        [16 * r + 15, 63, 16 * r + 15],
        stone,
    );
    w
}

/// A long plan (many ticks of search and check): the player starts walking within a few
/// ticks instead of standing until the whole plan is ready, and arrives sooner.
#[test]
fn long_plans_start_walking_at_once() {
    fn course<P: Physics, W: BlockSource>(w: &W) {
        let (from, goal) = ([-60.5, 64.0, 0.5], Goal::Block([70, 64, 5]));
        let go = |walk| {
            run::<P, W>(
                w,
                from,
                Config::default(),
                slow(walk),
                goal.clone(),
                4000,
                0,
                |_, _, _| {},
            )
        };
        let (on, off) = (go(true), go(false));
        assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
        assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
        assert!(off.first_move.unwrap() > 10, "{off:?}");
        assert!(on.first_move.unwrap() <= 3, "{on:?}");
        assert!(on.ticks + 10 < off.ticks, "on {on:?}\noff {off:?}");
        assert_eq!((on.stats.plans, on.stats.replans), (1, 0), "{on:?}");
    }
    course::<P18, _>(&flat(4));
    course::<P26, _>(&flat26(4));
}

/// A maze. Found in one tick and checked over many, the path's checked part is walked
/// meanwhile: it arrives sooner. Found over many ticks, the walk follows the way the search
/// expects, which in a maze may be a dead end the search leaves later: the finished path is
/// then joined by a small search, and the run is about as long as standing (not longer
/// than 2 %) but hardly stands.
#[test]
fn mazes_are_walked_while_planning() {
    let n = 15;
    let mut w = flat(4);
    maze(&mut w, (-n, -n), n, 2, 9);
    let from = [f64::from(-n - 3) + 0.5, 64.0, f64::from(-n + 1) + 0.5];
    let goal = Goal::Block([n + 2, 64, n - 2]);
    let go = |cfg: FollowConfig, walk| {
        run::<P18, _>(
            &w,
            from,
            Config::default(),
            cfg.with_walk_while_planning(walk),
            goal.clone(),
            20_000,
            0,
            |_, _, _| {},
        )
    };
    let checked = FollowConfig::default()
        .with_budget(Budget::nodes(2000))
        .with_verify_ticks(40);
    let (on, off) = (go(checked.clone(), true), go(checked, false));
    for r in [&on, &off] {
        assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
    }
    assert!(off.first_move.unwrap() > 4, "{off:?}");
    assert!(on.first_move.unwrap() <= 2, "{on:?}");
    assert!(on.ticks + 3 < off.ticks, "on {on:?}\noff {off:?}");
    let (on, off) = (go(slow(true), true), go(slow(false), false));
    for r in [&on, &off] {
        assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
    }
    assert!(on.first_move.unwrap() <= 3, "{on:?}");
    assert!(
        on.ticks <= off.ticks + off.ticks / 50,
        "on {on:?}\noff {off:?}"
    );
    assert!(
        on.stats.standing_ticks * 4 < off.stats.standing_ticks,
        "on {on:?}\noff {off:?}"
    );
}

/// A node budget smaller than the way: one partial path after another. The next leg is
/// planned from a leg's end while the player walks its last moves: no stop at leg ends.
#[test]
fn partial_legs_run_on() {
    let w = flat(4);
    let pf = Config::default().with_max_nodes(40);
    let go = |walk| {
        run::<P18, _>(
            &w,
            [-60.5, 64.0, 0.5],
            pf.clone(),
            slow(walk),
            Goal::Block([70, 64, 0]),
            4000,
            0,
            |_, _, _| {},
        )
    };
    let (on, off) = (go(true), go(false));
    assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
    assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
    assert!(off.stats.partial_paths >= 2, "{off:?}");
    assert!(on.stats.partial_paths >= 2, "{on:?}");
    assert!(
        on.stats.standing_ticks * 4 < off.stats.standing_ticks,
        "on {on:?}\noff {off:?}"
    );
    assert!(on.ticks < off.ticks, "on {on:?}\noff {off:?}");
}

/// A moving goal: `retarget` keeps the player walking while the new goal is planned;
/// `goto` stops it for the first slices of the plan.
#[test]
fn retarget_keeps_walking() {
    let w = flat(4);
    let go = |retarget: bool| {
        run::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Config::default(),
            slow(true),
            Goal::Block([40, 64, 0]),
            4000,
            30,
            |t, _, f| {
                if t == 30 {
                    let g = Goal::Block([45, 64, 12]);
                    if retarget {
                        f.retarget(g);
                    } else {
                        f.goto(g);
                    }
                }
            },
        )
    };
    let (on, off) = (go(true), go(false));
    assert_eq!(on.status, FollowStatus::Arrived, "{on:?}");
    assert_eq!(block(on.end), [45, 64, 12], "{on:?}");
    assert_eq!(off.status, FollowStatus::Arrived, "{off:?}");
    assert_eq!(on.stats.standing_ticks, 0, "on {on:?}\noff {off:?}");
    assert!(off.stats.standing_ticks >= 1, "on {on:?}\noff {off:?}");
}

/// A wall appears across the way: the replan runs while the player finishes its move
/// and goes on round the wall with less standing still.
#[test]
fn change_ahead_replans_on_the_move() {
    let w = flat(4);
    let go = |walk| {
        run::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Config::default(),
            slow(walk),
            Goal::Block([30, 64, 0]),
            4000,
            40,
            |t, io, _| {
                if t == 40 {
                    for z in -8..=8 {
                        for y in 64..=65 {
                            io.world.set.insert([15, y, z], STONE18.into());
                        }
                    }
                }
            },
        )
    };
    let (on, off) = (go(true), go(false));
    for r in [&on, &off] {
        assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
        assert_eq!(r.stats.world_replans, 1, "{r:?}");
    }
    assert!(
        on.stats.standing_ticks * 2 < off.stats.standing_ticks,
        "on {on:?}\noff {off:?}"
    );
    assert!(on.released < off.released, "on {on:?}\noff {off:?}");
}

/// An unreachable goal (sealed in) on a large world: the player walks toward the closest
/// place while the search floods the world, instead of standing until it gives up. A search
/// that ends early (`AllOf`: a kind of goal none does for) takes it to the same place.
#[test]
fn unreachable_goal_walks_meanwhile() {
    let mut w = flat(6);
    w.fill_raw([48, 64, -2], [52, 68, 2], STONE18);
    w.fill_raw([50, 64, 0], [50, 65, 0], 0);
    let go = |walk, goal| {
        let cfg = FollowConfig::default()
            .with_budget(Budget::nodes(2000))
            .with_walk_while_planning(walk);
        run::<P18, _>(
            &w,
            [0.5, 64.0, 0.5],
            Config::default(),
            cfg,
            goal,
            4000,
            0,
            |_, _, _| {},
        )
    };
    let block = Goal::Block([50, 64, 0]);
    let slow = Goal::AllOf(vec![block.clone()]);
    let (on, off) = (go(true, slow.clone()), go(false, slow));
    let early = go(false, block);
    for r in [&on, &off, &early] {
        assert_eq!(
            r.status,
            FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
            "{r:?}"
        );
        assert_eq!(r.stats.plans, 1, "{r:?}");
        assert_eq!(
            Pathfinder::start_block(r.end),
            Pathfinder::start_block(off.end),
            "{r:?}"
        );
    }
    assert!(off.first_move.unwrap() > 20, "{off:?}");
    assert!(on.first_move.unwrap() <= 3, "{on:?}");
    assert!(on.ticks < off.ticks, "on {on:?}\noff {off:?}");
    assert!(
        early.stats.expanded * 4 < off.stats.expanded,
        "early {early:?}\noff {off:?}"
    );
}

/// A trench to jump on the way: while the plan is not final the player walks only plain
/// moves, so it never jumps (or stands past the take-off) before the plan with the jump
/// is checked from the live player.
#[test]
fn no_gap_jump_before_the_plan_is_final() {
    let mut w = flat(4);
    // Walls 1..=8 apart: a corridor along +X, a 2-wide trench at x = 20..=21.
    w.fill_raw([-8, 64, -2], [40, 66, -2], STONE18);
    w.fill_raw([-8, 64, 2], [40, 66, 2], STONE18);
    w.fill_raw([20, 59, -1], [21, 63, 1], 0);
    let mut planning_past = 0;
    let r = run::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        Config::default(),
        slow(true),
        Goal::Block([35, 64, 0]),
        4000,
        0,
        |_, io, f| {
            if f.is_planning() && io.feet()[0] > 19.7 {
                planning_past += 1;
            }
        },
    );
    assert_eq!(r.status, FollowStatus::Arrived, "{r:?}");
    assert_eq!(planning_past, 0, "{r:?}");
    assert!(r.first_move.unwrap() <= 3, "{r:?}");
    assert!(r.end[1] >= 64.0, "{r:?}");
}
