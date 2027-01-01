//! Follower cases from a review: planned dives into deep water, escapes that plan over
//! several ticks, block changes ahead of dig / gate moves, an idle follower's memory.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower, Io};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    water: u16,
    lava: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    water: 9 << 4,
    lava: 11 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        water: id("water"),
        lava: id("lava"),
    }
}

/// A `fill_raw` of a world.
type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

/// Runs `f` on a 1.8.9 and a 26.4 world (chunks -2..=2), each filled by `build`.
fn both(
    build: impl Fn(Ids, Fill<'_>),
    f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version),
    f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version),
) {
    both_r(2, build, f18, f26);
}

/// [`both`] with chunks -r..=r.
fn both_r(
    r: i32,
    build: impl Fn(Ids, Fill<'_>),
    mut f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version),
    mut f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version),
) {
    let mut w = super::sim_io::flat(r);
    build(IDS_1_8, &mut |a, b, r| w.fill_raw(a, b, r));
    f18(&w, Version::V1_8);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-r, -r, r, r);
    build(ids_26_4(), &mut |a, b, r| m.fill_raw(a, b, r));
    f26(&m, Version::V26_4);
}

/// Steps the follower to the end (at most `max` ticks); the status, the ticks and whether
/// the player ever touched lava or a hazard block.
fn run<P: Physics, W: BlockSource>(
    io: &mut SimIo<'_, P, W>,
    f: &mut Follower,
    version: Version,
    max: u32,
) -> (FollowStatus, u32) {
    let mut status = FollowStatus::Moving;
    let mut ticks = 0;
    while ticks < max {
        status = f.step(io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        ticks += 1;
    }
    let _ = version;
    (status, ticks)
}

/// A stone floor (y 60-63), a 1x1 tower at the origin up to y 69 (feet 70), a 2-deep pool
/// (water y 62-63) of `size` x `size` blocks east of it. The only way down is the 7-block
/// dive into the pool: a planned fall deeper than `max_fall`, which the fall guard must
/// let the player finish with the keys held (steering into the pool).
fn dive(size: i32) -> impl Fn(Ids, Fill<'_>) {
    move |ids, fill| {
        fill([-32, 60, -32], [31, 63, 31], ids.stone);
        fill([0, 64, 0], [0, 69, 0], ids.stone);
        fill([1, 62, 0], [size, 63, size - 1], ids.water);
    }
}

fn dive_run<P: Physics, W: BlockSource>(w: &W, version: Version, size: i32) {
    let name = format!("{version:?} pool {size}");
    let goal = Goal::Block([8, 64, 0]);
    let feet = [0.5, 70.0, 0.5];
    let from = Pathfinder::start_block_in(version, w, feet);
    let path = Pathfinder::new(Config::default())
        .plan(version, w, from, &goal)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    eprintln!(
        "{name}: {:?}",
        path.steps
            .iter()
            .map(|s| (s.pos, s.kind))
            .collect::<Vec<_>>()
    );
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal);
    let mut io = SimIo::<P, W>::new(w, feet);
    let (status, ticks) = run(&mut io, &mut f, version, 1500);
    eprintln!(
        "{name}: {status:?} in {ticks} ticks {:?} hurts {}",
        f.stats(),
        io.hurts
    );
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
    assert_eq!(f.stats().replans, 0, "{name}: {:?}", f.stats());
    assert_eq!(io.hurts, 0, "{name}");
}

#[test]
fn planned_dive_into_deep_water() {
    for size in [2, 3] {
        both(
            dive(size),
            |w, v| dive_run::<P18, _>(w, v, size),
            |w, v| dive_run::<P264, _>(w, v, size),
        );
    }
}

/// A 7x7 lava pool (1 deep, floor y 62) at the origin of a stone floor (y 63), the player
/// in its middle: three cells of lava to wade through to the shore.
fn lava_pool(ids: Ids, fill: Fill<'_>) {
    fill([-32, 63, -32], [31, 63, 31], ids.stone);
    fill([-3, 62, -3], [3, 62, 3], ids.stone);
    fill([-3, 63, -3], [3, 63, 3], ids.lava);
}

/// From the middle of [`lava_pool`] to a far goal with a small node budget, so the plan
/// takes several ticks (the watch re-checks the whole path after it): out of the lava
/// soon, never back in, without world replans.
fn escape_slowly<P: Physics, W: BlockSource>(w: &W, version: Version, walk: bool) {
    let name = format!("{version:?} walk {walk}");
    let cfg = FollowConfig::default()
        .with_budget(crate::Budget::nodes(40))
        .with_walk_while_planning(walk);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block([28, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 63.0, 0.5]);
    let t = crate::class::table(version);
    let (mut status, mut ticks, mut out_at) = (FollowStatus::Moving, 0u32, None);
    while ticks < 3000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        ticks += 1;
        let inside = super::touches_hazard(t, w, io.feet());
        match out_at {
            None if !inside => out_at = Some(ticks),
            Some(_) => assert!(!inside, "{name}: back in a hazard at tick {ticks}"),
            None => {}
        }
    }
    eprintln!(
        "{name}: {status:?} in {ticks} ticks, out at {out_at:?}, {:?}",
        f.stats()
    );
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert!(
        out_at.is_some_and(|t| t <= 100),
        "{name}: out at {out_at:?}"
    );
    assert_eq!(f.stats().world_replans, 0, "{name}: {:?}", f.stats());
    assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
}

#[test]
fn escape_planned_over_several_ticks() {
    for walk in [false, true] {
        both(
            lava_pool,
            |w, v| escape_slowly::<P18, _>(w, v, walk),
            |w, v| escape_slowly::<P264, _>(w, v, walk),
        );
    }
}

/// A wall across the way at x = 3 with a closed gate (1.8.9) at z = 0, or a stone block
/// to dig (`dig`); the goal 9 east. While the controller opens the gate (or digs), a block
/// appears on the way ahead (x 6, z 0, two high; the way round it stays open): the
/// follower plans again from where the player is, not from the gate's (still closed)
/// cell, and arrives.
fn work_then_change<P: Physics, W: BlockSource>(w: &W, version: Version, stone: u32) {
    let name = format!("{version:?}");
    let mut f = Follower::new(
        Pathfinder::new(Config::default().with_dig(Some(crate::DigCost::default()))),
        FollowConfig::default(),
    );
    f.goto(Goal::Block([12, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let (mut status, mut changed) = (FollowStatus::Moving, false);
    for _ in 0..1500 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        let working = f
            .ctrl()
            .is_some_and(|c| c.progress() == crate::control::Progress::Working);
        if working && !changed {
            changed = true;
            io.world.set.insert([6, 64, 0], stone);
            io.world.set.insert([6, 65, 0], stone);
        }
        io.advance();
    }
    eprintln!("{name}: {status:?} {:?} {:?}", io.feet(), f.stats());
    assert!(changed, "{name}: never worked");
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
}

/// Standing in a nether portal at the origin with a strip of lava right beside it
/// (x 1, z -10..=10, on the floor) between it and the goal 6 east: the way out of the
/// portal goes round the lava, not through it.
fn portal_beside_lava<P: Physics, W: BlockSource>(w: &W, version: Version) {
    let name = format!("{version:?}");
    let t = crate::class::table(version);
    let lava = |p: [i32; 3]| {
        (p[1]..=p[1] + 1).any(|y| {
            super::body::class_at(t, w, [p[0], y, p[2]])
                .is_some_and(|c| c.has(crate::class::flag::LAVA))
        })
    };
    let goal = Goal::Block([6, 64, 0]);
    let feet = [0.5, 64.0, 0.5];
    let from = Pathfinder::start_block_in(version, w, feet);
    let path = Pathfinder::new(Config::default())
        .plan(version, w, from, &goal)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let cells: Vec<_> = path.steps.iter().map(|s| s.pos).collect();
    assert!(
        !cells.iter().any(|&p| lava(p)),
        "{name}: through the lava: {cells:?}"
    );
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal);
    let mut io = SimIo::<P, W>::new(w, feet);
    let (mut status, mut burnt) = (FollowStatus::Moving, 0);
    for _ in 0..1500 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        let p = io.feet();
        let fb = Pathfinder::start_block(p);
        if lava(fb) || super::touches_hazard(t, w, p) && fb[0] >= 1 {
            burnt += 1;
        }
    }
    eprintln!("{name}: {status:?} {:?} {:?}", io.feet(), f.stats());
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    assert_eq!(burnt, 0, "{name}: ticks in the lava");
}

#[test]
fn escape_does_not_open_other_hazards() {
    let portal18 = 90 << 4 | 1;
    let portal26 = ghast_data::v26_4::BlockState::parse("nether_portal[axis=x]")
        .unwrap()
        .id();
    both(
        |ids, fill| {
            fill([-32, 63, -32], [31, 63, 31], ids.stone);
            let portal = if ids.stone == IDS_1_8.stone {
                portal18
            } else {
                portal26
            };
            fill([0, 64, 0], [0, 65, 0], portal);
            fill([1, 64, -10], [1, 64, 10], ids.lava);
        },
        portal_beside_lava::<P18, _>,
        portal_beside_lava::<P264, _>,
    );
}

/// A corridor along +x (floor y 63, walls at z -2 and 2) with a `gap`-wide gap over lava
/// from x = 10; the goal on the far side.
fn gap_course(gap: i32) -> impl Fn(Ids, Fill<'_>) {
    lower_gap_course(gap, 0)
}

/// [`gap_course`] with the floor past the gap `drop` blocks lower (goal at y 64 - drop).
fn lower_gap_course(gap: i32, drop: i32) -> impl Fn(Ids, Fill<'_>) {
    move |ids, fill| {
        fill([-32, 63, -32], [31, 63, 31], 0);
        fill([-8, 63, -3], [30, 63, 3], ids.stone);
        fill([-8, 56, -2], [30, 67, -2], ids.stone);
        fill([-8, 56, 2], [30, 67, 2], ids.stone);
        fill([10, 55, -1], [30, 63, 1], 0);
        fill([10 + gap, 63 - drop, -1], [30, 63 - drop, 1], ids.stone);
        fill([10, 55, -1], [9 + gap, 55, 1], ids.lava);
    }
}

/// Follows the gap course without the simulated check and calls `goto(call)` on the `nth`
/// tick on the ground of the gap jump under way (its run-up; 0 = never); the plans after
/// the call get a small node budget. The status, the run-up ticks seen, whether the
/// player touched lava, its hurts.
fn run_up_goto<P: Physics, W: BlockSource>(
    w: &W,
    version: Version,
    nth: u32,
    call: &Goal,
) -> (FollowStatus, u32, bool, u32) {
    let goal = Goal::Block([20, 64, 0]);
    let t = crate::class::table(version);
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let cfg = FollowConfig::default().with_verify(false);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg.clone());
    f.goto(goal.clone());
    if nth > 0 {
        // The plan after the call takes a few ticks.
        f.cfg = cfg.with_budget(crate::Budget::nodes(6));
    }
    let (mut status, mut ground, mut lava) = (FollowStatus::Moving, 0, false);
    for _ in 0..1500 {
        let jumping = f.ctrl().is_some_and(|c| {
            let s = &c.path().steps;
            matches!(
                s.get(c.reached() + 1).map(|s| s.kind),
                Some(crate::MoveKind::Parkour { .. })
            )
        });
        if jumping && io.observation().on_ground && f.plan.stage.is_none() {
            ground += 1;
            if ground == nth {
                f.goto(call.clone());
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        lava |= super::touches_hazard(t, w, io.feet());
    }
    (status, ground, lava, io.hurts)
}

fn run_up<P: Physics, W: BlockSource>(w: &W, version: Version, gap: i32) {
    let name = format!("{version:?} gap {gap}");
    let same = Goal::Block([20, 64, 0]);
    let (status, ground, lava, hurts) = run_up_goto::<P, W>(w, version, 0, &same);
    assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
    assert!(!lava && hurts == 0, "{name}: hurt without a call");
    eprintln!("{name}: {ground} ticks on the ground");
    let mut failed = Vec::new();
    let landing = Goal::Block([10 + gap, 64, 0]);
    let back = Goal::Block([0, 64, 0]);
    let past = Goal::Block([12 + gap, 64, 0]);
    for call in [same, landing, back, past] {
        for nth in 1..=ground {
            let (status, _, lava, hurts) = run_up_goto::<P, W>(w, version, nth, &call);
            if status != FollowStatus::Arrived || lava || hurts > 0 {
                failed.push(format!(
                    "{call:?} {nth}/{ground}: {status:?} lava {lava} hurts {hurts}"
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{name}: {failed:#?}");
}

/// Follows [`lower_gap_course`] and calls `goto` (the same goal) on the `nth` tick in the
/// air of the gap jump (0 = never); the plan from the landing then takes a few ticks. The
/// status, the ticks, the air ticks seen, the replans and whether a move was banned.
fn air_goto<P: Physics, W: BlockSource>(
    w: &W,
    nth: u32,
    drop: i32,
) -> (FollowStatus, u32, u32, u32, bool) {
    let goal = Goal::Block([20, 64 - drop, 0]);
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal.clone());
    let (mut status, mut ticks, mut air) = (FollowStatus::Moving, 0, 0);
    while ticks < 1500 {
        let o = io.observation();
        if !o.on_ground && o.pos[0] > 9.0 && o.pos[1] > 62.0 - f64::from(drop) {
            air += 1;
            if air == nth {
                f.goto(goal.clone());
                // The plan from the landing takes a few ticks.
                f.cfg = f.cfg.clone().with_budget(crate::Budget::nodes(1));
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        ticks += 1;
    }
    (
        status,
        ticks,
        air,
        f.stats().replans,
        !f.trip.banned.is_empty(),
    )
}

fn air_gotos<P: Physics, W: BlockSource>(w: &W, version: Version, gap: i32, drop: i32) {
    let name = format!("{version:?} gap {gap} drop {drop}");
    let (status, base, air, _, _) = air_goto::<P, W>(w, 0, drop);
    assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
    let mut failed = Vec::new();
    for nth in 1..=air {
        let (status, ticks, _, replans, banned) = air_goto::<P, W>(w, nth, drop);
        if status != FollowStatus::Arrived || replans > 0 || banned || ticks > base + 20 {
            failed.push(format!(
                "{nth}/{air}: {status:?} in {ticks} (base {base}) replans {replans} \
                 banned {banned}"
            ));
        }
    }
    assert!(failed.is_empty(), "{name}: {failed:#?}");
}

#[test]
fn goto_in_the_air_of_a_gap_jump() {
    for (gap, drop) in [
        (1, 0),
        (1, 1),
        (1, 2),
        (2, 0),
        (3, 0),
        (4, 0),
        (2, 1),
        (2, 2),
        (3, 1),
        (3, 2),
        (4, 2),
    ] {
        both(
            lower_gap_course(gap, drop),
            |w, v| air_gotos::<P18, _>(w, v, gap, drop),
            |w, v| air_gotos::<P264, _>(w, v, gap, drop),
        );
    }
}

/// A goal sealed in stone right under the start on a flat world of chunks -5..=5: one
/// large search ends the goal (no path) with nothing to walk. The follower, still ticked
/// while idle, frees that search over the next ticks instead of keeping it until the next
/// goal walks.
fn idle_after_unreachable<P: Physics, W: BlockSource>(w: &W, version: Version) {
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    // (`AllOf`: a kind of goal no search ends early for.)
    let goal = Goal::AllOf(vec![Goal::Block([0, 60, 0])]);
    let d = super::sim_io::drive_io(&mut io, &mut f, goal, 20_000);
    assert_eq!(
        d.status,
        FollowStatus::Failed(super::FollowError::Plan(crate::PlanError::NoPath)),
        "{version:?}: {d:?}"
    );
    assert!(
        f.stats().expanded >= super::planning::SPENT_NODES as u64,
        "{:?}",
        f.stats()
    );
    assert!(
        f.spent.is_some(),
        "{version:?}: no large search left to free"
    );
    for _ in 0..100 {
        f.step(&mut io);
        io.advance();
    }
    assert!(
        f.spent.is_none(),
        "{version:?}: the last search is still held"
    );
}

#[test]
fn idle_follower_frees_its_last_search() {
    both_r(
        5,
        |ids, fill| {
            fill([-80, 63, -80], [95, 63, 95], ids.stone);
            fill([-1, 58, -1], [1, 62, 1], ids.stone);
            fill([0, 60, 0], [0, 61, 0], 0);
        },
        idle_after_unreachable::<P18, _>,
        idle_after_unreachable::<P264, _>,
    );
}

/// A lake 7 deep across the way (x 3..=25), the goal past it, a slow search (a small node
/// budget): the legs walked while planning stop on a floor, not out in the water where the
/// player would sink while it waits. Returns the ticks the player waited released in water
/// deeper than its body and the follower's replans.
fn lake<P: Physics, W: BlockSource>(w: &W, version: Version) -> (u32, u32) {
    let name = format!("{version:?}");
    let cfg = FollowConfig::default().with_budget(crate::Budget::nodes(30));
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block([30, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let t = crate::class::table(version);
    let (mut status, mut wet_waits) = (FollowStatus::Moving, 0);
    for _ in 0..3000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        let p = Pathfinder::start_block(io.feet());
        let deep = (p[1] - 1..=p[1] + 1).all(|y| {
            super::body::class_at(t, w, [p[0], y, p[2]])
                .is_some_and(|c| c.has(crate::class::flag::WATER))
        });
        if deep && io.keys == ghast_physics::Keys::NONE {
            wet_waits += 1;
        }
        io.advance();
    }
    eprintln!(
        "{name}: {status:?} {:?} waited in deep water {wet_waits}",
        f.stats()
    );
    assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    (wet_waits, f.stats().replans)
}

#[test]
fn legs_walked_while_planning_end_on_a_floor() {
    let check = |v: Version, r: (u32, u32)| assert_eq!(r, (0, 0), "{v:?}: waits, replans");
    both_r(
        3,
        |ids, fill| {
            fill([-48, 56, -48], [47, 63, 47], ids.stone);
            fill([3, 57, -20], [25, 63, 20], ids.water);
        },
        |w, v| check(v, lake::<P18, _>(w, v)),
        |w, v| check(v, lake::<P264, _>(w, v)),
    );
}

/// Walking while a slow plan runs (legs adopted every few ticks) beside a lava strip
/// (z 1..=4, lava on the floor's level), a push into the lava on tick `push`: the guard
/// stops the leg (a hazard counted) whatever tick the contact falls on. The hazards
/// counted, the ticks in lava, the status.
fn pushed_into_lava<P: Physics, W: BlockSource>(
    w: &W,
    version: Version,
    push: u32,
) -> (u32, u32, FollowStatus) {
    let cfg = FollowConfig::default().with_budget(crate::Budget::nodes(3));
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block([30, 64, 0]));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    io.push_at = vec![(push, [0.0, 0.2, 0.45])];
    let t = crate::class::table(version);
    let (mut status, mut lava) = (FollowStatus::Moving, 0);
    for _ in 0..2000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        if super::touches_hazard(t, w, io.feet()) {
            lava += 1;
        }
    }
    (f.stats().hazards, lava, status)
}

fn pushes<P: Physics, W: BlockSource>(w: &W, version: Version) {
    let mut failed = Vec::new();
    for push in 2..100 {
        let (hazards, lava, status) = pushed_into_lava::<P, W>(w, version, push);
        if lava > 0 && (hazards == 0 || lava > 150) || status != FollowStatus::Arrived {
            failed.push(format!(
                "push {push}: hazards {hazards} lava {lava} {status:?}"
            ));
        }
    }
    assert!(failed.is_empty(), "{version:?}: {failed:#?}");
}

#[test]
fn lava_contact_on_any_tick_of_a_slow_plan() {
    both(
        |ids, fill| {
            fill([-32, 63, -32], [31, 63, 31], ids.stone);
            fill([-2, 62, 1], [31, 62, 4], ids.stone);
            fill([-2, 63, 1], [31, 63, 4], ids.lava);
        },
        pushes::<P18, _>,
        pushes::<P264, _>,
    );
}

/// A time budget no larger than the follower's own reserve (walking while planning on and
/// off): the plan still makes progress each tick and the player arrives.
fn tiny_time_budget<P: Physics, W: BlockSource>(w: &W, version: Version) {
    for walk in [true, false] {
        let budget = crate::Budget::nodes(2000).with_time(std::time::Duration::from_micros(100));
        let cfg = FollowConfig::default()
            .with_budget(budget)
            .with_walk_while_planning(walk);
        let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
        let d = super::sim_io::drive_io(
            &mut SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]),
            &mut f,
            Goal::Block([12, 64, 3]),
            600,
        );
        assert_eq!(
            d.status,
            FollowStatus::Arrived,
            "{version:?} walk {walk}: {d:?}"
        );
    }
}

#[test]
fn plans_with_a_tiny_time_budget() {
    both(
        |ids, fill| fill([-32, 63, -32], [31, 63, 31], ids.stone),
        tiny_time_budget::<P18, _>,
        tiny_time_budget::<P264, _>,
    );
}

#[test]
fn goto_during_a_run_up_without_verify() {
    for gap in [3, 4] {
        both(
            gap_course(gap),
            |w, v| run_up::<P18, _>(w, v, gap),
            |w, v| run_up::<P264, _>(w, v, gap),
        );
    }
}

#[test]
fn change_ahead_while_working() {
    // A closed fence gate (1.8.9 raw: facing east, closed).
    let gate18 = 107 << 4 | 3;
    let gate26 = ghast_data::v26_4::BlockState::parse("oak_fence_gate[facing=east,open=false]")
        .unwrap()
        .id();
    for dig in [false, true] {
        both(
            |ids, fill| {
                fill([-32, 63, -32], [31, 63, 31], ids.stone);
                fill([3, 64, -32], [3, 65, 31], ids.stone);
                if !dig {
                    let gate = if ids.stone == IDS_1_8.stone {
                        gate18
                    } else {
                        gate26
                    };
                    fill([3, 64, 0], [3, 64, 0], gate);
                    fill([3, 65, 0], [3, 65, 0], 0);
                }
            },
            |w, v| work_then_change::<P18, _>(w, v, u32::from(IDS_1_8.stone)),
            |w, v| work_then_change::<P264, _>(w, v, u32::from(ids_26_4().stone)),
        );
    }
}

/// A plain walk with digging and placing on; a wall appears on the way, or its floor goes: the
/// follower plans again at once (digs through, or fills the hole), nothing counts as a failure.
fn change_that_work_would_mend<P: Physics, W: BlockSource>(w: &W, version: Version, stone: u32) {
    let cfg = || {
        Config::default()
            .with_dig(Some(crate::DigCost::default()))
            .with_parkour(false)
    };
    let mut bad = Vec::new();
    for (name, cfg, change, floor) in [
        ("a wall", cfg(), vec![[8, 64, 0], [8, 65, 0]], stone),
        (
            "a wall, placing",
            cfg().with_place(Some(5.0)),
            vec![[8, 64, 0], [8, 65, 0]],
            stone,
        ),
        (
            "no floor",
            cfg().with_place(Some(5.0)),
            vec![[8, 63, 0], [8, 62, 0]],
            0,
        ),
        // The moves after it still hold: no more way on than before, or a jump-up whose end is
        // free.
        (
            "a wall at the end",
            cfg(),
            vec![[14, 65, 0], [14, 66, 0]],
            stone,
        ),
        ("no headroom for the jump", cfg(), vec![[11, 66, 0]], stone),
    ] {
        for at in [2, 15, 20] {
            let name = format!("{version:?} {name} at tick {at}");
            let mut f = Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
            f.goto(Goal::Block([14, 65, 0]));
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            let mut status = FollowStatus::Moving;
            while status == FollowStatus::Moving && io.ticks < 600 {
                if io.ticks == at {
                    io.world.set.extend(change.iter().map(|&p| (p, floor)));
                }
                status = f.step(&mut io);
                io.advance();
            }
            let s = f.stats();
            if status != FollowStatus::Arrived || (s.replans, s.world_replans) != (0, 1) {
                bad.push(format!("{name}: {status:?} tick {}, {s:?}", io.ticks));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_change_that_digging_or_placing_would_mend() {
    // A passage one block wide, one block up from x 12 on.
    both(
        |ids, fill| {
            fill([-32, 60, -32], [31, 69, 31], ids.stone);
            fill([-1, 64, 0], [11, 65, 0], 0);
            fill([11, 65, 0], [16, 66, 0], 0);
        },
        |w, v| change_that_work_would_mend::<P18, _>(w, v, u32::from(IDS_1_8.stone)),
        |w, v| change_that_work_would_mend::<P264, _>(w, v, u32::from(ids_26_4().stone)),
    );
}
