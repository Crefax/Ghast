//! The follower's safety rules, driven in the physics like [`super::tests`]: setbacks, hazards,
//! pushes, mid-air replans, unreachable goals.

use super::sim_io::{SimIo, drive_io, flat};
use super::{FollowConfig, FollowError, FollowStatus, Follower};
use crate::Goal;
use crate::physics::P18;
use crate::plan::{Config, Pathfinder, PlanError};

const STONE18: u16 = 1 << 4;

fn follower() -> Follower {
    Follower::new(Pathfinder::new(Config::default()), FollowConfig::default())
}

/// An anticheat sets the player back on one move every time: the follower avoids the move
/// after the second setback instead of replanning the same path forever. In a 1-wide
/// corridor (no other way) it ends with no path; in the open it goes round.
#[test]
fn setback_loops_end() {
    let m = ([9, 64, 0], [10, 64, 0]);
    let mut w = flat(2);
    w.fill_raw([-2, 64, -1], [24, 65, 1], STONE18);
    w.fill_raw([0, 64, 0], [22, 65, 0], 0);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.setback_on = Some(m);
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 4000);
    eprintln!("corridor: {d:?}, {} setbacks, {:?}", io.setbacks, f.stats());
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    // Momentum after a setback at the cell's edge may carry the standing player over once
    // more; those count as loose setbacks.
    assert!(io.setbacks <= 8 && d.ticks < 400, "{d:?}");
    assert_eq!(f.stats().setbacks, io.setbacks);

    let w = flat(2);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.setback_on = Some(m);
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 4000);
    eprintln!("open: {d:?}, {} setbacks, {:?}", io.setbacks, f.stats());
    // The simulated anticheat judges block crossings, so a diagonal that cuts through the
    // same crossing is set back too: each such move is avoided after two setbacks.
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    assert!(
        f.stats().replans <= f.stats().setbacks / 2,
        "{:?}",
        f.stats()
    );
}

/// 1.8 still lava.
const LAVA18: u32 = 11 << 4;

/// Drives `f` with `io` toward `goal` for at most `max` ticks; also returns whether the
/// keys were still pressed in the air after a fall deeper than `deep`.
fn drive_watching(
    io: &mut SimIo<'_, P18, ghast_physics::v1_8::MemoryWorld>,
    f: &mut Follower,
    goal: Goal,
    max: u32,
    deep: f64,
) -> (FollowStatus, bool) {
    use super::Io;
    f.goto(goal);
    let mut top = io.feet()[1];
    let mut pressed_deep = false;
    for _ in 0..max {
        let status = f.step(io);
        if status != FollowStatus::Moving {
            return (status, pressed_deep);
        }
        let o = io.observation();
        top = if o.on_ground {
            o.pos[1]
        } else {
            top.max(o.pos[1])
        };
        if !o.on_ground && top - o.pos[1] > deep && io.keys != ghast_physics::Keys::NONE {
            pressed_deep = true;
        }
        io.advance();
    }
    (FollowStatus::Moving, pressed_deep)
}

/// A flat world with a 6-deep pit (floor at y 57) along the way at z 1..=4.
fn beside_a_pit() -> ghast_physics::v1_8::MemoryWorld {
    let mut w = flat(2);
    w.fill_raw([-2, 57, 1], [20, 57, 4], STONE18);
    w.fill_raw([-2, 58, 1], [20, 63, 4], 0);
    w
}

/// A push throws the player off the edge into a 6-deep pit beside the way (no block
/// changes: nothing for the watch to see). The guard lets go of the keys once the fall
/// passes the allowed drop, avoids the move and plans again after landing at the bottom
/// (no way out: no path).
#[test]
fn deep_fall_ends_the_leg() {
    let w = beside_a_pit();
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.push_at = vec![(10, [0.0, 0.2, 0.45])];
    let mut f = follower();
    let (status, pressed) = drive_watching(&mut io, &mut f, Goal::Block([12, 64, 0]), 600, 3.6);
    eprintln!(
        "{status:?} {:?} {:?} hurts {}",
        io.feet(),
        f.stats(),
        io.hurts
    );
    // Planned again only after landing at the bottom.
    assert_eq!(io.feet()[1], 58.0, "did not land: {:?}", io.feet());
    assert_eq!(f.stats().hazards, 1, "{:?}", f.stats());
    assert!(!pressed, "keys held while falling deep");
    assert_eq!(
        status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath))
    );
}

/// A push throws the player into lava beside the way: the follower stops instead of
/// wading on toward the goal, plans its shortest way out of the lava and goes on from the
/// shore, never back in.
#[test]
fn lava_contact_ends_the_leg() {
    use super::Io;
    let mut w = flat(2);
    w.fill_raw([-2, 62, 1], [20, 62, 4], STONE18);
    w.fill_raw([-2, 63, 1], [20, 63, 4], LAVA18 as u16);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.push_at = vec![(10, [0.0, 0.2, 0.45])];
    let mut f = follower();
    f.goto(Goal::Block([12, 64, 0]));
    let t = crate::class::table(crate::Version::V1_8);
    let (mut status, mut lava, mut left) = (FollowStatus::Moving, 0u32, false);
    let mut lava_x = (f64::INFINITY, f64::NEG_INFINITY);
    for _ in 0..600 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
        let p = io.observation().pos;
        if super::touches_hazard(t, &w, p) {
            assert!(!left, "back in the lava at {p:?}");
            lava += 1;
            lava_x = (lava_x.0.min(p[0]), lava_x.1.max(p[0]));
        } else if lava > 0 {
            left = true;
        }
    }
    eprintln!(
        "{status:?} {:?} {:?} hurts {}, {lava} ticks in lava over x {lava_x:?}",
        io.feet(),
        f.stats(),
        io.hurts
    );
    assert!(f.stats().hazards >= 1, "{:?}", f.stats());
    assert_eq!(status, FollowStatus::Arrived);
    // Out the shortest way (to the side it came from), not along the lava to the goal.
    assert!(lava_x.1 - lava_x.0 < 1.5, "waded through lava: {lava_x:?}");
    // Lava holds a player to about 0.02 blocks a tick.
    assert!(lava <= 150, "{lava} ticks in lava");
}

/// The server puts the player three blocks up in the air mid-way: the next plan waits for the
/// landing and starts from the block the player lands in, not from one it falls through.
#[test]
fn no_plan_in_mid_air() {
    let w = flat(2);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.teleport_in(10, [5.5, 67.0, 3.5]);
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 600);
    let start = f.path().map(|p| p.steps[0].pos);
    eprintln!("{d:?} {:?} start {start:?}", f.stats());
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    assert_eq!(d.plans, 2, "{d:?}");
    assert_eq!(start, Some([5, 64, 3]));
}

/// A knockback throws the player back along its only way (a 1-wide corridor): the move it
/// was on is not blamed (no ban), so the goal stays reachable.
#[test]
fn knockback_does_not_ban_the_move() {
    let mut w = flat(2);
    w.fill_raw([-2, 64, -1], [12, 65, 1], STONE18);
    w.fill_raw([-1, 64, 0], [12, 65, 0], 0);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.push_at = vec![(30, [-4.0, 0.4, 0.0])];
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([20, 64, 0]), 1000);
    eprintln!("{d:?} {:?}", f.stats());
    assert_eq!(f.stats().pushed_replans, 1, "{:?}", f.stats());
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
}

/// Hurt on the way (an attack): the follower checks the end with a fresh plan instead of
/// reporting arrival from the leg it was hurt in.
#[test]
fn hurt_leg_is_not_reported_arrived() {
    let w = flat(2);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.hurt_at = vec![6];
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([10, 64, 0]), 600);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    assert_eq!(d.plans, 2, "{d:?}");
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let d = drive_io(&mut io, &mut f, Goal::Block([10, 64, 0]), 600);
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
}

/// A flat world of chunks -r..=r with a goal block sealed in stone at `g`.
fn sealed(r: i32, g: [i32; 3]) -> ghast_physics::v1_8::MemoryWorld {
    let mut w = flat(r);
    w.fill_raw([g[0] - 1, 64, g[2] - 1], [g[0] + 1, 66, g[2] + 1], STONE18);
    w.fill_raw([g[0], 64, g[2]], [g[0], 65, g[2]], 0);
    w
}

/// A sealed goal in a world larger than the node budget: every search ends at the budget,
/// not exhausted. After the first search reached the closest point, a second one from
/// there that finds nothing closer ends the goal (no walking back and forth between
/// searches until the replan budget runs out).
#[test]
fn capped_search_without_progress_ends() {
    let w = sealed(6, [90, 64, 90]);
    let f = Follower::new(
        Pathfinder::new(Config::default().with_max_nodes(10_000)),
        FollowConfig::default(),
    );
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let mut f = f;
    let d = drive_io(&mut io, &mut f, Goal::Block([90, 64, 90]), 20_000);
    eprintln!("{d:?} {:?}", f.stats());
    assert_eq!(
        d.status,
        FollowStatus::Failed(FollowError::Plan(PlanError::NoPath)),
        "{d:?}"
    );
    assert!(d.plans <= 2, "{d:?} {:?}", f.stats());
}

/// The measured case: a sealed goal on a 33 × 33 chunk flat world (more than the default
/// 250 000 nodes). Prints ticks, plans, nodes and the worst follower tick.
#[test]
#[ignore = "measurement, about a minute"]
fn unreachable_on_a_big_world() {
    let w = sealed(16, [200, 64, 200]);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([200, 64, 200]), 20_000);
    eprintln!("{d:?} {:?}", f.stats());
}

/// A hungry player (food 6) cannot sprint: the plan check runs the live player, so it
/// fails the 3-block gap jump (it needs a sprint) and the follower walks round the trench
/// at once instead of refusing the jump at its edge and replanning there.
#[test]
fn plan_check_uses_the_live_player() {
    let mut w = flat(2);
    w.fill_raw([5, 63, -20], [7, 63, 20], 0);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    io.set_food(6);
    let mut f = follower();
    let d = drive_io(&mut io, &mut f, Goal::Block([12, 64, 0]), 2000);
    eprintln!("{d:?} {:?}", f.stats());
    assert_eq!(d.status, FollowStatus::Arrived, "{d:?}");
    assert_eq!(f.stats().replans, 0, "{:?}", f.stats());
    assert!(
        f.path().is_some_and(|p| !p
            .steps
            .iter()
            .any(|s| matches!(s.kind, crate::MoveKind::Parkour { gap: 3 }))),
        "{:?}",
        f.path()
    );
}

/// A pillar appears in a side column of a diagonal step ahead: watched, so the follower
/// plans again before it brushes or runs into it.
#[test]
fn diagonal_side_column_is_watched() {
    let w = flat(2);
    let pillar = [([7, 64, 6], STONE18.into()), ([7, 65, 6], STONE18.into())];
    let (s, plans, _, _) = super::sim_io::drive_changing::<P18, _>(
        &w,
        [0.5, 64.0, 0.5],
        Goal::Block([12, 64, 12]),
        8,
        &pillar,
        [7.5, 6.5],
    );
    assert_eq!(s, FollowStatus::Arrived);
    assert_eq!(plans, 2);
}

/// A wall appears near the start while a plan spreads over several ticks: the search
/// already read (and cached) those blocks, so the snapshot taken at its end holds the wall.
/// The first check after the plan validates the moves ahead anyway and plans again before
/// the player walks into it.
#[test]
fn change_during_a_long_plan_is_seen() {
    let w = flat(3);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let mut f = Follower::new(
        Pathfinder::new(Config::default()),
        // Without the simulated check (which would read the new wall and plan round it).
        FollowConfig::default()
            .with_budget(crate::Budget::nodes(4))
            .with_verify(false),
    );
    f.goto(Goal::Block([30, 64, 0]));
    let mut status = FollowStatus::Moving;
    for t in 0..2000 {
        if t == 2 {
            assert!(f.is_planning());
            for z in -8..=8 {
                for y in 64..=65 {
                    io.world.set.insert([1, y, z], STONE18.into());
                }
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    let st = f.stats();
    eprintln!("{status:?} {st:?}");
    assert_eq!(status, FollowStatus::Arrived);
    assert_eq!((st.replans, st.world_replans), (0, 1), "{st:?}");
}

/// A wall appears in the water ahead while the player swims: watched while swimming too,
/// so it swims round it after a replan instead of getting stuck on it.
#[test]
fn swimming_paths_are_watched() {
    const WATER18: u32 = 9 << 4;
    let mut w = flat(2);
    w.fill_raw([3, 59, -32], [20, 59, 47], STONE18);
    w.fill_raw([3, 60, -32], [20, 63, 47], WATER18 as u16);
    let mut io = SimIo::<P18, _>::new(&w, [0.5, 64.0, 0.5]);
    let mut f = follower();
    f.goto(Goal::Block([24, 64, 0]));
    let mut status = FollowStatus::Moving;
    let mut placed = false;
    for _ in 0..3000 {
        if !placed && io.feet()[0] > 7.0 {
            placed = true;
            assert!(!super::Io::observation(&io).on_ground, "{:?}", io.feet());
            for z in -1..=1 {
                for y in 60..=64 {
                    io.world.set.insert([13, y, z], STONE18.into());
                }
            }
        }
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    let st = f.stats();
    eprintln!("{status:?} {st:?} {:?}", io.feet());
    assert!(placed);
    assert_eq!(status, FollowStatus::Arrived);
    assert_eq!((st.replans, st.world_replans), (0, 1), "{st:?}");
}
