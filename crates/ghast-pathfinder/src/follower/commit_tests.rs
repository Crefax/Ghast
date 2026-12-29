//! A new goal set while a move is under way that cannot be broken off (a gap jump, a deep
//! drop, a jump up, any tick in the air) finishes that move first: the player never drops
//! into the gap or drifts off the landing with its keys released.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder, PlanError};
use crate::world::BlockSource;
use crate::{Goal, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    lava: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    lava: 11 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        lava: id("lava"),
    }
}

/// The courses, in a corridor along +x (floor y = 63, walls at z = -2 and 2), the move of
/// interest out of x = 9.
#[derive(Clone, Copy, Debug)]
enum Course {
    /// A gap this wide over lava (9 deep).
    Gap(i32),
    /// A 3-block drop onto x = 10, a pit soon after it (x 12-13, lava 4 deep), the floor
    /// on from x = 14.
    Drop,
    /// A jump up one block, onto x = 10.
    JumpUp,
}

fn build(course: Course, ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
    fill([-8, 63, -3], [40, 63, 3], ids.stone);
    fill([-8, 56, -2], [40, 67, -2], ids.stone);
    fill([-8, 56, 2], [40, 67, 2], ids.stone);
    match course {
        Course::Gap(g) => {
            fill([10, 55, -1], [9 + g, 63, 1], 0);
            fill([10, 55, -1], [9 + g, 55, 1], ids.lava);
        }
        Course::Drop => {
            fill([10, 60, -1], [40, 63, 1], 0);
            fill([10, 60, -1], [40, 60, 1], ids.stone);
            fill([12, 56, -1], [13, 60, 1], 0);
            fill([12, 56, -1], [13, 56, 1], ids.lava);
        }
        Course::JumpUp => fill([10, 64, -1], [40, 64, 1], ids.stone),
    }
}

fn goal(course: Course) -> Goal {
    match course {
        Course::Gap(_) => Goal::Block([25, 64, 0]),
        Course::Drop => Goal::Block([25, 61, 0]),
        Course::JumpUp => Goal::Block([25, 65, 0]),
    }
}

/// The far end of the move of interest along x (the player is in the air for it while
/// 8.5 < x < this).
fn end_x(course: Course) -> f64 {
    match course {
        Course::Gap(g) => 10.0 + f64::from(g),
        Course::Drop | Course::JumpUp => 10.7,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    None,
    Goto,
    Retarget,
}

/// Follows `course` and calls `call` (to the same goal) on the `nth` tick in the air of
/// the move of interest (1 = first). Returns the status, whether the call was made, the
/// ticks in the air of that move, whether the player touched lava and its hurts.
fn follow<P: Physics, W: BlockSource>(
    w: &W,
    course: Course,
    call: Call,
    nth: u32,
) -> (FollowStatus, bool, u32, bool, u32) {
    let goal = goal(course);
    let t = crate::class::table(P::VERSION);
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal.clone());
    let (mut status, mut air, mut called, mut lava) = (FollowStatus::Moving, 0, false, false);
    for _ in 0..1500 {
        let o = io.observation();
        if !o.on_ground && o.pos[0] > 8.5 && o.pos[0] < end_x(course) && o.pos[1] > 60.9 {
            air += 1;
            if air == nth {
                called = true;
                match call {
                    Call::None => {}
                    Call::Goto => f.goto(goal.clone()),
                    Call::Retarget => f.retarget(goal.clone()),
                }
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        lava |= super::touches_hazard(t, w, io.feet());
    }
    (status, called, air, lava, io.hurts)
}

/// Every call at every tick in the air: arrives, never in the lava, never hurt. Returns
/// the failed cases.
fn check<P: Physics, W: BlockSource>(w: &W, v: Version, course: Course) -> Vec<String> {
    let (status, _, air, lava, hurts) = follow::<P, W>(w, course, Call::None, 0);
    let name = format!("{v:?} {course:?}");
    assert_eq!(status, FollowStatus::Arrived, "{name}: without a call");
    assert!(!lava && hurts == 0, "{name}: hurt without a call");
    assert!(air >= 3, "{name}: {air} ticks in the air");
    let mut failed = Vec::new();
    for call in [Call::Goto, Call::Retarget] {
        for nth in 1..=air {
            let (status, called, _, lava, hurts) = follow::<P, W>(w, course, call, nth);
            if !called || status != FollowStatus::Arrived || lava || hurts > 0 {
                failed.push(format!(
                    "{name} {call:?} at air tick {nth}/{air}: called {called}, {status:?}, \
                     lava {lava}, hurts {hurts}"
                ));
            }
        }
    }
    failed
}

const COURSES: [Course; 4] = [Course::Gap(3), Course::Gap(4), Course::Drop, Course::JumpUp];

fn report(failed: &[String]) {
    for f in failed {
        eprintln!("{f}");
    }
    assert!(failed.is_empty(), "{} failed cases", failed.len());
}

#[test]
fn new_goal_mid_move_1_8() {
    let mut failed = Vec::new();
    for course in COURSES {
        let mut w = super::sim_io::flat(2);
        w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
        build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        failed.extend(check::<P18, _>(&w, Version::V1_8, course));
    }
    report(&failed);
}

#[test]
fn new_goal_mid_move_26_4() {
    let ids = ids_26_4();
    let mut failed = Vec::new();
    for course in COURSES {
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        build(course, ids, |a, b, r| w.fill_raw(a, b, r));
        failed.extend(check::<P264, _>(&w, Version::V26_4, course));
    }
    report(&failed);
}

/// A parkour course over lava (gaps 2, 3, 4 level, 2 up one, 1 down one), the goal set
/// again on every tick with `retarget`: arrives, never in the lava. Each plan finishes
/// within its tick here (a plan restarted on every tick that needs more never ends).
fn storm<P: Physics, W: BlockSource>(w: &W, v: Version) {
    let goal = Goal::Block([34, 64, 0]);
    let t = crate::class::table(v);
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    let cfg = FollowConfig::default()
        .with_budget(crate::Budget::UNLIMITED)
        .with_verify_ticks(100_000);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(goal.clone());
    let mut status = FollowStatus::Moving;
    for _ in 0..2000 {
        f.retarget(goal.clone());
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        assert!(
            !super::touches_hazard(t, w, io.feet()),
            "{v:?}: in the lava at {:?}",
            io.feet()
        );
    }
    assert_eq!(status, FollowStatus::Arrived, "{v:?}: {:?}", io.feet());
    assert_eq!(io.hurts, 0, "{v:?}: hurt");
}

fn parkour(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
    build(Course::Gap(1), ids, &mut fill);
    // Pits (air down to lava at y 55) and platforms along x.
    let pit = |fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), a: i32, b: i32| {
        fill([a, 55, -1], [b, 63, 1], 0);
        fill([a, 55, -1], [b, 55, 1], ids.lava);
    };
    pit(&mut fill, 5, 6);
    pit(&mut fill, 10, 12);
    pit(&mut fill, 15, 18);
    pit(&mut fill, 21, 22);
    fill([23, 64, -1], [25, 64, 1], ids.stone);
    pit(&mut fill, 26, 26);
}

#[test]
fn retarget_storm_on_a_parkour_course() {
    let mut w = super::sim_io::flat(2);
    w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
    parkour(IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
    storm::<P18, _>(&w, Version::V1_8);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    parkour(ids_26_4(), |a, b, r| m.fill_raw(a, b, r));
    storm::<P264, _>(&m, Version::V26_4);
}

/// A goal nobody can get to (in the air over the landing), set on each tick of a gap jump: its
/// plan fails while the player is in the air. The jump is finished, and the failure reported on
/// the tick after the landing; on the landing's own tick the follower has neither leg nor plan.
fn unreachable_goal_mid_jump<P: Physics, W: BlockSource>(w: &W, v: Version) {
    let t = crate::class::table(v);
    let course = Course::Gap(3);
    for nth in 1..=5 {
        let name = format!("{v:?} air tick {nth}");
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal(course));
        let (mut status, mut air, mut between) = (FollowStatus::Moving, 0, 0);
        for _ in 0..400 {
            let o = io.observation();
            if !o.on_ground && o.pos[0] > 8.5 {
                air += 1;
                if air == nth {
                    f.goto(Goal::Block([13, 90, 0]));
                }
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            between += u32::from(f.leg.is_none() && f.plan.fail_after.is_some());
            io.advance();
            assert!(!super::touches_hazard(t, w, io.feet()), "{name}: lava");
        }
        let failed = FollowStatus::Failed(FollowError::Plan(PlanError::NoPath));
        assert_eq!((status, between), (failed, 1), "{name}: {:?}", io.feet());
        assert!(io.feet()[0] > 12.7 && io.hurts == 0, "{name}");
    }
}

#[test]
fn an_unreachable_goal_mid_jump_fails_after_the_landing() {
    let course = Course::Gap(3);
    let mut w = super::sim_io::flat(2);
    w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
    build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
    unreachable_goal_mid_jump::<P18, _>(&w, Version::V1_8);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    build(course, ids_26_4(), |a, b, r| m.fill_raw(a, b, r));
    unreachable_goal_mid_jump::<P264, _>(&m, Version::V26_4);
}
