//! The live player's state on the way: movement effects (speed, slowness, jump boost) the
//! client knows go into the plan's limits and into every simulated look-ahead and check.

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower, Io, touches_hazard};
use crate::physics::{P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Goal, Version};

#[derive(Clone, Copy)]
struct Ids {
    stone: u16,
    lava: u16,
    /// The most slippery floor of the version: ice on 1.8.9, blue ice on 26.4.
    slick: u16,
}

const IDS_1_8: Ids = Ids {
    stone: 1 << 4,
    lava: 11 << 4,
    slick: 79 << 4,
};

fn ids_26_4() -> Ids {
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    Ids {
        stone: id("stone"),
        lava: id("lava"),
        slick: id("blue_ice"),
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
        let mut w18 = super::sim_io::flat(2);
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
    let w18 = super::sim_io::flat(2);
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
    let w18 = super::sim_io::flat(2);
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
    let mut w18 = super::sim_io::flat(2);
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
    let mut w18 = super::sim_io::flat(2);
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
    let mut w18 = super::sim_io::flat(2);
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
    assert!(super::body::standing_fits(t, &hidden, end));
    assert!(!super::body::standing_fits(t, &hidden, [1.5, 64.0, 0.5]));
    assert!(!super::body::standing_fits(t, &hidden, [0.75, 64.0, 0.5]));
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

/// The follower centres itself for a `Reach` its standing eyes miss from where it stopped; a slab
/// comes down over its cell. It cannot stand up there any more: the crouched eyes it keeps
/// are the ones that count, and where they reach the block it has arrived.
#[test]
fn reach_arrival_counts_the_eyes_of_a_player_that_stays_crouched() {
    let slab = ghast_data::v26_4::BlockState::parse("stone_slab[type=top]")
        .unwrap()
        .id();
    let mut w = ghast_physics::modern::memory_world_26_4();
    w.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    w.fill_raw([4, 64, 0], [4, 64, 0], stone);
    let mut seen = 0;
    for i in 0..110 {
        let range = 3.4 + 0.01 * f64::from(i);
        let goal = Goal::Reach {
            pos: [4, 64, 0],
            range,
        };
        let mut io = SimIo::<P264, _>::new(&w, [-4.5, 64.0, 0.5]);
        io.live_eyes = Some(1.27);
        let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        f.goto(goal.clone());
        while io.ticks < 200 && f.step(&mut io) == FollowStatus::Moving {
            io.advance();
            let p = io.feet();
            let here = Pathfinder::start_block(p);
            let sees = |eye| goal.reached_at(here, p, eye, Version::V26_4, &w);
            let at_end = f.path().is_some_and(|p| f.steps_done() == p.steps.len());
            if at_end && !sees(EYE) && sees(1.27) {
                let [x, y, z] = here;
                io.world.set.insert([x, y + 1, z], u32::from(slab));
                assert_eq!(f.step(&mut io), FollowStatus::Arrived, "{range}: {p:?}");
                assert_eq!(f.stats().replans, 0, "{range}: {:?}", f.stats());
                seen += 1;
                break;
            }
        }
        assert_eq!(
            f.status(),
            FollowStatus::Arrived,
            "{range}: {:?}",
            f.stats()
        );
    }
    assert!(seen > 0, "no range told the eyes apart");
}

/// The planner judges `Reach` at its end block's centre; the controller stops anywhere inside
/// its stop tolerance. A block overhead 4.38 from the standing eyes at the end's centre (x 1.5)
/// is in a reach of 4.42, but not from where the player coming from x 2.5 comes to rest
/// (x ≈ 1.77). The follower centres on the end block until the eyes it stands with see the
/// block, and only then reports `Arrived` (before: `Arrived` at x ≈ 1.77, out of reach), on
/// the first plan, on 1.8.9 and 26.4.
#[test]
fn reach_arrival_centres_where_the_stop_tolerance_is_out_of_reach() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) -> Option<String> {
        let goal = Goal::Reach {
            pos: [0, 70, 0],
            range: 4.42,
        };
        // In reach from the end's centre, not from the far side of the stop tolerance.
        assert!(goal.reached_at([1, 64, 0], [1.5, 64.0, 0.5], EYE, version, w));
        assert!(!goal.reached_at([1, 64, 0], [1.77, 64.0, 0.5], EYE, version, w));
        let mut io = SimIo::<P, _>::new(w, [2.5, 64.0, 0.5]);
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
        let line = format!(
            "{version:?}: {status:?} at {p:?} after {} ticks, {s:?}",
            io.ticks
        );
        eprintln!("{line}");
        let good = status == FollowStatus::Arrived
            && s.replans == 0
            && Pathfinder::start_block(p) == [1, 64, 0]
            && goal.reached_at([1, 64, 0], p, EYE, version, w);
        (!good).then_some(line)
    }
    let mut w18 = super::sim_io::flat(2);
    w18.fill_raw([0, 70, 0], [0, 70, 0], IDS_1_8.stone);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    w26.fill_raw([0, 70, 0], [0, 70, 0], stone);
    let bad: Vec<String> = [
        check::<P18, _>(&w18, Version::V1_8),
        check::<P264, _>(&w26, Version::V26_4),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert!(
        bad.is_empty(),
        "not arrived on the first plan where the standing eyes see the block: {bad:#?}"
    );
}

/// The worlds of the band runs: a floor of the version's most slippery block (y 63) with two
/// blocks overhead, (0, 70, 0) and (2, 70, 0), on 1.8.9 and 26.4.
fn band_worlds() -> (
    ghast_physics::v1_8::MemoryWorld,
    ghast_physics::modern::MemoryWorld264,
) {
    fn course(ids: Ids, fill: Fill<'_>) {
        fill([-32, 63, -32], [47, 63, 47], ids.slick);
        fill([0, 70, 0], [0, 70, 0], ids.stone);
        fill([2, 70, 0], [2, 70, 0], ids.stone);
    }
    let mut w18 = super::sim_io::flat(2);
    course(IDS_1_8, &mut |a, b, r| w18.fill_raw(a, b, r));
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    course(ids_26_4(), &mut |a, b, r| w26.fill_raw(a, b, r));
    (w18, w26)
}

/// Both blocks of [`band_worlds`] in reach: the smallest range (in steps of 0.0005) that
/// reaches (0, 70, 0) from standing feet at x 1.5 + `half`, z 0.5 (by symmetry (2, 70, 0)
/// from x 1.5 − `half`). Only a band of x around the centre of block (1, 64, 0) reaches both.
fn reach_band<W: BlockSource>(w: &W, version: Version, half: f64) -> Goal {
    let feet = [1.5 + half, 64.0, 0.5];
    let p = Pathfinder::start_block(feet);
    let mut range = 4.3;
    while !(Goal::Reach {
        pos: [0, 70, 0],
        range,
    })
    .reached_at(p, feet, EYE, version, w)
    {
        range += 0.0005;
        assert!(range < 5.0, "{version:?}: no range reaches the block");
    }
    let goal = Goal::AllOf(vec![
        Goal::Reach {
            pos: [0, 70, 0],
            range,
        },
        Goal::Reach {
            pos: [2, 70, 0],
            range,
        },
    ]);
    let at = |x: f64| goal.reached_at([1, 64, 0], [x, 64.0, 0.5], EYE, version, w);
    assert!(at(1.5), "{version:?}: the band's centre out of reach");
    assert!(
        !at(1.5 + half + 0.05) && !at(1.5 - half - 0.05),
        "{version:?}: the band is wider than ±{half} + 0.05"
    );
    goal
}

/// One run of the band: the follower walks to `goal` from `start` on the slippery floor for
/// at most `limit` ticks. The line describes the outcome, with the keys of the last 160 ticks
/// (`k` a tick with keys pressed, `.` none).
struct BandRun {
    status: FollowStatus,
    feet: [f64; 3],
    ticks: u32,
    replans: u32,
    line: String,
}

fn band_run<P: Physics, W: BlockSource>(
    w: &W,
    version: Version,
    goal: &Goal,
    start: [f64; 3],
    limit: u32,
) -> BandRun {
    let mut io = SimIo::<P, _>::new(w, start);
    let mut f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
    f.goto(goal.clone());
    let mut status = FollowStatus::Moving;
    let mut keys = String::new();
    while io.ticks < limit {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        keys.push(if io.keys == ghast_physics::Keys::NONE {
            '.'
        } else {
            'k'
        });
        io.advance();
    }
    let feet = io.feet();
    let s = f.stats();
    let tail = &keys[keys.len().saturating_sub(160)..];
    BandRun {
        status,
        feet,
        ticks: io.ticks,
        replans: s.replans,
        line: format!(
            "{version:?} from x {}: {status:?} at {feet:?} after {} ticks, {} plans, {} replans; \
             keys {tail}",
            start[0], io.ticks, s.plans, s.replans
        ),
    }
}

/// The x of the starts of the band runs: 3 to 10 blocks east of the end block, so the
/// player arrives at walking speed from most of them and slides past the band.
const BAND_STARTS: [f64; 8] = [4.5, 5.5, 6.3, 7.5, 8.5, 9.7, 10.5, 11.5];

/// On ice (1.8.9) and blue ice (26.4), arriving at walking speed, the player slides past the
/// band of x that reaches both blocks and needs a while to come to rest (blue ice: about 40
/// ticks from walking speed) before it can tap back. Waiting for rest does not use up the
/// centring taps' budget: from every start the follower reports `Arrived` on its first plan,
/// standing where the eyes reach both blocks (before: the wait counted against the 40 ticks
/// of taps, which ran out before the player was centred, and it planned again).
#[test]
fn reach_arrival_on_ice_waits_for_rest_then_centres() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) -> Vec<String> {
        let goal = reach_band(w, version, 0.06);
        let mut bad = Vec::new();
        for x in BAND_STARTS {
            let r = band_run::<P, W>(w, version, &goal, [x, 64.0, 0.5], 1500);
            eprintln!("{}", r.line);
            let good = r.status == FollowStatus::Arrived
                && r.replans == 0
                && goal.reached_at(Pathfinder::start_block(r.feet), r.feet, EYE, version, w);
            if !good {
                bad.push(r.line);
            }
        }
        bad
    }
    let (w18, w26) = band_worlds();
    let mut bad = check::<P18, _>(&w18, Version::V1_8);
    bad.extend(check::<P264, _>(&w26, Version::V26_4));
    assert!(
        bad.is_empty(),
        "not arrived on the first plan on a slippery floor: {bad:#?}"
    );
}

/// A band narrower than the centring taps' resolution on ice: the taps may not get the eyes
/// into it, the follower plans again from where it stands. The replan starts at the end block
/// itself, judged from the real feet, so it cannot end there again; the band is one block
/// wide, so no other end exists. The follower does not cycle through replans until
/// `GaveUp`: from each start it arrives, or fails with `FollowError::CannotCentre` once the
/// taps cannot get the eyes into the band and no other end exists (before that variant:
/// `Plan(NoPath)`), after at most two replans, on 1.8.9 and 26.4.
#[test]
fn reach_band_narrower_than_a_tap_does_not_cycle() {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version) -> Vec<String> {
        use super::FollowError;
        let goal = reach_band(w, version, 0.005);
        let mut bad = Vec::new();
        for x in BAND_STARTS {
            let r = band_run::<P, W>(w, version, &goal, [x, 64.0, 0.5], 3000);
            eprintln!("{}", r.line);
            let ended = r.status == FollowStatus::Arrived
                || r.status == FollowStatus::Failed(FollowError::CannotCentre);
            if !ended || r.replans > 2 {
                bad.push(r.line);
            }
        }
        bad
    }
    let (w18, w26) = band_worlds();
    let mut bad = check::<P18, _>(&w18, Version::V1_8);
    bad.extend(check::<P264, _>(&w26, Version::V26_4));
    assert!(bad.is_empty(), "replan cycles at a narrow band: {bad:#?}");
}

/// One arrival on a slippery floor: the follower walks to `goal` from `start` (with or
/// without sprinting), then, once it reports `Arrived`, the player is left alone with the keys
/// released until it comes to rest.
struct SlideRun {
    status: FollowStatus,
    /// Feet when the follower reported its outcome.
    at_end: [f64; 3],
    /// Feet at rest afterwards.
    rest: [f64; 3],
    line: String,
}

fn slide_run<P: Physics, W: BlockSource>(
    w: &W,
    version: Version,
    goal: &Goal,
    start: [f64; 3],
    sprint: bool,
) -> SlideRun {
    let mut io = SimIo::<P, _>::new(w, start);
    let cfg = FollowConfig::default()
        .with_controller(crate::control::ControllerConfig::default().with_sprint(sprint));
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(goal.clone());
    let mut status = FollowStatus::Moving;
    while io.ticks < 1500 {
        status = f.step(&mut io);
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    let ended = io.ticks;
    let o = P::observe(&io.state);
    let (at_end, speed) = (o.pos, o.vel[0].hypot(o.vel[2]));
    io.keys = ghast_physics::Keys::NONE;
    for _ in 0..200 {
        let o = P::observe(&io.state);
        if o.on_ground && o.vel[0].hypot(o.vel[2]) < 1e-4 {
            break;
        }
        io.advance();
    }
    let rest = io.feet();
    let s = f.stats();
    SlideRun {
        status,
        at_end,
        rest,
        line: format!(
            "{version:?} from x {} sprint {sprint}: {status:?} after {ended} ticks at {at_end:?} \
             moving {speed:.4}, at rest at {rest:?}; {} plans, {} replans",
            start[0], s.plans, s.replans
        ),
    }
}

/// The starts of the slide runs: from 3 to 19 blocks east of the end block (1, 64, 0).
const SLIDE_STARTS: [f64; 9] = [4.5, 5.5, 6.3, 7.5, 8.5, 9.7, 11.5, 14.5, 19.5];

/// Every slide run of `goal` on 1.8.9 (ice) and 26.4 (blue ice), walking and sprinting: the
/// lines of the runs that did not arrive or whose player came to rest outside the goal. The
/// goal is the end block (1, 64, 0), or with `band` the [`reach_band`] of that half width.
fn slide_check(band: Option<f64>) -> Vec<String> {
    fn check<P: Physics, W: BlockSource>(w: &W, version: Version, goal: &Goal) -> Vec<String> {
        let mut bad = Vec::new();
        for sprint in [false, true] {
            for x in SLIDE_STARTS {
                let r = slide_run::<P, W>(w, version, goal, [x, 64.0, 0.5], sprint);
                eprintln!("{}", r.line);
                let inside =
                    |p: [f64; 3]| goal.reached_at(Pathfinder::start_block(p), p, EYE, version, w);
                let good = r.status == FollowStatus::Arrived && inside(r.at_end) && inside(r.rest);
                if !good {
                    bad.push(r.line);
                }
            }
        }
        bad
    }
    let (w18, w26) = band_worlds();
    let block = Goal::Block([1, 64, 0]);
    let g18 = band.map_or(block.clone(), |h| reach_band(&w18, Version::V1_8, h));
    let g26 = band.map_or(block, |h| reach_band(&w26, Version::V26_4, h));
    let mut bad = check::<P18, _>(&w18, Version::V1_8, &g18);
    bad.extend(check::<P264, _>(&w26, Version::V26_4, &g26));
    bad
}

/// A block goal on ice (1.8.9) and blue ice (26.4), arriving at walking and at sprinting
/// speed: when the follower reports `Arrived`, the player comes to rest on the goal block
/// (before: `Arrived` on the tick the feet entered the block, still sliding, and the player
/// slid off it).
#[test]
fn block_arrival_on_ice_comes_to_rest_on_the_block() {
    let bad = slide_check(None);
    assert!(
        bad.is_empty(),
        "arrived, then slid off the goal block: {bad:#?}"
    );
}

/// A Reach goal on ice (1.8.9) and blue ice (26.4) whose standing band is ±0.06 around the
/// end block's centre, arriving at walking and at sprinting speed: when the follower reports
/// `Arrived`, the player comes to rest with the block still in reach (before: `Arrived` on the
/// tick the eyes passed through the band, and the player slid on out of reach).
#[test]
fn reach_arrival_on_ice_comes_to_rest_in_reach() {
    let bad = slide_check(Some(0.06));
    assert!(bad.is_empty(), "arrived, then slid out of reach: {bad:#?}");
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
    let mut w18 = super::sim_io::flat(2);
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
    let w18 = super::sim_io::flat(2);
    check::<P18, _>(&w18, Version::V1_8);
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    let stone = ids_26_4().stone;
    w26.fill_raw([-32, 63, -32], [47, 63, 47], stone);
    check::<P264, _>(&w26, Version::V26_4);
}

/// A stone shore (y 63) with a pool 3 deep at x 3..=12 (water y 61..=63 on stone y 60) and
/// a stone wall at x -4 with a ladder on its east side (x -3, y 64..=72).
fn water_and_ladder_worlds() -> (
    ghast_physics::v1_8::MemoryWorld,
    ghast_physics::modern::MemoryWorld264,
) {
    fn course(stone: u16, water: u16, ladder: u16, fill: Fill<'_>) {
        fill([-32, 60, -32], [47, 63, 47], stone);
        fill([3, 61, -4], [12, 63, 4], water);
        fill([-4, 64, -4], [-4, 73, 4], stone);
        fill([-3, 64, 0], [-3, 72, 0], ladder);
    }
    let mut w18 = super::sim_io::flat(2);
    course(1 << 4, 9 << 4, (65 << 4) | 5, &mut |a, b, r| {
        w18.fill_raw(a, b, r);
    });
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    let mut w26 = ghast_physics::modern::memory_world_26_4();
    w26.load_chunks(-2, -2, 2, 2);
    course(
        id("stone"),
        id("water"),
        id("ladder[facing=east]"),
        &mut |a, b, r| w26.fill_raw(a, b, r),
    );
    (w18, w26)
}

/// Runs `goal` from each start: the lines of the runs that did not report `Arrived` in the
/// goal, on the first plan, within `limit` ticks.
fn held_up_check(goal: &Goal, starts: &[[f64; 3]], limit: u32) -> Vec<String> {
    let (w18, w26) = water_and_ladder_worlds();
    let mut bad = Vec::new();
    for &start in starts {
        for r in [
            band_run::<P18, _>(&w18, Version::V1_8, goal, start, 1500),
            band_run::<P264, _>(&w26, Version::V26_4, goal, start, 1500),
        ] {
            eprintln!("{}", r.line);
            let good = r.status == FollowStatus::Arrived
                && goal.is_reached(Pathfinder::start_block(r.feet))
                && r.replans == 0
                && r.ticks < limit;
            if !good {
                bad.push(r.line);
            }
        }
    }
    bad
}

/// A goal in the water, reached swimming, is arrived at when the player is in it: nothing
/// holds a swimmer up once the keys are released, so there is no resting point to wait for
/// (before: the player was let sink out of the goal, and `Arrived` came on the bottom).
#[test]
fn block_arrival_in_water_is_reported_in_the_goal_block() {
    let bad = held_up_check(&Goal::Block([6, 63, 0]), &[[0.5, 64.0, 0.5]], 100);
    assert!(bad.is_empty(), "not arrived in the water block: {bad:#?}");
}

/// A swimmer deep under the goal swims up into it before `Arrived` (before: `Arrived` on the
/// first tick from up to 2.5 blocks below).
#[test]
fn block_arrival_in_water_swims_up_first() {
    let bad = held_up_check(
        &Goal::Block([6, 63, 0]),
        &[[6.5, 61.0, 0.5], [6.5, 61.6, 0.5], [6.5, 62.4, 0.5]],
        100,
    );
    assert!(bad.is_empty(), "arrived below the goal: {bad:#?}");
}

/// A goal in the middle of a ladder is arrived at in its block, at once (before: from half a
/// block below it).
#[test]
fn block_arrival_on_a_ladder_is_reported_at_once() {
    let bad = held_up_check(&Goal::Block([-3, 68, 0]), &[[0.5, 64.0, 0.5]], 80);
    assert!(bad.is_empty(), "not arrived on the ladder: {bad:#?}");
}
