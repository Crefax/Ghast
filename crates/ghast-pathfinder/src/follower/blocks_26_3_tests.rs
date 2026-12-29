//! 26.3: the follower through the blocks new in 26.3, in the simulated client of
//! [`super::sim_io`] (clicks, digs and places through the crosshair of the pose the server has).

use super::sim_io::{SimIo, run};
use super::{FollowConfig, FollowStatus, Follower};
use crate::Goal;
use crate::physics::P263;
use crate::plan::{Config, Pathfinder};

fn id(spec: &str) -> u16 {
    ghast_data::v26_3::BlockState::parse(spec)
        .unwrap_or_else(|| panic!("{spec}"))
        .id()
}

fn follower() -> Follower {
    Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
}

/// Stone floor at y = 63 and a stone wall at x = 3 (y 64..=66) with an opening at z = 0.
fn walled() -> ghast_physics::modern::MemoryWorld263 {
    let mut w = ghast_physics::modern::memory_world_26_3();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
    w.fill_raw([3, 64, -32], [3, 66, 31], id("stone"));
    w.fill_raw([3, 64, 0], [3, 65, 0], 0);
    w
}

/// A closed and an open poplar door, both hinges.
#[test]
fn poplar_door() {
    for open in [false, true] {
        for hinge in ["left", "right"] {
            let mut w = walled();
            for (y, half) in [(64, "lower"), (65, "upper")] {
                w.set_raw(
                    3,
                    y,
                    0,
                    id(&format!(
                        "poplar_door[facing=east,half={half},hinge={hinge},open={open}]"
                    )),
                );
            }
            let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -3.5]);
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
}

/// A closed poplar fence gate in a poplar fence (1.5 high: no jumping over it).
#[test]
fn poplar_fence_gate() {
    let mut w = ghast_physics::modern::memory_world_26_3();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
    w.fill_raw(
        [3, 64, -32],
        [3, 64, 31],
        id("poplar_fence[east=false,north=true,south=true,waterlogged=false,west=false]"),
    );
    w.set_raw(
        3,
        64,
        0,
        id("poplar_fence_gate[facing=east,in_wall=false,open=false,powered=false]"),
    );
    let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -2.5]);
    let status = run(&mut io, follower(), Goal::Block([7, 64, 1]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(io.clicks, 1);
}

/// A closed poplar trapdoor at head height in a two-high opening.
#[test]
fn poplar_trapdoor() {
    let mut w = walled();
    w.set_raw(
        3,
        65,
        0,
        id("poplar_trapdoor[facing=north,half=bottom,open=false,powered=false,waterlogged=false]"),
    );
    let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, -2.5]);
    let status = run(&mut io, follower(), Goal::Block([6, 64, 0]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", io.feet());
    assert_eq!(io.clicks, 1);
}

/// Up a staircase of half steps (concrete slabs, bottom and double) and the matching
/// concrete stairs, to a goal three blocks higher.
#[test]
fn concrete_slab_staircase() {
    let bottom = id("white_concrete_slab[type=bottom,waterlogged=false]");
    let double = id("white_concrete_slab[type=double,waterlogged=false]");
    let stairs =
        id("red_concrete_stairs[facing=east,half=bottom,shape=straight,waterlogged=false]");
    for (name, step) in [("slabs", None), ("stairs", Some(stairs))] {
        let mut w = ghast_physics::modern::memory_world_26_3();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
        // x = 2k + 2: a half step at height k, x = 2k + 3: a full block (k = 0, 1, 2).
        for k in 0..3 {
            let x = 2 * k + 2;
            w.fill_raw([x, 64, -1], [x + 1, 63 + k, 1], double);
            w.fill_raw([x, 64 + k, -1], [x, 64 + k, 1], step.unwrap_or(bottom));
            w.fill_raw([x + 1, 64 + k, -1], [x + 1, 64 + k, 1], double);
        }
        w.fill_raw([8, 64, -1], [10, 66, 1], double);
        let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([9, 67, 0]), 2000);
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
    }
}

/// Shelf mushrooms (ledges at y 0.375..0.6875 that bounce 0.75): the planner does not
/// stand on a partial block that floats above its cell's bottom (`moves::spot`), so a
/// mushroom is an obstacle: walked around in the open, and no plan when it is the only
/// step onto a platform 1.5 high (a bottom slab in its place is climbed, see the check).
#[test]
fn shelf_mushroom_is_an_obstacle() {
    let mut w = ghast_physics::modern::memory_world_26_3();
    w.load_chunks(-2, -2, 2, 2);
    w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
    w.fill_raw(
        [3, 64, -1],
        [3, 64, 1],
        id("shelf_mushroom[age=1,facing=west]"),
    );
    let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
    let status = run(&mut io, follower(), Goal::Block([7, 64, 0]), 1500);
    assert_eq!(status, FollowStatus::Arrived, "around: {:?}", io.feet());

    for (step, arrives) in [
        ("shelf_mushroom[age=1,facing=west]", false),
        ("smooth_stone_slab[type=bottom,waterlogged=false]", true),
    ] {
        let mut w = ghast_physics::modern::memory_world_26_3();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-32, 63, -32], [31, 63, 31], id("stone"));
        w.fill_raw([4, 64, -32], [10, 64, 31], id("stone"));
        w.fill_raw(
            [4, 65, -32],
            [10, 65, 31],
            id("smooth_stone_slab[type=bottom,waterlogged=false]"),
        );
        w.set_raw(3, 64, 0, id(step));
        let mut io = SimIo::<P263, _>::new(&w, [0.5, 64.0, 0.5]);
        let status = run(&mut io, follower(), Goal::Block([6, 65, 0]), 2000);
        assert_eq!(
            status == FollowStatus::Arrived,
            arrives,
            "{step}: {status:?} {:?}",
            io.feet()
        );
    }
}
