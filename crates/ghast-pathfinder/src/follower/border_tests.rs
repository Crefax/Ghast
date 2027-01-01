//! The world border: the player beyond it or in its last half block walks back in, and a border
//! that moves over the way is noticed.

use std::cell::Cell;

use ghast_physics::WorldBorder;

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower};
use crate::physics::{P12, P16, P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, MemorySource};

/// A world with a border that can move.
struct Bordered<'w> {
    world: &'w MemorySource,
    border: Cell<WorldBorder>,
}

impl BlockSource for Bordered<'_> {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.raw_block(x, y, z)
    }

    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.world.is_column_loaded(cx, cz)
    }

    fn world_border(&self) -> Option<WorldBorder> {
        Some(self.border.get())
    }
}

/// A border of `size` blocks round (0, 0).
fn round(size: f64) -> WorldBorder {
    WorldBorder {
        center_x: 0.0,
        center_z: 0.0,
        size,
    }
}

fn floor<P: Physics>() -> MemorySource {
    let mut w = MemorySource::new();
    let stone = P::VERSION.block_state("stone").unwrap();
    w.fill([-40, 63, -40], [40, 63, 40], stone);
    w
}

struct Went {
    status: FollowStatus,
    feet: [f64; 3],
    ticks: u32,
    f: Follower,
}

/// Follows `goal` from `feet`; before each tick `each` gets the world and the tick.
fn go<P: Physics>(
    w: &Bordered<'_>,
    feet: [f64; 3],
    goal: [i32; 3],
    mut each: impl FnMut(&Bordered<'_>, u32),
) -> Went {
    let mut io = SimIo::<P, _>::new(w, feet);
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(Goal::Block(goal));
    let mut status = FollowStatus::Moving;
    while io.ticks < 1200 {
        each(w, io.ticks);
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    Went {
        status,
        feet: io.feet(),
        ticks: io.ticks,
        f,
    }
}

fn walks_back_in<P: Physics>() {
    let (world, v) = (floor::<P>(), P::VERSION);
    let mut bad = Vec::new();
    for size in [20.0, 21.0, 21.8] {
        let w = Bordered {
            world: &world,
            border: Cell::new(round(size)),
        };
        // Beyond the border, far and near, at a corner; in the last, half block.
        for x in [25.5, 12.5, 11.5, 11.2, 10.9, 10.6, 10.4, 10.2] {
            for z in [0.5, x] {
                // 1.8 and 1.12 take a player less than a block beyond the border for one inside
                // (unless it came from further out), and every block out there for a full cube:
                // off a corner it cannot move at all. 26.x holds it on to the corner too, which
                // costs a try or two.
                let old = matches!(P::VERSION, crate::Version::V1_8 | crate::Version::V1_12);
                let past = x - size / 2.0;
                let corner = z == x && past > 0.0 && past < 1.5;
                if old && corner && past < 1.0 {
                    continue;
                }
                let tries = if corner { 2 } else { 0 };
                let r = go::<P>(&w, [x, 64.0, z], [2, 64, 0], |_, _| ());
                let s = r.f.stats();
                if r.status != FollowStatus::Arrived || s.replans > tries {
                    bad.push(format!(
                        "size {size} from {x} {z}: {:?} at {:?} {s:?}",
                        r.status, r.feet
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{v:?}: {bad:#?}");
}

#[test]
fn a_player_beyond_the_border_walks_back_in() {
    walks_back_in::<P18>();
    walks_back_in::<P12>();
    walks_back_in::<P16>();
    walks_back_in::<P264>();
}

/// From beyond the border to a goal far along it: in at some place, and never out again.
#[test]
fn a_goal_far_along_the_border() {
    fn check<P: Physics>() {
        let (world, v) = (floor::<P>(), P::VERSION);
        for size in [60.0, 61.0] {
            let w = Bordered {
                world: &world,
                border: Cell::new(round(size)),
            };
            for (x, goal) in [
                (33.5, [29, 64, 28]),
                (31.2, [29, 64, 28]),
                (33.5, [20, 64, 28]),
            ] {
                let r = go::<P>(&w, [x, 64.0, -27.5], goal, |_, _| ());
                let s = r.f.stats();
                let name = format!("{v:?} size {size} from {x} to {goal:?}");
                assert_eq!(r.status, FollowStatus::Arrived, "{name}: {s:?}");
                assert_eq!((s.replans, s.world_replans), (0, 0), "{name}: {s:?}");
            }
        }
    }
    check::<P18>();
    check::<P12>();
    check::<P16>();
    check::<P264>();
}

/// The goal inside, a way along the border; the border moves in over the way ahead while the
/// player walks: planned again round it before it gets there, once per block it moves at most.
fn moves_over_the_way<P: Physics>() {
    let (mut world, v) = (floor::<P>(), P::VERSION);
    // A wall across from z -40 to 7: the way round its end is at z 8, that through the door in
    // it at z -6 longer. The border closes the first.
    let stone = v.block_state("stone").unwrap();
    world.fill([0, 64, -40], [0, 66, 7], stone);
    world.fill([0, 64, -6], [0, 66, -6], 0);
    let w = Bordered {
        world: &world,
        border: Cell::new(round(40.0)),
    };
    let r = go::<P>(&w, [-9.5, 64.0, 5.5], [5, 64, 5], |w, t| {
        if t == 10 {
            w.border.set(WorldBorder {
                center_z: -4.0,
                ..round(24.0)
            });
        }
    });
    let s = r.f.stats();
    eprintln!(
        "{v:?}: {:?} at {:?} after {} ticks, {s:?}",
        r.status, r.feet, r.ticks
    );
    assert_eq!(r.status, FollowStatus::Arrived, "{v:?}: {s:?}");
    assert_eq!(s.replans, 0, "{v:?}: {s:?}");
    assert_eq!(s.world_replans, 1, "{v:?}: {s:?}");

    // One that keeps moving, about as fast as the player runs: it overtakes the player at the
    // start and stays near it most of the way.
    let world = floor::<P>();
    let w = Bordered {
        world: &world,
        border: Cell::new(round(60.0)),
    };
    let r = go::<P>(&w, [-25.5, 64.0, 0.5], [3, 64, 3], |w, t| {
        w.border.set(round((52.0 - f64::from(t) * 0.5).max(12.0)));
    });
    let s = r.f.stats();
    eprintln!(
        "{v:?} slow: {:?} at {:?} after {} ticks, {s:?}",
        r.status, r.feet, r.ticks
    );
    assert_eq!(r.status, FollowStatus::Arrived, "{v:?}: {s:?}");
    assert_eq!(s.replans, 0, "{v:?}: {s:?}");
    assert!(s.plans < 30, "{v:?}: {s:?}");
}

#[test]
fn a_border_that_moves_over_the_way() {
    moves_over_the_way::<P18>();
    moves_over_the_way::<P264>();
}

/// A goal beyond the border from inside it: still a way to the border and no further.
#[test]
fn a_goal_beyond_the_border_is_not_walked_to() {
    fn check<P: Physics>() {
        let world = floor::<P>();
        let w = Bordered {
            world: &world,
            border: Cell::new(round(21.0)),
        };
        for x in [0.5, 10.2] {
            let r = go::<P>(&w, [x, 64.0, 0.5], [20, 64, 0], |_, _| ());
            let s = r.f.stats();
            assert_ne!(r.status, FollowStatus::Arrived, "{:?}", P::VERSION);
            assert!(r.feet[0] < 10.3, "{:?}: {:?}", P::VERSION, r.feet);
            assert_eq!(s.replans, 0, "{:?} from {x}: {s:?}", P::VERSION);
        }
    }
    check::<P18>();
    check::<P264>();
}
