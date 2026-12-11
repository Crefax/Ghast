//! Mouse-step rotation as the vanilla client applies it (1.8 renderer + `Entity` angle update).
//!
//! A real mouse moves in whole counts, so every yaw / pitch change the server sees is an integer
//! multiple of `multiplier * 0.15` degrees (the "GCD" anti-cheats check). These helpers turn a
//! sensitivity setting and integer mouse counts into the exact `f32` angles a vanilla client
//! would have. How many counts to move per tick (aim speed, smoothing) is client policy and lives
//! above this crate.

/// Mouse sensitivity factor (`f * f * f * 8` with `f = sensitivity * 0.6 + 0.2`, all `float`).
/// `sensitivity` is the options value `0.0..=1.0` (0.5 = 100 %).
#[must_use]
pub fn mouse_multiplier(sensitivity: f32) -> f32 {
    let f = sensitivity * 0.6 + 0.2;
    f * f * f * 8.0
}

/// Smallest possible rotation change in degrees: one mouse count (`multiplier * 0.15`, as
/// `float`).
#[must_use]
pub fn mouse_step_degrees(sensitivity: f32) -> f32 {
    mouse_multiplier(sensitivity) * 0.15
}

/// Applies whole mouse counts to an angle pair: `yaw_counts` turn right (positive yaw),
/// `pitch_counts` look down (positive pitch). Pitch is clamped to ±90 like vanilla.
#[must_use]
pub fn turn(
    yaw: f32,
    pitch: f32,
    yaw_counts: i32,
    pitch_counts: i32,
    multiplier: f32,
) -> (f32, f32) {
    // The renderer scales the raw mouse deltas in float; the entity adds them ×0.15 in double.
    // Mouse "up" is positive and lowers the pitch, so looking down is a negative mouse delta.
    let dx = yaw_counts as f32 * multiplier;
    let dy = (-pitch_counts) as f32 * multiplier;
    let yaw = (f64::from(yaw) + f64::from(dx) * 0.15) as f32;
    let pitch = ((f64::from(pitch) - f64::from(dy) * 0.15) as f32).clamp(-90.0, 90.0);
    (yaw, pitch)
}

/// Vanilla `MathHelper.wrapDegrees(float)`: an angle in `[-180, 180)`.
#[must_use]
pub fn wrap_degrees(a: f32) -> f32 {
    let mut v = a % 360.0;
    if v >= 180.0 {
        v -= 360.0;
    }
    if v < -180.0 {
        v += 360.0;
    }
    v
}

/// The two 257-entry tables of the table-driven `atan2` (the same values since 1.8).
#[path = "v1_8/atan_table.rs"]
#[allow(dead_code, clippy::duplicate_mod)]
mod atan_table;

/// The game's table-driven `atan2(y, x)` (`MathHelper.atan2` / `Mth.atan2`, not `Math.atan2`).
fn table_atan2(mut y: f64, mut x: f64) -> f64 {
    let d = x * x + y * y;
    if d.is_nan() {
        return f64::NAN;
    }
    let neg_y = y < 0.0;
    if neg_y {
        y = -y;
    }
    let neg_x = x < 0.0;
    if neg_x {
        x = -x;
    }
    let steep = y > x;
    if steep {
        core::mem::swap(&mut x, &mut y);
    }
    // One Newton step on the bit-trick inverse square root.
    let r = f64::from_bits((6_910_469_410_427_058_090_i64 - ((d.to_bits() as i64) >> 1)) as u64);
    let r = r * (1.5 - 0.5 * d * r * r);
    x *= r;
    y *= r;
    let bias = f64::from_bits(4_805_340_802_404_319_232);
    let yp = bias + y;
    let i = yp.to_bits() as i32 as usize;
    let phi = f64::from_bits(atan_table::ARCSINE[i]);
    let c = f64::from_bits(atan_table::COSINE[i]);
    let s = yp - bias;
    let sd = y * c - x * s;
    let mut t = phi + (6.0 + sd * sd) * sd * 0.166_666_666_666_666_66;
    if steep {
        t = core::f64::consts::FRAC_PI_2 - t;
    }
    if neg_x {
        t = core::f64::consts::PI - t;
    }
    if neg_y {
        t = -t;
    }
    t
}

/// The angles `Entity.lookAt` gives an entity looking along `(dx, dy, dz)` (target minus the
/// anchor point: feet, or feet plus the eye height), as `(yaw, pitch)` in degrees: the server's
/// "face" turn (`tp … facing`, the `player_look_at` packet; 1.13 and later).
///
/// `float_horizontal` selects the 1.13–1.16 rounding, where the horizontal length is taken as a
/// `float` square root; 1.17 and later keep it in `double`. The client sends no answer of its
/// own: the next movement packet carries the new angles.
#[must_use]
pub fn look_at(dx: f64, dy: f64, dz: f64, float_horizontal: bool) -> (f32, f32) {
    let h = (dx * dx + dz * dz).sqrt();
    let h = if float_horizontal {
        f64::from(h as f32)
    } else {
        h
    };
    let deg = |r: f64| r * 180.0 / f64::from(core::f32::consts::PI);
    let pitch = wrap_degrees(-deg(table_atan2(dy, h)) as f32);
    let yaw = wrap_degrees(deg(table_atan2(dz, dx)) as f32 - 90.0);
    (yaw, pitch.clamp(-90.0, 90.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_whole_multiples() {
        let m = mouse_multiplier(0.338_028_2);
        let (y, p) = turn(0.0, 0.0, 10, -4, m);
        let step = f64::from(m) * 0.15;
        assert!((f64::from(y) / step - 10.0).abs() < 1e-3);
        assert!((f64::from(p) / step + 4.0).abs() < 1e-3);
        assert_eq!(turn(0.0, 89.0, 0, 1000, m).1, 90.0);
    }

    #[test]
    fn wrap() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-180.0), -180.0);
        assert_eq!(wrap_degrees(540.0), -180.0);
    }

    type LookCase = ([i64; 3], i32, i32);

    include!("rotation_look_cases.rs");

    #[test]
    fn look_at_matches_the_game() {
        for (cases, float_horizontal) in [(LOOK_26, false), (LOOK_1_16, true)] {
            for &([x, y, z], yaw, pitch) in cases {
                let [x, y, z] = [x, y, z].map(|b| f64::from_bits(b as u64));
                let (got_yaw, got_pitch) = look_at(x, y, z, float_horizontal);
                assert_eq!(
                    (got_yaw.to_bits(), got_pitch.to_bits()),
                    (yaw as u32, pitch as u32),
                    "({x}, {y}, {z}) float_horizontal={float_horizontal}: {got_yaw} {got_pitch} vs {} {}",
                    f32::from_bits(yaw as u32),
                    f32::from_bits(pitch as u32),
                );
            }
        }
    }
}
