//! Air under water: stretches with the head under water no longer than the air lasts, from the
//! live air for the stretch the player is in.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    water: u16,
    ice: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    water: 9 << 4,
    ice: 79 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        water: id("water"),
        ice: id("ice"),
    }
}

/// A `fill_raw` of a world.
type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

/// A stone floor (y 63) and a stone block (x 0..len, y 64..=70) through which a flooded
/// tunnel (z -1..=1, y 64..=66) runs along x; the block spans z -`half`..=`half` (the way round
/// it is past that). Start west of it at (-3.5, 64, 0.5), goal east at (len + 2, 64, 0).
fn tunnel(len: i32, half: i32) -> impl Fn(Ids, Fill<'_>) {
    move |ids, fill| {
        fill([-32, 63, -32], [47, 63, 47], ids.stone);
        // `half` 32 or more: across the loaded terrain (chunks -2..=2).
        let (lo, hi) = if half >= 32 { (-32, 47) } else { (-half, half) };
        fill([0, 64, lo], [len - 1, 70, hi], ids.stone);
        fill([0, 64, -1], [len - 1, 66, 1], ids.water);
    }
}

/// Runs `f` on a 1.8.9 and a 26.4 world (chunks -2..=2), each built by `build`.
fn both(
    build: impl Fn(Ids, Fill<'_>),
    mut f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version),
    mut f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version),
) {
    let mut w = super::sim_io::flat(2);
    build(IDS_1_8, &mut |a, b, r| w.fill_raw(a, b, r));
    f18(&w, Version::V1_8);
    let mut m = ghast_physics::modern::memory_world_26_4();
    m.load_chunks(-2, -2, 2, 2);
    build(ids_26_4(), &mut |a, b, r| m.fill_raw(a, b, r));
    f26(&m, Version::V26_4);
}

/// What a run did.
#[derive(Debug)]
struct Outcome {
    status: FollowStatus,
    ticks: u32,
    drowned: u32,
    /// The longest time with the head under water.
    longest_under: i32,
    /// The furthest east the feet went in the tunnel's line (x below 30).
    max_x: f64,
    end: [f64; 3],
}

/// Follows from `feet` to `goal` with `cfg`, the player's air set to `air` first.
fn run<P: Physics, W: BlockSource>(
    w: &W,
    feet: [f64; 3],
    goal: [i32; 3],
    cfg: Config,
    air: i32,
) -> Outcome {
    let mut io = SimIo::<P, W>::new(w, feet);
    io.air = air;
    let mut f = Follower::new(Pathfinder::new(cfg), FollowConfig::default());
    f.goto(Goal::Block(goal));
    let mut o = Outcome {
        status: FollowStatus::Moving,
        ticks: 0,
        drowned: 0,
        longest_under: 0,
        max_x: feet[0],
        end: feet,
    };
    while o.ticks < 4000 {
        o.status = f.step(&mut io);
        if o.status != FollowStatus::Moving {
            break;
        }
        io.advance();
        o.ticks += 1;
        o.longest_under = o.longest_under.max(air - io.air);
        let p = io.feet();
        if p[2].abs() < 2.0 && p[0] < 30.0 {
            o.max_x = o.max_x.max(p[0]);
        }
    }
    o.drowned = io.drowned;
    o.end = io.feet();
    o
}

/// No way round (the block fills the loaded terrain across): a short tunnel is swum through;
/// a long one gets no path and the player stays out of it, where without the air limit
/// (before it existed) the follower swims in and drowns.
#[test]
fn flooded_tunnels_without_a_way_round() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version, len: i32) {
        let goal = [len + 2, 64, 0];
        let o = run::<P, W>(w, [-3.5, 64.0, 0.5], goal, Config::default(), 300);
        eprintln!("{version:?} tunnel {len}: {o:?}");
        assert_eq!(o.drowned, 0, "{version:?} {len}: {o:?}");
        if len < 10 {
            assert_eq!(o.status, FollowStatus::Arrived, "{version:?} {len}: {o:?}");
            assert!(o.longest_under > 20, "{version:?} {len}: {o:?}");
            return;
        }
        assert_ne!(o.status, FollowStatus::Arrived, "{version:?} {len}: {o:?}");
        assert!(o.end[0] < 1.0, "{version:?} {len}: into the tunnel {o:?}");
        let off = Config::default().with_air(false);
        let o = run::<P, W>(w, [-3.5, 64.0, 0.5], goal, off, 300);
        eprintln!("{version:?} tunnel {len}, no air limit: {o:?}");
        assert!(o.drowned > 0, "{version:?} {len}: {o:?}");
    }
    for len in [8, 40] {
        both(
            tunnel(len, 32),
            |w, v| check::<P18, _>(w, v, len),
            |w, v| check::<P264, _>(w, v, len),
        );
    }
}

/// A way round the block: a tunnel swum through without the air limit (it is the cheaper way
/// by the move costs) drowns the player; with it the follower walks round.
#[test]
fn flooded_tunnel_too_long_takes_the_way_round() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let goal = [22, 64, 0];
        let o = run::<P, W>(w, [-3.5, 64.0, 0.5], goal, Config::default(), 300);
        eprintln!("{version:?}: {o:?}");
        assert_eq!(o.status, FollowStatus::Arrived, "{version:?}: {o:?}");
        assert_eq!(o.drowned, 0, "{version:?}: {o:?}");
        assert!(o.longest_under < 20, "{version:?}: {o:?}");
        let off = Config::default().with_air(false);
        let o = run::<P, W>(w, [-3.5, 64.0, 0.5], goal, off, 300);
        eprintln!("{version:?}, no air limit: {o:?}");
        assert!(o.drowned > 0 || o.longest_under > 200, "{version:?}: {o:?}");
    }
    both(tunnel(20, 30), check::<P18, _>, check::<P264, _>);
}

/// Already in a long tunnel with little air left: the follower goes back out the near end
/// (the far one is out of reach of the air), before the air runs out, and walks round. (On
/// 26.4 the swim back may end in the swimming pose under the tunnel's mouth: the next plan
/// starts from the water block below, see `swimming_under_a_ceiling_starts_one_block_lower`.)
#[test]
fn nearly_out_of_air_turns_back() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let o = run::<P, W>(w, [3.5, 64.0, 0.5], [42, 64, 0], Config::default(), 120);
        eprintln!("{version:?}: {o:?}");
        assert_eq!(o.drowned, 0, "{version:?}: {o:?}");
        assert!(o.max_x < 4.0, "{version:?}: deeper into the tunnel {o:?}");
        assert_eq!(o.status, FollowStatus::Arrived, "{version:?}: {o:?}");
    }
    both(tunnel(40, 12), check::<P18, _>, check::<P264, _>);
}

/// A pool `depth` deep (floor at y 63 - `depth`, water up to y 63) spanning x and z
/// -`half`..=`half` in stone; with `ice`, an ice sheet on the top water layer but for a hole at
/// x 5, z 0. Ground (stone, top y 63) round it; the goals stand on it at x `half` + 3.
fn pool(depth: i32, half: i32, ice: bool) -> impl Fn(Ids, Fill<'_>) {
    move |ids, fill| {
        fill([-32, 63 - depth, -32], [47, 63, 47], ids.stone);
        fill([-half, 64 - depth, -half], [half, 63, half], ids.water);
        if ice {
            fill([-half, 63, -half], [half, 63, half], ids.ice);
            fill([5, 63, 0], [5, 63, 0], ids.water);
        }
    }
}

/// A plan from `from` to `goal` with the player's air at `air` (of 300).
fn plan_with_air<W: BlockSource>(
    w: &W,
    version: Version,
    from: [i32; 3],
    goal: [i32; 3],
    air: i32,
) -> Result<crate::Path, crate::PlanError> {
    let pf = Pathfinder::new(Config::default());
    let mut s = pf
        .search(version, from, Goal::Block(goal), Default::default())
        .with_air_supply(Some((air, crate::plan::MAX_AIR)));
    s.step(w, crate::Budget::UNLIMITED)
        .expect("unlimited budget")
}

/// The player can always try to get out: under water with little or no air the planner still
/// finds the way up (open water) or sideways to the nearest air (under an ice sheet), however
/// long the stretch, where refusing it would leave no way out at all.
#[test]
fn deep_water_always_has_a_way_out() {
    fn check<W: BlockSource>(w: &W, version: Version, depth: i32, ice: bool) {
        let goal = [11, 64, 0];
        let starts: &[([i32; 3], i32)] = if ice {
            &[([0, 59, 0], 300), ([0, 59, 0], 0), ([-6, 61, 0], 0)]
        } else {
            &[
                ([0, 64 - depth, 0], 300),
                ([0, 64 - depth, 0], 0),
                ([0, 60, 0], 0),
            ]
        };
        for &(from, air) in starts {
            let p = plan_with_air(w, version, from, goal, air);
            let p = p.unwrap_or_else(|e| panic!("{version:?} {from:?} air {air}: {e}"));
            assert!(!p.partial, "{version:?} {from:?} air {air}: partial");
            assert_eq!(p.steps.last().unwrap().pos, goal, "{version:?} {from:?}");
        }
    }
    for (depth, ice) in [(16, false), (8, true)] {
        both(
            pool(depth, 8, ice),
            |w, v| check(w, v, depth, ice),
            |w, v| check(w, v, depth, ice),
        );
    }
}

/// No air left three blocks into a 40-block flooded tunnel: past the air limit at once, the way
/// out with the least time under water is back through the near end (not on through the
/// tunnel toward the goal, which the move costs alone would pick).
#[test]
fn no_air_in_a_tunnel_goes_back_out() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let o = run::<P, W>(w, [3.5, 64.0, 0.5], [42, 64, 0], Config::default(), 0);
        eprintln!("{version:?}: {o:?}");
        assert!(o.max_x < 4.0, "{version:?}: deeper into the tunnel {o:?}");
        assert!(o.drowned < 40, "{version:?}: {o:?}");
        assert_eq!(o.status, FollowStatus::Arrived, "{version:?}: {o:?}");
    }
    both(tunnel(40, 12), check::<P18, _>, check::<P264, _>);
}

/// The follower swims out of deep water with no air left (before, the plan failed with
/// `NoPath`, the keys were released and the player sank).
#[test]
fn out_of_air_swims_out() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version, feet: [f64; 3]) {
        let o = run::<P, W>(w, feet, [11, 64, 0], Config::default(), 0);
        eprintln!("{version:?} {feet:?}: {o:?}");
        assert_eq!(
            o.status,
            FollowStatus::Arrived,
            "{version:?} {feet:?}: {o:?}"
        );
    }
    both(
        pool(16, 8, false),
        |w, v| check::<P18, _>(w, v, [0.5, 48.0, 0.5]),
        |w, v| check::<P264, _>(w, v, [0.5, 48.0, 0.5]),
    );
    both(
        pool(8, 8, true),
        |w, v| check::<P18, _>(w, v, [0.5, 59.0, 0.5]),
        |w, v| check::<P264, _>(w, v, [0.5, 59.0, 0.5]),
    );
}

/// Swimming (26.x pose, 0.6 high) pressed against a tunnel's ceiling: the feet block has stone
/// right above it, no standing body fits there, and the 0.6-wide box lies in that one column.
/// The start is the water block below (where a standing body fits), not `StartBlocked`.
#[test]
fn swimming_under_a_ceiling_starts_one_block_lower() {
    fn check<W: BlockSource>(w: &W, version: Version) {
        let feet = [0.609, 66.395, -0.567];
        assert_eq!(Pathfinder::start_block(feet), [0, 66, -1]);
        let start = Pathfinder::start_block_in(version, w, feet);
        assert_eq!(start, [0, 65, -1], "{version:?}");
        let pf = Pathfinder::new(Config::default());
        let p = pf.plan(version, w, start, &Goal::Block([-3, 64, 0]));
        assert!(p.is_ok_and(|p| !p.partial), "{version:?}");
    }
    both(tunnel(40, 12), check, check);
}
