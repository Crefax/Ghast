//! Rare turns of a walk: knocked away while digging, moved by the server while a window is
//! open, the floor changing under the end of a leg, falls longer than the usual three blocks,
//! and extreme settings of the planner.

use super::sim_io::{SimIo, flat};
use super::{Busy, FollowConfig, FollowStatus, Follower};
use crate::class::flag;
use crate::physics::{P18, P264};
use crate::plan::{Budget, Config, DigCost, Pathfinder};
use crate::{Goal, Version};

fn id26(s: &str) -> u16 {
    ghast_data::v26_4::BlockState::parse(s).unwrap().id()
}

/// Knocked back five blocks while it digs through a wall, the follower notices that it is off
/// its path and goes back to work soon (before: it stood there until the dig's time limit, 400
/// ticks or more, and then avoided the move).
#[test]
fn knocked_away_while_digging() {
    let mut w = flat(2);
    // obsidian: a long dig; no way round it
    w.fill_raw([6, 64, -32], [6, 72, 47], 49 << 4);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let dig = DigCost {
        max_hardness: 60.0,
        ..DigCost::default()
    };
    let cfg = Config::default().with_dig(Some(dig));
    let mut f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    f.goto(Goal::Block([10, 64, 0]));
    let (mut pushed, mut back) = (None, None);
    while io.ticks < 400 {
        if pushed.is_none() && io.feet()[0] > 4.5 && io.starts > 0 {
            io.push_at.push((io.ticks + 1, [-1.4, 0.4, 0.0]));
            pushed = Some(io.ticks);
        }
        assert_eq!(f.step(&mut io), FollowStatus::Moving);
        if let Some(at) = pushed
            && back.is_none()
            && f.stats().pushed_replans > 0
        {
            back = Some(io.ticks - at);
        }
        io.advance();
        if back.is_some() && io.feet()[0] > 4.5 {
            break;
        }
    }
    let s = f.stats();
    eprintln!(
        "back after {back:?}, tick {}: {s:?} {:?}",
        io.ticks,
        io.feet()
    );
    assert!(back.is_some_and(|t| t <= 60), "{back:?} {s:?}");
    assert!(io.feet()[0] > 4.5, "{:?}", io.feet());
    assert_eq!(s.replans, 0, "a push is not a failed move: {s:?}");
}

/// The server moves the player while a container window is open: the way is planned again from
/// the new place, without a failed move.
#[test]
fn moved_while_a_window_is_open() {
    let w = flat(2);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.busy_at = Some((15..60, Busy::Window));
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(Goal::Block([20, 64, 0]));
    let mut status = FollowStatus::Moving;
    while io.ticks < 600 && status == FollowStatus::Moving {
        if io.ticks == 30 {
            io.teleport_in(1, [2.5, 64.0, -14.5]);
        }
        status = f.step(&mut io);
        io.advance();
    }
    let s = f.stats();
    eprintln!("{status:?} tick {}: {s:?}", io.ticks);
    assert_eq!(status, FollowStatus::Arrived);
    assert_eq!((s.replans, s.hazards), (0, 0), "{s:?}");
}

/// A carpet laid under the player while it waits at the end of a leg for a long plan: the plan
/// starts on the new floor (before: it never fitted the leg's end again, and the follower
/// joined and searched for ever).
#[test]
fn floor_changes_under_a_waiting_player() {
    let n = 15;
    let (mut laid, mut bad) = (0, Vec::new());
    for seed in 1..=8 {
        for nodes in [2, 5, 10] {
            let mut w = flat(4);
            super::sim_io::maze(&mut w, (-n, -n), n, 2, seed);
            let from = [f64::from(-n - 3) + 0.5, 64.0, f64::from(-n + 1) + 0.5];
            let mut io = SimIo::<P18, _>::new(&w, from);
            let cfg = FollowConfig::default()
                .with_budget(Budget::nodes(nodes))
                .with_verify_ticks(10);
            let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
            f.goto(Goal::Block([n + 2, 64, n - 2]));
            let mut status = FollowStatus::Moving;
            while io.ticks < 6000 && status == FollowStatus::Moving {
                status = f.step(&mut io);
                let waits = f
                    .ctrl()
                    .is_some_and(|c| c.progress() == crate::control::Progress::Arrived);
                if status == FollowStatus::Moving && waits && io.feet()[1] < 64.01 {
                    let p = Pathfinder::start_block(io.feet());
                    io.world.set.insert(p, 171 << 4);
                    laid += 1;
                }
                io.advance();
            }
            let s = f.stats();
            if status != FollowStatus::Arrived || s.joins > 20 {
                bad.push(format!("seed {seed} nodes {nodes}: {status:?} {s:?}"));
            }
        }
    }
    assert!(
        laid > 10,
        "the player waited at a leg's end only {laid} times"
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Slow falling lets the plan drop further than three blocks; the check of the blocks ahead
/// knows that too (before: it took the drop for a changed block and planned again).
#[test]
fn slow_falling_drops_hold_on_the_way() {
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 58, -32], [47, 58, 47], id26("stone"));
    w.fill_raw([-32, 59, -32], [10, 63, 47], id26("stone"));
    let mut io = SimIo::<P264, _>::new(&w, [0.5, 64.0, 0.5]);
    io.state.effects.slow_falling = true;
    let cfg = FollowConfig::default().with_budget(Budget::nodes(40));
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block([18, 59, 0]));
    let mut status = FollowStatus::Moving;
    while io.ticks < 1500 && status == FollowStatus::Moving {
        // a block next to the edge changes while the player walks to it
        if io.ticks == 12 {
            io.world.set.insert([10, 64, 0], id26("short_grass").into());
        }
        status = f.step(&mut io);
        io.advance();
    }
    let s = f.stats();
    eprintln!("{status:?} tick {}: {s:?}", io.ticks);
    assert_eq!(status, FollowStatus::Arrived);
    assert_eq!((s.world_replans, s.replans), (0, 0), "{s:?}");
}

/// The same with the effect gone before the edge (before: the drop, planned under slow falling,
/// was taken all the same): the plan looks for another way down. A staircase lies off to the side.
#[test]
fn slow_falling_that_ends_before_the_drop() {
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-3, -3, 3, 3);
    w.fill_raw([-48, 50, -48], [63, 50, 63], id26("stone"));
    w.fill_raw([-48, 51, -48], [10, 63, 63], id26("stone"));
    for i in 0..13 {
        w.fill_raw([11, 51, 12 + i], [11, 63 - i, 12 + i], id26("stone"));
    }
    for (end, max_fall) in [(0, 3.0), (5, 3.0), (12, 3.0), (30, 3.0), (12, 5.0)] {
        let mut io = SimIo::<P264, _>::new(&w, [0.5, 64.0, 0.5]);
        io.state.effects.slow_falling = true;
        let pf = Pathfinder::new(Config::default().with_max_fall(max_fall));
        let mut f = Follower::new(pf, FollowConfig::default());
        f.goto(Goal::Block([18, 51, 0]));
        let (mut status, mut fell) = (FollowStatus::Moving, 0.0f64);
        while io.ticks < 1500 && status == FollowStatus::Moving {
            if io.ticks == end {
                io.state.effects.slow_falling = false;
            }
            status = f.step(&mut io);
            io.advance();
            fell = fell.max(io.state.fall_distance);
        }
        let s = f.stats();
        eprintln!(
            "{end} {max_fall}: {status:?} tick {}, fell {fell}: {s:?}",
            io.ticks
        );
        assert_eq!(status, FollowStatus::Arrived, "{end} {max_fall}");
        assert!(fell <= max_fall + 0.3, "{end} {max_fall}: fell {fell}");
        assert_eq!(s.replans, 0, "{s:?}");
    }
}

/// Fall limits without a bound (or absurdly high ones) plan like high ones, below y 0 too.
#[test]
fn fall_limits_without_a_bound() {
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-1, -1, 1, 1);
    w.fill_raw([-16, -30, -16], [31, -30, 31], id26("stone"));
    w.fill_raw([-16, -29, -16], [4, -11, 31], id26("stone"));
    for fall in [40.0, 1e300, f64::INFINITY] {
        let mut cfg = Config::default().with_max_fall(fall);
        cfg.max_water_fall = fall;
        let p = Pathfinder::new(cfg)
            .plan(Version::V26_4, &w, [0, -10, 0], &Goal::Block([8, -29, 0]))
            .unwrap_or_else(|e| panic!("max fall {fall}: {e}"));
        assert!(!p.partial, "max fall {fall}");
    }
}

/// With climbing off no path ends on a ladder reached by a diagonal step.
#[test]
fn no_diagonal_step_onto_a_ladder_without_climbing() {
    let mut w = flat(1);
    // a ladder over a hole at (1, 1), the wall it hangs on at (2, 1)
    w.fill_raw([1, 55, 1], [1, 63, 1], 0);
    w.fill_raw([2, 60, 1], [2, 67, 1], 1 << 4);
    w.fill_raw([1, 60, 1], [1, 66, 1], (65 << 4) | 4);
    let plan = |climb| {
        let cfg = Config::default().with_climb(climb);
        Pathfinder::new(cfg)
            .plan(Version::V1_8, &w, [0, 64, 0], &Goal::Block([1, 64, 1]))
            .ok()
            .filter(|p| !p.partial)
    };
    assert!(plan(true).is_some());
    assert_eq!(plan(false), None);
}

/// A goal beyond the loaded terrain past a flooded tunnel: the partial path ends with the head
/// out of the water (a player waiting there for more terrain can breathe).
#[test]
fn partial_paths_end_out_of_the_water() {
    let mut w = flat(1);
    // solid rock with a room at x -8..=22 and a flooded 1x2 tunnel to the terrain's edge
    w.fill_raw([-16, 60, -16], [31, 75, 31], 1 << 4);
    w.fill_raw([-8, 64, -2], [22, 66, 2], 0);
    w.fill_raw([23, 64, 0], [31, 65, 0], 9 << 4);
    let p = Pathfinder::new(Config::default()).plan(
        Version::V1_8,
        &w,
        [-4, 64, 0],
        &Goal::Block([200, 64, 0]),
    );
    let t = crate::class::table(Version::V1_8);
    if let Ok(p) = p {
        assert!(p.partial);
        let [x, y, z] = p.steps.last().unwrap().pos;
        let head = crate::world::BlockSource::raw_block(&w, x, y + 1, z).unwrap();
        let water = t.classes[t.index(head) as usize].has(flag::WATER);
        assert!(!water, "ends under water at {:?}", [x, y, z]);
    }
}
