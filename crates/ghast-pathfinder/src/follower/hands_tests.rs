//! What a path may dig and whose left button it is: ice that melts, a block put in the way of a
//! dig, a walk without hands; and a goal judged where its plan starts.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower, Io};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, DigCost, Pathfinder};
use crate::world::BlockSource;
use crate::{Constraints, Goal, MoveKind, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    dirt: u16,
    clay: u16,
    chest: u16,
    ice: u16,
    packed_ice: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    dirt: 3 << 4,
    clay: 82 << 4,
    chest: 54 << 4 | 2,
    ice: 79 << 4,
    packed_ice: 174 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        dirt: id("dirt"),
        clay: id("clay"),
        chest: id("chest"),
        ice: id("ice"),
        packed_ice: id("packed_ice"),
    }
}

/// A `fill_raw` of a world.
type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

/// Runs `f` on a 1.8.9 and a 26.4 world (chunks -2..=2, a stone floor at y 63), each filled by
/// `build`.
fn both(
    build: impl Fn(Ids, Fill<'_>),
    mut f18: impl FnMut(&ghast_physics::v1_8::MemoryWorld, Version, Ids),
    mut f26: impl FnMut(&ghast_physics::modern::MemoryWorld264, Version, Ids),
) {
    let mut w = super::sim_io::flat(2);
    build(IDS_1_8, &mut |a, b, r| w.fill_raw(a, b, r));
    f18(&w, Version::V1_8, IDS_1_8);
    let (mut m, ids) = (ghast_physics::modern::memory_world_26_4(), ids_26_4());
    m.load_chunks(-2, -2, 2, 2);
    m.fill_raw([-32, 63, -32], [47, 63, 47], ids.stone);
    build(ids, &mut |a, b, r| m.fill_raw(a, b, r));
    f26(&m, Version::V26_4, ids);
}

/// Digging on, up to this hardness.
fn digging(max_hardness: f64) -> Config {
    Config::default().with_dig(Some(DigCost {
        max_hardness,
        ..DigCost::default()
    }))
}

/// Ice broken over a block leaves water behind (not in creative mode): it is no more dug than a
/// block beside water. Packed ice, and ice with nothing under it, are.
#[test]
fn ice_that_would_melt_is_not_dug() {
    fn wall<P: Physics, W: BlockSource>(w: &W, v: Version, dug: bool, name: &str) {
        let goal = Goal::Block([8, 64, 0]);
        let digs = Pathfinder::new(digging(2.0))
            .plan(v, w, [0, 64, 0], &goal)
            .is_ok_and(|p| !p.partial && p.steps.iter().any(|s| !s.dig.is_empty()));
        assert_eq!(digs, dug, "{v:?} {name}");
        for creative in [false, true] {
            let mut f = Follower::new(Pathfinder::new(digging(2.0)), FollowConfig::default());
            f.goto(goal.clone());
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            io.creative = creative;
            let status = run(&mut f, &mut io);
            let through = status == FollowStatus::Arrived && io.digs > 0;
            assert_eq!(
                through,
                dug || creative,
                "{v:?} {name}, creative {creative}: {status:?}, {} digs",
                io.digs
            );
        }
    }
    for packed in [false, true] {
        let name = if packed { "packed ice" } else { "ice" };
        both(
            |ids, fill| {
                let ice = if packed { ids.packed_ice } else { ids.ice };
                fill([4, 64, -32], [4, 72, 47], ice);
            },
            |w, v, _| wall::<P18, _>(w, v, packed, name),
            |w, v, _| wall::<P264, _>(w, v, packed, name),
        );
    }
    // the floor the player stands on, a hole under it
    fn down<W: BlockSource>(w: &W, v: Version) {
        let p = Pathfinder::new(digging(2.0))
            .plan(v, w, [0, 64, 0], &Goal::Block([0, 62, 0]))
            .unwrap();
        assert!(!p.partial, "{v:?}: {p:?}");
        assert_eq!(p.steps[1].kind, MoveKind::DigDown, "{v:?}: {p:?}");
    }
    both(
        |ids, fill| {
            fill([-32, 61, -32], [47, 62, 47], ids.stone);
            fill([0, 63, 0], [0, 63, 0], ids.ice);
            fill([0, 62, 0], [0, 62, 0], 0);
        },
        |w, v, _| down(w, v),
        |w, v, _| down(w, v),
    );
}

/// Steps `f` to its end (at most 2000 ticks).
fn run<P: Physics, W: BlockSource>(f: &mut Follower, io: &mut SimIo<'_, P, W>) -> FollowStatus {
    let mut status = FollowStatus::Moving;
    while status == FollowStatus::Moving && io.ticks < 2000 {
        status = f.step(io);
        io.advance();
    }
    status
}

/// A block put where the path digs, before the dig or during it: one the rules forbid to break
/// stays, and the way goes round it; one they allow is dug as the block before it was.
#[test]
fn a_forbidden_block_in_the_way_of_a_dig_stays() {
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version, ids: Ids) {
        let rules = Constraints::default().no_break_block("chest");
        let (soft, named) = (digging(1.0), digging(3.0).with_constraints(rules));
        for (name, cfg, put, stays) in [
            ("too hard", &soft, ids.stone, true),
            ("a chest", &named, ids.chest, true),
            ("clay", &soft, ids.clay, false),
            ("stone", &named, ids.stone, false),
        ] {
            for mid_dig in [false, true] {
                let what = format!("{v:?} {name}, mid dig {mid_dig}");
                let mut f = Follower::new(Pathfinder::new(cfg.clone()), FollowConfig::default());
                f.goto(Goal::Block([12, 64, 0]));
                let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
                let cells = [[8, 64, 0], [8, 65, 0]];
                let (mut status, mut done) = (FollowStatus::Moving, false);
                while status == FollowStatus::Moving && io.ticks < 2000 {
                    let now = if mid_dig {
                        io.left_button()
                    } else {
                        io.feet()[0] > 5.0
                    };
                    if now && !done {
                        done = true;
                        io.world.set.extend(cells.map(|p| (p, u32::from(put))));
                    }
                    status = f.step(&mut io);
                    io.advance();
                }
                assert!(done, "{what}");
                assert_eq!(status, FollowStatus::Arrived, "{what}: {:?}", f.stats());
                let kept =
                    cells.map(|[x, y, z]| io.world.raw_block(x, y, z) == Some(u32::from(put)));
                assert_eq!(kept, [stays; 2], "{what}");
                assert_eq!(f.stats().replans, u32::from(stays), "{what}");
            }
        }
    }
    both(
        |ids, fill| fill([8, 64, -32], [8, 72, 47], ids.dirt),
        check::<P18, _>,
        check::<P264, _>,
    );
}

/// The rules are asked once per block dug, not in every tick of its dig.
#[test]
fn the_dig_rules_are_asked_once_per_block() {
    use crate::constraints::ASKED;
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version, _: Ids) {
        let rules = Constraints::default().no_break_block("chest");
        let pf = Pathfinder::new(digging(1.0).with_constraints(rules));
        let mut f = Follower::new(pf, FollowConfig::default());
        f.goto(Goal::Block([12, 64, 0]));
        let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
        ASKED.set(0);
        assert_eq!(run(&mut f, &mut io), FollowStatus::Arrived, "{v:?}");
        assert_eq!((io.digs, ASKED.get()), (4, 4), "{v:?}");
    }
    both(
        |ids, fill| {
            fill([6, 64, -32], [6, 72, 47], ids.dirt);
            fill([8, 64, -32], [8, 72, 47], ids.dirt);
        },
        check::<P18, _>,
        check::<P264, _>,
    );
}

/// A left button the follower did not press: a walk without doors, digging and placing never
/// uses the hands and leaves it held, standing for a plan, on a replan and on arrival. A path
/// that may use the hands lets go of it, as before.
#[test]
fn a_walk_without_hands_leaves_the_left_button_alone() {
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version, _: Ids) {
        let plain = Config::default().with_doors(false);
        for (cfg, held) in [
            (plain.clone(), true),
            (Config::default(), false),
            (plain.with_dig(Some(DigCost::default())), false),
        ] {
            let mut f = Follower::new(
                Pathfinder::new(cfg),
                FollowConfig::default().with_movement_only(true),
            );
            f.goto(Goal::Block([8, 64, 0]));
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            io.set_left_button(true);
            let mut status = FollowStatus::Moving;
            while status == FollowStatus::Moving && io.ticks < 400 {
                if io.ticks == 15 {
                    io.teleport_now([2.5, 64.0, 3.5]);
                }
                status = f.step(&mut io);
                assert!(!held || io.left_button(), "{v:?} at tick {}", io.ticks);
                io.advance();
            }
            assert_eq!(status, FollowStatus::Arrived, "{v:?}");
            assert_eq!(io.left_button(), held, "{v:?}");
        }
    }
    both(|_, _| {}, check::<P18, _>, check::<P264, _>);
}

/// A new goal in mid-walk is planned from the end of the move under way, and judged from there:
/// a block in reach of where the player is now, and not of that end, is no goal reached.
#[test]
fn reach_in_mid_walk_is_judged_where_the_plan_starts() {
    fn check<P: Physics, W: BlockSource>(w: &W, v: Version, _: Ids) {
        let mut bad = Vec::new();
        for at in 4..40 {
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            f.goto(Goal::Block([24, 64, 0]));
            let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
            while io.ticks < at {
                assert_eq!(f.step(&mut io), FollowStatus::Moving);
                io.advance();
            }
            let goal = Goal::Reach {
                pos: [4, 64, 3],
                range: 4.5,
            };
            f.retarget(goal);
            let status = run(&mut f, &mut io);
            let s = f.stats();
            if status != FollowStatus::Arrived || s.replans > 0 {
                bad.push(format!("{v:?} at tick {at}: {status:?}, {s:?}"));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
    both(
        |ids, fill| fill([4, 64, 3], [4, 64, 3], ids.stone),
        check::<P18, _>,
        check::<P264, _>,
    );
}
