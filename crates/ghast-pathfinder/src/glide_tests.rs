//! [`Cells::glide`] against the physics it forecasts, and the terrain the tests of its users
//! share.

use super::*;
use crate::class::state_count;
#[cfg(ghast_modern)]
use crate::control::open_tests::change_modern;
use crate::control::open_tests::{Limited, Rng, change_12, change_16, change_18};
#[cfg(feature = "v26_1")]
use crate::physics::P26;
#[cfg(feature = "v26_2")]
use crate::physics::P262;
#[cfg(feature = "v26_3")]
use crate::physics::P263;
#[cfg(feature = "v26_4")]
use crate::physics::P264;
use crate::physics::{Live, Observation, P12, P16, P18};
use crate::world::MemorySource;

/// Columns of a [`Hills`] either side of its middle.
pub(crate) const REACH: i32 = 8;

/// Random ground: hills, cliffs, blocks over holes, flat land; most of it ordinary cubes, with
/// slabs and now and then any other block in the floor, at the feet or at the head.
pub(crate) struct Hills {
    pub(crate) world: Limited,
    /// The middle column.
    pub(crate) at: [i32; 2],
    /// The feet height on top of each column (its uppermost whole block, or a slab on it).
    tops: Vec<f64>,
}

impl Hills {
    pub(crate) fn new(v: crate::Version, r: &mut Rng) -> Hills {
        let states = state_count(v) as u64;
        let tbl = table(v);
        let firm: Vec<u32> = (0..states as u32)
            .filter(|&s| tbl.classes[tbl.index(s) as usize].has(flag::FIRM))
            .collect();
        let odd = [15, 60, 250, u64::MAX][r.below(4) as usize];
        let mut at = [0, 0];
        if r.one_in(2) {
            // Near, far, and close to the end of the world.
            let far = [0, 0, 1_000_000, 28_000_000][r.below(4) as usize];
            at = [far; 2].map(|c: i32| {
                let sign = if r.one_in(2) { 1 } else { -1 };
                sign * c + r.below(4000) as i32 - 2000
            });
        }
        let ends = r.one_in(8);
        if ends && r.one_in(2) {
            // Up to the edge of a chunk.
            at[0] = (at[0] & !15) - 3;
        }
        let cube = firm[r.below(firm.len() as u64) as usize];
        let (style, drop) = (r.below(4), 1 + r.below(6) as i32);
        let slabs = [3, 12, u64::MAX][r.below(3) as usize];
        let slab = v.block_state("stone_slab").unwrap();
        let mut blocks = MemorySource::new();
        let mut tops = Vec::new();
        for i in -REACH..=REACH {
            for k in -REACH..=REACH {
                let top = match style {
                    // Hills.
                    0 => 64 + [0, 0, 0, 1, -1, -1, -2][r.below(7) as usize],
                    // A cliff.
                    1 => 64 - if i > 1 { drop } else { 0 },
                    // Blocks over a hole.
                    2 => 64 - if r.one_in(2) { drop + 2 } else { 0 },
                    _ => 64,
                };
                let (x, z) = (at[0] + i, at[1] + k);
                for y in 54..top {
                    let any = y == top - 1 && r.one_in(odd);
                    let raw = if any {
                        r.below(states) as u32
                    } else if y == top - 1 && r.one_in(4) {
                        firm[r.below(firm.len() as u64) as usize]
                    } else {
                        cube
                    };
                    blocks.set([x, y, z], raw);
                }
                for y in [top, top + 1, top + 2] {
                    if r.one_in(odd.saturating_mul(2)) {
                        blocks.set([x, y, z], r.below(states) as u32);
                    }
                }
                let half = r.one_in(slabs);
                if half {
                    blocks.set([x, top, z], slab);
                }
                tops.push(f64::from(top) + if half { 0.5 } else { 0.0 });
            }
        }
        let world = Limited {
            blocks,
            border: r.one_in(8).then(|| ghast_physics::WorldBorder {
                center_x: f64::from(at[0]),
                center_z: f64::from(at[1]),
                size: r.range(3.0, 24.0),
            }),
            end: if ends { at[0] + 3 } else { i32::MAX },
        };
        Hills { world, at, tops }
    }

    /// The feet height on the column at `x`, `z` (the nearest one there is).
    pub(crate) fn top(&self, x: f64, z: f64) -> f64 {
        let i = |v: f64, a: i32| ((v.floor() as i32 - a).clamp(-REACH, REACH) + REACH) as usize;
        let row = (2 * REACH + 1) as usize;
        self.tops[i(x, self.at[0]) * row + i(z, self.at[1])]
    }

    /// A spot within `far` blocks of the middle, on the ground there.
    pub(crate) fn spot(&self, r: &mut Rng, far: f64) -> [f64; 3] {
        let x = f64::from(self.at[0]) + 0.5 + r.range(-far, far);
        let z = f64::from(self.at[1]) + 0.5 + r.range(-far, far);
        [x, self.top(x, z), z]
    }
}

/// A player at `pos` on its way.
pub(crate) fn moving(r: &mut Rng, pos: [f64; 3]) -> Observation {
    let v = [0.02, 0.15, 0.3][r.below(3) as usize];
    Observation {
        pos,
        vel: [r.range(-v, v), -0.08 * FALL, r.range(-v, v)],
        on_ground: true,
        yaw: r.range(-180.0, 180.0) as f32,
        pitch: 0.0,
        sprinting: r.one_in(2),
        food: 20,
    }
}

/// How far a player rebuilt at `pos` may start from there: a face that nearly touches a block is
/// put onto it (`snap_faces`; 3e-7 at the end of the world, far more than the last digits).
fn snap(pos: [f64; 3]) -> f64 {
    pos[0].abs().max(pos[2].abs()) * 1.1e-14
}

/// A start velocity for `obs` that brings the player within 1e-8 of [`Physics::CUT`] after 1 to 3
/// ticks, the first ones with the keys `held`; `None` if the physics does not go that way.
pub(crate) fn near_cut<P: Physics, S: BlockSource>(
    r: &mut Rng,
    view: &SourceView<'_, P, S>,
    obs: &Observation,
    held: &[Keys],
) -> Option<[f64; 3]> {
    let ticks = held.len().max(1) + r.below(2) as usize;
    let run = |vel: [f64; 3], each: &mut dyn FnMut(&Observation, &Observation)| {
        let mut s = P::from_observation(&Observation { vel, ..*obs }, &Live::default());
        for i in 0..ticks {
            let before = P::observe(&s);
            let keys = held.get(i).copied().unwrap_or(Keys::NONE);
            P::tick(&mut s, keys, obs.yaw, 0.0, view);
            each(&before, &P::observe(&s));
        }
        P::observe(&s).vel
    };
    // What each tick adds and leaves, from a run fast enough that nothing is cut.
    let mut steps = Vec::new();
    let fast = [0.2, 0.2].map(|v| if r.one_in(2) { v } else { -v });
    run([fast[0], obs.vel[1], fast[1]], &mut |a, b| {
        let k = if a.on_ground { FLOOR } else { AIR };
        steps.push((k, [0, 2].map(|i| b.vel[i] / k - a.vel[i])));
    });
    let off = r.range(-1e-8, 1e-8);
    let turn = r.range(0.0, std::f64::consts::TAU);
    let mut v = match P::CUT {
        Cut::Axis(c) => {
            let slow = if r.one_in(2) { c + off } else { -c - off };
            let other = r.range(-0.05, 0.05);
            if r.one_in(2) {
                [slow, other]
            } else {
                [other, slow]
            }
        }
        Cut::Plane(c) => [turn.cos() * (c + off), turn.sin() * (c + off)],
    };
    for (k, acc) in steps.into_iter().rev() {
        v = [v[0] / k - acc[0], v[1] / k - acc[1]];
    }
    let vel = [v[0], obs.vel[1], v[1]];
    let end = run(vel, &mut |_, _| {});
    let close = match P::CUT {
        Cut::Axis(c) => (end[0].abs() - c).abs().min((end[2].abs() - c).abs()),
        Cut::Plane(c) => (end[0].hypot(end[2]) - c).abs(),
    };
    (close < 2e-8 && v[0].hypot(v[1]) < 0.6).then_some(vel)
}

/// Moves `pos` along an axis until the box touches the next cell, or reaches a little into it.
pub(crate) fn against(r: &mut Rng, pos: &mut [f64; 3]) {
    let i = [0, 2][r.below(2) as usize];
    let into = [0.0, 0.0, 1e-9, 1e-7, 1e-5, 1e-3, 0.1][r.below(7) as usize];
    pos[i] = if r.one_in(2) {
        pos[i].floor() + 1.0 - HALF_EXACT + into
    } else {
        pos[i].floor() + HALF_EXACT - into
    };
}

/// Players that walked, sneaked, sprinted or jumped over random ground let go of their keys:
/// wherever the forecast is sure, the physics goes the same way, tick by tick and in the long
/// run, touching nothing.
fn forecast<P: Physics>(change: fn(&mut P::State, &mut Rng), rounds: u64) {
    let v = P::VERSION;
    let (mut sure, mut unsure, mut landed, mut airborne, mut slid) = (0u32, 0u32, 0u32, 0u32, 0u32);
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hills = Hills::new(v, &mut r);
        let view = SourceView::<P, Limited>::new(&hills.world);
        for _ in 0..12 {
            let mut pos = hills.spot(&mut r, 3.0);
            if r.one_in(3) {
                pos[1] += r.range(0.0, 2.5);
            } else if r.one_in(8) {
                // Just above the floor.
                pos[1] += r.range(0.0, 1e-3);
            } else if r.one_in(6) {
                // At the very edge of a block.
                pos[0] = pos[0].floor() + [0.3, 0.7, 0.0][r.below(3) as usize];
            } else if r.one_in(6) {
                against(&mut r, &mut pos);
            }
            let mut yaw = r.range(-180.0, 180.0) as f32;
            // (As the look-ahead has it: a box that touches a block does not overlap it by rounding.)
            let still = Observation {
                vel: [0.0; 3],
                sprinting: false,
                yaw,
                ..moving(&mut r, pos)
            };
            let mut s = P::from_observation(&still, &Live::default());
            let held = r.keys();
            for _ in 0..r.below(8) {
                P::tick(&mut s, held, yaw, 0.0, &view);
            }
            if r.one_in(4) {
                change(&mut s, &mut r);
            }
            let mut long: Option<(Glide, Cells<'_, '_, P, Limited>)> = None;
            for tick in 0..40 {
                let from = P::observe(&s);
                let one = Glide::of::<P>(&s);
                // (The window's middle need not be the player.)
                let middle = [
                    from.pos[0] + r.range(-2.0, 2.0),
                    from.pos[1],
                    from.pos[2] + r.range(-2.0, 2.0),
                ];
                let floor = from.pos[1] - r.range(0.0, 3.0);
                let mut fresh = Cells::<P, Limited>::new(&view, middle, floor);
                let one = one.filter(|_| fresh.is_some()).and_then(|mut g| {
                    let ok = fresh.as_mut().is_some_and(|c| c.glide(&mut g));
                    ok.then_some(g)
                });
                if long.is_none() {
                    long = Glide::of::<P>(&s).zip(Cells::new(&view, from.pos, from.pos[1] - 3.0));
                }
                long = long.and_then(|(mut g, mut c)| c.glide(&mut g).then_some((g, c)));
                let old = P::fall_distance(&s);
                P::tick(&mut s, Keys::NONE, yaw, 0.0, &view);
                let o = P::observe(&s);
                for (g, slack) in [(one, 1e-9), (long.as_ref().map(|l| l.0), SLACK / 4.0)] {
                    let Some(g) = g else { continue };
                    let near = |a: [f64; 3], b: [f64; 3], slack: f64| {
                        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= slack)
                    };
                    assert!(
                        near(g.pos, o.pos, slack + snap(o.pos))
                            && near(g.vel, o.vel, slack)
                            && g.on_ground == o.on_ground
                            && (g.fall - f64::from(P::fall_distance(&s))).abs() < 1e-4
                            && !P::horizontal_collision(&s),
                        "{v:?} {round} {tick}: {g:?}, really {o:?} fall {} from {from:?} fall {old}",
                        P::fall_distance(&s)
                    );
                }
                if let Some(g) = one {
                    sure += 1;
                    landed += u32::from(g.on_ground && !from.on_ground);
                    airborne += u32::from(!g.on_ground);
                    slid += u32::from(g.on_ground && g.pos != from.pos);
                } else {
                    unsure += 1;
                }
                yaw += r.range(-14.0, 14.0) as f32;
            }
        }
    }
    println!(
        "{v:?}: {sure} sure ({landed} landed, {airborne} in the air, {slid} slid), {unsure} not"
    );
    assert!(
        unsure > 0 && u64::from(sure) > rounds * 150,
        "{v:?}: {sure}"
    );
    assert!(
        u64::from(landed) > rounds && u64::from(airborne) > rounds * 8 && u64::from(slid) > rounds,
        "{v:?}: {landed} {airborne} {slid}"
    );
}

/// Players that hold their keys over random ground, now and then other ones: wherever the forecast
/// from what the physics showed of the keys ([`Pull`]) is sure, the physics goes the same way,
/// tick by tick and in the long run; and it runs into something where the forecast says so.
fn held<P: Physics>(change: fn(&mut P::State, &mut Rng), rounds: u64) {
    let v = P::VERSION;
    let (mut sure, mut unsure, mut hits, mut airborne, mut sneaked) = (0u32, 0u32, 0u32, 0u32, 0);
    let mut beside = 0u32;
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let hills = Hills::new(v, &mut r);
        let view = SourceView::<P, Limited>::new(&hills.world);
        for _ in 0..12 {
            let mut pos = hills.spot(&mut r, 3.0);
            if r.one_in(3) {
                pos[1] += r.range(0.0, 2.5);
            }
            if r.one_in(3) {
                against(&mut r, &mut pos);
            }
            let mut s = P::from_observation(&moving(&mut r, pos), &Live::default());
            if r.one_in(4) {
                change(&mut s, &mut r);
            }
            let (mut keys, mut yaw) = (Keys::NONE, 0.0);
            let mut pull = Pull::default();
            let mut long: Option<(Glide, Cells<'_, '_, P, Limited>)> = None;
            for tick in 0..40 {
                if tick == 0 || r.one_in(12) {
                    keys = Keys {
                        jump: false,
                        ..r.keys()
                    };
                    yaw = [0.0, 90.0, r.range(-180.0, 180.0) as f32][r.below(3) as usize];
                    (pull, long) = (Pull::default(), None);
                }
                let (from, before) = (P::observe(&s), s);
                let mut one = None;
                if let Some(mut g) = Glide::of::<P>(&s)
                    && let Some(acc) = pull.at(&g)
                {
                    let mut cells = Cells::<P, Limited>::new(&view, from.pos, from.pos[1] - 3.0);
                    if let Some(c) = &mut cells {
                        one = Some(c.push(&mut g, acc, keys.sneak).map(|()| g));
                    }
                    if long.is_none() {
                        long = Glide::of::<P>(&s).zip(cells);
                    }
                }
                long = long.and_then(|(mut g, mut c)| {
                    let acc = pull.at(&g)?;
                    c.push(&mut g, acc, keys.sneak).ok()?;
                    Some((g, c))
                });
                P::tick(&mut s, keys, yaw, 0.0, &view);
                let o = P::observe(&s);
                let hit = P::horizontal_collision(&s);
                let foreseen = [
                    (one.and_then(Result::ok), 1e-9),
                    (long.as_ref().map(|l| l.0), SLACK / 4.0),
                ];
                for (g, slack) in foreseen {
                    let Some(g) = g else { continue };
                    let near = |a: [f64; 3], b: [f64; 3], slack: f64| {
                        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= slack)
                    };
                    assert!(
                        near(g.pos, o.pos, slack + snap(o.pos))
                            && near(g.vel, o.vel, slack)
                            && g.on_ground == o.on_ground
                            && (g.fall - f64::from(P::fall_distance(&s))).abs() < 1e-4
                            && !hit,
                        "{v:?} {round} {tick}: {g:?}, really {o:?} from {from:?}, {keys:?} {yaw}"
                    );
                }
                match one {
                    Some(Ok(g)) => {
                        sure += 1;
                        airborne += u32::from(!g.on_ground);
                        sneaked += u32::from(keys.sneak);
                        beside += u32::from(g.vel[0] == 0.0 || g.vel[2] == 0.0);
                    }
                    Some(Err(Refused::Hit)) => {
                        hits += 1;
                        assert!(
                            hit,
                            "{v:?} {round} {tick}: no hit, {o:?} from {from:?}, {keys:?} {yaw}"
                        );
                    }
                    Some(Err(Refused::Unsure)) => unsure += 1,
                    None => {}
                }
                if let Some(mut c) = Cells::<P, Limited>::new(&view, from.pos, from.pos[1] - 3.0) {
                    pull.see(&mut c, (&before, &s), keys);
                } else {
                    pull = Pull::default();
                }
            }
        }
    }
    println!(
        "{v:?}: {sure} sure ({airborne} in the air, {sneaked} sneaking, {beside} along an axis), \
         {hits} hits, {unsure} not"
    );
    let n = rounds as u32;
    assert!(
        sure > n * 60 && airborne > n * 2 && sneaked > n * 2 && beside > n && hits * 20 > n,
        "{v:?}: {sure} {airborne} {sneaked} {beside} {hits}"
    );
}

/// The tests of a check over random ground, for every version: `rounds` in the ordinary run,
/// `long` in the long one.
macro_rules! per_version {
    ($check:ident, $rounds:expr, $many:expr; $($(#[$c:meta])? $name:ident, $long:ident: $p:ty $(, $change:path)?;)*) => {
        $(
            $(#[$c])?
            #[test]
            fn $name() {
                $check::<$p>($($change,)? $rounds);
            }
            $(#[$c])?
            #[test]
            #[ignore = "the long run"]
            fn $long() {
                $check::<$p>($($change,)? $many);
            }
        )*
    };
}
pub(crate) use per_version;

per_version! { forecast, 60, 25_000;
    forecast_1_8, forecast_long_1_8: P18, change_18;
    forecast_1_12, forecast_long_1_12: P12, change_12;
    forecast_1_16, forecast_long_1_16: P16, change_16;
    #[cfg(feature = "v26_1")]
    forecast_26_1, forecast_long_26_1: P26, change_modern;
    #[cfg(feature = "v26_2")]
    forecast_26_2, forecast_long_26_2: P262, change_modern;
    #[cfg(feature = "v26_3")]
    forecast_26_3, forecast_long_26_3: P263, change_modern;
    #[cfg(feature = "v26_4")]
    forecast_26_4, forecast_long_26_4: P264, change_modern;
}

per_version! { held, 60, 25_000;
    held_1_8, held_long_1_8: P18, change_18;
    held_1_12, held_long_1_12: P12, change_12;
    held_1_16, held_long_1_16: P16, change_16;
    #[cfg(feature = "v26_1")]
    held_26_1, held_long_26_1: P26, change_modern;
    #[cfg(feature = "v26_2")]
    held_26_2, held_long_26_2: P262, change_modern;
    #[cfg(feature = "v26_3")]
    held_26_3, held_long_26_3: P263, change_modern;
    #[cfg(feature = "v26_4")]
    held_26_4, held_long_26_4: P264, change_modern;
}
