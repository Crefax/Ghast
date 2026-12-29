//! A player inside a hazard (a portal it arrived through, a cobweb, lava beside a shore)
//! plans its way out and walks on, on a legacy and a 26.x version.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, Version};

/// Raw ids of the blocks the courses use.
#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    portal: u16,
    web: u16,
    lava: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    portal: 90 << 4 | 1,
    web: 30 << 4,
    lava: 11 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        portal: id("nether_portal[axis=x]"),
        web: id("cobweb"),
        lava: id("lava"),
    }
}

/// The courses: a hazard at the origin of a flat stone floor (y 63), the goal 6 east.
#[derive(Clone, Copy, Debug)]
enum Course {
    /// Standing in a nether portal (both blocks of the body).
    Portal,
    /// Standing in a cobweb.
    Web,
    /// Standing in a 1-deep lava pool 5x5, the shore 2 blocks away, one block up.
    Lava,
}

/// Fills `course` into a world through `fill` (a `fill_raw`).
fn build(course: Course, ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
    fill([-32, 63, -32], [31, 63, 31], ids.stone);
    match course {
        Course::Portal => fill([0, 64, 0], [0, 65, 0], ids.portal),
        Course::Web => fill([0, 64, 0], [0, 64, 0], ids.web),
        Course::Lava => {
            fill([-2, 62, -2], [2, 62, 2], ids.stone);
            fill([-2, 63, -2], [2, 63, 2], ids.lava);
        }
    }
}

/// The start feet of `course`.
fn start(course: Course) -> [f64; 3] {
    match course {
        Course::Lava => [0.5, 63.0, 0.5],
        _ => [0.5, 64.0, 0.5],
    }
}

/// Plans from the hazard: the path leaves it and never enters one again. Then the
/// follower walks it to the goal: arrived, no hazard stop, out of the hazard soon and
/// never back in.
fn escape<P: Physics, W: BlockSource>(w: &W, version: Version, course: Course) {
    let feet = start(course);
    let lava = matches!(course, Course::Lava);
    let name = &format!("{version:?} {course:?}");
    let goal = Goal::Block([6, 64, 0]);
    let from = Pathfinder::start_block_in(version, w, feet);
    let path = Pathfinder::new(Config::default())
        .plan(version, w, from, &goal)
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
    let t = crate::class::table(version);
    let hazard = |p: [i32; 3]| {
        (p[1]..=p[1] + 1).any(|y| {
            super::body::class_at(t, w, [p[0], y, p[2]])
                .unwrap()
                .has(crate::class::flag::AVOID | crate::class::flag::LAVA)
        })
    };
    let out = path.steps.iter().position(|s| !hazard(s.pos));
    let out = out.unwrap_or_else(|| panic!("{name}: never out: {path:?}"));
    assert!(out >= 1, "{name}: started out of the hazard");
    for s in &path.steps[out..] {
        assert!(!hazard(s.pos), "{name}: step {s:?} back in a hazard");
    }
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal.clone());
    let mut io = SimIo::<P, W>::new(w, feet);
    let (mut status, mut ticks, mut out_at) = (FollowStatus::Moving, 0u32, None);
    while ticks < 1500 {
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
    // Lava slows a player wading on its floor: 2.5 blocks to the shore take about 60
    // ticks (1.8.9 64, 26.4 62); swimming up instead never reached a step and doubled it.
    let max = if lava { 75 } else { 40 };
    assert!(
        out_at.is_some_and(|t| t <= max),
        "{name}: out at {out_at:?}"
    );
    assert_eq!(f.stats().hazards, 0, "{name}: {:?}", f.stats());
    // One plan out (and the follower's first check), no replan after a stuck step.
    assert!(f.stats().plans <= 2, "{name}: {:?}", f.stats());
}

#[test]
fn start_inside_a_hazard_1_8() {
    for course in [Course::Portal, Course::Web, Course::Lava] {
        let mut w = super::sim_io::flat(2);
        build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        escape::<P18, _>(&w, Version::V1_8, course);
    }
}

#[test]
fn start_inside_a_hazard_26_4() {
    let ids = ids_26_4();
    for course in [Course::Portal, Course::Web, Course::Lava] {
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        build(course, ids, |a, b, r| w.fill_raw(a, b, r));
        escape::<P264, _>(&w, Version::V26_4, course);
    }
}
