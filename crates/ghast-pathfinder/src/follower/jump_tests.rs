//! Gap jumps on the way: the cells watched for them, the food they need.

use super::body::class_at;
use super::watch::watched;
use super::{FollowConfig, FollowStatus, Follower, sim_io};

mod watch {
    //! The watch list of a diagonal gap jump holds the cells the jump sweeps at the
    //! take-off's feet and head height (not the cells of a jump along the diagonal).

    use crate::jump::{Frame, Jumps, Key, select};
    use crate::moves::MoveKind;
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// Stepping stones over a pit: (0, 63, 0) to (2, 63, 1) (gap 1, one to the side) to
    /// (5, 62, 3) (gap 2, two to the side, one down).
    fn stones(stone: u16, mut fill: impl FnMut([i32; 3], [i32; 3], u16)) {
        fill([-4, 58, -4], [12, 58, 12], stone);
        for p in [[0, 63, 0], [2, 63, 1], [5, 62, 3]] {
            fill(p, p, stone);
        }
    }

    fn check<W: BlockSource>(w: &W, v: Version) {
        let cfg = Config::default().with_diagonal_jumps(true);
        let path = Pathfinder::new(cfg)
            .plan(v, w, [0, 64, 0], &Goal::Block([5, 63, 3]))
            .unwrap_or_else(|e| panic!("{v:?}: {e:?}"));
        let t = crate::class::table(v);
        let mut diagonal = 0;
        for s in path.steps.windows(2) {
            let MoveKind::Parkour { gap } = s[1].kind else {
                continue;
            };
            let a = s[0].pos;
            let (frame, along, side) = Frame::of((s[1].pos[0] - a[0], s[1].pos[2] - a[2])).unwrap();
            if side == 0 {
                continue;
            }
            diagonal += 1;
            let key = Key {
                gap,
                dy: (s[1].feet_y - s[0].feet_y).round() as i8,
                run: u8::try_from(along - i32::from(gap) - 1).unwrap(),
                side: u8::try_from(side).unwrap(),
            };
            let spec = select(&Jumps::of(v), a, frame, key, true, |q| {
                super::class_at(t, w, q).unwrap()
            })
            .unwrap_or_else(|| panic!("{v:?}: no mode for {key:?}"));
            let (cells, n) = super::watched(v, Some(&s[0]), &s[1]);
            for c in spec
                .cells
                .iter()
                .filter(|c| !c.speed && (0..=1).contains(&c.up))
            {
                let q = frame.at(a, c.along, c.side, c.up);
                assert!(
                    cells[..n].contains(&q),
                    "{v:?} {key:?}: {q:?} not watched in {:?}",
                    &cells[..n]
                );
            }
        }
        assert!(diagonal >= 1, "{v:?}: no diagonal jump in {path:?}");
    }

    #[test]
    fn diagonal_jump_cells_are_watched() {
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-1, -1, 1, 1);
        stones(1 << 4, |a, b, r| w.fill_raw(a, b, r));
        check(&w, Version::V1_8);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-1, -1, 1, 1);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        stones(stone, |a, b, r| m.fill_raw(a, b, r));
        check(&m, Version::V26_4);
    }
}

mod food {
    //! The planner offers sprinting gap jumps only where the controller takes them: not at
    //! food 7 (`control::SPRINT_JUMP_FOOD`), where the sprint may not last the run.

    use super::sim_io::{SimIo, drive_io, flat};
    use super::{FollowConfig, FollowStatus, Follower};
    use crate::moves::MoveKind;
    use crate::physics::{P18, P264, Physics};
    use crate::plan::{Config, Pathfinder};
    use crate::world::BlockSource;
    use crate::{Goal, Version};

    /// A 3-wide trench across the way (it needs a sprinting jump), with a way round at its
    /// end. At food 7 the follower plans the way round at once (one plan, no replans); at
    /// food 8 it jumps.
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version) {
        for (food, jumps) in [(7, false), (8, true)] {
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            io.set_food(food);
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            let d = drive_io(&mut io, &mut f, Goal::Block([12, 64, 0]), 3000);
            let s = f.stats();
            assert_eq!(
                d.status,
                FollowStatus::Arrived,
                "{v:?} food {food}: {d:?} {s:?}"
            );
            assert_eq!((s.plans, s.replans), (1, 0), "{v:?} food {food}: {s:?}");
            let jumped = f.path().is_some_and(|p| {
                p.steps
                    .iter()
                    .any(|s| matches!(s.kind, MoveKind::Parkour { gap: 3 }))
            });
            assert_eq!(jumped, jumps, "{v:?} food {food}: {:?}", f.path());
        }
    }

    #[test]
    fn food_7_plans_round_a_sprint_jump() {
        let mut w = flat(2);
        w.fill_raw([5, 63, -20], [7, 63, 20], 0);
        check::<P18, _>(&w, Version::V1_8);
        let stone = ghast_data::v26_4::BlockState::parse("stone").unwrap().id();
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        m.fill_raw([-32, 63, -32], [47, 63, 47], stone);
        m.fill_raw([5, 63, -20], [7, 63, 20], 0);
        check::<P264, _>(&m, Version::V26_4);
    }
}
