//! How a goal ends: where an area goal stops, and what interrupts one.

use super::sim_io;
use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};

mod area {
    //! Area goals (`Y`, `Near`, `Xz`) end standing on a floor when one is a few nodes past the
    //! first swimming or climbing node that reaches them; released there, the player stays.

    use super::sim_io::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::moves::NodeKind;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        /// A ladder on the west face of a block (facing west).
        ladder: u16,
        water: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        ladder: 65 << 4 | 4,
        water: 9 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            ladder: id("ladder[facing=west]"),
            water: id("water"),
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// `Y(70)` up a ladder on a tower's west face whose top is the goal height too.
        LadderUp,
        /// `Xz` of a ladder column, from the top of a 2-high tower: its foot is a floor.
        LadderDown,
        /// `Near` a point in a 2-deep pool with a 1-block island in reach.
        Pool,
    }

    /// Builds `course` on a stone floor (y 63); its start feet and goal.
    fn build(
        course: Course,
        ids: Ids,
        mut fill: impl FnMut([i32; 3], [i32; 3], u16),
    ) -> ([f64; 3], Goal) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        match course {
            Course::LadderUp => {
                fill([3, 64, -1], [5, 69, 1], ids.stone);
                fill([2, 64, 0], [2, 70, 0], ids.ladder);
                ([-3.5, 64.0, 0.5], Goal::Y(70))
            }
            Course::LadderDown => {
                fill([3, 64, -1], [5, 65, 1], ids.stone);
                fill([2, 64, 0], [2, 66, 0], ids.ladder);
                ([4.5, 66.0, 0.5], Goal::Xz { x: 2, z: 0 })
            }
            Course::Pool => {
                fill([1, 62, -4], [9, 63, 4], ids.water);
                fill([1, 61, -4], [9, 61, 4], ids.stone);
                fill([4, 62, 0], [4, 63, 0], ids.stone);
                let goal = Goal::Near {
                    pos: [4, 63, 0],
                    radius: 2.5,
                };
                ([-2.5, 64.0, 0.5], goal)
            }
        }
    }

    /// The plan ends on a floor; the follower arrives there and the player is still there 40
    /// ticks after the keys were released.
    fn ends_on_a_floor<P: Physics, W: BlockSource>(
        w: &W,
        version: Version,
        c: Course,
        s: [f64; 3],
        goal: Goal,
    ) {
        let name = format!("{version:?} {c:?}");
        let from = Pathfinder::start_block_in(version, w, s);
        let path = Pathfinder::new(Config::default())
            .plan(version, w, from, &goal)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let last = path.steps.last().unwrap();
        eprintln!(
            "{name}: ends {:?} {:?} after {} steps",
            last.pos,
            last.node,
            path.steps.len()
        );
        assert_eq!(last.node, NodeKind::Ground, "{name}: {path:?}");
        assert!(goal.is_reached(last.pos), "{name}");
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let mut io = SimIo::<P, W>::new(w, s);
        let mut status = FollowStatus::Moving;
        for _ in 0..1500 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        let at = io.feet();
        for _ in 0..40 {
            f.step(&mut io);
            io.advance();
        }
        let now = io.feet();
        assert!(
            (now[1] - at[1]).abs() < 0.1 && goal.is_reached(Pathfinder::start_block(now)),
            "{name}: arrived at {at:?}, 40 ticks later at {now:?}"
        );
    }

    #[test]
    fn area_goals_end_on_a_floor() {
        for c in [Course::LadderUp, Course::LadderDown, Course::Pool] {
            let mut w = super::sim_io::flat(2);
            let (s, goal) = build(c, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            ends_on_a_floor::<P18, _>(&w, Version::V1_8, c, s, goal);
            let mut w = ghast_physics::modern::memory_world_26_4();
            w.load_chunks(-2, -2, 2, 2);
            let (s, goal) = build(c, ids_26_4(), |a, b, r| w.fill_raw(a, b, r));
            ends_on_a_floor::<P264, _>(&w, Version::V26_4, c, s, goal);
        }
    }

    /// A `Block` goal is exact: in the water it ends in the water.
    #[test]
    fn block_goals_end_where_asked() {
        let mut w = super::sim_io::flat(2);
        let (s, _) = build(Course::Pool, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        let path = Pathfinder::new(Config::default())
            .plan(
                Version::V1_8,
                &w,
                Pathfinder::start_block(s),
                &Goal::Block([3, 63, 0]),
            )
            .unwrap();
        let last = path.steps.last().unwrap();
        assert_eq!((last.pos, last.node), ([3, 63, 0], NodeKind::Swim));
    }
}

mod interrupt {
    //! A death, a respawn or a dimension change ends the goal (its coordinates were meant for
    //! the old life / dimension): `FollowError::Interrupted`, keys released, no walking on.

    use super::sim_io::SimIo;
    use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
    use crate::Goal;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;

    /// Walks toward (20, 64, 0) and dies (`die`) or respawns elsewhere at tick 10.
    fn interrupted<P: Physics, W: BlockSource>(w: &W, die: bool) {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block([20, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        if !die {
            io.respawns = true;
            io.teleport_in(10, [-6.5, 64.0, 7.5]);
        }
        let mut status = FollowStatus::Moving;
        for t in 0..400 {
            if die && t == 10 {
                io.dead = true;
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(
            status,
            FollowStatus::Failed(FollowError::Interrupted),
            "die {die}: {:?}",
            io.feet()
        );
        assert_eq!(io.keys, ghast_physics::Keys::NONE);
        assert!(io.observation().pos[0] < 8.0, "die {die}: walked on");
    }

    #[test]
    fn death_and_respawn_interrupt() {
        let w = super::sim_io::flat(2);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        m.fill_raw([-32, 63, -32], [47, 63, 47], stone);
        for die in [false, true] {
            interrupted::<P18, _>(&w, die);
            interrupted::<P264, _>(&m, die);
        }
    }
}
