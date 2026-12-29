//! The look-aheads that foresee ends ([`crate::glide`]) against running every sequence in the
//! physics: the same keys and the same score, bit for bit.

use super::*;
#[cfg(ghast_modern)]
use crate::control::open_tests::change_modern;
use crate::control::open_tests::{Limited, Rng, change_12, change_16, change_18};
use crate::glide::tests::{Hills, against, moving, near_cut, per_version};

/// Landing steers from random places near the steps of paths over random ground.
fn steers<P: Physics>(rounds: u64) {
    let v = P::VERSION;
    let (mut all, mut quick, mut lands, mut cut) = (0u32, 0u32, 0u32, 0u32);
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hills = Hills::new(v, &mut r);
        let view = SourceView::<P, Limited>::new(&hills.world);
        let (a, b) = (hills.spot(&mut r, 5.0), hills.spot(&mut r, 5.0));
        let finder = Pathfinder::new(crate::Config::default().with_max_nodes(3000));
        let goal = crate::Goal::Block(Pathfinder::start_block(b));
        let Ok(path) = finder.plan(v, &hills.world, Pathfinder::start_block(a), &goal) else {
            continue;
        };
        let mut c = Controller::new(path, ControllerConfig::default());
        for i in 0..c.path.steps.len() - 1 {
            c.reached = i;
            let (f, t) = (c.path.steps[i].clone(), c.path.steps[i + 1].clone());
            for _ in 0..3 {
                // From the step before on: half way to the next at most.
                let on = |a: f64, b: f64, w: f64| a + (b - a) * w;
                let w = r.range(-0.2, 0.7);
                let (p, q) = (f.target(), t.target());
                let from = [
                    on(p[0], q[0], w) + r.range(-0.2, 0.2),
                    f.feet_y,
                    on(p[2], q[2], w) + r.range(-0.2, 0.2),
                ];
                let mut obs = moving(&mut r, from);
                if r.one_in(3) {
                    // On its way down already.
                    obs.on_ground = false;
                    obs.pos[1] = on(f.feet_y.max(t.feet_y), t.feet_y, r.range(0.0, 1.0)) + 0.1;
                    obs.vel[1] = r.range(-0.5, 0.0);
                }
                let yaw = yaw_to(obs.pos, q) + r.range(-20.0, 20.0) as f32;
                let look = (yaw, 0.0);
                let ahead = dir_keys(yaw, yaw_to(obs.pos, q)).0;
                let prims = [
                    Keys {
                        sprint: true,
                        ..ahead
                    },
                    ahead,
                    r.keys(),
                ];
                if r.one_in(3) {
                    let held = vec![prims[r.below(2) as usize]; r.below(3) as usize];
                    if let Some(vel) = near_cut::<P, _>(&mut r, &view, &obs, &held) {
                        obs.vel = vel;
                        cut += 1;
                    }
                }
                let n = 1 + r.below(3) as usize;
                let far = c.path.steps.get(i + 2).map(Step::target);
                let aim = c.steer_aim(&t, r.one_in(2), far.filter(|_| r.one_in(2)));
                let start = Landing {
                    s: P::from_observation(&obs, &c.live),
                    m: Mark {
                        o: obs,
                        left: !obs.on_ground,
                        rested: false,
                        hurt: false,
                        touched: false,
                    },
                };
                let full = c.steer_run::<P, _>(&view, &start, look, &aim, &prims[..n]);
                all += 1;
                lands += u32::from(full.1 < 100.0);
                if let Some(fast) = c.steer_foreseen::<P, _>(&view, &start, look, &aim, &prims[..n])
                {
                    quick += 1;
                    assert_eq!(
                        (fast.0, fast.1.to_bits()),
                        (full.0, full.1.to_bits()),
                        "{v:?} {round} step {i}: {fast:?}, really {full:?} at {obs:?}"
                    );
                }
            }
        }
    }
    println!("{v:?}: {all} steers, {cut} near the cut, {lands} land, {quick} foreseen");
    assert!(u64::from(cut) > rounds / 2, "{v:?}: {cut} near the cut");
    assert!(u64::from(quick) > rounds, "{v:?}: {quick} of {all}");
    assert!(quick * 10 > lands * 6, "{v:?}: {quick} of {lands}");
}

/// Key taps toward random spots, from random places on random ground.
fn taps<P: Physics>(rounds: u64) {
    let v = P::VERSION;
    let (mut all, mut quick, mut moved, mut cut) = (0u32, 0u32, 0u32, 0u32);
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hills = Hills::new(v, &mut r);
        let view = SourceView::<P, Limited>::new(&hills.world);
        for _ in 0..12 {
            let pos = hills.spot(&mut r, 4.0);
            let mut obs = moving(&mut r, pos);
            if r.one_in(2) {
                (obs.vel[0], obs.vel[2]) = (0.0, 0.0);
            }
            if r.one_in(4) {
                against(&mut r, &mut obs.pos);
            }
            let mut to = [
                obs.pos[0] + r.range(-0.4, 0.4),
                obs.pos[2] + r.range(-0.4, 0.4),
            ];
            if r.one_in(2) {
                // Slowed down to about the cut after a tap that may well be the best one.
                let n = r.below(25) as usize;
                let (first, then) = Taps::<P, Limited>::all().nth(n).unwrap();
                let held: Vec<Keys> = [first].into_iter().chain(then).collect();
                if let Some(vel) = near_cut::<P, _>(&mut r, &view, &obs, &held) {
                    obs.vel = vel;
                    cut += 1;
                    let mut s = P::from_observation(&obs, &Live::default());
                    for i in 0..TAP_TICKS as usize {
                        let k = held.get(i).copied().unwrap_or(Keys::NONE);
                        P::tick(&mut s, k, obs.yaw, 0.0, &view);
                    }
                    let end = P::observe(&s).pos;
                    to = [0, 2].map(|i| end[i] + r.range(-0.06, 0.06));
                }
            }
            let (half, wide) = (r.range(0.02, 0.2), jump::LATERAL);
            let score =
                |p: [f64; 3]| ((p[0] - to[0]) / half).powi(2) + ((p[2] - to[1]) / wide).powi(2);
            let start = P::from_observation(&obs, &Live::default());
            let tap = Taps::<P, _> {
                view: &view,
                look: (obs.yaw, 0.0),
                y: obs.pos[1],
                score: &score,
                half: half.min(wide),
            };
            let full = tap.run(&start);
            all += 1;
            moved += u32::from(full.0 != Keys::NONE);
            if let Some(fast) = tap.foreseen(&start) {
                quick += 1;
                assert_eq!(fast, full, "{v:?} {round}: to {to:?} from {obs:?}");
            }
        }
    }
    println!("{v:?}: {all} taps, {cut} near the cut, {moved} with keys, {quick} foreseen");
    assert!(cut * 10 > all, "{v:?}: {cut} of {all} near the cut");
    assert!(
        quick * 10 > all * 6 && moved * 4 > all,
        "{v:?}: {quick} of {all}, {moved}"
    );
}

/// Walking forward and to the right leaves this player's x just on the other side of the cut than
/// the sum of the single keys has it (they are off by the game's `f32` rounding): too close to tell.
#[test]
fn tap_that_ends_at_the_cut() {
    let mut world = crate::MemorySource::new();
    world.fill(
        [-5, 63, -5],
        [5, 63, 5],
        crate::sim::stone_raw(Version::V1_8),
    );
    let view = SourceView::<P18, crate::MemorySource>::new(&world);
    let obs = Observation {
        pos: [0.5, 64.0, 0.5],
        vel: [
            -0.005759270075188248,
            -0.0784000015258789,
            -0.011354910178089206,
        ],
        on_ground: true,
        yaw: -43.05,
        pitch: 0.0,
        sprinting: false,
        food: 20,
    };
    let to = [0.5380585339290564, 0.6257614813609954];
    let score =
        |p: [f64; 3]| ((p[0] - to[0]) / 0.1).powi(2) + ((p[2] - to[1]) / jump::LATERAL).powi(2);
    let tap = Taps::<P18, _> {
        view: &view,
        look: (obs.yaw, 0.0),
        y: 64.0,
        score: &score,
        half: 0.1,
    };
    let start = P18::from_observation(&obs, &Live::default());
    let walk = Keys {
        forward: true,
        right: true,
        ..Keys::NONE
    };
    assert_eq!(tap.run(&start), (walk, None));
    assert_eq!(tap.foreseen(&start), Some((walk, None)));
}

/// [`Controller::safe_run`] with and without its short cut.
fn safes<P: Physics>(rounds: u64) {
    let v = P::VERSION;
    let (mut all, mut quick, mut unsafe_) = (0u32, 0u32, 0u32);
    let mut world = crate::MemorySource::new();
    world.fill([-2, 63, -2], [6, 63, 2], crate::sim::stone_raw(v));
    let path = Pathfinder::new(crate::Config::default())
        .plan(v, &world, [0, 64, 0], &crate::Goal::Block([4, 64, 0]))
        .unwrap();
    let c = Controller::new(path, ControllerConfig::default());
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hills = Hills::new(v, &mut r);
        let view = SourceView::<P, Limited>::new(&hills.world);
        for _ in 0..20 {
            let pos = hills.spot(&mut r, 4.0);
            let obs = moving(&mut r, pos);
            let (keys, look) = (r.keys(), (obs.yaw, 0.0));
            let full = c.safe_run::<P, _>(&view, &obs, keys, look, false);
            let fast = c.safe_run::<P, _>(&view, &obs, keys, look, true);
            assert_eq!(fast, full, "{v:?} {round}: {keys:?} at {obs:?}");
            let mut s = P::from_observation(&obs, &c.live);
            P::tick(&mut s, keys, look.0, look.1, &view);
            all += 1;
            quick += u32::from(P::observe(&s).on_ground && stays::<P, _>(&view, &s, 11));
            unsafe_ += u32::from(full != (true, true));
        }
    }
    println!("{v:?}: {all} checks, {unsafe_} not safe, {quick} foreseen");
    assert!(quick * 4 > all && unsafe_ > 0, "{v:?}: {quick} of {all}");
}

/// Players on random ground, some of them pushed, with keys held for as long as
/// [`Controller::climbs`] looks ahead: where [`level_ahead`] says yes, none is lifted or leaves
/// the reach its cells were looked at in ([`held_reach`]) while it stays on the ground.
fn levels<P: Physics>(change: fn(&mut P::State, &mut Rng), rounds: u64) {
    let v = P::VERSION;
    let slab = v.block_state("stone_slab").unwrap();
    let (mut all, mut quick, mut lifted, mut walls) = (0u32, 0u32, 0u32, 0u32);
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut hills = Hills::new(v, &mut r);
        if r.one_in(2) {
            // Some half steps up.
            for _ in 0..12 {
                let [x, y, z] = hills.spot(&mut r, 5.0).map(|v| v.floor() as i32);
                hills.world.blocks.set([x, y, z], slab);
            }
        }
        let view = SourceView::<P, Limited>::new(&hills.world);
        for _ in 0..20 {
            let pos = hills.spot(&mut r, 4.0);
            let mut obs = moving(&mut r, pos);
            if r.one_in(4) {
                obs.vel[1] = r.range(-0.6, 0.3);
            }
            if r.one_in(3) {
                against(&mut r, &mut obs.pos);
            }
            let mut live = Live::default();
            if r.one_in(4) {
                let mut s = P::new_state(pos, obs.yaw, 0.0);
                change(&mut s, &mut r);
                P::feed(&mut live, &s);
            }
            let pos = obs.pos;
            let keys = Keys {
                jump: false,
                ..r.keys()
            };
            let look = (obs.yaw, 0.0);
            let level = level_ahead::<P, _>(&view, &obs, &live, keys, look);
            let mut s = P::from_observation(&obs, &live);
            let (mut up, mut wall) = (false, false);
            for _ in 0..CLIMB_TICKS {
                P::tick(&mut s, keys, look.0, look.1, &view);
                let o = P::observe(&s);
                if !o.on_ground {
                    break;
                }
                up |= o.pos[1] > pos[1] + 0.02;
                wall |= P::horizontal_collision(&s);
                for (a, i) in [0, 2].into_iter().enumerate().filter(|_| level) {
                    let speed = P::walker_speed(&obs, &live).unwrap();
                    let acc = pressed(keys, obs.yaw, speed)[a];
                    let (lo, hi) = held_reach(pos[i], obs.vel[i], acc);
                    assert!(
                        o.pos[i] - 0.3 > lo && o.pos[i] + 0.3 < hi,
                        "{v:?} {round}: got to {o:?}, {keys:?} at {obs:?}"
                    );
                }
            }
            assert!(
                !(level && up),
                "{v:?} {round}: lifted to {:?}, {keys:?} at {obs:?}",
                P::observe(&s)
            );
            all += 1;
            quick += u32::from(level);
            lifted += u32::from(up);
            walls += u32::from(level && wall);
        }
    }
    println!("{v:?}: {all} walks, {lifted} lifted, {quick} surely not, {walls} of them at a wall");
    assert!(
        quick * 6 > all && lifted * 50 > all && walls * 60 > all,
        "{v:?}: {quick} and {lifted} of {all}, {walls}"
    );
}

macro_rules! checks {
    ($($check:ident, $rounds:expr, $many:expr => $a:ident $la:ident $b:ident $lb:ident $d:ident $ld:ident
        $e:ident $le:ident $f:ident $lf:ident $g:ident $lg:ident $h:ident $lh:ident;)*) => {
        $(per_version! { $check, $rounds, $many;
            $a, $la: P18;
            $b, $lb: P12;
            $d, $ld: P16;
            #[cfg(feature = "v26_1")]
            $e, $le: P26;
            #[cfg(feature = "v26_2")]
            $f, $lf: P262;
            #[cfg(feature = "v26_3")]
            $g, $lg: P263;
            #[cfg(feature = "v26_4")]
            $h, $lh: P264;
        })*
    };
}

checks! {
    steers, 120, 4000 => steers_1_8 steers_long_1_8 steers_1_12 steers_long_1_12
        steers_1_16 steers_long_1_16 steers_26_1 steers_long_26_1
        steers_26_2 steers_long_26_2 steers_26_3 steers_long_26_3
        steers_26_4 steers_long_26_4;
    taps, 60, 2000 => taps_1_8 taps_long_1_8 taps_1_12 taps_long_1_12
        taps_1_16 taps_long_1_16 taps_26_1 taps_long_26_1
        taps_26_2 taps_long_26_2 taps_26_3 taps_long_26_3
        taps_26_4 taps_long_26_4;
    safes, 40, 4000 => safes_1_8 safes_long_1_8 safes_1_12 safes_long_1_12
        safes_1_16 safes_long_1_16 safes_26_1 safes_long_26_1
        safes_26_2 safes_long_26_2 safes_26_3 safes_long_26_3
        safes_26_4 safes_long_26_4;
}

per_version! { levels, 60, 25_000;
    levels_1_8, levels_long_1_8: P18, change_18;
    levels_1_12, levels_long_1_12: P12, change_12;
    levels_1_16, levels_long_1_16: P16, change_16;
    #[cfg(feature = "v26_1")]
    levels_26_1, levels_long_26_1: P26, change_modern;
    #[cfg(feature = "v26_2")]
    levels_26_2, levels_long_26_2: P262, change_modern;
    #[cfg(feature = "v26_3")]
    levels_26_3, levels_long_26_3: P263, change_modern;
    #[cfg(feature = "v26_4")]
    levels_26_4, levels_long_26_4: P264, change_modern;
}
