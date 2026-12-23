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
use crate::physics::{Observation, P12, P16, P18};
use crate::world::MemorySource;
use ghast_physics::Keys;

/// Columns of a [`Hills`] either side of its middle.
pub(crate) const REACH: i32 = 8;

/// Random ground: hills, cliffs, blocks over holes, flat land; most of it ordinary cubes, with
/// slabs and now and then any other block in the floor, at the feet or at the head.
pub(crate) struct Hills {
    pub(crate) world: Limited,
    /// The middle column.
    pub(crate) at: [i32; 2],
    /// The feet height on top of each column (its uppermost whole block).
    tops: Vec<i32>,
}

impl Hills {
    pub(crate) fn new(v: crate::Version, r: &mut Rng) -> Hills {
        let states = state_count(v) as u64;
        let tbl = table(v);
        let firm: Vec<u32> = (0..states as u32)
            .filter(|&s| tbl.classes[tbl.index(s) as usize].has(flag::FIRM))
            .collect();
        let odd = [15, 60, 250, u64::MAX][r.below(4) as usize];
        let mut at = if r.one_in(2) {
            [0, 0]
        } else {
            [r.below(4000) as i32 - 2000, r.below(4000) as i32 - 2000]
        };
        let ends = r.one_in(8);
        if ends && r.one_in(2) {
            // Up to the edge of a chunk.
            at[0] = (at[0] & !15) - 3;
        }
        let cube = firm[r.below(firm.len() as u64) as usize];
        let (style, drop) = (r.below(4), 1 + r.below(6) as i32);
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
                tops.push(top);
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
        f64::from(self.tops[i(x, self.at[0]) * row + i(z, self.at[1])])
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
            }
            let mut yaw = r.range(-180.0, 180.0) as f32;
            let mut s = P::new_state(pos, yaw, 0.0);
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
                    let near = |a: [f64; 3], b: [f64; 3]| {
                        a.iter().zip(b).all(|(a, b)| (a - b).abs() <= slack)
                    };
                    assert!(
                        near(g.pos, o.pos)
                            && near(g.vel, o.vel)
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
