//! Launch velocities of player-launched projectiles, cast fishing bobbers, aimed fireballs and
//! dropped items in 1.12.2, exactly as the server computes them (`ThrowableEntity.setProperties`,
//! the arrow's own variant of it, the bobber's casting constructor, `ExplosiveProjectileEntity`'s
//! aimed constructor, `PlayerEntity.dropItem`), checked against the vanilla oracle
//! (`tests/golden/1.12.2/projectile_launch.jsonl.gz`).
//!
//! The server adds a random spread: per axis of the normalised direction a Gaussian term
//! `nextGaussian() * 0.0075 * uncertainty`, before the power scales it. A client cannot know the
//! server's random, so [`shoot`] with [`Noise::NONE`] is the expected launch. A thrown or shot
//! projectile starts at the shooter's `x, eye_y - 0.1, z` ([`launch_y`]), a dropped item at
//! `y - 0.3 + eye_height` ([`drop_y`]).

use crate::math::{cos, sin, sqrt_f64_as_f32};
use crate::nonliving::{LegacyRandom, atan2, degrees};

/// The spread's standard deviation per unit of uncertainty (`0.0075F`).
pub const SPREAD: f64 = 0.0075f32 as f64;

/// How an item launches its projectile.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct LaunchSpec {
    /// Speed of the launch.
    pub power: f32,
    /// Added to the shooter's pitch for the vertical direction (potions and bottles are thrown
    /// 20 degrees higher; arrows ignore it, see [`shoot_arrow`]).
    pub pitch_offset: f32,
    /// `inaccuracy` (1 for players).
    pub uncertainty: f32,
}

impl LaunchSpec {
    /// A launch of `power` with the vertical direction `pitch_offset` degrees off the shooter's
    /// pitch and the given uncertainty.
    #[must_use]
    pub const fn new(power: f32, pitch_offset: f32, uncertainty: f32) -> LaunchSpec {
        LaunchSpec {
            power,
            pitch_offset,
            uncertainty,
        }
    }

    /// Snowballs, eggs and ender pearls (`1.5`).
    pub const THROWN: LaunchSpec = LaunchSpec::new(1.5, 0.0, 1.0);
    /// Splash and lingering potions (`0.5`, 20 degrees up).
    pub const POTION: LaunchSpec = LaunchSpec::new(0.5, -20.0, 1.0);
    /// Bottles o' enchanting (`0.7`, 20 degrees up).
    pub const EXPERIENCE_BOTTLE: LaunchSpec = LaunchSpec::new(0.7, -20.0, 1.0);

    /// A bow released after `ticks_held` ticks (power `3 * bow_power(ticks)`); `None` when the
    /// draw is too short to shoot (power below 0.1).
    #[must_use]
    pub fn bow(ticks_held: i32) -> Option<LaunchSpec> {
        let p = bow_power(ticks_held);
        if f64::from(p) < 0.1 {
            None
        } else {
            Some(LaunchSpec::new(p * 3.0, 0.0, 1.0))
        }
    }
}

/// `BowItem.getPullProgress(ticks)`: `(t^2 + 2t) / 3` with `t = ticks / 20`, at most 1.
#[must_use]
pub fn bow_power(ticks_held: i32) -> f32 {
    let t = ticks_held as f32 / 20.0;
    let p = (t * t + t * 2.0) / 3.0;
    if p > 1.0 { 1.0 } else { p }
}

/// The three random spread terms of a launch (`nextGaussian() * 0.0075F * uncertainty` for x, y,
/// z, in that order).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise(pub [f64; 3]);

impl Noise {
    /// No spread: the expected launch.
    pub const NONE: Noise = Noise([0.0; 3]);

    /// The spread a projectile whose entity random was created with `seed` draws.
    #[must_use]
    pub fn from_seed(seed: i64, uncertainty: f32) -> Noise {
        let mut r = LegacyRandom::new(seed);
        let k = f64::from(0.0075f32);
        let u = f64::from(uncertainty);
        let x = r.next_gaussian() * k * u;
        let y = r.next_gaussian() * k * u;
        let z = r.next_gaussian() * k * u;
        Noise([x, y, z])
    }
}

/// A launched projectile's motion and rotation.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Launch {
    /// The projectile's motion after the launch.
    pub vel: [f64; 3],
    /// Its yaw (degrees, from the motion before the shooter's own motion is added).
    pub yaw: f32,
    /// Its pitch.
    pub pitch: f32,
}

const DEG_TO_RAD: f32 = (core::f64::consts::PI / 180.0) as f32;

fn horizontal(v: [f64; 3]) -> f64 {
    f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[2] * v[2]))
}

/// `setVelocity(x, y, z, speed, divergence)` then the shooter's motion.
fn launch(
    d: [f32; 3],
    spec: &LaunchSpec,
    noise: Noise,
    shooter_motion: [f64; 3],
    shooter_on_ground: bool,
) -> Launch {
    let v = d.map(f64::from);
    let f = f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]));
    let mut m = [0.0; 3];
    for a in 0..3 {
        m[a] = (v[a] / f + noise.0[a]) * f64::from(spec.power);
    }
    let yaw = degrees(atan2(m[0], m[2]));
    let pitch = degrees(atan2(m[1], horizontal(m)));
    m[0] += shooter_motion[0];
    m[2] += shooter_motion[2];
    if !shooter_on_ground {
        m[1] += shooter_motion[1];
    }
    Launch { vel: m, yaw, pitch }
}

/// `ThrowableEntity.setProperties(shooter, pitch, yaw, pitch_offset, power, uncertainty)` with the
/// given spread: the direction from the rotation (sine table), normalised, plus the noise, times
/// the power, plus the shooter's motion (its vertical part only when it is not on the ground).
#[must_use]
pub fn shoot(
    yaw: f32,
    pitch: f32,
    spec: &LaunchSpec,
    noise: Noise,
    shooter_motion: [f64; 3],
    shooter_on_ground: bool,
) -> Launch {
    let d = [
        -sin(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD),
        -sin((pitch + spec.pitch_offset) * DEG_TO_RAD),
        cos(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD),
    ];
    launch(d, spec, noise, shooter_motion, shooter_on_ground)
}

/// The arrow's variant of [`shoot`] (`AbstractArrowEntity.method_13278`): the same, but the pitch
/// offset is ignored.
#[must_use]
pub fn shoot_arrow(
    yaw: f32,
    pitch: f32,
    spec: &LaunchSpec,
    noise: Noise,
    shooter_motion: [f64; 3],
    shooter_on_ground: bool,
) -> Launch {
    let d = [
        -sin(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD),
        -sin(pitch * DEG_TO_RAD),
        cos(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD),
    ];
    launch(d, spec, noise, shooter_motion, shooter_on_ground)
}

/// Where a thrown or shot projectile starts: 0.1 below the shooter's eyes.
#[must_use]
pub fn launch_y(eye_y: f64) -> f64 {
    eye_y - f64::from(0.1f32)
}

/// A cast fishing bobber: its start position and its launch, for a player at `pos` with
/// `eye_height` whose rotation is `yaw`, `pitch` (and `prev_yaw`, `prev_pitch` the tick before:
/// the cast reads `prev + (now - prev)`), and the bobber's three Gaussian draws (`[0.0; 3]` for the
/// expected cast; [`bobber_noise`] for a known seed).
#[must_use]
pub fn bobber_cast(
    yaw: f32,
    pitch: f32,
    prev_yaw: f32,
    prev_pitch: f32,
    pos: [f64; 3],
    eye_height: f32,
    gaussians: [f64; 3],
) -> ([f64; 3], Launch) {
    let f = prev_pitch + (pitch - prev_pitch);
    let g = prev_yaw + (yaw - prev_yaw);
    let h = cos(-g * DEG_TO_RAD - core::f32::consts::PI);
    let i = sin(-g * DEG_TO_RAD - core::f32::consts::PI);
    let j = -cos(-f * DEG_TO_RAD);
    let k = sin(-f * DEG_TO_RAD);
    let start = [
        pos[0] - f64::from(i) * 0.3,
        pos[1] + f64::from(eye_height),
        pos[2] - f64::from(h) * 0.3,
    ];
    let d = [
        f64::from(-i),
        f64::from((-(k / j)).clamp(-5.0, 5.0)),
        f64::from(-h),
    ];
    let m = f64::from(sqrt_f64_as_f32(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]));
    let mut v = [0.0; 3];
    for a in 0..3 {
        v[a] = d[a] * (0.6 / m + 0.5 + gaussians[a] * 0.0045);
    }
    let yaw = degrees(atan2(v[0], v[2]));
    let pitch = degrees(atan2(v[1], horizontal(v)));
    (start, Launch { vel: v, yaw, pitch })
}

/// The three Gaussian draws of a bobber (or an aimed fireball) whose entity random was created
/// with `seed`.
#[must_use]
pub fn bobber_noise(seed: i64) -> [f64; 3] {
    let mut r = LegacyRandom::new(seed);
    [r.next_gaussian(), r.next_gaussian(), r.next_gaussian()]
}

/// The acceleration of a fireball or wither skull a mob aims along `dir`: the server adds
/// `gaussian * 0.4` per axis (`gaussians`, `[0.0; 3]` for the expected aim), then `dir / |dir| *
/// 0.1` (the length a float square root).
#[must_use]
pub fn aimed_power(dir: [f64; 3], gaussians: [f64; 3]) -> [f64; 3] {
    let d = [
        dir[0] + gaussians[0] * 0.4,
        dir[1] + gaussians[1] * 0.4,
        dir[2] + gaussians[2] * 0.4,
    ];
    let g = f64::from(sqrt_f64_as_f32(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]));
    [d[0] / g * 0.1, d[1] / g * 0.1, d[2] / g * 0.1]
}

/// The four random floats of a held-item drop, in draw order (angle, radius, then two for the
/// vertical term); all zero for the expected drop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DropNoise(pub [f32; 4]);

impl DropNoise {
    /// No spread: the expected drop.
    pub const NONE: DropNoise = DropNoise([0.0; 4]);

    /// The draws of a player whose entity random was created with `seed`.
    #[must_use]
    pub fn from_seed(seed: i64) -> DropNoise {
        let mut r = LegacyRandom::new(seed);
        DropNoise([
            r.next_float(),
            r.next_float(),
            r.next_float(),
            r.next_float(),
        ])
    }
}

/// `PlayerEntity.dropItem(stack, false, _)`: the motion of an item the player drops from its hand
/// at rotation `yaw`, `pitch` (it starts at [`drop_y`]).
///
/// The random horizontal term reads `Math.cos` / `Math.sin` of the angle, which the JVM computes
/// with its own intrinsic; here they are Rust's `f64::cos` / `f64::sin`, which differ from it by
/// one unit in the last place for about 0.2 % of the angles (measured on x86-64 Linux), so a
/// replay with a known seed may be one unit off in x or z. [`DropNoise::NONE`], the expected
/// drop, is exact.
#[must_use]
pub fn drop_velocity(yaw: f32, pitch: f32, noise: DropNoise) -> [f64; 3] {
    let [r1, r2, r3, r4] = noise.0;
    let x = -sin(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD) * 0.3;
    let z = cos(yaw * DEG_TO_RAD) * cos(pitch * DEG_TO_RAD) * 0.3;
    let y = -sin(pitch * DEG_TO_RAD) * 0.3 + 0.1;
    let i = f64::from(r1 * core::f32::consts::TAU);
    let h = f64::from(0.02f32 * r2);
    [
        f64::from(x) + i.cos() * h,
        f64::from(y) + f64::from((r3 - r4) * 0.1),
        f64::from(z) + i.sin() * h,
    ]
}

/// The motion of an item dropped in a random direction (`dropItem(stack, true, _)`) for its two
/// random floats.
#[must_use]
pub fn drop_velocity_random(noise: [f32; 2]) -> [f64; 3] {
    let f = noise[0] * 0.5;
    let g = noise[1] * core::f32::consts::TAU;
    [
        f64::from(-sin(g) * f),
        f64::from(0.2f32),
        f64::from(cos(g) * f),
    ]
}

/// Where a dropped item starts: `y - 0.3F + eye_height` (in that order).
#[must_use]
pub fn drop_y(y: f64, eye_height: f32) -> f64 {
    y - f64::from(0.3f32) + f64::from(eye_height)
}
