//! The player's body in the world: what its box touches, where it fits, and whether it comes
//! to rest safely with the keys released.

use ghast_physics::Keys;

use super::io::{Io, world_of};
use crate::Version;
use crate::class::{Class, Table, flag, table};
use crate::physics::{Live, Observation};
use crate::world::BlockSource;

/// The player's place in the world from tick to tick, whatever it follows.
#[derive(Clone, Copy, Debug)]
pub(super) struct Body {
    /// Highest feet height since the player last stood on the ground or was in water or on a
    /// ladder (the fall so far is this minus the feet height).
    top: f64,
    /// The player stood on the ground or was in water or on a ladder this tick.
    pub(super) held: bool,
}

impl Default for Body {
    fn default() -> Body {
        Body {
            top: f64::NEG_INFINITY,
            held: true,
        }
    }
}

impl Body {
    /// The fall so far no longer counts (the server or a vehicle moved the player, a new goal).
    pub(super) fn forget_fall(&mut self) {
        self.top = f64::NEG_INFINITY;
    }

    /// Follows the player to `obs` and returns the fall so far: on the tick the player lands (or
    /// reaches water or a ladder) the whole fall, then 0.
    pub(super) fn track<I: Io + ?Sized>(&mut self, ctx: &I, obs: &Observation) -> f64 {
        let [x, y, z] = obs.pos;
        let fall = (self.top - y).max(0.0);
        let held = obs.on_ground
            || ctx.version().is_some_and(|v| {
                class_at(
                    table(v),
                    &world_of(ctx),
                    [x.floor() as i32, y.floor() as i32, z.floor() as i32],
                )
                .is_some_and(|c| c.has(flag::WATER | flag::LAVA | flag::CLIMB))
            });
        if held || y > self.top {
            self.top = y;
        }
        self.held = held;
        if held && !obs.on_ground {
            // Water and ladders break the fall.
            return 0.0;
        }
        fall
    }
}

/// The class of the block at `p` (`None`: unloaded).
pub(super) fn class_at<W: BlockSource + ?Sized>(t: &Table, w: &W, p: [i32; 3]) -> Option<Class> {
    w.raw_block(p[0], p[1], p[2])
        .map(|raw| t.classes[t.index(raw) as usize])
}

/// Whether the player's box at feet `pos` overlaps lava or a hazard block it would be inside
/// (fire, a cobweb, a berry bush, powder snow, ...; solid ones like a cactus are only touched).
pub(super) fn touches_hazard<W: BlockSource + ?Sized>(t: &Table, w: &W, pos: [f64; 3]) -> bool {
    const HALF: f64 = 0.3;
    const EPS: f64 = 1e-7;
    let [px, py, pz] = pos;
    for x in (px - HALF).floor() as i32..=(px + HALF - EPS).floor() as i32 {
        for z in (pz - HALF).floor() as i32..=(pz + HALF - EPS).floor() as i32 {
            for y in py.floor() as i32..=(py + 1.8 - EPS).floor() as i32 {
                if class_at(t, w, [x, y, z]).is_some_and(|c| {
                    c.has(flag::LAVA) || (c.has(flag::AVOID) && !c.has(flag::SOLID))
                }) {
                    return true;
                }
            }
        }
    }
    false
}

/// 1.14+ (1.16.5, 26.x): sneaking shrinks the box to 1.5, and with the keys released a
/// ceiling too low for the standing box keeps the player crouched (`Player.updatePlayerPose`
/// falls back to the crouching pose). 1.8 – 1.12 have no such pose: the player always stands.
pub(super) const fn ceiling_crouches(version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => false,
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => false,
        #[allow(unreachable_patterns)]
        _ => true,
    }
}

/// Whether a standing player's box (0.6 × 1.8) at feet `pos` is clear of collision, by the
/// planner's block classes (a cell's collision counts over the whole cell; an unloaded cell
/// counts as clear, so the standing eyes stay the judge there).
pub(super) fn standing_fits<W: BlockSource + ?Sized>(t: &Table, w: &W, pos: [f64; 3]) -> bool {
    const HALF: f64 = 0.3;
    const EPS: f64 = 1e-7;
    let [px, py, pz] = pos;
    let top = py + crate::moves::HEIGHT;
    for x in (px - HALF + EPS).floor() as i32..=(px + HALF - EPS).floor() as i32 {
        for z in (pz - HALF + EPS).floor() as i32..=(pz + HALF - EPS).floor() as i32 {
            for y in (py + EPS).floor() as i32..=(top - EPS).floor() as i32 {
                let fy = f64::from(y);
                if class_at(t, w, [x, y, z])
                    .is_some_and(|c| c.blocks_between((py - fy) as f32, (top - fy) as f32))
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Most ticks [`rest_is_safe`] lets the player slide with the keys released before it must be
/// at rest (a sprint on ice slides longer: not a moment to let go).
const REST_TICKS: u32 = 40;

/// Deepest the player may go down while it comes to rest with the keys released (a step's
/// height): anything deeper is a fall off a ledge, a slide down a ladder or a sink in water.
const REST_DROP: f64 = 0.6;

/// Horizontal speed (blocks per tick) under which a player on the ground counts as at rest.
pub(super) const REST_SPEED: f64 = 0.003;

/// Whether the player, from its state now and with every key released, comes to rest on the
/// ground within [`REST_TICKS`] without going down more than [`REST_DROP`] below the highest
/// point on the way, without touching lava or a hazard block, and with its eyes out of water
/// at rest (unless it breathes under water). Runs `version`'s vanilla-exact physics on the
/// world as the client sees it (unknown blocks read as air, so a player over unloaded terrain
/// is never at rest).
pub(super) fn rest_is_safe<I: Io + ?Sized>(ctx: &I, version: Version) -> bool {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => rest_is_safe_as::<crate::physics::P18, I>(ctx),
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => rest_is_safe_as::<crate::physics::P12, I>(ctx),
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => rest_is_safe_as::<crate::physics::P16, I>(ctx),
        #[cfg(feature = "v26_1")]
        Version::V26_1 => rest_is_safe_as::<crate::physics::P26, I>(ctx),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => rest_is_safe_as::<crate::physics::P262, I>(ctx),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => rest_is_safe_as::<crate::physics::P263, I>(ctx),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => rest_is_safe_as::<crate::physics::P264, I>(ctx),
    }
}

/// [`rest_is_safe`] for one version's physics.
fn rest_is_safe_as<P: crate::physics::Physics, I: Io + ?Sized>(ctx: &I) -> bool {
    let world = world_of(ctx);
    let t = table(P::VERSION);
    let obs = ctx.observation();
    if touches_hazard(t, &world, obs.pos) {
        return false;
    }
    let mut live = Live::default();
    ctx.legacy_live(&mut live);
    #[cfg(ghast_modern)]
    if let Some(p) = ctx.modern_player() {
        live.set_modern(p);
    }
    let view = crate::physics::SourceView::<P, _>::new(&world);
    let mut s = P::from_observation(&obs, &live);
    let mut o = obs;
    let at_rest = |o: &Observation| o.on_ground && o.vel[0].hypot(o.vel[2]) < REST_SPEED;
    let mut top = obs.pos[1];
    let mut ticks = 0;
    while !at_rest(&o) {
        if ticks == REST_TICKS {
            return false;
        }
        ticks += 1;
        P::tick(&mut s, Keys::NONE, obs.yaw, obs.pitch, &view);
        o = P::observe(&s);
        top = top.max(o.pos[1]);
        if top - o.pos[1] > REST_DROP + 1e-9 || touches_hazard(t, &world, o.pos) {
            return false;
        }
    }
    let eyes = [
        o.pos[0].floor() as i32,
        (o.pos[1] + 1.62).floor() as i32,
        o.pos[2].floor() as i32,
    ];
    ctx.breathes_under_water() || !class_at(t, &world, eyes).is_some_and(|c| c.has(flag::WATER))
}
