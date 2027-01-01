//! An item in use on the way (a meal, a drawn bow, a shield: another task's, which leaves the walk
//! the keys): the player walks at a fifth of its speed and does not sprint.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower, Io};
use crate::Goal;
use crate::physics::{P12, P16, P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;

/// A strip three wide along x with a gap of `gap` blocks from x 10 on, void below.
fn strip(gap: i32, stone: u16, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
    fill([-32, 63, -32], [47, 63, 47], 0);
    fill([-8, 63, -1], [9, 63, 1], stone);
    fill([10 + gap, 63, -1], [30, 63, 1], stone);
}

/// How a walk over the gap went.
struct Went {
    status: FollowStatus,
    /// The player's lowest feet height.
    lowest: f64,
    ticks: u32,
    /// The tick of the jump over the gap.
    left_floor: u32,
    replans: u32,
}

fn walk<P: Physics, W: BlockSource>(w: &W, using: std::ops::Range<u32>) -> Went {
    let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
    io.using = using;
    let mut f = Follower::new(
        Pathfinder::new(Config::default().with_doors(false)),
        FollowConfig::default(),
    );
    f.goto(Goal::Block([20, 64, 0]));
    let (mut status, mut lowest, mut left_floor) = (FollowStatus::Moving, 64.0f64, 0);
    while io.ticks < 1900 && status == FollowStatus::Moving && lowest > 50.0 {
        status = f.step(&mut io);
        io.advance();
        lowest = lowest.min(io.feet()[1]);
        if left_floor == 0 && !io.observation().on_ground {
            left_floor = io.ticks;
        }
    }
    Went {
        status,
        lowest,
        ticks: io.ticks,
        left_floor,
        replans: f.stats().replans,
    }
}

fn used_at_any_tick<P: Physics, W: BlockSource>(w: &W, gap: i32) {
    let v = P::VERSION;
    let plain = walk::<P, W>(w, 0..0);
    assert_eq!(plain.status, FollowStatus::Arrived, "{v:?} gap {gap}");
    let jump = plain.left_floor;
    let (mut fell, mut bad) = (Vec::new(), Vec::new());
    for n in 0..plain.ticks {
        // A meal, several in a row, a shield held for good: that is not waited out.
        for len in [32, 100, 2000] {
            let r = walk::<P, W>(w, n..n + len);
            let ended = if len < 2000 {
                r.status == FollowStatus::Arrived && r.replans == 0
            } else {
                r.status != FollowStatus::Moving
            };
            if r.lowest < 63.9 {
                fell.push((n, len));
            } else if !ended {
                bad.push((n, len, r.status, r.replans));
            }
        }
    }
    eprintln!(
        "{v:?} gap {gap}, jump at tick {jump} of {}: fell {fell:?}, bad {bad:?}",
        plain.ticks
    );
    // Begun in the flight, the jump is lost: nothing the keys do carries the player over.
    assert!(
        fell.iter().all(|&(n, _)| n + 1 >= jump),
        "{v:?} gap {gap}: {fell:?}, jump at {jump}"
    );
    assert!(bad.is_empty(), "{v:?} gap {gap}: {bad:?}");
}

/// A name, the height of the floor at some columns, and the goal.
type Course = (&'static str, Vec<([i32; 2], f64)>, [i32; 3]);

/// Courses without a gap, and the goal of each from (0, 64, 0): every column given by its floor's
/// height over y 63, half a block being a slab.
fn courses() -> Vec<Course> {
    let line = |h: &[f64]| -> Vec<([i32; 2], f64)> {
        let wide = |x: i32| (-1..=1).map(move |z| [x, z]);
        let h = h.iter().enumerate();
        h.flat_map(|(x, &h)| wide(x as i32 - 1).map(move |p| (p, h)))
            .collect()
    };
    // One wide: along x to x 4, then along z, with a step up (`first` cells after the turn).
    let turn = |first: i32| -> Vec<([i32; 2], f64)> {
        let x = (-1..=4).map(|x| ([x, 0], 0.0));
        x.chain((1..=6).map(|z| ([4, z], if z > first { 1.0 } else { 0.0 })))
            .collect()
    };
    vec![
        (
            "a step up",
            line(&[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            [5, 65, 0],
        ),
        (
            "a step up from the start",
            line(&[0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            [3, 65, 0],
        ),
        (
            "stairs up",
            line(&[0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0]),
            [5, 67, 0],
        ),
        (
            "stairs down",
            line(&[3.0, 3.0, 3.0, 2.0, 1.0, 0.0, 0.0, 0.0]),
            [5, 64, 0],
        ),
        (
            "slabs up",
            line(&[0.0, 0.0, 0.0, 0.5, 1.0, 1.5, 2.0, 2.0]),
            [5, 66, 0],
        ),
        (
            "a slab, then a block up",
            line(&[0.0, 0.0, 0.0, 0.5, 1.5, 1.5, 1.5]),
            [4, 65, 0],
        ),
        ("a corner", turn(6), [4, 64, 5]),
        ("a step up at a corner", turn(0), [4, 65, 5]),
        ("a step up after a corner", turn(1), [4, 65, 5]),
    ]
}

/// A use that never ends slows the walk, and that is all: steps up are still jumped onto.
fn climbs<P: Physics>() {
    let v = P::VERSION;
    let raw = |name: &str| v.block_state(name).unwrap();
    let (stone, slab) = (raw("stone"), raw("stone_slab"));
    let mut bad = Vec::new();
    for (name, columns, goal) in courses() {
        let mut w = crate::MemorySource::new();
        for &([x, z], h) in &columns {
            let top = 63 + h.floor() as i32;
            w.fill([x, 60, z], [x, top, z], stone);
            if h.fract() > 0.0 {
                w.set([x, top + 1, z], slab);
            }
        }
        let start = columns.iter().find(|c| c.0 == [0, 0]).unwrap().1;
        for from in (0..40).step_by(3) {
            let mut io = SimIo::<P, _>::new(&w, [0.5, 64.0 + start, 0.5]);
            io.using = from..u32::MAX;
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            f.goto(Goal::Block(goal));
            let mut status = FollowStatus::Moving;
            while status == FollowStatus::Moving && io.ticks < 1500 {
                status = f.step(&mut io);
                io.advance();
            }
            let s = f.stats();
            // (A path down stairs jumps over some; a use that begins after the plan was made is
            // waited out there, then the way down is walked.)
            let jumps = u32::from(name == "stairs down");
            if status != FollowStatus::Arrived || s.replans > jumps {
                bad.push(format!(
                    "{name}, used from {from}: {status:?} at {:?} tick {}, {} replans",
                    io.feet(),
                    io.ticks,
                    s.replans
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{v:?}: {bad:#?}");
}

#[test]
fn steps_are_climbed_with_an_item_in_use_1_8() {
    climbs::<P18>();
}

#[test]
fn steps_are_climbed_with_an_item_in_use_1_12() {
    climbs::<P12>();
}

#[test]
fn steps_are_climbed_with_an_item_in_use_1_16() {
    climbs::<P16>();
}

#[test]
fn steps_are_climbed_with_an_item_in_use_26_4() {
    climbs::<P264>();
}

#[test]
fn an_item_used_on_the_way_over_a_gap() {
    for gap in [2, 3, 4] {
        let mut w = super::sim_io::flat(2);
        strip(gap, 1 << 4, |a, b, r| w.fill_raw(a, b, r));
        used_at_any_tick::<P18, _>(&w, gap);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        strip(gap, stone, |a, b, r| w.fill_raw(a, b, r));
        used_at_any_tick::<P264, _>(&w, gap);
    }
}
