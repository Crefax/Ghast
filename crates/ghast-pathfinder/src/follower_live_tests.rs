//! The live player's state on the way: movement effects (speed, slowness, jump boost) the
//! client knows go into the plan's limits and into every simulated look-ahead and check.

use super::tests::SimIo;
use super::{FollowConfig, FollowStatus, Follower, Io, touches_hazard};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    lava: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    lava: 11 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        lava: id("lava"),
    }
}

/// A `fill_raw` of a world.
type Fill<'a> = &'a mut dyn FnMut([i32; 3], [i32; 3], u16);

/// A stone floor (y 63) crossed along x = 10..=12 by a 3-wide lava trench, from z -8 to 8;
/// the way around is past z 8. Start (0.5, 64, 0.5), goal (20, 64, 0): a gap jump saves
/// about 18 blocks of walking.
fn trench_course(ids: Ids, fill: Fill<'_>) {
    fill([-8, 63, -16], [30, 63, 16], ids.stone);
    fill([10, 55, -8], [12, 63, 8], 0);
    fill([10, 55, -8], [12, 55, 8], ids.lava);
}

/// A 3-wide corridor cut into a stone block (y 64..=70, x -8..=30), open above, over a
/// 3-wide lava trench (x 10..=12), a 1-long stone pad (x 13) and a 2-wide trench (x 14..=15).
/// The way around leaves the corridor at its west end.
fn pad_course(ids: Ids, fill: Fill<'_>) {
    fill([-32, 63, -32], [47, 63, 47], ids.stone);
    fill([-8, 64, -16], [30, 70, 16], ids.stone);
    fill([-8, 64, -1], [30, 70, 1], 0);
    for (x, w) in [(10, 3), (14, 2)] {
        fill([x, 55, -1], [x + w - 1, 63, 1], 0);
        fill([x, 55, -1], [x + w - 1, 55, 1], ids.lava);
    }
}

/// The effect of a run.
#[derive(Clone, Copy, Debug)]
enum Effect {
    Speed2,
    Slowness2,
    JumpBoost2,
}

const EFFECTS: [Effect; 3] = [Effect::Speed2, Effect::Slowness2, Effect::JumpBoost2];

/// 1.8.9: the effect as the client has it (speed and slowness are movement speed modifiers
/// from the server's entity properties, jump boost an effect).
fn apply_18(s: &mut ghast_physics::v1_8::PlayerState, e: Effect) {
    match e {
        Effect::Speed2 => s.speed_modifiers.insert(
            0x91AE_AA56_376B_4498_935B_2F7F_6807_0635,
            f64::from(0.2f32) * 2.0,
            2,
        ),
        Effect::Slowness2 => s.speed_modifiers.insert(
            0x7107_DE5E_7CE8_4030_940E_514C_1F16_0890,
            f64::from(-0.15f32) * 2.0,
            2,
        ),
        Effect::JumpBoost2 => s.effects.jump_boost = Some(1),
    }
}

/// 26.4: the same effects on the modern player.
fn apply_26(s: &mut ghast_physics::modern::PlayerState, e: Effect) {
    use ghast_physics::modern::ModifierId;
    match e {
        Effect::Speed2 => {
            s.attributes
                .movement_speed
                .add(ModifierId::new("minecraft:effect.speed"), 0.4, 2)
        }
        Effect::Slowness2 => {
            s.attributes
                .movement_speed
                .add(ModifierId::new("minecraft:effect.slowness"), -0.3, 2)
        }
        Effect::JumpBoost2 => s.effects.jump_boost = Some(1),
    }
}

/// What a run did.
#[derive(Debug)]
struct Outcome {
    status: FollowStatus,
    ticks: u32,
    lava_ticks: u32,
    hurts: u32,
    replans: u32,
}

impl Outcome {
    /// Arrived on the first plan, never in the lava, never hurt.
    fn clean(&self) -> bool {
        self.status == FollowStatus::Arrived
            && self.lava_ticks == 0
            && self.hurts == 0
            && self.replans == 0
    }
}

/// Follows a course from (0.5, 64, 0.5) to (20, 64, 0) with the player's state set by
/// `prepare`; `hide`: the follower is not told the live state (legacy versions).
fn run<P: Physics, W: BlockSource>(
    w: &W,
    version: Version,
    verify: bool,
    hide: bool,
    prepare: impl FnOnce(&mut P::State),
) -> Outcome {
    let t = crate::class::table(version);
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    prepare(&mut io.state);
    io.hide_live = hide;
    let cfg = FollowConfig::default().with_verify(verify);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block([20, 64, 0]));
    let mut o = Outcome {
        status: FollowStatus::Moving,
        ticks: 0,
        lava_ticks: 0,
        hurts: 0,
        replans: 0,
    };
    while o.ticks < 1500 {
        o.status = f.step(&mut io);
        if o.status != FollowStatus::Moving {
            break;
        }
        io.advance();
        o.ticks += 1;
        if touches_hazard(t, w, io.feet()) {
            o.lava_ticks += 1;
        }
    }
    o.hurts = io.hurts;
    o.replans = f.stats().replans;
    o
}

type Course = fn(Ids, Fill<'_>);

/// Speed II, Slowness II and Jump Boost II on two lava courses, with and without the
/// simulated check: told the live state, the follower arrives on its first plan and is never
/// hurt, on 1.8.9 and 26.4. Told nothing (1.8.9 before the live state was passed on), speed
/// and slowness end in the lava and jump boost needs a replan.
#[test]
fn effects_on_lava_courses() {
    let courses: [(&str, Course); 2] = [("trench", trench_course), ("pads", pad_course)];
    let mut bad = Vec::new();
    let mut before = Vec::new();
    for (name, course) in courses {
        let mut w18 = super::tests::flat(2);
        course(IDS_1_8, &mut |a, b, r| w18.fill_raw(a, b, r));
        let mut w26 = ghast_physics::modern::memory_world_26_4();
        w26.load_chunks(-2, -2, 2, 2);
        course(ids_26_4(), &mut |a, b, r| w26.fill_raw(a, b, r));
        for e in EFFECTS {
            for verify in [true, false] {
                let tag = format!("{name} {e:?} verify {verify}");
                let o = run::<P18, _>(&w18, Version::V1_8, verify, false, |s| apply_18(s, e));
                eprintln!("1.8.9 {tag}: {o:?}");
                if !o.clean() {
                    bad.push(format!("1.8.9 {tag}: {o:?}"));
                }
                let o = run::<P264, _>(&w26, Version::V26_4, verify, false, |s| apply_26(s, e));
                eprintln!("26.4 {tag}: {o:?}");
                if !o.clean() {
                    bad.push(format!("26.4 {tag}: {o:?}"));
                }
                let o = run::<P18, _>(&w18, Version::V1_8, verify, true, |s| apply_18(s, e));
                eprintln!("1.8.9 {tag}, hidden: {o:?}");
                if !o.clean() {
                    before.push(tag);
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    eprintln!("hidden live state, not clean: {before:?}");
    for e in ["Speed2", "Slowness2", "JumpBoost2"] {
        assert!(
            before.iter().any(|b| b.contains(e)),
            "no course tells {e} apart"
        );
    }
}

/// A world with a world border.
struct Bordered<W> {
    world: W,
    border: ghast_physics::WorldBorder,
}

impl<W: BlockSource> BlockSource for Bordered<W> {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        self.world.raw_block(x, y, z)
    }

    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool {
        self.world.is_column_loaded(cx, cz)
    }

    fn world_border(&self) -> Option<ghast_physics::WorldBorder> {
        Some(self.border)
    }
}

/// A border 20 blocks across round (0, 0) on a flat floor: a goal inside it is reached on a
/// way along the border; one outside gets a path to the border and no further (no replans
/// into the border), on 1.8.9 and 26.4.
#[test]
fn world_border_bounds_the_plan() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let border = ghast_physics::WorldBorder {
            center_x: 0.0,
            center_z: 0.0,
            size: 20.0,
        };
        let w = Bordered { world: w, border };
        for (goal, inside) in [([9, 64, -9], true), ([30, 64, 3], false)] {
            let mut io = SimIo::<P, _>::new(&w, [-8.5, 64.0, 8.5]);
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            f.goto(Goal::Block(goal));
            let mut status = FollowStatus::Moving;
            let mut ticks = 0;
            while ticks < 1500 {
                status = f.step(&mut io);
                if status != FollowStatus::Moving {
                    break;
                }
                io.advance();
                ticks += 1;
            }
            let p = io.feet();
            let s = f.stats();
            eprintln!("{version:?} {goal:?}: {status:?} at {p:?} after {ticks} ticks, {s:?}");
            assert!(
                p[0].abs() < 10.0 && p[2].abs() < 10.0,
                "{version:?} {goal:?}: {p:?}"
            );
            assert_eq!(s.replans, 0, "{version:?} {goal:?}: {s:?}");
            if inside {
                assert_eq!(status, FollowStatus::Arrived, "{version:?} {goal:?}");
            } else {
                assert_ne!(status, FollowStatus::Arrived, "{version:?} {goal:?}");
                assert!(p[0] > 8.0, "{version:?} {goal:?}: not at the border {p:?}");
                assert!(s.plans <= 2, "{version:?} {goal:?}: {s:?}");
            }
        }
    }
    let w18 = super::tests::flat(2);
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    check::<P264, _>(&w26, Version::V26_4);
}

/// A border centred on a block centre (`/worldborder center 0 0` puts it at 0.5, 0.5) with an
/// even size has its edges at x.5: a player against the east edge at x 10.2 stands in a block
/// only half inside. Its start is the block next to it, and it plans along the border and away
/// from it, on 1.8.9 and 26.4.
#[test]
fn start_against_a_half_block_border() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let border = ghast_physics::WorldBorder {
            center_x: 0.5,
            center_z: 0.5,
            size: 20.0,
        };
        let w = Bordered { world: w, border };
        let feet = [10.2, 64.0, 0.5];
        assert_eq!(
            Pathfinder::start_block_in(version, &w, feet),
            [9, 64, 0],
            "{version:?}"
        );
        for goal in [[9, 64, -8], [-5, 64, 0]] {
            let mut io = SimIo::<P, _>::new(&w, feet);
            let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
            f.goto(Goal::Block(goal));
            let mut status = FollowStatus::Moving;
            while io.ticks < 600 {
                status = f.step(&mut io);
                if status != FollowStatus::Moving {
                    break;
                }
                io.advance();
            }
            assert_eq!(status, FollowStatus::Arrived, "{version:?} {goal:?}");
        }
    }
    let w18 = super::tests::flat(2);
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    check::<P264, _>(&w26, Version::V26_4);
}

/// A block just out of reach from where the player stands but in reach from its start block's
/// centre: the search tests its start with the real feet, like the arrival does, so the
/// player steps closer and arrives (before: a path of no moves, "not in sight" at its end, a
/// replan of the same, until `GaveUp`), on 1.8.9 and 26.4.
#[test]
fn reach_from_off_centre_start_steps_closer() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let (feet, target, range) = ([0.2, 64.0, 0.5], [5, 64, 0], 4.75);
        let goal = Goal::Reach { pos: target, range };
        let start = Pathfinder::start_block(feet);
        let centre = [0.5, 64.0, 0.5];
        assert!(
            goal.reached_at(start, centre, EYE, version, w),
            "{version:?}"
        );
        assert!(
            !goal.reached_at(start, feet, EYE, version, w),
            "{version:?}"
        );
        let mut io = SimIo::<P, _>::new(w, feet);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let mut status = FollowStatus::Moving;
        while io.ticks < 400 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        let p = io.feet();
        let s = f.stats();
        assert_eq!(status, FollowStatus::Arrived, "{version:?} at {p:?}, {s:?}");
        let here = Pathfinder::start_block(p);
        assert!(
            goal.reached_at(here, p, EYE, version, w),
            "{version:?} at {p:?}"
        );
        assert_eq!(s.replans, 0, "{version:?}: {s:?}");
    }
    let mut w18 = super::tests::flat(2);
    w18.fill_raw([5, 64, 0], [5, 64, 0], IDS_1_8.stone);
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    w26.fill_raw([5, 64, 0], [5, 64, 0], stone);
    check::<P264, _>(&w26, Version::V26_4);
}

/// A standing player's eye height.
const EYE: f64 = crate::sight::EYE_HEIGHT;

/// The live arrival check reads `Reach` from the live eyes: a block overhead 4.38 from the
/// standing eyes is in a reach of 4.42, but not from the sneaking eyes (1.8.9: 1.54, 4.46
/// away; 26.4: 1.27, 4.73 away), on 1.8.9 and 26.4.
#[test]
fn reach_from_the_sneaking_eyes() {
    fn check<W: BlockSource>(w: &W, version: Version, sneak_eye: f64) {
        let (feet, target) = ([0.5, 64.0, 0.5], [0, 70, 0]);
        let goal = Goal::Reach {
            pos: target,
            range: 4.42,
        };
        let p = Pathfinder::start_block(feet);
        assert!(goal.reached_at(p, feet, EYE, version, w), "{version:?}");
        assert!(
            !goal.reached_at(p, feet, sneak_eye, version, w),
            "{version:?}"
        );
    }
    let mut w18 = super::tests::flat(2);
    w18.fill_raw([0, 70, 0], [0, 70, 0], IDS_1_8.stone);
    check(&w18, Version::V1_8, 1.62 - 0.08);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    w26.fill_raw([0, 70, 0], [0, 70, 0], stone);
    check(&w26, Version::V26_4, 1.27);
}

/// Reach arrival right after a sneaking centre-tap: the live pose still reads sneaking at the
/// arrival check (the eyes 0.08 lower on 1.8.9, 0.35 on 26.4), where the block overhead is
/// out of reach, while the standing eyes the planner used (and the player has once the
/// follower releases the keys) see it. The follower arrives instead of replanning the same
/// path until `GaveUp`, on 1.8.9 and 26.4.
#[test]
fn reach_arrival_right_after_a_sneaking_centre_tap() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version, sneak_eye: f64) {
        let goal = Goal::Reach {
            pos: [0, 70, 0],
            range: 4.42,
        };
        let feet = [2.5, 64.0, 0.5];
        let start = Pathfinder::start_block(feet);
        assert!(
            !goal.reached_at(start, feet, EYE, version, w),
            "{version:?}"
        );
        // The planner's end (x 1, standing) sees the block; sneaking eyes there do not.
        let end = [1.5, 64.0, 0.5];
        assert!(
            goal.reached_at([1, 64, 0], end, EYE, version, w),
            "{version:?}"
        );
        assert!(
            !goal.reached_at([1, 64, 0], end, sneak_eye, version, w),
            "{version:?}"
        );
        let mut io = SimIo::<P, _>::new(w, feet);
        io.live_eyes = Some(sneak_eye);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        let mut status = FollowStatus::Moving;
        while io.ticks < 400 {
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        let s = f.stats();
        assert_eq!(status, FollowStatus::Arrived, "{version:?} {s:?}");
        assert_eq!(s.replans, 0, "{version:?}: {s:?}");
        // On the planner's end block (judged at its centre, like the search).
        let p = io.feet();
        assert_eq!(
            Pathfinder::start_block(p),
            [1, 64, 0],
            "{version:?} at {p:?}"
        );
    }
    let mut w18 = super::tests::flat(2);
    w18.fill_raw([0, 70, 0], [0, 70, 0], IDS_1_8.stone);
    check::<P18, _>(&w18, Version::V1_8, 1.62 - 0.08);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    w26.fill_raw([0, 70, 0], [0, 70, 0], stone);
    check::<P264, _>(&w26, Version::V26_4, 1.27);
}

/// The opposite case on 26.4: at the planner's end an overhang (a top slab, y 65.5 – 66, in
/// the next cell toward the block) appears, which hides the block from the standing eyes but
/// not from the sneaking eyes (1.27) the live pose still reads. The player can stand up there
/// (nothing over its own cell), and `release` stands it: the follower must not report
/// `Arrived` from eyes it will no longer have. It plans again and arrives where the standing
/// eyes see the block.
#[test]
fn reach_arrival_ignores_sneaking_eyes_where_the_player_stands_up() {
    let goal = Goal::Reach {
        pos: [4, 65, 0],
        range: 4.0,
    };
    let slab = ghast_data::v26_4::BlockState::parse("stone_slab[type=top]")
        .unwrap()
        .id();
    let world = |overhang: bool| {
        let mut w = ghast_physics::modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        let stone = ids_26_4().stone;
        w.fill_raw([-32, 63, -32], [47, 63, 47], stone);
        w.fill_raw([4, 65, 0], [4, 65, 0], stone);
        if overhang {
            w.fill_raw([1, 65, 0], [1, 65, 0], slab);
        }
        w
    };
    let (w, hidden) = (world(false), world(true));
    // The geometry: from the end block [0, 64, 0] only the sneaking eyes see past the slab.
    let end = [0.5, 64.0, 0.5];
    assert!(goal.reached_at([0, 64, 0], end, EYE, Version::V26_4, &w));
    assert!(!goal.reached_at([0, 64, 0], end, EYE, Version::V26_4, &hidden));
    assert!(goal.reached_at([0, 64, 0], end, 1.27, Version::V26_4, &hidden));
    // The player stands up at the end; under the slab it could not (and the live eyes count).
    let t = crate::class::table(Version::V26_4);
    assert!(super::standing_fits(t, &hidden, end));
    assert!(!super::standing_fits(t, &hidden, [1.5, 64.0, 0.5]));
    assert!(!super::standing_fits(t, &hidden, [0.75, 64.0, 0.5]));
    // One block back the block is out of reach: the plan ends on [0, 64, 0].
    assert!(!goal.reached_at([-1, 64, 0], [-0.5, 64.0, 0.5], EYE, Version::V26_4, &w));

    let mut io = SimIo::<P264, _>::new(&w, [-2.5, 64.0, 0.5]);
    io.live_eyes = Some(1.27);
    io.trap = Some(([0, 64, 0], vec![([1, 65, 0], u32::from(slab))]));
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal.clone());
    let mut status = FollowStatus::Moving;
    while io.ticks < 600 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    assert!(io.trap.is_none(), "the player reached the planner's end");
    let p = io.feet();
    let s = f.stats();
    assert_eq!(status, FollowStatus::Arrived, "at {p:?}, {s:?}");
    assert!(s.replans >= 1, "{s:?}");
    let here = Pathfinder::start_block(p);
    assert!(
        goal.reached_at(here, p, EYE, Version::V26_4, io.world()),
        "arrived at {p:?} where the standing eyes do not see the block"
    );
}

/// A behaviour that retargets every 10 ticks (an entity followed) keeps what the follower
/// learnt on the way: a block the server puts back is still dug at most twice (then the way
/// through the planks), and a player busy for good still fails with `FollowError::Busy`, on
/// 1.8.9 and 26.4.
#[test]
fn retarget_keeps_refusals_and_busy_time() {
    use super::Busy;
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        let goal = Goal::Block([6, 64, 0]);
        let cfg = Config::default().with_dig(Some(crate::DigCost::default()));
        let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
        io.protected = vec![[3, 64, 0], [3, 65, 0]];
        // No time limit per tick: on a slow machine a plan would not end between two retargets.
        let follow = FollowConfig::default().with_budget(crate::Budget::nodes(2000));
        let mut f = Follower::new(Pathfinder::new(cfg.clone()), follow.clone());
        f.goto(goal.clone());
        let mut status = FollowStatus::Moving;
        while io.ticks < 3000 {
            if io.ticks % 10 == 9 {
                f.retarget(goal.clone());
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(
            status,
            FollowStatus::Arrived,
            "{version:?}: {:?}",
            f.stats()
        );
        assert!(io.digs <= 2 * 2 + 2, "{version:?}: {} digs", io.digs);

        let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
        io.busy_at = Some((15..u32::MAX, Busy::Vehicle));
        let follow = follow.with_max_busy_ticks(Some(100));
        let mut f = Follower::new(Pathfinder::new(cfg), follow);
        f.goto(Goal::Block([0, 64, 20]));
        let mut status = FollowStatus::Moving;
        while io.ticks < 1000 {
            if io.ticks % 10 == 9 {
                f.retarget(Goal::Block([0, 64, 20]));
            }
            status = f.step(&mut io);
            if status != FollowStatus::Moving {
                break;
            }
            io.advance();
        }
        assert_eq!(
            status,
            FollowStatus::Failed(super::FollowError::Busy),
            "{version:?} after {} ticks",
            io.ticks
        );
        assert!(io.ticks < 200, "{version:?}: {} ticks", io.ticks);
    }
    // A stone floor; a bedrock wall at x = 3 with two stone blocks on the line z = 0 and two
    // planks at z = 3.
    let wall = |stone: u16, bedrock: u16, planks: u16, fill: Fill<'_>| {
        fill([-32, 63, -32], [31, 63, 31], stone);
        fill([3, 64, -32], [3, 80, 31], bedrock);
        fill([3, 64, 0], [3, 65, 0], stone);
        fill([3, 64, 3], [3, 65, 3], planks);
    };
    let mut w18 = super::tests::flat(2);
    wall(1 << 4, 7 << 4, 5 << 4, &mut |a, b, r| w18.fill_raw(a, b, r));
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    wall(
        id("stone"),
        id("bedrock"),
        id("oak_planks"),
        &mut |a, b, r| w26.fill_raw(a, b, r),
    );
    check::<P264, _>(&w26, Version::V26_4);
}

/// Busy (a container window open, asleep, riding) for a while on the way: the follower stands
/// with the keys released, then goes on and arrives without a replan; busy for good, it fails
/// with `FollowError::Busy` after `FollowConfig::max_busy_ticks`, on 1.8.9 and 26.4.
#[test]
fn busy_player_waits_then_goes_on() {
    use super::Busy;
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) {
        for busy in [Busy::Window, Busy::Sleeping, Busy::Vehicle] {
            for (range, max) in [(15..75, Some(600)), (15..u32::MAX, Some(100))] {
                let forever = range.end == u32::MAX;
                let mut io = SimIo::<P, _>::new(w, [0.5, 64.0, 0.5]);
                io.busy_at = Some((range.clone(), busy));
                let cfg = FollowConfig::default().with_max_busy_ticks(max);
                let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
                f.goto(Goal::Block([20, 64, 0]));
                let (mut status, mut moved_busy) = (FollowStatus::Moving, 0);
                let mut busy_ticks = 0;
                while io.ticks < 1000 {
                    let before = io.feet();
                    status = f.step(&mut io);
                    if status != FollowStatus::Moving {
                        break;
                    }
                    let now_busy = range.contains(&io.ticks);
                    if now_busy {
                        busy_ticks += 1;
                        assert_eq!(io.keys, ghast_physics::Keys::NONE, "{version:?} {busy:?}");
                    }
                    io.advance();
                    // Ten ticks into the state the player has slid to a stop.
                    let step = (io.feet()[0] - before[0]).hypot(io.feet()[2] - before[2]);
                    if now_busy && io.ticks > range.start + 10 && step > 1e-3 {
                        moved_busy += 1;
                    }
                }
                let s = f.stats();
                eprintln!("{version:?} {busy:?} {range:?}: {status:?} {s:?} busy {busy_ticks}");
                assert!(moved_busy < 3, "{version:?} {busy:?}: moved while busy");
                assert_eq!(s.replans, 0, "{version:?} {busy:?}: {s:?}");
                if forever {
                    assert_eq!(
                        status,
                        FollowStatus::Failed(super::FollowError::Busy),
                        "{version:?} {busy:?}"
                    );
                    assert_eq!(busy_ticks, 100, "{version:?} {busy:?}");
                } else {
                    assert_eq!(status, FollowStatus::Arrived, "{version:?} {busy:?}");
                }
            }
        }
    }
    let w18 = super::tests::flat(2);
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    check::<P264, _>(&w26, Version::V26_4);
}
