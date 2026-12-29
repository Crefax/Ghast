//! The follower driven tick by tick in the physics (a simulated client): mazes, unreachable
//! goals, gap jumps.

use std::time::Duration;

use super::sim_io::{
    STONE18, SimIo, drive, drive_changing, flat, flat_in, follower, id262, maze, rng, run,
};
use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
use crate::physics::{P12, P16, P18, P26, P262, Physics};
use crate::plan::{Config, Pathfinder, PlanError};
use crate::world::BlockSource;
use crate::{Goal, Version};

/// Movement only: the behaviour looks a fixed way (a fight's target) the whole time, the
/// follower never touches the aim and still walks the maze with strafe-relative keys.
#[test]
fn movement_only_walks_a_maze_with_the_behaviours_look() {
    for (n, seed) in [(7, 3u64), (15, 5)] {
        let mut w = flat(6);
        maze(&mut w, (-n, -n), n, 2, seed);
        let c = if n % 2 == 1 { 0 } else { 1 };
        let goal = Goal::Near {
            pos: [c, 64, c],
            radius: 1.0,
        };
        let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
        for look in [37.0f32, -120.0, 180.0] {
            let mut f = Follower::new(
                Pathfinder::new(Config::default()),
                FollowConfig::default().with_movement_only(true),
            );
            f.goto(goal.clone());
            let mut io = SimIo::<P18, _>::new(&w, from);
            let mut status = FollowStatus::Moving;
            let mut ticks = 0;
            while ticks < 20_000 {
                io.set_aim(look, 0.0);
                status = f.step(&mut io);
                if status != FollowStatus::Moving {
                    break;
                }
                assert!(!f.aiming(), "a plain walk aimed");
                io.advance();
                ticks += 1;
            }
            eprintln!(
                "maze {n} look {look}: {status:?} in {ticks} ticks, {} plans",
                f.plans()
            );
            assert_eq!(status, FollowStatus::Arrived, "maze {n} look {look}");
            assert!(goal.is_reached(Pathfinder::start_block(io.feet())));
        }
    }
}

/// Mazes of 15, 31 and 63 blocks: the bot starts outside, the goal is the centre cell,
/// whose way through the maze is many times the straight distance.
#[test]
fn mazes_are_solved() {
    for (n, seed) in [(7, 3u64), (15, 5), (31, 7)] {
        let mut w = flat(6);
        maze(&mut w, (-n, -n), n, 2, seed);
        let centre = [
            if n % 2 == 1 { 0 } else { 1 },
            64,
            if n % 2 == 1 { 0 } else { 1 },
        ];
        let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
        let d = drive::<P18, _>(
            &w,
            from,
            follower(),
            Goal::Near {
                pos: centre,
                radius: 1.0,
            },
            20_000,
        );
        eprintln!("maze {}: {d:?}", 2 * n + 1);
        assert_eq!(d.status, FollowStatus::Arrived, "maze {}", 2 * n + 1);
        let end = Pathfinder::start_block(d.end);
        assert!(
            Goal::Near {
                pos: centre,
                radius: 1.0
            }
            .is_reached(end)
        );
    }
}

/// Unreachable goals end cleanly: the bot walks to the reachable block closest to the
/// goal, then fails with `NoPath`, after a single search (no second full search from the
/// closest block).
#[test]
fn unreachable_goals_end_after_one_search() {
    // A goal in the air (a flying player) and a goal sealed inside a maze.
    let w = flat(4);
    let d = drive::<P18, _>(
        &w,
        [-20.5, 64.0, 3.5],
        follower(),
        Goal::Near {
            pos: [10, 70, -4],
            radius: 2.0,
        },
        3000,
    );
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert_eq!(d.plans, 1, "{d:?}");
    let end = Pathfinder::start_block(d.end);
    assert!((end[0] - 10).abs() <= 1 && (end[2] + 4).abs() <= 1, "{d:?}");
    let mut w = flat(4);
    maze(&mut w, (-15, -15), 15, 2, 11);
    w.fill_raw([-2, 64, -2], [2, 65, 2], STONE18);
    w.fill_raw([0, 64, 0], [0, 65, 0], 0);
    let d = drive::<P18, _>(
        &w,
        [-18.5, 64.0, 18.5],
        follower(),
        Goal::Block([0, 64, 0]),
        20_000,
    );
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert_eq!(d.plans, 1, "{d:?}");
}

/// A `Goal::Block` far up in the air (the climb dominates every estimate, so they tie): the
/// bot walks under it, then fails with `NoPath` after one search.
#[test]
fn block_goal_in_the_air_walks_under_it() {
    let w = flat(4);
    let d = drive::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        follower(),
        Goal::Block([10, 74, 0]),
        3000,
    );
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert_eq!(d.plans, 1, "{d:?}");
    assert_eq!(Pathfinder::start_block(d.end), [10, 64, 0], "{d:?}");
}

/// A goal beyond the loaded terrain: the search ends at the edge of the loaded terrain on
/// the way to it, without expanding all the loaded terrain (view distance 10 here, some
/// 110 000 nodes). A goal in loaded terrain behind a wall still searches it all.
#[test]
fn partial_plans_toward_unloaded_goals_stay_small() {
    let mut w = flat(10);
    let pf = Pathfinder::new(Config::default());
    let p = pf
        .plan(Version::V1_8, &w, [0, 64, 0], &Goal::Block([400, 64, 30]))
        .unwrap();
    assert!(p.partial);
    let end = p.steps.last().unwrap().pos;
    assert!(end[0] == 175 || end[2] == 175, "{end:?}");
    assert!(p.expanded < 3000, "{} nodes", p.expanded);
    let open = p.expanded;
    // A wall across the way, open at one end: the way out goes round it.
    w.fill_raw([20, 64, -160], [20, 65, 150], STONE18);
    let p = pf
        .plan(Version::V1_8, &w, [0, 64, 0], &Goal::Block([400, 64, 0]))
        .unwrap();
    assert!(p.partial);
    assert!(p.steps.iter().any(|s| s.pos[0] == 20 && s.pos[2] > 150));
    // Goal loaded but sealed off: exhausted, as before.
    w.fill_raw([100, 64, -1], [102, 65, 1], STONE18);
    w.set_raw(101, 64, 0, 0);
    w.set_raw(101, 65, 0, 0);
    let mut s = pf.search(
        Version::V1_8,
        [0, 64, 0],
        Goal::Block([101, 64, 0]),
        std::collections::HashSet::new(),
    );
    let r = s.step(&w, crate::Budget::UNLIMITED).unwrap();
    assert!(r.is_err() || r.unwrap().partial);
    assert!(s.exhausted());
    eprintln!(
        "edge of the loaded terrain: {open} nodes, round a wall {} nodes; all of it: {} nodes",
        p.expanded,
        s.expanded()
    );
}

/// A node budget far below what the maze needs: partial paths into dead ends must not make
/// the bot wander (and search) forever.
#[test]
fn capped_searches_give_up() {
    let mut w = flat(4);
    maze(&mut w, (-31, -31), 31, 2, 13);
    let f = Follower::new(
        Pathfinder::new(Config::default().with_max_nodes(1500)),
        FollowConfig::default(),
    );
    let d = drive::<P18, _>(&w, [-34.5, 64.0, -29.5], f, Goal::Block([0, 64, 0]), 40_000);
    eprintln!("{d:?}");
    assert_ne!(d.status, FollowStatus::Moving, "still wandering: {d:?}");
    assert!(d.plans <= 20, "{d:?}");
}

/// A player standing inside a closed fence gate's cell beside the gate's bar (a gate shut
/// in front of it) starts from the neighbour its box reaches into: it plans, opens the gate
/// when the way leads through it, and arrives on either side.
#[test]
fn start_inside_a_closed_gate_cell() {
    // 1.8: oak fence gate id 107, meta 3 = facing east, closed.
    let gate18 = 107 << 4 | 3;
    let gate26 = id26("oak_fence_gate[facing=east,open=false]");
    let stone26 = id26("stone");
    for wall in [false, true] {
        let mut w = flat(4);
        if wall {
            w.fill_raw([3, 64, -64], [3, 65, 63], STONE18);
        }
        w.set_raw(3, 64, 0, gate18);
        w.set_raw(3, 65, 0, 0);
        let mut m = ghast_physics::modern::memory_world_26_1();
        m.load_chunks(-4, -4, 4, 4);
        m.fill_raw([-64, 63, -64], [63, 63, 63], stone26);
        if wall {
            m.fill_raw([3, 64, -64], [3, 65, 63], stone26);
        }
        m.set_raw(3, 64, 0, gate26);
        m.set_raw(3, 65, 0, 0);
        let from = [3.07, 64.0, 0.5];
        assert_eq!(
            Pathfinder::start_block_in(Version::V1_8, &w, from),
            [2, 64, 0]
        );
        assert_eq!(
            Pathfinder::start_block_in(Version::V26_1, &m, from),
            [2, 64, 0]
        );
        // Away from the gate's cell the plain feet block stays.
        assert_eq!(
            Pathfinder::start_block_in(Version::V1_8, &w, [4.5, 64.0, 0.5]),
            [4, 64, 0]
        );
        for goal in [[10, 64, 0], [-6, 64, 0]] {
            let d = drive::<P18, _>(&w, from, follower(), Goal::Block(goal), 2000);
            assert_eq!(
                d.status,
                FollowStatus::Arrived,
                "1.8 wall {wall} {goal:?}: {d:?}"
            );
            let d = drive::<P26, _>(&m, from, follower(), Goal::Block(goal), 2000);
            assert_eq!(
                d.status,
                FollowStatus::Arrived,
                "26.1 wall {wall} {goal:?}: {d:?}"
            );
        }
    }
}

/// A wall filled across the way and a gate shut on it while the player walks: the follower
/// sees the changed blocks ahead and plans again before it runs into them (one replan, no
/// stuck detection), through the gap or the gate.
#[test]
fn replans_when_the_path_ahead_changes() {
    let gate18 = |open: bool| (107 << 4 | 3 | if open { 4 } else { 0 }) as u32;
    let gate26 = |open: bool| u32::from(id26(&format!("oak_fence_gate[facing=east,open={open}]")));
    let stone26 = u32::from(id26("stone"));
    // A wall at x = 15 (z -8..=8, two high) appears at tick 10, with the way open
    // around its ends.
    let wall = |stone: u32| -> Vec<([i32; 3], u32)> {
        (-8..=8)
            .flat_map(|z| [([15, 64, z], stone), ([15, 65, z], stone)])
            .collect()
    };
    let w = flat(4);
    let (s, plans, _, closest) = drive_changing::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        Goal::Block([30, 64, 0]),
        10,
        &wall(u32::from(STONE18)),
        [15.5, 0.5],
    );
    assert_eq!(s, FollowStatus::Arrived);
    assert_eq!(plans, 2, "1.8 wall");
    assert!(closest > 1.5, "1.8: ran into the wall ({closest})");
    let mut m = ghast_physics::modern::memory_world_26_1();
    m.load_chunks(-4, -4, 4, 4);
    m.fill_raw([-64, 63, -64], [63, 63, 63], stone26 as u16);
    let (s, plans, _, closest) = drive_changing::<P26, _>(
        &m,
        [0.5, 64.0, 0.5],
        Goal::Block([30, 64, 0]),
        10,
        &wall(stone26),
        [15.5, 0.5],
    );
    assert_eq!(s, FollowStatus::Arrived);
    assert_eq!(plans, 2, "26.1 wall");
    assert!(closest > 1.5, "26.1: ran into the wall ({closest})");
    // A long wall at x = 15 with an open gate at z = 0; the gate shuts at tick 10.
    let mut w = flat(4);
    w.fill_raw([15, 64, -64], [15, 65, 63], STONE18);
    w.set_raw(15, 64, 0, gate18(true) as u16);
    w.set_raw(15, 65, 0, 0);
    let (s, plans, clicks, _) = drive_changing::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        Goal::Block([30, 64, 0]),
        10,
        &[([15, 64, 0], gate18(false))],
        [15.5, 0.5],
    );
    assert_eq!(s, FollowStatus::Arrived);
    assert_eq!((plans, clicks), (2, 1), "1.8 gate");
    m.fill_raw([15, 64, -64], [15, 65, 63], stone26 as u16);
    m.set_raw(15, 64, 0, gate26(true) as u16);
    m.set_raw(15, 65, 0, 0);
    let (s, plans, clicks, _) = drive_changing::<P26, _>(
        &m,
        [0.5, 64.0, 0.5],
        Goal::Block([30, 64, 0]),
        10,
        &[([15, 64, 0], gate26(false))],
        [15.5, 0.5],
    );
    assert_eq!(s, FollowStatus::Arrived);
    assert_eq!((plans, clicks), (2, 1), "26.1 gate");
    // Blocks changing beside the way (not on it) cost no replan.
    let w = flat(4);
    let (s, plans, _, _) = drive_changing::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        Goal::Block([30, 64, 0]),
        10,
        &[
            ([15, 64, 3], u32::from(STONE18)),
            ([20, 64, -3], u32::from(STONE18)),
        ],
        [15.5, 3.5],
    );
    assert_eq!((s, plans), (FollowStatus::Arrived, 1));
}

/// The per-tick work stays in the budget on the biggest maze. The wall-clock check runs
/// only with `GHAST_TIMING` set, in release builds (debug builds are ~10 times slower,
/// and a loaded machine stretches any tick).
#[test]
fn per_tick_budget_on_a_big_maze() {
    let mut w = flat(10);
    maze(&mut w, (-63, -63), 63, 2, 17);
    let budget = FollowConfig::default().budget;
    let d = drive::<P18, _>(
        &w,
        [-67.5, 64.0, 67.5],
        follower(),
        Goal::Near {
            pos: [1, 64, 1],
            radius: 1.0,
        },
        40_000,
    );
    eprintln!("maze 127, view distance 10: {d:?}");
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    if !cfg!(debug_assertions) && std::env::var_os("GHAST_TIMING").is_some() {
        let max = budget.time.unwrap() + Duration::from_millis(3);
        assert!(d.worst_tick <= max, "{d:?}");
    }
    let _ = P16::VERSION;
}

/// The parkour corridor of `lab/pathfinder-course.sh` (superflat: grass y 3, feet y 4),
/// east and back west, driven by the follower.
#[test]
fn the_lab_parkour_corridor() {
    let w = corridor(ghast_physics::v1_8::memory_world());
    run_corridor::<P18, _>(&w);
    let w = corridor(ghast_physics::v1_12::memory_world());
    run_corridor::<P12, _>(&w);
}

/// The 1.12 rules through mazes and an unreachable goal as well.
#[test]
fn mazes_on_1_12() {
    let n = 15;
    let mut w = flat_in(ghast_physics::v1_12::memory_world(), 6);
    maze(&mut w, (-n, -n), n, 2, 5);
    let from = [f64::from(-n - 4) + 0.5, 64.0, f64::from(n + 4) + 0.5];
    let goal = Goal::Near {
        pos: [1, 64, 1],
        radius: 1.0,
    };
    let d = drive::<P12, _>(&w, from, follower(), goal, 20_000);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    let air = Goal::Near {
        pos: [1, 70, 1],
        radius: 2.0,
    };
    let d = drive::<P12, _>(&w, from, follower(), air, 20_000);
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert_eq!(d.plans, 1, "{d:?}");
}

fn corridor<B: Copy>(mut w: ghast_physics::MemoryWorld<B>) -> ghast_physics::MemoryWorld<B> {
    w.load_chunks(0, -2, 9, 2);
    w.fill_raw([0, 0, -32], [159, 0, 47], 7 << 4);
    w.fill_raw([0, 1, -32], [159, 2, 47], 3 << 4);
    w.fill_raw([0, 3, -32], [159, 3, 47], 2 << 4);
    for z in [-2, 2] {
        w.fill_raw([60, 1, z], [123, 7, z], STONE18);
    }
    w.fill_raw([123, 4, -2], [123, 7, 2], STONE18);
    let trench = |w: &mut ghast_physics::MemoryWorld<B>, a: i32, b: i32| {
        w.fill_raw([a, 1, -1], [b, 3, 1], 0);
    };
    trench(&mut w, 66, 66);
    trench(&mut w, 71, 72);
    trench(&mut w, 77, 79);
    trench(&mut w, 84, 84);
    w.fill_raw([85, 4, -1], [89, 4, 1], STONE18);
    trench(&mut w, 90, 91);
    trench(&mut w, 96, 111);
    for (x, top) in [(98, 3), (100, 3), (104, 3), (107, 4), (109, 3)] {
        w.fill_raw([x, 1, 0], [x, top, 0], STONE18);
    }
    w
}

/// A 26.1 block's state id.
fn id26(spec: &str) -> u16 {
    ghast_data::v26_1::BlockState::parse(spec)
        .unwrap_or_else(|| panic!("{spec}"))
        .id()
}

/// The lab corridor in a 26.1 world (same layout, 26.1 ids).
fn corridor_26() -> ghast_physics::modern::MemoryWorld26 {
    let mut w = ghast_physics::modern::memory_world_26_1();
    let stone = id26("stone");
    w.load_chunks(0, -2, 9, 2);
    w.fill_raw([0, 0, -32], [159, 0, 47], id26("bedrock"));
    w.fill_raw([0, 1, -32], [159, 2, 47], id26("dirt"));
    w.fill_raw([0, 3, -32], [159, 3, 47], id26("grass_block"));
    for z in [-2, 2] {
        w.fill_raw([60, 1, z], [123, 7, z], stone);
    }
    w.fill_raw([123, 4, -2], [123, 7, 2], stone);
    let trench = |w: &mut ghast_physics::modern::MemoryWorld26, a: i32, b: i32| {
        w.fill_raw([a, 1, -1], [b, 3, 1], 0);
    };
    trench(&mut w, 66, 66);
    trench(&mut w, 71, 72);
    trench(&mut w, 77, 79);
    trench(&mut w, 84, 84);
    w.fill_raw([85, 4, -1], [89, 4, 1], stone);
    trench(&mut w, 90, 91);
    trench(&mut w, 96, 111);
    for (x, top) in [(98, 3), (100, 3), (104, 3), (107, 4), (109, 3)] {
        w.fill_raw([x, 1, 0], [x, top, 0], stone);
    }
    w
}

/// The parkour corridor driven by the follower on 26.1.
#[test]
fn the_lab_parkour_corridor_26_1() {
    run_corridor::<P26, _>(&corridor_26());
}

/// 26.1: a maze (in negative Y, under the overworld's old floor) and an unreachable goal.
#[test]
fn mazes_on_26_1() {
    let n = 15;
    let (y, stone) = (-40, id26("stone"));
    let mut w = ghast_physics::modern::memory_world_26_1();
    w.load_chunks(-6, -6, 6, 6);
    w.fill_raw([-96, y - 1, -96], [111, y - 1, 111], stone);
    let size = 2 * n + 1;
    let (ox, oz) = (-n, -n);
    w.fill_raw([ox, y, oz], [ox + size - 1, y + 1, oz + size - 1], stone);
    let mut s = 5u64 | 1;
    let mut seen = vec![false; (n * n) as usize];
    let mut stack = vec![(0, 0)];
    seen[0] = true;
    let carve = |w: &mut ghast_physics::modern::MemoryWorld26, gx: i32, gz: i32| {
        w.fill_raw([ox + gx, y, oz + gz], [ox + gx, y + 1, oz + gz], 0);
    };
    carve(&mut w, 1, 1);
    while let Some(&(cx, cz)) = stack.last() {
        let nb: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .map(|(dx, dz)| (cx + dx, cz + dz))
            .filter(|&(x, z)| x >= 0 && z >= 0 && x < n && z < n && !seen[(z * n + x) as usize])
            .collect();
        if nb.is_empty() {
            stack.pop();
            continue;
        }
        let (nx, nz) = nb[(rng(&mut s) % nb.len() as u64) as usize];
        seen[(nz * n + nx) as usize] = true;
        carve(&mut w, 2 * nx + 1, 2 * nz + 1);
        carve(&mut w, cx + nx + 1, cz + nz + 1);
        stack.push((nx, nz));
    }
    carve(&mut w, 0, 1);
    carve(&mut w, size - 1, size - 2);
    let from = [
        f64::from(-n - 4) + 0.5,
        f64::from(y),
        f64::from(n + 4) + 0.5,
    ];
    let goal = Goal::Near {
        pos: [1, y, 1],
        radius: 1.0,
    };
    let d = drive::<P26, _>(&w, from, follower(), goal, 20_000);
    eprintln!("26.1 maze 31: {d:?}");
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    let air = Goal::Near {
        pos: [1, y + 6, 1],
        radius: 2.0,
    };
    let d = drive::<P26, _>(&w, from, follower(), air, 20_000);
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert_eq!(d.plans, 1, "{d:?}");
}

/// The live attributes drive the look-ahead and the verification: with jump strength 0
/// (a server attribute) a one-block step cannot be climbed, and the follower plans around
/// it instead of jumping in place forever.
#[test]
fn live_attributes_26_1() {
    use ghast_physics::modern::AttributeKind;
    let stone = id26("stone");
    let mut w = ghast_physics::modern::memory_world_26_1();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], stone);
    // A wall one block high across the way, with a gap at z = 6.
    w.fill_raw([4, 64, -32], [4, 64, 31], stone);
    w.set_raw(4, 64, 6, 0);
    let goal = Goal::Block([8, 64, 0]);
    // Default attributes: straight over the step.
    let d = drive::<P26, _>(&w, [0.5, 64.0, 0.5], follower(), goal.clone(), 2000);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    // No jumping: around through the gap.
    let mut io = SimIo::<P26, _>::new(&w, [0.5, 64.0, 0.5]);
    io.state
        .apply_attribute(AttributeKind::JumpStrength, 0.0, &[]);
    let mut f = follower();
    f.goto(goal);
    let mut through_gap = false;
    let mut status = FollowStatus::Moving;
    for _ in 0..3000 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        let p = io.feet();
        through_gap |= p[0].floor() as i32 == 4 && p[2].floor() as i32 == 6;
    }
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert!(through_gap, "the step was not avoided");
    // Planned around at plan time (the move set follows the attributes), not by repairs.
    assert_eq!(f.plans(), 1, "replanned");
}

/// Digging straight down through dirt (the probe's `dig_down_6`), driven by the follower
/// in a client that digs through its crosshair: six digs, each aimed a tick before it
/// starts, and a goal level six blocks down.
#[test]
fn dig_down_6_follower() {
    let cfg = Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }));
    let mut w = flat(2);
    w.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
    let f = Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    let status = run(&mut io, f, Goal::Block([0, 64, 0]), 2000);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    // 26.2 (the version the probe runs).
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-1, -1, 1, 1);
    w.fill_raw([-8, 63, -8], [8, 63, 8], id262("stone"));
    w.fill_raw([-3, 64, -3], [3, 69, 3], id262("dirt"));
    let f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
    let status = run(&mut io, f, Goal::Y(64), 2000);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(Pathfinder::start_block(io.feet())[1], 64);
}

/// Drives `f` to `goal` in `io` like [`run`]; also returns the ticks it took and whether
/// the client still showed a prediction of its own when the follower reported the goal.
fn run_acked<P: Physics, W: BlockSource>(
    io: &mut SimIo<'_, P, W>,
    f: &mut Follower,
    goal: Goal,
    max: u32,
) -> (FollowStatus, u32, bool) {
    f.goto(goal);
    let mut status = FollowStatus::Moving;
    let mut ticks = 0;
    for _ in 0..max {
        status = f.step(io);
        ticks += 1;
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    (status, ticks, io.predictions_pending())
}

/// The dig-down world of [`dig_down_6_follower`] and its follower, in 1.8.9 and 26.2.
fn dig_down_cfg() -> Config {
    Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }))
}

fn dig_down_18() -> ghast_physics::v1_8::MemoryWorld {
    let mut w = flat(2);
    w.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
    w
}

fn dig_down_262() -> ghast_physics::modern::MemoryWorld262 {
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-1, -1, 1, 1);
    w.fill_raw([-8, 63, -8], [8, 63, 8], id262("stone"));
    w.fill_raw([-3, 64, -3], [3, 69, 3], id262("dirt"));
    w
}

/// The last dig of the way down is still the client's prediction when the player lands on
/// the goal: the follower reports Arrived only after the server's answer.
#[test]
fn arrived_waits_for_the_dig_answer() {
    let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
    let w = dig_down_18();
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    let (s, plain, _) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
    assert_eq!(s, FollowStatus::Arrived);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    io.ack_delay = 20;
    let (s, held, pending) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
    assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
    assert!(!pending, "Arrived on an unanswered prediction");
    assert!(held > plain, "no wait: {held} vs {plain} ticks");
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    let w = dig_down_262();
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
    io.ack_delay = 20;
    let (s, _, pending) = run_acked(&mut io, &mut new(), Goal::Block([0, 64, 0]), 2000);
    assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
    assert!(!pending, "26.2: Arrived on an unanswered prediction");
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
}

/// The server refuses the last dig: the block comes back under the player, who is moved
/// back up to where it was dug from; the follower plans again and digs it a second time.
#[test]
fn refused_dig_replans() {
    let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
    let w = dig_down_18();
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    io.ack_delay = 10;
    io.refuse = vec![6];
    let mut f = new();
    let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 2000);
    assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
    assert!(!pending);
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    assert_eq!(io.digs, 7, "the refused block was not dug again");
    assert!(f.stats().replans >= 1, "{:?}", f.stats());
    let w = dig_down_262();
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
    io.ack_delay = 10;
    io.refuse = vec![6];
    let mut f = new();
    let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 2000);
    assert_eq!(s, FollowStatus::Arrived, "26.2: {:?}", io.feet());
    assert!(!pending);
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    assert_eq!(io.digs, 7, "26.2: the refused block was not dug again");
}

/// A block the client may not dig (adventure mode): the follower goes around it at once
/// instead of holding the button until the move's time limit.
#[test]
fn a_forbidden_dig_replans_at_once() {
    let new = || Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
    let w = dig_down_18();
    let goal = Goal::Block([0, 64, 0]);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    let (s, plain, _) = run_acked(&mut io, &mut new(), goal.clone(), 2000);
    assert_eq!(s, FollowStatus::Arrived);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 70.0, 0.5]);
    io.forbidden = vec![[0, 66, 0]];
    let mut f = new();
    let (s, ticks, _) = run_acked(&mut io, &mut f, goal, 2000);
    assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
    // (one for each move that needs the block)
    assert!((1..=4).contains(&f.stats().refused), "{:?}", f.stats());
    assert_eq!(io.world.raw_block(0, 66, 0), Some(3 << 4));
    // The way around takes 7 more digs of about 32 ticks; one time limit alone is 400 ticks.
    assert!(ticks < plain + 350, "{ticks} vs {plain} ticks");
}

/// A teleport arrives while the last dig waits for its answer: the follower plans again
/// from where the server put the player instead of reporting the goal.
#[test]
fn teleport_before_the_dig_answer_replans() {
    let w = dig_down_262();
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 70.0, 0.5]);
    // The player lands on the goal a few ticks after the dig; the teleport comes later.
    io.ack_delay = 25;
    io.teleport = Some((6, 12, [3.5, 70.0, 0.5]));
    let mut f = Follower::new(Pathfinder::new(dig_down_cfg()), FollowConfig::default());
    let (s, _, pending) = run_acked(&mut io, &mut f, Goal::Block([0, 64, 0]), 3000);
    assert_eq!(s, FollowStatus::Arrived, "{:?}", io.feet());
    assert!(!pending);
    assert_eq!(Pathfinder::start_block(io.feet()), [0, 64, 0]);
    assert!(f.plans() >= 2, "no plan after the teleport");
}

/// Through a closed oak door (the probe's `door_closed`) and an open one, driven by the
/// follower in a client that clicks through its crosshair; the approach comes in at an
/// angle, so the walk lines up with the door's free side on its own.
#[test]
fn doors_follower() {
    for open in [false, true] {
        for hinge in ["left", "right"] {
            let mut w = ghast_physics::modern::memory_world_26_2();
            w.load_chunks(-2, -2, 2, 2);
            w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
            w.fill_raw([3, 64, -32], [3, 66, 31], id262("stone"));
            for (y, half) in [(64, "lower"), (65, "upper")] {
                w.set_raw(
                    3,
                    y,
                    0,
                    id262(&format!(
                        "oak_door[facing=east,half={half},hinge={hinge},open={open}]"
                    )),
                );
            }
            let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, -3.5]);
            let status = run(&mut io, follower(), Goal::Block([7, 64, 2]), 1500);
            assert_eq!(
                status,
                FollowStatus::Arrived,
                "open {open} {hinge}: {:?}",
                io.feet()
            );
            assert_eq!(io.clicks, u32::from(!open), "open {open} {hinge}");
        }
    }
    // 1.8.9: the door's state is split over both halves.
    let mut w = flat(2);
    w.fill_raw([3, 64, -32], [3, 66, 31], STONE18);
    w.set_raw(3, 64, 0, 64 << 4); // lower half: facing east, closed
    w.set_raw(3, 65, 0, 64 << 4 | 8); // upper half: left hinge
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, -3.5]);
    let status = run(&mut io, follower(), Goal::Block([7, 64, 2]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(io.clicks, 1);
}

/// Bridging over a three-wide gap and towering up three blocks (the probe's
/// `bridge_gap_3` and `tower_up_3`), driven by the follower in a client that places only
/// where its crosshair, from the pose the server has, is on the clicked face and the new
/// block clears the player.
#[test]
fn bridge_and_tower_follower() {
    let cfg = Config::default().with_place(Some(20.0)).with_parkour(false);
    let follower = || Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
    // 26.2
    let stone = id262("stone");
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-8, 63, -8], [1, 63, 8], stone);
    w.fill_raw([5, 63, -8], [12, 63, 8], stone);
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, 0.5]);
    let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 2000);
    assert_eq!(
        status,
        FollowStatus::Arrived,
        "bridge 26.2: {:?}",
        io.feet()
    );
    assert_eq!(io.places, 3, "bridge 26.2");
    assert_eq!(
        io.overlapping, 0,
        "bridge 26.2: a place overlapped the player"
    );
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-8, 63, -8], [8, 63, 8], stone);
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, 0.5]);
    let status = run(&mut io, follower(), Goal::Block([0, 67, 0]), 2000);
    assert_eq!(status, FollowStatus::Arrived, "tower 26.2: {:?}", io.feet());
    assert_eq!(io.places, 3, "tower 26.2");
    assert_eq!(
        io.overlapping, 0,
        "tower 26.2: a place overlapped the player"
    );
    // 1.8.9
    let mut w = ghast_physics::v1_8::memory_world();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-8, 63, -8], [1, 63, 8], STONE18);
    w.fill_raw([5, 63, -8], [12, 63, 8], STONE18);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 2000);
    assert_eq!(status, FollowStatus::Arrived, "bridge 1.8: {:?}", io.feet());
    let w = flat(2);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let status = run(&mut io, follower(), Goal::Block([0, 67, 0]), 2000);
    assert_eq!(status, FollowStatus::Arrived, "tower 1.8: {:?}", io.feet());
    assert_eq!(
        io.overlapping, 0,
        "tower 1.8: a place overlapped the player"
    );
}

/// A staircase down through dirt to a goal ten lower and ten away, on 26.2, driven by the
/// follower in a client that digs through its crosshair.
#[test]
fn staircase_follower() {
    let cfg = Config::default().with_dig(Some(crate::DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 1.0,
    }));
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
    w.fill_raw([-32, 64, -32], [31, 80, 31], id262("dirt"));
    w.fill_raw([0, 74, 0], [0, 75, 0], 0);
    let f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 74.0, 0.5]);
    let status = run(&mut io, f, Goal::Block([10, 64, 0]), 6000);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
}

/// A closed oak trapdoor at head height in a two-high opening, clicked open through the
/// crosshair (26.2 and 1.8.9).
#[test]
fn trapdoor_follower() {
    let mut w = ghast_physics::modern::memory_world_26_2();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], id262("stone"));
    w.fill_raw([3, 64, -32], [3, 66, 31], id262("stone"));
    w.set_raw(3, 64, 0, 0);
    w.set_raw(
        3,
        65,
        0,
        id262("oak_trapdoor[facing=north,half=bottom,open=false]"),
    );
    let mut io = SimIo::<P262, _>::new(&w, [0.5, 64.0, -2.5]);
    let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(io.clicks, 1);
    let mut w = flat(2);
    w.fill_raw([3, 64, -32], [3, 66, 31], STONE18);
    w.set_raw(3, 64, 0, 0);
    w.set_raw(3, 65, 0, 96 << 4); // trapdoor, facing north, bottom half, closed
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, -2.5]);
    let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(io.clicks, 1);
}

fn run_corridor<P: Physics, W: BlockSource>(w: &W) {
    let d = drive::<P, _>(
        w,
        [62.5, 4.0, 0.5],
        follower(),
        Goal::Xz { x: 119, z: 0 },
        4000,
    );
    eprintln!("{:?} east: {d:?}", P::VERSION);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    let d = drive::<P, _>(w, d.end, follower(), Goal::Xz { x: 62, z: 0 }, 4000);
    eprintln!("{:?} west: {d:?}", P::VERSION);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
}
