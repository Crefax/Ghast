//! Standing still inside a narrow goal on ice: how often the follower gets there.

use ghast_physics::Keys;

use super::sim_io::{SimIo, rng};
use super::{FollowConfig, FollowError, FollowStatus, Follower};
use crate::physics::{Live, P16, P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::sight::EYE_HEIGHT;
use crate::world::{BlockSource, MemorySource};
use crate::{ControllerConfig, Goal, Version};

/// The blocks overhead the goals reach for: two for a band of x, all four for a square.
const OVERHEAD: [[i32; 3]; 4] = [[0, 70, 0], [2, 70, 0], [1, 70, -1], [1, 70, 1]];

/// A floor (y 63) of `floor`, with the blocks of [`OVERHEAD`] over it.
fn rink(version: Version, floor: &str) -> MemorySource {
    let raw = |name: &str| version.block_state(name).expect("a block of the version");
    let mut w = MemorySource::new();
    w.fill([-24, 63, -24], [40, 63, 40], raw(floor));
    for p in OVERHEAD {
        w.set(p, raw("stone"));
    }
    w
}

/// Whether the goal is reached from standing feet at (`x`, 64, `z`).
fn holds<W: BlockSource>(w: &W, version: Version, goal: &Goal, x: f64, z: f64) -> bool {
    let feet = [x, 64.0, z];
    goal.reached_at(Pathfinder::start_block(feet), feet, EYE_HEIGHT, version, w)
}

/// The first `blocks` of [`OVERHEAD`] in reach at once: only from within `half` of the centre
/// of block (1, 64, 0) along x (two blocks), or along x and along z (four).
fn narrow<W: BlockSource>(w: &W, version: Version, half: f64, blocks: usize) -> Goal {
    let reach = |range: f64, n: usize| {
        let one = |&pos| Goal::Reach { pos, range };
        Goal::AllOf(OVERHEAD[..n].iter().map(one).collect())
    };
    // The least range that reaches the first block from the band's far edge.
    let (mut lo, mut hi) = (4.0, 5.0);
    while hi - lo > 1e-6 {
        let mid = (lo + hi) / 2.0;
        if holds(w, version, &reach(mid, 1), 1.5 + half, 0.5) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let goal = reach(hi, blocks);
    for side in [-1.0, 1.0] {
        assert!(holds(w, version, &goal, 1.5 + side * half * 0.9, 0.5));
        assert!(!holds(w, version, &goal, 1.5 + side * half * 1.1, 0.5));
    }
    goal
}

/// The starts of an approach along x or along a diagonal, 3 to 13 blocks away and anywhere on
/// their block.
fn starts(diagonal: bool, n: usize) -> Vec<[f64; 3]> {
    let mut s = 0x9e37_79b9_7f4a_7c15u64;
    let mut off = || (rng(&mut s) % 601) as f64 / 1000.0 - 0.3;
    (0..n)
        .map(|i| {
            let d = 3.0 + (i % 11) as f64;
            let z = if diagonal { d } else { 0.0 };
            [1.5 + d + off(), 64.0, 0.5 + z + off()]
        })
        .collect()
}

#[derive(Debug)]
struct Run {
    status: FollowStatus,
    ticks: u32,
    replans: u32,
    /// Ticks the follower set the aim after the player had come to the end block.
    turns: u32,
    /// Feet once the player, its keys released, is at rest.
    rest: [f64; 3],
}

fn sprinting(on: bool) -> FollowConfig {
    FollowConfig::default().with_controller(ControllerConfig::default().with_sprint(on))
}

fn run<P: Physics, W: BlockSource>(w: &W, goal: &Goal, start: [f64; 3], cfg: FollowConfig) -> Run {
    let mut io = SimIo::<P, _>::new(w, start);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(goal.clone());
    let mut status = FollowStatus::Moving;
    let mut turns = 0;
    while io.ticks < 5000 {
        status = f.step(&mut io);
        turns += u32::from(f.aiming() && f.current_move().is_none() && f.path().is_some());
        if status != FollowStatus::Moving {
            break;
        }
        io.advance();
    }
    let ticks = io.ticks;
    for _ in 0..150 {
        io.advance();
    }
    Run {
        status,
        ticks,
        replans: f.stats().replans,
        turns,
        rest: io.feet(),
    }
}

/// A square of ±0.03 on ice and blue ice, narrower than one tap: the follower turns for its taps
/// and comes to rest inside on its first plan (before: `CannotCentre` from about every second
/// start).
#[test]
fn turned_taps_end_in_a_square_narrower_than_a_tap() {
    fn check<P: Physics>(floor: &str) {
        let v = P::VERSION;
        let w = rink(v, floor);
        let goal = narrow(&w, v, 0.03, 4);
        let mut turned = 0;
        for s in [starts(false, 11), starts(true, 11)].concat() {
            let r = run::<P, _>(&w, &goal, s, sprinting(true));
            assert_eq!(
                r.status,
                FollowStatus::Arrived,
                "{v:?} {floor} {s:?}: {r:?}"
            );
            assert_eq!(r.replans, 0, "{v:?} {floor} {s:?}: {r:?}");
            let inside = holds(&w, v, &goal, r.rest[0], r.rest[2]);
            assert!(inside, "{v:?} {floor} {s:?}: {r:?}");
            turned += u32::from(r.turns > 0);
        }
        assert!(turned > 0, "{v:?} {floor}: no start needs a turn");
    }
    check::<P16>("ice");
    check::<P16>("blue_ice");
    check::<P264>("ice");
    check::<P264>("blue_ice");
}

/// A square of ±0.0005, which hardly any slide ends in: `CannotCentre` as before, after one
/// replan and a bounded time.
#[test]
fn a_goal_too_narrow_for_any_tap_still_fails() {
    fn check<P: Physics>(floor: &str) {
        let v = P::VERSION;
        let w = rink(v, floor);
        let goal = narrow(&w, v, 0.0005, 4);
        let mut failed = 0;
        for s in [starts(false, 11), starts(true, 11)].concat() {
            let r = run::<P, _>(&w, &goal, s, sprinting(true));
            eprintln!("{v:?} {floor} {s:?}: {r:?}");
            let cannot = r.status == FollowStatus::Failed(FollowError::CannotCentre);
            assert!(cannot || r.status == FollowStatus::Arrived, "{s:?}: {r:?}");
            assert!(
                r.replans <= 1 && r.ticks < 1000,
                "{v:?} {floor} {s:?}: {r:?}"
            );
            failed += u32::from(cannot);
        }
        assert!(failed > 0, "{v:?} {floor}: every start arrives");
    }
    check::<P16>("blue_ice");
    check::<P264>("blue_ice");
}

/// When [`a_push_at_the_turned_taps_is_walked_back`] pushes.
#[derive(Clone, Copy, Debug)]
enum Push {
    /// While the look turns for a tap: the server's push (knockback).
    Turning,
    /// The same without a word to the follower (a mob in the way).
    Unannounced,
    /// The server's push on the slide after the tap.
    Sliding,
    /// The same without a word.
    SlidingUnannounced,
}

/// Pushed about 0.35 blocks (no damage) around a turned tap: farther than such taps reach, so
/// plain ones walk back, on the same plan (before: `CannotCentre` from some places).
#[test]
fn a_push_at_the_turned_taps_is_walked_back() {
    fn check<P: Physics>(when: Push) -> Vec<String> {
        let v = P::VERSION;
        let w = rink(v, "blue_ice");
        let goal = narrow(&w, v, 0.03, 4);
        let (mut pushes, mut bad) = (0, Vec::new());
        let ways = [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)];
        for (s, (x, z)) in starts(false, 11)
            .into_iter()
            .flat_map(|s| ways.map(|d| (s, d)))
        {
            let by = [x * 0.035, 0.0, z * 0.035];
            let mut io = SimIo::<P, _>::new(&w, s);
            let mut f = Follower::new(Pathfinder::new(Config::default()), sprinting(true));
            f.goto(goal.clone());
            let mut status = FollowStatus::Moving;
            // Where the player was pushed; the tick (as [`SimIo::ticks`]) it is pushed before.
            let (mut turned, mut from, mut at) = (false, None, 0);
            while status == FollowStatus::Moving && io.ticks < 3000 {
                status = f.step(&mut io);
                let at_end = f.current_move().is_none() && f.path().is_some();
                turned |= at_end && f.aiming();
                if turned && from.is_none() {
                    let pressed = io.keys != Keys::NONE;
                    let after = match when {
                        Push::Turning | Push::Unannounced if !pressed => Some(0),
                        Push::Sliding | Push::SlidingUnannounced if pressed => Some(3),
                        _ => None,
                    };
                    if let Some(after) = after {
                        from = Some(io.feet());
                        at = io.ticks + after;
                    }
                }
                if from.is_some() && io.ticks == at {
                    if matches!(when, Push::Turning | Push::Sliding) {
                        io.push_at = vec![(at + 1, by)];
                    } else {
                        let mut o = P::observe(&io.state);
                        o.vel = [o.vel[0] + by[0], o.vel[1], o.vel[2] + by[2]];
                        io.state = P::from_observation(&o, &Live::default());
                    }
                }
                io.advance();
            }
            let Some(from) = from else {
                continue;
            };
            pushes += 1;
            if status != FollowStatus::Arrived || f.stats().replans > 0 {
                bad.push(format!(
                    "{v:?} {when:?} {s:?} by {by:?} at {from:?}: {status:?} at {:?}, {} ticks",
                    io.feet(),
                    io.ticks
                ));
            }
        }
        eprintln!("{v:?} {when:?}: {pushes} pushes, {} bad", bad.len());
        assert!(pushes > 0, "{v:?} {when:?}: no start needs a turn");
        bad
    }
    let mut bad = Vec::new();
    for when in [
        Push::Turning,
        Push::Unannounced,
        Push::Sliding,
        Push::SlidingUnannounced,
    ] {
        bad.extend(check::<P16>(when));
        bad.extend(check::<P264>(when));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Movement only: the look is the behaviour's, so nothing turns for a tap.
#[test]
fn movement_only_does_not_turn_for_a_tap() {
    let v = Version::V26_4;
    let w = rink(v, "blue_ice");
    let goal = narrow(&w, v, 0.03, 4);
    let mut failed = 0;
    for s in starts(false, 11) {
        let r = run::<P264, _>(&w, &goal, s, sprinting(true).with_movement_only(true));
        assert_eq!(r.turns, 0, "{s:?}: {r:?}");
        failed += u32::from(r.status == FollowStatus::Failed(FollowError::CannotCentre));
    }
    assert!(failed > 0, "every start arrives without a turn");
}

/// The table of how narrow goals on ice end (ignored: a measurement).
///
/// ```text
/// cargo test -p ghast-pathfinder --lib ice_table -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement"]
fn ice_table() {
    fn rows<P: Physics>(floor: &str, n: usize) {
        let v = P::VERSION;
        let w = rink(v, floor);
        for blocks in [2, 4] {
            for half in [0.01, 0.03, 0.06, 0.1, 0.2] {
                let goal = narrow(&w, v, half, blocks);
                for diagonal in [false, true] {
                    let (mut arrived, mut cannot, mut other, mut slid) = (0, 0, 0, 0);
                    let (mut ticks, mut worst, mut worst_fail, mut replans) = (0, 0, 0, 0);
                    for s in starts(diagonal, n) {
                        for sprint in [false, true] {
                            let r = run::<P, _>(&w, &goal, s, sprinting(sprint));
                            replans += r.replans;
                            match r.status {
                                FollowStatus::Arrived => {
                                    arrived += 1;
                                    ticks += r.ticks;
                                    worst = worst.max(r.ticks);
                                    slid += u32::from(!holds(&w, v, &goal, r.rest[0], r.rest[2]));
                                }
                                FollowStatus::Failed(FollowError::CannotCentre) => {
                                    cannot += 1;
                                    worst_fail = worst_fail.max(r.ticks);
                                }
                                _ => other += 1,
                            }
                        }
                    }
                    println!(
                        "{v:?} {floor:10} {} ±{half:<4} {}: arrived {arrived:3} (slid out {slid}), \
                         CannotCentre {cannot:3}, other {other}; ticks mean {:3} max {worst}, \
                         failing max {worst_fail}, replans {replans}",
                        if blocks == 2 { "band  " } else { "square" },
                        if diagonal { "diagonal" } else { "straight" },
                        ticks / arrived.max(1),
                    );
                }
            }
        }
    }
    let n = std::env::var("GHAST_ICE_STARTS").map_or(33, |s| s.parse().expect("a number"));
    rows::<P18>("ice", n);
    rows::<P18>("packed_ice", n);
    rows::<P16>("ice", n);
    rows::<P16>("blue_ice", n);
    rows::<P264>("ice", n);
    rows::<P264>("blue_ice", n);
}
