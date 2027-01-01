//! At the edge of the loaded terrain, with the goal beyond it: the follower walks up to the edge,
//! waits there for the terrain and goes on as soon as it has loaded, or gives up in the end.
//! Walking while planning on and off, on 1.8.9 and 26.4.

use std::cell::{Cell, RefCell};

use ghast_physics::Keys;

use super::sim_io::SimIo;
use super::{FollowConfig, FollowError, FollowStats, FollowStatus, Follower};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder, PlanError};
use crate::world::BlockSource;
use crate::{Budget, Goal};

const GAVE_UP: FollowStatus = FollowStatus::Failed(FollowError::GaveUp);
const NO_PATH: FollowStatus = FollowStatus::Failed(FollowError::Plan(PlanError::NoPath));

/// The first column (`x >> 4`) that is not loaded at first: the edge is at x 31 / 32.
const EDGE: i32 = 2;
const GOAL: Goal = Goal::Block([60, 64, 0]);

/// A world whose columns from [`Late::edge`] on have not been sent yet, but for some.
struct Late<'w, W> {
    world: &'w W,
    edge: Cell<i32>,
    sent: RefCell<Vec<(i32, i32)>>,
}

impl<W: BlockSource> BlockSource for Late<'_, W> {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        let loaded = self.is_column_loaded(x >> 4, z >> 4);
        loaded.then(|| self.world.raw_block(x, y, z)).flatten()
    }

    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        (cx < self.edge.get() || self.sent.borrow().contains(&(cx, cz)))
            && self.world.is_column_loaded(cx, cz)
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        self.world.build_height()
    }
}

/// Stone, water.
type Ids = [u16; 2];

/// Runs `f18` and `f26` on a 1.8.9 and a 26.4 world (chunks -2..=4) filled by `build`.
fn each(
    build: impl Fn(Ids, &mut dyn FnMut([i32; 3], [i32; 3], u16)),
    f18: impl FnOnce(&ghast_physics::v1_8::MemoryWorld),
    f26: impl FnOnce(&ghast_physics::modern::MemoryWorld264),
) {
    let mut w = ghast_physics::v1_8::memory_world();
    w.load_chunks(-2, -2, 4, 2);
    build([1 << 4, 9 << 4], &mut |a, b, r| w.fill_raw(a, b, r));
    f18(&w);
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-2, -2, 4, 2);
    build([id("stone"), id("water")], &mut |a, b, r| {
        w.fill_raw(a, b, r);
    });
    f26(&w);
}

macro_rules! on_both {
    ($build:expr, $f:ident) => {
        each(
            $build,
            |w| $f::<P18, _>(w, "1.8.9"),
            |w| $f::<P264, _>(w, "26.4"),
        )
    };
}

/// What a run came to.
#[derive(Debug)]
struct Run {
    status: FollowStatus,
    stats: FollowStats,
    /// Ticks since the player first stood in the last block before the edge.
    waited: u32,
    feet: [f64; 3],
}

/// Follows [`GOAL`] from x `start`; before each tick `server` gets the world, the client and the
/// ticks since the player reached the last block before the edge (0: not there yet).
fn run<P: Physics, W: BlockSource>(
    w: &W,
    name: &str,
    start: f64,
    walk: bool,
    mut server: impl FnMut(&Late<'_, W>, &mut SimIo<'_, P, Late<'_, W>>, u32),
) -> Run {
    let late = Late {
        world: w,
        edge: Cell::new(EDGE),
        sent: RefCell::default(),
    };
    let mut io = SimIo::<P, _>::new(&late, [start, 64.0, 0.5]);
    let cfg = FollowConfig::default()
        .with_budget(Budget::nodes(2000))
        .with_walk_while_planning(walk);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(GOAL);
    let mut r = Run {
        status: FollowStatus::Moving,
        stats: f.stats(),
        waited: 0,
        feet: io.feet(),
    };
    for _ in 0..1500 {
        r.waited += u32::from(r.waited > 0 || io.feet()[0] > 31.0);
        server(&late, &mut io, r.waited);
        r.status = f.step(&mut io);
        if r.status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    assert_eq!(io.keys, Keys::NONE, "{name}: keys held");
    (r.stats, r.feet) = (f.stats(), io.feet());
    eprintln!("{name}, walk {walk}: {r:?}");
    r
}

fn plain([stone, _]: Ids, fill: &mut dyn FnMut([i32; 3], [i32; 3], u16)) {
    fill([-32, 63, -32], [79, 63, 47], stone);
}

/// A way one block wide between walls: no other edge block to go to from its end.
fn tunnel([stone, _]: Ids, fill: &mut dyn FnMut([i32; 3], [i32; 3], u16)) {
    fill([-4, 63, -1], [79, 66, 1], stone);
    fill([-3, 64, 0], [78, 65, 0], 0);
}

/// The terrain comes one and three seconds after the player reached the edge: it goes on from
/// there, with a plan every ten ticks of the wait and hardly any other.
fn loads_late<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        for delay in [20, 60] {
            let name = format!("{version} loads after {delay} ticks");
            let r = run::<P, W>(w, &name, 0.5, walk, |late, _, waited| {
                if waited == delay {
                    late.edge.set(100);
                }
            });
            assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
            assert!(r.stats.replans <= delay / 10, "{name}: {r:?}");
            assert!(r.stats.plans <= delay / 10 + 2, "{name}: {r:?}");
            // Some 30 blocks from the edge to the goal.
            assert!(r.waited < delay + 150, "{name}: {r:?}");
        }
    }
}

#[test]
fn terrain_that_loads_late_is_waited_for() {
    on_both!(plain, loads_late);
}

#[test]
fn terrain_that_loads_late_is_waited_for_in_a_tunnel() {
    on_both!(tunnel, loads_late);
}

/// The goal is set with the player standing in the last block before the edge already.
fn starts_at_the_edge<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        let name = format!("{version} starts at the edge");
        let r = run::<P, W>(w, &name, 31.5, walk, |late, _, waited| {
            if waited == 60 {
                late.edge.set(100);
            }
        });
        assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
        assert!(r.stats.plans <= 9, "{name}: {r:?}");
    }
}

#[test]
fn a_goal_set_at_the_edge_waits_too() {
    on_both!(plain, starts_at_the_edge);
    on_both!(tunnel, starts_at_the_edge);
}

/// The columns come one by one, the one straight ahead last: planned again for each, which costs
/// no replan.
fn loads_in_parts<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        for first in [1, 30] {
            let name = format!("{version} loads in parts from tick {first}");
            let mut left = vec![(2, 0), (3, 0), (2, 1), (2, -1), (2, 2), (2, -2)];
            let r = run::<P, W>(w, &name, 0.5, walk, |late, io, waited| {
                let begun = waited >= first || (first == 1 && io.feet()[0] > 25.0);
                if begun && let Some(c) = left.pop() {
                    late.sent.borrow_mut().push(c);
                    if left.is_empty() {
                        late.edge.set(100);
                    }
                }
            });
            assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
            assert!(r.stats.replans <= first / 10, "{name}: {r:?}");
            assert!(r.stats.plans <= 10, "{name}: {r:?}");
        }
    }
}

#[test]
fn terrain_that_loads_in_parts() {
    on_both!(plain, loads_in_parts);
}

/// The terrain never comes: given up at the edge after 90 ticks of waiting (the ninth of the
/// plans ten ticks apart is over the default budget of 8).
fn never_loads<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        let name = format!("{version} never loads");
        let r = run::<P, W>(w, &name, 0.5, walk, |_, _, _| {});
        assert_eq!(r.status, GAVE_UP, "{name}: {r:?}");
        assert!(r.feet[0] > 31.0, "{name}: {r:?}");
        assert!((90..=110).contains(&r.waited), "{name}: {r:?}");
        assert_eq!((r.stats.replans, r.stats.plans), (9, 9), "{name}: {r:?}");
    }
}

#[test]
fn terrain_that_never_loads_is_given_up_at_the_edge() {
    on_both!(plain, never_loads);
    on_both!(tunnel, never_loads);
}

/// The way is blocked in loaded terrain, not at its edge: nothing is waited for. The goal
/// beyond the edge, and in loaded terrain.
fn blocked<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        for loaded in [false, true] {
            let name = format!("{version} blocked, goal loaded {loaded}");
            let r = run::<P, W>(w, &name, 0.5, walk, |late, _, _| {
                if loaded {
                    late.edge.set(100);
                }
            });
            assert_eq!(r.status, NO_PATH, "{name}: {r:?}");
            assert!(r.stats.plans <= 2 && r.stats.replans == 0, "{name}: {r:?}");
        }
    }
}

#[test]
fn a_way_blocked_before_the_edge_is_not_waited_for() {
    let walled = |ids: Ids, fill: &mut dyn FnMut([i32; 3], [i32; 3], u16)| {
        tunnel(ids, fill);
        fill([20, 64, 0], [20, 65, 0], ids[0]);
    };
    on_both!(walled, blocked);
}

/// The edge is in deep water: on 1.8.9 the player keeps afloat while it waits, and swims on. On
/// 26.4 nothing can hold it there: vanilla knows no water within a block of terrain that is not
/// loaded, so it falls to the pool's bottom; it swims up and on from there once more has loaded.
fn swims<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        let name = format!("{version} in water");
        let mut lowest = f64::INFINITY;
        let r = run::<P, W>(w, &name, 0.5, walk, |late, io, waited| {
            if waited > 0 {
                lowest = lowest.min(io.feet()[1]);
            }
            if waited == 60 {
                late.edge.set(100);
            }
        });
        assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
        assert!(version != "1.8.9" || lowest > 62.0, "{name}: {lowest}");
        assert!(r.stats.replans <= 6, "{name}: {r:?}");
    }
}

#[test]
fn the_player_keeps_afloat_at_the_edge() {
    let pool = |ids: Ids, fill: &mut dyn FnMut([i32; 3], [i32; 3], u16)| {
        fill([-32, 50, -32], [79, 63, 47], ids[0]);
        fill([10, 51, -32], [50, 63, 47], ids[1]);
    };
    on_both!(pool, swims);
}

/// Pushed away from the edge while it waits: the follower walks back and goes on waiting.
fn pushed<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        let name = format!("{version} pushed");
        let r = run::<P, W>(w, &name, 0.5, walk, |late, io, waited| {
            if waited == 25 {
                io.push_at.push((io.ticks + 1, [-0.9, 0.4, 0.1]));
            }
            if waited == 100 {
                late.edge.set(100);
            }
        });
        assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
        assert!(r.stats.plans < 14, "{name}: {r:?}");
    }
}

#[test]
fn a_push_at_the_edge() {
    on_both!(plain, pushed);
}

/// A teleport to a place whose chunks come later: the player is there, on the ground still by its
/// own reckoning, before any block of it is known. From 26.x on the client ticks there.
fn teleported_far<P: Physics, W: BlockSource>(w: &W, version: &str) {
    for walk in [true, false] {
        for (from_tick, delay) in [(0, 1), (0, 20), (20, 1), (20, 20)] {
            let name = format!("{version} teleported at {from_tick}, loaded after {delay}");
            let mut ticks = 0;
            let r = run::<P, W>(w, &name, 0.5, walk, |late, io, _| {
                if ticks == from_tick {
                    io.teleport_now([50.5, 90.0, 0.5]);
                }
                if ticks == from_tick + delay {
                    late.edge.set(100);
                }
                ticks += 1;
            });
            assert_eq!(r.status, FollowStatus::Arrived, "{name}: {r:?}");
            assert_eq!(r.stats.replans, 0, "{name}: {r:?}");
        }
    }
    // Terrain that never comes is not waited for without end.
    let mut ticks = 0;
    let r = run::<P, W>(w, version, 0.5, true, |_, io, _| {
        if ticks == 20 {
            io.teleport_now([50.5, 90.0, 0.5]);
        }
        ticks += 1;
    });
    let unknown = FollowStatus::Failed(FollowError::Plan(PlanError::StartUnknown));
    assert_eq!(r.status, unknown, "{version}: {r:?}");
    assert!((100..150).contains(&ticks), "{version}: {ticks} ticks");
}

#[test]
fn a_teleport_out_of_the_loaded_terrain_waits_for_it() {
    each(plain, |_| (), |w| teleported_far::<P264, _>(w, "26.4"));
}
