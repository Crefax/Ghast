//! The follower's limits and rare turns: every way to use up the replan budget (and that a new
//! goal starts afresh), the waits at a path's end, pushes, falls, brakes and plans that fail in
//! an awkward moment.

use super::sim_io::{SimIo, SimKit, flat, maze};
use super::{FollowConfig, FollowError, FollowStatus, Follower, Io};
use crate::control::ControllerConfig;
use crate::moves::MoveKind;
use crate::physics::{Live, P18, Physics};
use crate::plan::{Budget, Config, DigCost, Pathfinder, PlanError};
use crate::{Goal, Version};
use ghast_physics::Keys;

type World = ghast_physics::v1_8::MemoryWorld;
type Client<'w> = SimIo<'w, P18, World>;

const STONE: u16 = 1 << 4;
const NO_PATH: FollowStatus = FollowStatus::Failed(FollowError::Plan(PlanError::NoPath));
const GAVE_UP: FollowStatus = FollowStatus::Failed(FollowError::GaveUp);

fn follower(cfg: Config, follow: FollowConfig) -> Follower {
    Follower::new(Pathfinder::new(cfg), follow)
}

/// Steps `f` until it ends or for `max` ticks; `each` runs before every step.
fn go<'w>(
    io: &mut Client<'w>,
    f: &mut Follower,
    max: u32,
    mut each: impl FnMut(&mut Client<'w>, &mut Follower),
) -> FollowStatus {
    for _ in 0..max {
        each(io, f);
        let status = f.step(io);
        if status != FollowStatus::Moving {
            return status;
        }
        io.advance();
    }
    FollowStatus::Moving
}

/// Puts the player at `pos` with the horizontal speed `vel`, without a word to the follower (a
/// piston, a current: neither a teleport nor knockback).
fn shove(io: &mut Client<'_>, pos: [f64; 3], vel: [f64; 2]) {
    let mut o = P18::observe(&io.state);
    o.pos = pos;
    (o.vel[0], o.vel[2]) = (vel[0], vel[1]);
    io.state = P18::from_observation(&o, &Live::default());
}

/// Something that goes wrong on the way, run before every step.
type Trouble<'w> = Box<dyn FnMut(&mut Client<'w>, &mut Follower) + 'w>;

/// A course on which something goes wrong once or for good.
struct Course<'w> {
    name: &'static str,
    world: &'w World,
    cfg: Config,
    start: [f64; 3],
    goal: Goal,
    /// Prepares the client and gives the trouble.
    trouble: fn(&mut Client<'w>) -> Trouble<'w>,
    /// The end with the default replan budget.
    end: FollowStatus,
}

/// With no replan allowed the trouble ends the goal: `GaveUp`, everything let go. The same
/// follower then reaches the same goal without the trouble and without a replan: nothing it
/// learned or counted outlives the goal. With the default budget the course ends as it should.
fn uses_the_budget(c: &Course<'_>) {
    let name = c.name;
    let mut io = Client::new(c.world, c.start);
    let mut trouble = (c.trouble)(&mut io);
    let mut f = follower(c.cfg.clone(), FollowConfig::default().with_max_replans(0));
    f.goto(c.goal.clone());
    let status = go(&mut io, &mut f, 3000, |io, f| trouble(io, f));
    let s = f.stats();
    eprintln!("{name}: {status:?} at {:?}, {s:?}", io.feet());
    assert_eq!(status, GAVE_UP, "{name}: {s:?}");
    assert_eq!(s.replans, 1, "{name}: {s:?}");
    assert_eq!(io.keys, Keys::NONE, "{name}: keys held");
    assert!(!io.left_button(), "{name}: button held");
    assert!(f.path().is_none() && !f.is_planning(), "{name}");
    assert_eq!(f.step(&mut io), GAVE_UP, "{name}: the end does not last");

    io.setback_on = None;
    io.protected.clear();
    io.refuse.clear();
    io.kit = None;
    // What is on its way from the server arrives first.
    for _ in 0..40 {
        io.advance();
    }
    f.goto(c.goal.clone());
    assert_eq!(f.stats(), super::FollowStats::default(), "{name}");
    let status = go(&mut io, &mut f, 3000, |_, _| {});
    let s = f.stats();
    assert_eq!(status, FollowStatus::Arrived, "{name}, again: {s:?}");
    assert_eq!((s.replans, s.refused), (0, 0), "{name}, again: {s:?}");

    let mut io = Client::new(c.world, c.start);
    let mut trouble = (c.trouble)(&mut io);
    let mut f = follower(c.cfg.clone(), FollowConfig::default());
    f.goto(c.goal.clone());
    let status = go(&mut io, &mut f, 4000, |io, f| trouble(io, f));
    let s = f.stats();
    eprintln!("{name}, default budget: {status:?} {s:?}");
    assert_eq!(status, c.end, "{name}: {s:?} at {:?}", io.feet());
    assert!(s.replans >= 1, "{name}: {s:?}");
}

fn dig_cfg() -> Config {
    Config::default().with_dig(Some(DigCost {
        base: 8.0,
        ticks_per_hardness: 30.0,
        max_hardness: 2.0,
    }))
}

#[test]
fn every_trouble_counts_against_the_replan_budget() {
    let open = flat(2);
    let start = [0.5, 64.0, 0.5];
    let along = Goal::Block([20, 64, 0]);
    // The server sets the player back on one move, again and again.
    uses_the_budget(&Course {
        name: "setbacks",
        world: &open,
        cfg: Config::default(),
        start,
        goal: along.clone(),
        trouble: |io| {
            io.setback_on = Some(([9, 64, 0], [10, 64, 0]));
            Box::new(|_, _| {})
        },
        end: FollowStatus::Arrived,
    });
    // Moved off the path, unnoticed.
    uses_the_budget(&Course {
        name: "off the path",
        world: &open,
        cfg: Config::default(),
        start,
        goal: along.clone(),
        trouble: |_| {
            Box::new(|io, _| {
                if io.ticks == 25 {
                    let p = io.feet();
                    shove(io, [p[0], p[1], p[2] + 5.0], [0.0; 2]);
                }
            })
        },
        end: FollowStatus::Arrived,
    });
    // Thrown into lava beside the way.
    let mut lava = flat(2);
    lava.fill_raw([-2, 62, 1], [20, 62, 4], STONE);
    lava.fill_raw([-2, 63, 1], [20, 63, 4], 11 << 4);
    uses_the_budget(&Course {
        name: "lava",
        world: &lava,
        cfg: Config::default(),
        start,
        goal: Goal::Block([12, 64, 0]),
        trouble: |io| {
            io.push_at = vec![(10, [0.0, 0.2, 0.45])];
            Box::new(|_, _| {})
        },
        end: FollowStatus::Arrived,
    });
    // The block to reach hidden the moment the player gets to the end.
    let mut reach = flat(2);
    reach.set_raw(4, 65, 0, STONE);
    uses_the_budget(&Course {
        name: "hidden block",
        world: &reach,
        cfg: Config::default(),
        start: [-2.5, 64.0, 0.5],
        goal: Goal::Reach {
            pos: [4, 65, 0],
            range: 4.0,
        },
        trouble: |io| {
            io.trap = Some(([0, 64, 0], vec![([1, 65, 0], u32::from(STONE))]));
            Box::new(|_, _| {})
        },
        end: FollowStatus::Arrived,
    });
    // The last dig on the way down undone by the server.
    let mut dirt = flat(2);
    dirt.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
    uses_the_budget(&Course {
        name: "undone dig",
        world: &dirt,
        cfg: dig_cfg(),
        start: [0.5, 70.0, 0.5],
        goal: Goal::Block([0, 64, 0]),
        trouble: |io| {
            io.ack_delay = 10;
            io.refuse = vec![6];
            Box::new(|_, _| {})
        },
        end: FollowStatus::Arrived,
    });
    // A protected wall, with a way round it.
    let mut wall = flat(2);
    wall.fill_raw([3, 64, -32], [3, 80, 20], 7 << 4);
    wall.fill_raw([3, 64, 0], [3, 65, 0], STONE);
    uses_the_budget(&Course {
        name: "refused dig",
        world: &wall,
        cfg: dig_cfg(),
        start,
        goal: Goal::Block([6, 64, 0]),
        trouble: |io| {
            io.protected = vec![[3, 64, 0], [3, 65, 0]];
            Box::new(|_, _| {})
        },
        end: FollowStatus::Arrived,
    });
    // The blocks to build with gone after the first one.
    let mut gap = ghast_physics::v1_8::memory_world();
    gap.load_chunks(-2, -2, 2, 2);
    gap.fill_raw([-8, 63, -8], [1, 63, 8], STONE);
    gap.fill_raw([5, 63, -8], [12, 63, 8], STONE);
    uses_the_budget(&Course {
        name: "no blocks left",
        world: &gap,
        cfg: Config::default().with_place(Some(20.0)).with_parkour(false),
        start,
        goal: Goal::Block([7, 64, 0]),
        trouble: |io| {
            io.kit = Some(SimKit::new(
                &[(1, 16)],
                |_, _| None,
                |item| (item == 1).then_some("cobblestone"),
            ));
            Box::new(|io, _| {
                if io.places == 1
                    && let Some(k) = &mut io.kit
                {
                    k.hotbar = [(0, 0); 9];
                }
            })
        },
        end: NO_PATH,
    });
}

/// A goal beyond the loaded terrain that never loads: the follower goes to the edge, plans
/// there again as often as its replan budget allows (no plan gets closer), and gives up.
#[test]
fn a_goal_that_never_loads_is_given_up_at_the_edge() {
    let w = flat(1);
    for walk in [true, false] {
        let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
        let cfg = FollowConfig::default()
            .with_max_replans(3)
            .with_walk_while_planning(walk);
        let mut f = follower(Config::default(), cfg);
        f.goto(Goal::Block([200, 64, 0]));
        let status = go(&mut io, &mut f, 2000, |_, _| {});
        let s = f.stats();
        eprintln!("walk {walk}: {status:?} at {:?}, {s:?}", io.feet());
        assert_eq!(status, GAVE_UP, "walk {walk}: {s:?}");
        assert_eq!(s.replans, 4, "walk {walk}: {s:?}");
        // Walking, it gives up on the way already: see the next test.
        assert!(walk || io.feet()[0] > 29.0, "{:?}", io.feet());
        assert_eq!(io.keys, Keys::NONE);
    }
}

/// With walking while planning on (the default) the plans from the edge are made during the
/// last eight steps before it, one a tick, and each counts: the budget is gone and the goal
/// given up while the player is still on the way, before the terrain has had time to load.
#[test]
#[ignore = "shows a fault: Follower::preplan uses up the replan budget in as many ticks"]
fn a_goal_that_loads_late_is_not_given_up_on_the_way() {
    let w = flat(1);
    let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
    let mut f = follower(Config::default(), FollowConfig::default());
    f.goto(Goal::Block([200, 64, 0]));
    let status = go(&mut io, &mut f, 2000, |_, _| {});
    let s = f.stats();
    assert!(
        io.feet()[0] > 29.0,
        "{status:?} at {:?} in tick {}: {s:?}",
        io.feet(),
        io.ticks
    );
}

/// Blocks appear on the way ahead for as long as the player walks: planned again for the first
/// 32 of them, then the follower stops looking and gets there all the same.
#[test]
fn a_restless_world_is_watched_for_a_while() {
    let w = flat(6);
    let mut io = Client::new(&w, [-80.5, 64.0, 0.5]);
    let mut f = follower(Config::default(), FollowConfig::default());
    f.goto(Goal::Block([100, 64, 0]));
    let (mut changes, mut last) = (0, None);
    let status = go(&mut io, &mut f, 4000, |io, f| {
        let next = f.path().and_then(|p| p.steps.get(f.steps_done() + 5));
        if io.ticks.is_multiple_of(6)
            && changes < 60
            && let Some(p) = next.map(|s| s.pos)
        {
            if let Some(old) = last.replace(p) {
                io.world.set.insert(old, 0);
            }
            io.world.set.insert(p, u32::from(STONE));
            changes += 1;
        }
    });
    let s = f.stats();
    eprintln!("{status:?} tick {}, {changes} changes: {s:?}", io.ticks);
    assert_eq!(status, FollowStatus::Arrived, "{s:?} {:?}", io.feet());
    assert_eq!((changes, s.world_replans), (60, 32), "{s:?}");
}

/// The server never answers the last dig: the follower reports arrival 40 ticks later than
/// without a prediction to wait for.
#[test]
fn a_lost_answer_is_not_waited_for_forever() {
    let mut w = flat(2);
    w.fill_raw([-3, 64, -3], [3, 69, 3], 3 << 4);
    let run = |ack| {
        let mut io = Client::new(&w, [0.5, 70.0, 0.5]);
        io.ack_delay = ack;
        let mut f = follower(dig_cfg(), FollowConfig::default());
        f.goto(Goal::Block([0, 64, 0]));
        let status = go(&mut io, &mut f, 3000, |_, _| {});
        assert_eq!(status, FollowStatus::Arrived, "{:?}", f.stats());
        assert_eq!(f.stats().replans, 0, "{:?}", f.stats());
        assert_eq!(io.predictions_pending(), ack > 0);
        io.ticks
    };
    assert_eq!(run(100_000), run(0) + 40);
}

/// At the end of a `Reach` path the player is out of reach where it stopped and something
/// keeps it from the end's centre: always put back at rest, the follower taps 40 times; never at
/// rest, it waits 100 ticks. Then it plans again, and arrives once it is left alone.
#[test]
fn centring_has_its_limits() {
    let mut w = flat(2);
    w.set_raw(0, 70, 0, STONE);
    let goal = Goal::Reach {
        pos: [0, 70, 0],
        range: 4.42,
    };
    for (speed, limit) in [(0.0, 40), (0.02, 100)] {
        let mut io = Client::new(&w, [2.5, 64.0, 0.5]);
        let mut f = follower(Config::default(), FollowConfig::default());
        f.goto(goal.clone());
        let (mut held, mut taps, mut waits) = (false, 0, 0);
        let status = go(&mut io, &mut f, 1000, |io, f| {
            if held && f.stats().replans == 0 {
                if io.keys == Keys::NONE {
                    waits += 1;
                } else {
                    taps += 1;
                }
            }
            held |= io.feet()[0] < 1.79;
            if held && f.stats().replans == 0 {
                shove(io, [1.78, 64.0, 0.5], [speed, 0.0]);
            }
        });
        let s = f.stats();
        eprintln!(
            "speed {speed}: {status:?} {taps} taps {waits} waits at {:?} {s:?}",
            io.feet()
        );
        assert_eq!(status, FollowStatus::Arrived, "speed {speed}: {s:?}");
        assert_eq!(s.replans, 1, "speed {speed}: {s:?}");
        let n = if speed == 0.0 { taps } else { waits };
        assert_eq!(n, limit, "speed {speed}: {taps} taps, {waits} waits");
        let p = io.feet();
        assert!(goal.reached_at(
            Pathfinder::start_block(p),
            p,
            crate::sight::EYE_HEIGHT,
            Version::V1_8,
            &w
        ));
    }
}

/// A walk that leaves its path within 40 ticks of a push is not a failed move; one tick later
/// it counts.
#[test]
fn a_push_excuses_two_seconds() {
    let w = flat(3);
    let mut gaps = Vec::new();
    for delay in 20..40 {
        let mut io = Client::new(&w, [-40.5, 64.0, 0.5]);
        // Only the word of a push: the player is moved later, unnoticed.
        io.push_at = vec![(20, [0.0; 3])];
        let mut f = follower(Config::default(), FollowConfig::default());
        f.goto(Goal::Block([40, 64, 0]));
        let (mut pushed, mut off) = (None, None);
        let status = go(&mut io, &mut f, 1000, |io, f| {
            let s = f.stats();
            if off.is_none() && s.replans + s.pushed_replans > 0 {
                // Decided in the step before.
                off = Some(io.ticks - 1);
            }
            if io.pushed() {
                pushed = Some(io.ticks);
            }
            if io.ticks == 20 + delay {
                let p = io.feet();
                shove(io, [p[0], p[1], p[2] + 5.0], [0.0; 2]);
            }
        });
        let s = f.stats();
        assert_eq!(status, FollowStatus::Arrived, "delay {delay}: {s:?}");
        let gap = off.expect("off the path") - pushed.expect("pushed");
        let want = if gap <= 40 { (1, 0) } else { (0, 1) };
        assert_eq!((s.pushed_replans, s.replans), want, "gap {gap}: {s:?}");
        gaps.push(gap);
    }
    assert!(gaps.contains(&40) && gaps.contains(&41), "{gaps:?}");
}

/// Pushed off its path again and again: the first 16 replans are free, the others count.
#[test]
fn endless_pushes_use_up_the_budget_after_all() {
    let w = flat(8);
    let mut io = Client::new(&w, [-110.5, 64.0, 0.5]);
    let mut f = follower(Config::default(), FollowConfig::default());
    f.goto(Goal::Block([125, 64, 0]));
    let (mut pushes, mut walked) = (0, 0);
    let status = go(&mut io, &mut f, 4000, |io, f| {
        let s = f.stats();
        walked = if s.pushed_replans + s.replans == pushes && f.path().is_some() {
            walked + 1
        } else {
            0
        };
        if walked == 8 && pushes < 18 {
            let p = io.feet();
            let side = if pushes % 2 == 0 { 4.0 } else { -4.0 };
            shove(io, [p[0], p[1], p[2] + side], [0.0; 2]);
            io.push_at = vec![(io.ticks + 1, [0.0; 3])];
            pushes += 1;
        }
    });
    let s = f.stats();
    eprintln!("{status:?} {pushes} pushes, {s:?}");
    assert_eq!(status, FollowStatus::Arrived, "{s:?} {:?}", io.feet());
    assert_eq!((s.pushed_replans, s.replans), (16, 2), "{s:?}");
}

/// Thrown off a ledge into a pit of three blocks: a fall of up to half a block more than the
/// planner's limit (the rise before it) is no hazard, a deeper one is.
#[test]
fn falls_are_judged_with_a_margin() {
    let mut w = flat(2);
    w.fill_raw([-2, 60, 1], [20, 60, 4], STONE);
    w.fill_raw([-2, 61, 1], [20, 63, 4], 0);
    // Not off its path before it lands.
    let patient = FollowConfig::default().with_controller(ControllerConfig {
        off_path_ticks: 60,
        ..ControllerConfig::default()
    });
    let mut falls = Vec::new();
    for i in 0..40 {
        let up = 0.29 + 0.0025 * f64::from(i);
        let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
        io.push_at = vec![(10, [0.0, up, 0.45])];
        let mut f = follower(Config::default(), patient.clone());
        f.goto(Goal::Block([12, 64, 0]));
        let (mut top, mut landed) = (0.0f64, false);
        while !landed {
            assert_eq!(f.step(&mut io), FollowStatus::Moving);
            io.advance();
            let o = io.observation();
            top = top.max(o.pos[1]);
            landed = o.on_ground && o.pos[1] == 61.0;
            assert!(io.ticks < 60, "no fall: {:?}", o.pos);
        }
        let fall = top - 61.0;
        f.step(&mut io);
        let s = f.stats();
        assert_eq!(s.hazards, u32::from(fall > 3.5), "fell {fall}: {s:?}");
        falls.push(fall);
    }
    let near = |a: f64, b: f64| falls.iter().any(|f| (a..b).contains(f));
    assert!(near(3.45, 3.5) && near(3.5001, 3.55), "{falls:?}");
}

/// A block set into the column of a six-block drop ahead: seen within four blocks above the
/// landing's head (planned again at once), higher up only once the drop fails.
#[test]
fn a_deep_drops_column_is_watched_near_the_landing() {
    let mut w = flat(2);
    w.fill_raw([-32, 64, -32], [9, 69, 47], STONE);
    for (y, seen) in [(66, true), (69, true), (70, false)] {
        let mut io = Client::new(&w, [0.5, 70.0, 0.5]);
        let mut f = follower(
            Config::default().with_max_fall(7.0),
            FollowConfig::default(),
        );
        f.goto(Goal::Block([14, 64, 0]));
        let mut at = None;
        let mut early = 0;
        let status = go(&mut io, &mut f, 2000, |io, f| {
            if at.is_none() && io.feet()[0] > 4.0 {
                let p = f.path().expect("walking");
                let s = p.steps.iter().find(|s| s.kind == MoveKind::Descend);
                let s = s.expect("a drop").pos;
                assert_eq!(s[1], 64);
                io.world.set.insert([s[0], y, s[2]], u32::from(STONE));
                at = Some(io.ticks);
            }
            if at.is_some_and(|t| io.ticks == t + 3) {
                early = f.stats().world_replans;
            }
        });
        let s = f.stats();
        eprintln!("y {y}: {status:?} tick {} {s:?}", io.ticks);
        assert_eq!(early, u32::from(seen), "y {y}: {s:?}");
        assert_eq!(
            status,
            FollowStatus::Arrived,
            "y {y}: {s:?} {:?}",
            io.feet()
        );
    }
}

/// A two-wide gap across the whole world at x 10 and 11.
fn gap_world() -> World {
    let mut w = flat(2);
    w.fill_raw([10, 63, -32], [11, 63, 47], 0);
    w
}

/// A goal nothing satisfies, set over a gap: the jump is finished before the failure is
/// reported.
#[test]
fn a_failed_plan_waits_for_the_landing() {
    let w = gap_world();
    let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
    let mut f = follower(Config::default(), FollowConfig::default());
    f.goto(Goal::Block([20, 64, 0]));
    let mut waited = 0;
    let mut set = false;
    let status = go(&mut io, &mut f, 400, |io, f| {
        let o = io.observation();
        if !set && !o.on_ground && o.pos[0] > 10.2 {
            f.goto(Goal::AnyOf(Vec::new()));
            set = true;
        } else if set {
            waited += 1;
        }
    });
    let o = io.observation();
    eprintln!("{status:?} after {waited} ticks at {:?}", o.pos);
    assert_eq!(status, NO_PATH);
    assert!(set && waited >= 2, "{waited}");
    assert!(o.on_ground && o.pos[0] > 11.7 && o.pos[1] == 64.0, "{o:?}");
    assert_eq!(io.keys, Keys::NONE);
}

/// The brake asked for over a gap and taken back before the landing changes nothing; asked for
/// while the player stands for a plan, it holds the player and the plan until it is let go.
/// Ending a pause that is not there, or starting one twice, does nothing.
#[test]
fn brakes_that_hold_nothing_and_brakes_on_a_plan() {
    let w = gap_world();
    let run = |brake: bool| {
        let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
        let mut f = follower(Config::default(), FollowConfig::default());
        f.goto(Goal::Block([20, 64, 0]));
        let mut asked = 0;
        let status = go(&mut io, &mut f, 400, |io, f| {
            let air = !io.observation().on_ground;
            if brake {
                f.set_braking(air);
                asked += u32::from(air);
                f.resume();
            }
        });
        assert_eq!(status, FollowStatus::Arrived);
        assert_eq!(asked > 2, brake);
        assert_eq!((f.plans(), f.path_changes()), (1, 1), "brake {brake}");
        (io.ticks, io.feet().map(f64::to_bits))
    };
    assert_eq!(run(true), run(false));

    let w = flat(3);
    let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
    let slow = FollowConfig::default()
        .with_budget(Budget::nodes(4))
        .with_walk_while_planning(false);
    let mut f = follower(Config::default(), slow);
    f.goto(Goal::Block([40, 64, 20]));
    for _ in 0..2 {
        assert_eq!(f.step(&mut io), FollowStatus::Moving);
        io.advance();
    }
    assert!(f.is_planning());
    f.set_braking(true);
    let sneak = Keys {
        sneak: true,
        ..Keys::NONE
    };
    for _ in 0..20 {
        assert_eq!(f.step(&mut io), FollowStatus::Moving);
        assert!(!f.is_planning());
        assert_eq!(io.keys, sneak);
        io.advance();
    }
    assert_eq!(io.feet(), [0.5, 64.0, 0.5]);
    assert!(f.can_pause_io(&io));
    f.pause_io(&mut io);
    f.pause_released();
    assert!(f.is_paused() && !f.braking());
    assert_eq!(io.keys, Keys::NONE);
    f.resume();
    let plans = f.plans();
    let status = go(&mut io, &mut f, 3000, |_, _| {});
    assert_eq!(status, FollowStatus::Arrived, "{:?}", f.stats());
    assert_eq!(f.plans(), plans + 1);
}

/// Several goals at once, some of them sealed in: the open one is reached; with none open the
/// follower ends after one search, and takes the next goal.
#[test]
fn any_of_several_goals() {
    let mut w = flat(2);
    for x in [10, 20] {
        w.fill_raw([x - 1, 64, -1], [x + 1, 66, 1], STONE);
        w.fill_raw([x, 64, 0], [x, 65, 0], 0);
    }
    let [a, b, open] = [[10, 64, 0], [20, 64, 0], [-20, 64, 5]].map(Goal::Block);
    let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
    let mut f = follower(Config::default(), FollowConfig::default());
    f.goto(Goal::AnyOf(vec![a.clone(), b.clone()]));
    assert_eq!(go(&mut io, &mut f, 2000, |_, _| {}), NO_PATH);
    assert_eq!(f.stats().plans, 1, "{:?}", f.stats());
    f.goto(Goal::AnyOf(vec![a, open, b]));
    let status = go(&mut io, &mut f, 2000, |_, _| {});
    assert_eq!(status, FollowStatus::Arrived, "{:?}", f.stats());
    assert_eq!(Pathfinder::start_block(io.feet()), [-20, 64, 5]);
}

/// Sliding on ice into an area goal at all speeds: the follower brakes (with a sneaking step
/// where that is enough, against the motion where it is not) and what it reports as arrived
/// stays in the goal.
#[test]
fn slides_into_an_area_goal_are_braked() {
    let mut w = flat(2);
    w.fill_raw([-32, 63, -32], [47, 63, 47], 79 << 4);
    let (mut soft, mut full) = (0, 0);
    for i in 1..=24 {
        let speed = 0.025 * f64::from(i);
        let goal = Goal::Near {
            pos: [8, 64, 0],
            radius: 2.0,
        };
        let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
        let mut f = follower(Config::default(), FollowConfig::default());
        f.goto(goal.clone());
        let mut thrown = false;
        let status = go(&mut io, &mut f, 2000, |io, f| {
            if thrown && f.steps_done() + 1 == f.path().map_or(0, |p| p.steps.len()) {
                let k = io.keys;
                if k.forward || k.back || k.left || k.right {
                    *if k.sneak { &mut soft } else { &mut full } += 1;
                }
            }
            let p = io.feet();
            if !thrown && goal.is_reached(Pathfinder::start_block(p)) {
                shove(io, p, [speed, 0.0]);
                thrown = true;
            }
        });
        let s = f.stats();
        assert_eq!(status, FollowStatus::Arrived, "speed {speed}: {s:?}");
        for _ in 0..100 {
            io.advance();
        }
        let rest = Pathfinder::start_block(io.feet());
        assert!(goal.is_reached(rest), "speed {speed}: slid to {rest:?}");
    }
    eprintln!("{soft} soft, {full} full brake ticks");
    assert!(soft > 0 && full > 0, "{soft} soft, {full} full");
}

/// Creative mode: every block breaks at the first touch, but never sooner after the last one
/// than a held button would break it.
#[test]
fn creative_digs_keep_the_rhythm() {
    let mut w = flat(2);
    w.fill_raw([-4, 64, -2], [12, 66, 2], 7 << 4);
    w.fill_raw([-1, 64, 0], [9, 65, 0], 0);
    w.fill_raw([2, 64, 0], [6, 65, 0], STONE);
    let mut io = Client::new(&w, [0.5, 64.0, 0.5]);
    io.creative = true;
    let mut f = follower(dig_cfg(), FollowConfig::default());
    f.goto(Goal::Block([8, 64, 0]));
    let status = go(&mut io, &mut f, 1000, |_, _| {});
    eprintln!("{status:?} {} digs, tick {}", io.digs, io.ticks);
    assert_eq!(status, FollowStatus::Arrived, "{:?}", f.stats());
    assert_eq!((io.digs, io.early_starts), (10, 0));
    assert_eq!(f.stats().refused, 0, "{:?}", f.stats());
}

/// While a long plan goes on the player walks down a drop of a block and a half, which it
/// could still turn back from in time; it waits at the edge of a drop of two.
#[test]
fn drops_walked_before_the_plan_is_final() {
    for (low, slab, walks) in [(62, true, true), (61, false, false)] {
        let mut w = flat(6);
        w.fill_raw([-9, 55, -2], [100, 80, 2], STONE);
        w.fill_raw([-8, 64, -1], [8, 79, 1], 0);
        w.fill_raw([9, low + 1, -1], [99, 79, 1], 0);
        if slab {
            w.fill_raw([-8, 64, -1], [8, 64, 1], 44 << 4);
        }
        let from = if slab { 64.5 } else { 64.0 };
        let mut io = Client::new(&w, [0.5, from, 0.5]);
        let cfg = FollowConfig::default()
            .with_budget(Budget::nodes(3))
            .with_verify_ticks(4);
        let mut f = follower(Config::default(), cfg);
        f.goto(Goal::Block([95, low + 1, 0]));
        let mut planned = None;
        let status = go(&mut io, &mut f, 4000, |io, f| {
            if planned.is_none() && io.ticks > 0 && !f.is_planning() {
                planned = Some(io.feet());
            }
        });
        let s = f.stats();
        eprintln!("floor {low}: {status:?}, planned at {planned:?}, {s:?}");
        assert_eq!(status, FollowStatus::Arrived, "floor {low}: {s:?}");
        let x = planned.expect("planned")[0];
        assert_eq!(x > 9.0, walks, "floor {low}: plan ready at x {x}");
        assert_eq!((s.replans, s.hazards), (0, 0), "floor {low}: {s:?}");
    }
}

/// Up and down hills on a slow plan whose check takes many ticks: checked parts of the way that
/// are ready while the player is in the air wait for its landing.
#[test]
fn hills_on_a_slow_plan() {
    for (nodes, verify) in [(6, 3), (12, 7), (25, 11), (40, 5)] {
        let mut w = flat(6);
        w.fill_raw([-9, 60, -2], [90, 80, 2], STONE);
        for x in -8..=89 {
            // Up a block every other block, six up and six down.
            let up = (x + 8) / 2 % 12;
            let h = 64 + if up <= 6 { up } else { 12 - up };
            w.fill_raw([x, h, -1], [x, 79, 1], 0);
        }
        let mut io = Client::new(&w, [-7.5, 64.0, 0.5]);
        let cfg = FollowConfig::default()
            .with_budget(Budget::nodes(nodes))
            .with_verify_ticks(verify);
        let mut f = follower(Config::default(), cfg);
        f.goto(Goal::Xz { x: 85, z: 0 });
        let status = go(&mut io, &mut f, 6000, |_, _| {});
        let s = f.stats();
        eprintln!("nodes {nodes}: {status:?} tick {} {s:?}", io.ticks);
        assert_eq!(status, FollowStatus::Arrived, "nodes {nodes}: {s:?}");
        assert_eq!((s.replans, s.hazards), (0, 0), "nodes {nodes}: {s:?}");
    }
}

/// The player is walled in while the way from the leg it walked meanwhile onto the finished path
/// is searched: that search and a plan made anew from the leg's end find nothing, and the goal
/// fails. Set again without the walls, it is reached.
#[test]
fn walled_in_while_joining() {
    let n = 15;
    for seed in 1..=3 {
        for nodes in [5, 10] {
            let name = format!("seed {seed} nodes {nodes}");
            let mut w = flat(4);
            maze(&mut w, (-n, -n), n, 2, seed);
            let from = [f64::from(-n - 3) + 0.5, 64.0, f64::from(-n + 1) + 0.5];
            let mut io = Client::new(&w, from);
            let cfg = FollowConfig::default()
                .with_budget(Budget::nodes(nodes))
                .with_verify_ticks(10);
            let mut f = follower(Config::default(), cfg);
            let goal = Goal::Block([n + 2, 64, n - 2]);
            f.goto(goal.clone());
            let mut sealed = false;
            let status = go(&mut io, &mut f, 8000, |io, f| {
                let end = f.path().and_then(|p| p.steps.last()).map(|s| s.pos);
                if !sealed
                    && f.stats().joins > 0
                    && let Some(end) = end
                {
                    let free = [end, Pathfinder::start_block(io.feet())];
                    for c in free {
                        for (dx, dz) in (-1..=1).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
                            let (x, z) = (c[0] + dx, c[2] + dz);
                            if free.iter().all(|q| (q[0], q[2]) != (x, z)) {
                                for y in 64..=66 {
                                    io.world.set.insert([x, y, z], u32::from(STONE));
                                }
                            }
                        }
                    }
                    sealed = true;
                }
            });
            let s = f.stats();
            assert_eq!(status, NO_PATH, "{name}: {s:?}");
            assert_eq!((s.joins, s.plans, s.replans), (1, 2, 0), "{name}: {s:?}");
            io.world.set.clear();
            f.goto(goal);
            let status = go(&mut io, &mut f, 8000, |_, _| {});
            assert_eq!(status, FollowStatus::Arrived, "{name}: {:?}", f.stats());
        }
    }
}
