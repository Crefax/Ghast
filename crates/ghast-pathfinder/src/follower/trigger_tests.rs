//! Redstone triggers on the way: stood on or swept over.

use super::sim_io;
use super::{FollowConfig, FollowStatus, Follower};

mod cost {
    //! Redstone triggers (tripwire, pressure plates) are passable at a cost, not hazards;
    //! a step down of more than half a block onto farmland (it may trample) is not planned.

    use super::sim_io::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Path, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        tripwire: u16,
        plate: u16,
        farmland: u16,
        slab: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        tripwire: 132 << 4,
        plate: 70 << 4,
        farmland: 60 << 4,
        slab: 44 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            tripwire: id("tripwire"),
            plate: id("stone_pressure_plate"),
            farmland: id("farmland"),
            slab: id("smooth_stone_slab[type=bottom]"),
        }
    }

    fn plan<W: BlockSource>(w: &W, v: Version, from: [i32; 3], to: [i32; 3]) -> Path {
        Pathfinder::new(Config::default())
            .plan(v, w, from, &Goal::Block(to))
            .unwrap_or_else(|e| panic!("{v:?} {from:?} -> {to:?}: {e:?}"))
    }

    fn cells(p: &Path) -> Vec<[i32; 3]> {
        p.steps.iter().map(|s| s.pos).collect()
    }

    /// Runs the follower to `to` from feet `s`: arrived, no hazard stop, no replan.
    fn follow<P: Physics, W: BlockSource>(w: &W, s: [f64; 3], to: [i32; 3], name: &str) {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block(to));
        let mut io = SimIo::<P, W>::new(w, s);
        let mut status = FollowStatus::Moving;
        for _ in 0..1000 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", io.feet());
        let st = f.stats();
        assert_eq!((st.hazards, st.replans), (0, 0), "{name}: {st:?}");
    }

    /// Fills the courses: a stone floor (y 63); a 1-wide corridor along +x at z = 0 (walls at
    /// z = +-1, x 2..=14) with a tripwire at x 5; an open field at z 6.. with a tripwire line at
    /// x 5, z 4..=8 and a pressure plate at (5, 64, 12) between walls with a 3-wide gap; a slab on
    /// a block at (0, 64..65, 20) beside farmland at (1, 64, 20), stone around.
    fn build(ids: Ids, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-32, 63, -32], [31, 63, 31], ids.stone);
        fill([2, 64, -1], [14, 65, -1], ids.stone);
        fill([2, 64, 1], [14, 65, 1], ids.stone);
        fill([5, 64, 0], [5, 64, 0], ids.tripwire);
        fill([5, 64, 4], [5, 64, 8], ids.tripwire);
        fill([5, 64, 10], [5, 65, 10], ids.stone);
        fill([5, 64, 14], [5, 65, 14], ids.stone);
        fill([5, 64, 12], [5, 64, 12], ids.plate);
        fill([0, 64, 20], [0, 64, 20], ids.stone);
        fill([0, 65, 20], [0, 65, 20], ids.slab);
        fill([1, 63, 20], [1, 63, 20], ids.stone);
        fill([1, 64, 20], [1, 64, 20], ids.farmland);
        fill([-1, 64, 19], [1, 66, 19], ids.stone);
        fill([-1, 64, 21], [1, 66, 21], ids.stone);
    }

    fn check<P: Physics, W: BlockSource>(w: &W, v: Version) {
        // Through the corridor's tripwire: the only way, walked like any other.
        let p = plan(w, v, [0, 64, 0], [8, 64, 0]);
        assert!(cells(&p).contains(&[5, 64, 0]), "{v:?}: {:?}", cells(&p));
        follow::<P, W>(w, [0.5, 64.0, 0.5], [8, 64, 0], &format!("{v:?} corridor"));
        // Round a short tripwire line in the open.
        let p = plan(w, v, [2, 64, 6], [8, 64, 6]);
        assert!(
            cells(&p)
                .iter()
                .all(|c| !(c[0] == 5 && (4..=8).contains(&c[2]))),
            "{v:?}: {:?}",
            cells(&p)
        );
        // Round a pressure plate in a 3-wide gap.
        let p = plan(w, v, [2, 64, 12], [8, 64, 12]);
        assert!(!cells(&p).contains(&[5, 64, 12]), "{v:?}: {:?}", cells(&p));
        // Never off the slab straight down onto the farmland (0.56 down).
        let p =
            Pathfinder::new(Config::default()).plan(v, w, [0, 65, 20], &Goal::Block([1, 64, 20]));
        if let Ok(p) = &p {
            let c = cells(p);
            assert!(
                !c.windows(2)
                    .any(|s| s[0] == [0, 65, 20] && s[1] == [1, 64, 20]),
                "{v:?}: {c:?}"
            );
        }
    }

    #[test]
    fn triggers_and_farmland() {
        let mut w = super::sim_io::flat(2);
        build(IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
        check::<P18, _>(&w, Version::V1_8);
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        build(ids_26_4(), |a, b, r| w.fill_raw(a, b, r));
        check::<P264, _>(&w, Version::V26_4);
    }
}

mod sweep {
    //! A pressure plate the body sweeps over without standing on it (the side column of a
    //! diagonal, the inner corner of a turn, the cells a gap jump passes) is set off like one
    //! stood on: the way round it is taken where there is one.

    use super::sim_io::SimIo;
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    #[derive(Clone, Copy)]
    struct Ids {
        stone: u16,
        plate: u16,
    }

    const IDS_1_8: Ids = Ids {
        stone: 1 << 4,
        plate: 70 << 4,
    };

    fn ids_26_4() -> Ids {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        Ids {
            stone: id("stone"),
            plate: id("stone_pressure_plate"),
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum Course {
        /// Plates in one side column of every step of a diagonal line (0, 0) -> (4, 4).
        Diagonal,
        /// A turn round an inner corner holding a plate: east along z = 0, then north along
        /// x = 3 (walls fill the rest of the square).
        Corner,
        /// A pit `pit` wide from x = 1 in a 1-wide corridor, a plate on the block after it,
        /// `dy` lower than the take-off, the floor on from there at that height.
        Jump { pit: i32, dy: i32 },
    }

    const COURSES: [Course; 6] = [
        Course::Diagonal,
        Course::Corner,
        Course::Jump { pit: 1, dy: 1 },
        Course::Jump { pit: 1, dy: 2 },
        Course::Jump { pit: 2, dy: 1 },
        Course::Jump { pit: 2, dy: 2 },
    ];

    /// Fills `course`; returns the plates, the start feet and the goal.
    fn build(
        course: Course,
        ids: Ids,
        mut fill: impl FnMut([i32; 3], [i32; 3], u16),
    ) -> (Vec<[i32; 3]>, [f64; 3], [i32; 3]) {
        fill([-16, 63, -16], [24, 63, 24], ids.stone);
        let plates: Vec<[i32; 3]> = match course {
            Course::Diagonal => (0..4).map(|k| [k + 1, 64, k]).collect(),
            Course::Corner => {
                fill([-1, 64, 1], [1, 65, 4], ids.stone);
                fill([2, 64, 2], [2, 65, 4], ids.stone);
                fill([-1, 64, -1], [4, 65, -1], ids.stone);
                fill([4, 64, 0], [4, 65, 4], ids.stone);
                vec![[2, 64, 1]]
            }
            Course::Jump { pit, dy } => {
                fill([-4, 64, -1], [10, 66, -1], ids.stone);
                fill([-4, 64, 1], [10, 66, 1], ids.stone);
                fill([1, 55, 0], [10, 63, 0], 0);
                fill([1, 55, 0], [pit, 55, 0], ids.stone);
                fill([pit + 1, 63 - dy, 0], [10, 63 - dy, 0], ids.stone);
                vec![[pit + 1, 64 - dy, 0]]
            }
        };
        for &p in &plates {
            fill(p, p, ids.plate);
        }
        let goal = match course {
            Course::Diagonal => [4, 64, 4],
            Course::Corner => [3, 64, 3],
            Course::Jump { dy, .. } => [7, 64 - dy, 0],
        };
        (plates, [0.5, 64.0, 0.5], goal)
    }

    /// Whether a body with feet at `pos` presses the plate in cell `p` (its sensitive box:
    /// inset by `inset` at the sides, a quarter block high).
    fn presses(pos: [f64; 3], p: [i32; 3], inset: f64) -> bool {
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        pos[0] + 0.3 > x + inset
            && pos[0] - 0.3 < x + 1.0 - inset
            && pos[2] + 0.3 > z + inset
            && pos[2] - 0.3 < z + 1.0 - inset
            && pos[1] < y + 0.25
            && pos[1] + 1.8 > y
    }

    /// A run: the status, the ticks a plate was pressed and the first path's cells.
    type Run = (FollowStatus, u32, Vec<[i32; 3]>);

    /// Follows `course`; returns the status, the ticks a plate was pressed and the path.
    fn follow<P: Physics, W: BlockSource>(
        w: &W,
        plates: &[[i32; 3]],
        from: [f64; 3],
        goal: [i32; 3],
        inset: f64,
    ) -> Run {
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(Goal::Block(goal));
        let mut io = SimIo::<P, W>::new(w, from);
        let (mut status, mut pressed) = (FollowStatus::Moving, 0);
        let mut cells = Vec::new();
        for _ in 0..1000 {
            status = f.step(&mut io);
            if cells.is_empty()
                && let Some(p) = f.path()
            {
                cells = p.steps.iter().map(|s| s.pos).collect();
            }
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
            pressed += u32::from(plates.iter().any(|&p| presses(io.feet(), p, inset)));
        }
        (status, pressed, cells)
    }

    #[test]
    fn swept_plates() {
        let mut failed = Vec::new();
        let mut check = |v: Version, course: Course, plates: &[[i32; 3]], r: Run| {
            let (status, pressed, cells) = r;
            eprintln!("{v:?} {course:?}: {status:?} pressed {pressed} path {cells:?}");
            // A plate pressed only where the path stands on it (the jump with no landing but
            // the plate's block).
            let on_plate = plates.iter().any(|p| cells.contains(p));
            if status != FollowStatus::Arrived || (pressed > 0 && !on_plate) {
                failed.push(format!("{v:?} {course:?}: {status:?} pressed {pressed}"));
            }
            if matches!(course, Course::Diagonal | Course::Corner) && on_plate {
                failed.push(format!("{v:?} {course:?}: stands on a plate: {cells:?}"));
            }
        };
        for course in COURSES {
            let mut w = super::sim_io::flat(2);
            w.fill_raw([-32, 63, -32], [47, 63, 47], 0);
            let (plates, from, goal) = build(course, IDS_1_8, |a, b, r| w.fill_raw(a, b, r));
            let r = follow::<P18, _>(&w, &plates, from, goal, 0.125);
            check(Version::V1_8, course, &plates, r);
            let mut m = ghast_physics::modern::memory_world_26_4();
            m.load_chunks(-2, -2, 2, 2);
            let (plates, from, goal) = build(course, ids_26_4(), |a, b, r| m.fill_raw(a, b, r));
            let r = follow::<P264, _>(&m, &plates, from, goal, 1.0 / 16.0);
            check(Version::V26_4, course, &plates, r);
        }
        assert!(failed.is_empty(), "{failed:#?}");
    }
}
