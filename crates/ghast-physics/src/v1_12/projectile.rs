//! Projectiles of 1.12.2: thrown items, arrows, hurting projectiles (fireballs, wither skulls)
//! and the fishing bobber, each ticked as the server and as a client tick it, checked bit for bit
//! against the vanilla oracle (`tests/golden/1.12.2/projectiles.jsonl.gz`).
//!
//! A [`Projectile`] is the entity's state; [`tick_projectile`] runs one tick of it in a world for
//! a [`Side`] and returns the block hit of that tick (vanilla `World.rayTrace`'s result: the block,
//! face and exact point); [`run_projectile`] ticks until the first block hit (or removal). No
//! entity is hit: which entity a projectile hits is the server's decision and needs the other
//! entities, which this module does not see.
//!
//! What the sides do differently (all from the vanilla tick):
//!
//! * thrown items and hurting projectiles: the server removes them on their first block hit; a
//!   client keeps ticking its copy, which moves on by its whole motion every tick;
//! * tipped arrows: a client's particles draw from the entity random;
//! * hurting projectiles: the server removes one whose chunk is not loaded;
//! * the fishing bobber: only the server looks for a block to stick in; the server removes it
//!   when the owner does not hold a rod or is more than 32 blocks away; in water only the
//!   client's bobbing is modelled (the server's bite timers draw from the same random).

use ghast_data::v1_12::BlockState;

use super::blocks::{is_air, is_water, state_at};
use super::body::{self, Body};
use crate::math::{Aabb, BoxOps, sqrt_f64_as_f32};
// (BoxOps: `grow` of the arrow's leave-the-ground probe)
pub use crate::nonliving::Side;
use crate::nonliving::{LegacyRandom, atan2, degrees, lerp_rotation, signum};
use crate::pick::{BlockHit, Direction};
use crate::world::BlockView;

/// The kinds of projectile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProjectileKind {
    /// `snowball` (gravity 0.03).
    Snowball,
    /// `egg` (gravity 0.03).
    Egg,
    /// `ender_pearl` (gravity 0.03).
    EnderPearl,
    /// `xp_bottle` (gravity 0.07).
    ExperienceBottle,
    /// `potion` thrown as a splash potion (gravity 0.05).
    SplashPotion,
    /// `potion` thrown as a lingering potion (gravity 0.05).
    LingeringPotion,
    /// `arrow` (gravity 0.05, water inertia 0.6; a tipped arrow is [`Projectile::with_tipped`]).
    Arrow,
    /// `spectral_arrow`.
    SpectralArrow,
    /// `small_fireball` (inertia 0.95).
    SmallFireball,
    /// `fireball` (the ghast's large fireball).
    LargeFireball,
    /// `dragon_fireball`.
    DragonFireball,
    /// `wither_skull` (a dangerous one: inertia 0.73).
    WitherSkull,
    /// `fishing_bobber`.
    FishingBobber,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Thrown,
    Hurting,
    Arrow,
    Bobber,
}

impl ProjectileKind {
    /// Every kind.
    pub const ALL: [ProjectileKind; 13] = [
        ProjectileKind::Snowball,
        ProjectileKind::Egg,
        ProjectileKind::EnderPearl,
        ProjectileKind::ExperienceBottle,
        ProjectileKind::SplashPotion,
        ProjectileKind::LingeringPotion,
        ProjectileKind::Arrow,
        ProjectileKind::SpectralArrow,
        ProjectileKind::SmallFireball,
        ProjectileKind::LargeFireball,
        ProjectileKind::DragonFireball,
        ProjectileKind::WitherSkull,
        ProjectileKind::FishingBobber,
    ];

    /// The name used for the kind (the modern entity type id; the two potion kinds are
    /// `"splash_potion"` and `"lingering_potion"`).
    #[must_use]
    pub const fn entity_name(self) -> &'static str {
        match self {
            ProjectileKind::Snowball => "snowball",
            ProjectileKind::Egg => "egg",
            ProjectileKind::EnderPearl => "ender_pearl",
            ProjectileKind::ExperienceBottle => "experience_bottle",
            ProjectileKind::SplashPotion => "splash_potion",
            ProjectileKind::LingeringPotion => "lingering_potion",
            ProjectileKind::Arrow => "arrow",
            ProjectileKind::SpectralArrow => "spectral_arrow",
            ProjectileKind::SmallFireball => "small_fireball",
            ProjectileKind::LargeFireball => "fireball",
            ProjectileKind::DragonFireball => "dragon_fireball",
            ProjectileKind::WitherSkull => "wither_skull",
            ProjectileKind::FishingBobber => "fishing_bobber",
        }
    }

    /// The kind of a name (with or without the `minecraft:` namespace).
    #[must_use]
    pub fn from_entity_name(name: &str) -> Option<ProjectileKind> {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        ProjectileKind::ALL
            .into_iter()
            .find(|k| k.entity_name() == name)
    }

    fn family(self) -> Family {
        match self {
            ProjectileKind::Snowball
            | ProjectileKind::Egg
            | ProjectileKind::EnderPearl
            | ProjectileKind::ExperienceBottle
            | ProjectileKind::SplashPotion
            | ProjectileKind::LingeringPotion => Family::Thrown,
            ProjectileKind::SmallFireball
            | ProjectileKind::LargeFireball
            | ProjectileKind::DragonFireball
            | ProjectileKind::WitherSkull => Family::Hurting,
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow => Family::Arrow,
            ProjectileKind::FishingBobber => Family::Bobber,
        }
    }

    /// Box width and height of the entity type.
    #[must_use]
    pub const fn dimensions(self) -> (f32, f32) {
        match self {
            ProjectileKind::SmallFireball | ProjectileKind::WitherSkull => (0.3125, 0.3125),
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow => (0.5, 0.5),
            ProjectileKind::LargeFireball | ProjectileKind::DragonFireball => (1.0, 1.0),
            _ => (0.25, 0.25),
        }
    }

    /// The gravity taken off the vertical motion each tick (the float constant as vanilla
    /// widens it).
    #[must_use]
    pub fn gravity(self) -> f64 {
        f64::from(match self {
            ProjectileKind::Snowball | ProjectileKind::Egg | ProjectileKind::EnderPearl => 0.03f32,
            ProjectileKind::ExperienceBottle => 0.07,
            ProjectileKind::SplashPotion | ProjectileKind::LingeringPotion => 0.05,
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow => 0.05,
            _ => 0.0,
        })
    }
}

/// The fishing bobber's own state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum BobberState {
    /// Flying (until it lands in water).
    #[default]
    Flying,
    /// Floating in water.
    Bobbing,
    /// Hooked to an entity ([`Projectile::set_hooked`]): it follows the entity.
    Hooked,
}

pub use crate::nonliving::HookedEntity;

/// A projectile's state. Create it with [`Projectile::new`] from the spawn packet's position and
/// motion (or a launch, [`super::launch`]); tick it with [`tick_projectile`].
#[derive(Clone, Debug)]
pub struct Projectile {
    kind: ProjectileKind,
    b: Body,
    power: [f64; 3],
    dangerous: bool,
    tipped: bool,
    in_ground: bool,
    in_ground_time: i32,
    life: i32,
    /// The arrow's stored block position, block id and metadata.
    stuck: [i32; 3],
    stuck_block: Option<(u8, u8)>,
    bobber: BobberState,
    owner: Option<[f64; 3]>,
    owner_holds_rod: bool,
    /// A bobber's hooked entity (`caughtEntity`).
    hooked: Option<HookedEntity>,
}

/// One tick's block hit (vanilla `BlockHitResult` of the projectile's ray).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ProjectileHit {
    /// The block.
    pub pos: [i32; 3],
    /// The face hit.
    pub face: Direction,
    /// The exact point.
    pub location: [f64; 3],
    /// Always `false`: a 1.12 hit has no "started inside" flag (kept for the shape the other
    /// version modules share).
    pub inside: bool,
}

/// The first block hit of [`run_projectile`] and the tick it happened (1 = the first tick run).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Impact {
    /// Tick number of the hit, counted from 1.
    pub tick: u32,
    /// The hit.
    pub hit: ProjectileHit,
}

impl Projectile {
    /// A projectile at `pos` moving by `vel` per tick, rotation 0, as freshly spawned (first
    /// update pending, not on the ground, entity random seed 0). A hurting projectile gets the
    /// acceleration a client gives it from its spawn motion (`vel` normalised, times 0.1).
    #[must_use]
    pub fn new(kind: ProjectileKind, pos: [f64; 3], vel: [f64; 3]) -> Projectile {
        let (w, h) = kind.dimensions();
        let b = Body::new(pos, vel, w, h);
        let power = if kind.family() == Family::Hurting {
            let d = f64::from(sqrt_f64_as_f32(
                vel[0] * vel[0] + vel[1] * vel[1] + vel[2] * vel[2],
            ));
            if d == 0.0 {
                [0.0; 3]
            } else {
                [vel[0] / d * 0.1, vel[1] / d * 0.1, vel[2] / d * 0.1]
            }
        } else {
            [0.0; 3]
        };
        Projectile {
            kind,
            b,
            power,
            dangerous: false,
            tipped: false,
            in_ground: false,
            in_ground_time: 0,
            life: 0,
            stuck: [-1, -1, -1],
            stuck_block: None,
            bobber: BobberState::Flying,
            owner: None,
            owner_holds_rod: true,
            hooked: None,
        }
    }

    /// The bobber's hooked entity this tick (`caughtEntity`: `None` when the tracked
    /// `HOOK_ENTITY_ID` is 0 or names no entity the client has; `pos[1]` is the bottom of its
    /// box). A flying bobber that gets one stops and follows it (at `minY` plus 0.8 of its
    /// height); when it is removed the bobber flies again and forgets it. Call before each tick
    /// with the entity's current position.
    pub fn set_hooked(&mut self, hooked: Option<HookedEntity>) {
        self.hooked = hooked;
    }

    /// A bobber's hooked entity as the last tick left it (`None` after it let go).
    #[must_use]
    pub fn hooked(&self) -> Option<HookedEntity> {
        self.hooked
    }

    /// The rotation (yaw, pitch in degrees).
    #[must_use]
    pub fn with_rotation(mut self, yaw: f32, pitch: f32) -> Projectile {
        self.b.yaw = yaw;
        self.b.pitch = pitch;
        self.b.yaw_o = yaw;
        self.b.pitch_o = pitch;
        self
    }

    /// A hurting projectile's acceleration (`powerX`, `powerY`, `powerZ`).
    #[must_use]
    pub fn with_power(mut self, power: [f64; 3]) -> Projectile {
        self.power = power;
        self
    }

    /// A dangerous (blue) wither skull (inertia 0.73).
    #[must_use]
    pub fn with_dangerous(mut self, dangerous: bool) -> Projectile {
        self.dangerous = dangerous;
        self
    }

    /// An arrow with a potion colour (a tipped arrow): a client's particles draw from the entity
    /// random.
    #[must_use]
    pub fn with_tipped(mut self, tipped: bool) -> Projectile {
        self.tipped = tipped;
        self
    }

    /// The seed of the entity's random (an arrow's sounds and fall, the bobber's bobbing, the
    /// water splash).
    #[must_use]
    pub fn with_random_seed(mut self, seed: i64) -> Projectile {
        self.b.rng = LegacyRandom::new(seed);
        self
    }

    /// The on-ground flag.
    #[must_use]
    pub fn with_on_ground(mut self, on_ground: bool) -> Projectile {
        self.b.on_ground = on_ground;
        self
    }

    /// The fall distance.
    #[must_use]
    pub fn with_fall_distance(mut self, fall: f32) -> Projectile {
        self.b.fall = fall;
        self
    }

    /// The no-gravity flag.
    #[must_use]
    pub fn with_no_gravity(mut self, no_gravity: bool) -> Projectile {
        self.b.no_gravity = no_gravity;
        self
    }

    /// A bobber's owner (its position and whether it holds a fishing rod); without one the
    /// bobber is removed on its first tick.
    #[must_use]
    pub fn with_owner(mut self, pos: Option<[f64; 3]>, holds_rod: bool) -> Projectile {
        self.owner = pos;
        self.owner_holds_rod = holds_rod;
        self
    }

    /// Moves the bobber's owner (call before each tick when the owner moves).
    pub fn set_owner_pos(&mut self, pos: Option<[f64; 3]>) {
        self.owner = pos;
    }

    /// Sets the position (`updatePosition`: the box is made there), keeping the rest of the
    /// state: what a client copy does when a server packet moves the entity between its ticks.
    pub fn set_pos(&mut self, pos: [f64; 3]) {
        self.b.set_position(pos);
    }

    /// Sets the motion, keeping the rest of the state.
    pub fn set_vel(&mut self, vel: [f64; 3]) {
        self.b.vel = vel;
    }

    /// Sets the rotation (`yaw`, `pitch`; the previous rotation is taken when the next tick
    /// starts).
    pub fn set_rotation(&mut self, yaw: f32, pitch: f32) {
        self.b.yaw = yaw;
        self.b.pitch = pitch;
    }

    /// Sets the on-ground flag.
    pub fn set_on_ground(&mut self, on_ground: bool) {
        self.b.on_ground = on_ground;
    }

    /// A velocity packet on a client (`setVelocityClient`): the motion; a thrown item or an arrow
    /// whose previous rotation is still 0 / 0 (a fresh spawn) also turns to the motion's
    /// direction (previous rotation too; an arrow also rebuilds its box at its position and
    /// restarts its despawn timer). Hurting projectiles and the bobber take the motion only.
    pub fn set_velocity_client(&mut self, vel: [f64; 3]) {
        let family = self.kind.family();
        let b = &mut self.b;
        b.vel = vel;
        if matches!(family, Family::Thrown | Family::Arrow) && b.pitch_o == 0.0 && b.yaw_o == 0.0 {
            let f = sqrt_f64_as_f32(vel[0] * vel[0] + vel[2] * vel[2]);
            b.pitch = degrees(atan2(vel[1], f64::from(f)));
            b.yaw = degrees(atan2(vel[0], vel[2]));
            b.pitch_o = b.pitch;
            b.yaw_o = b.yaw;
            if family == Family::Arrow {
                // refreshPositionAndAngles
                let p = b.pos;
                b.set_position(p);
                self.life = 0;
            }
        }
    }

    /// The world's entity update without the entity's own tick: the previous position and
    /// rotation become the current ones.
    pub fn skip_tick(&mut self) {
        let b = &mut self.b;
        b.old = b.pos;
        b.tick_start = b.pos;
        b.yaw_o = b.yaw;
        b.pitch_o = b.pitch;
    }

    /// Sets whether a wither skull is dangerous (its entity data).
    pub fn set_dangerous(&mut self, dangerous: bool) {
        self.dangerous = dangerous;
    }

    /// Sets whether an arrow is tipped (its colour entity data is not -1).
    pub fn set_tipped(&mut self, tipped: bool) {
        self.tipped = tipped;
    }

    /// Sets the no-gravity flag (its entity data).
    pub fn set_no_gravity(&mut self, no_gravity: bool) {
        self.b.no_gravity = no_gravity;
    }

    /// The kind.
    #[must_use]
    pub fn kind(&self) -> ProjectileKind {
        self.kind
    }

    /// Position.
    #[must_use]
    pub fn pos(&self) -> [f64; 3] {
        self.b.pos
    }

    /// Motion per tick.
    #[must_use]
    pub fn vel(&self) -> [f64; 3] {
        self.b.vel
    }

    /// Yaw in degrees.
    #[must_use]
    pub fn yaw(&self) -> f32 {
        self.b.yaw
    }

    /// Pitch in degrees.
    #[must_use]
    pub fn pitch(&self) -> f32 {
        self.b.pitch
    }

    /// The bounding box.
    #[must_use]
    pub fn bounding_box(&self) -> Aabb {
        self.b.bb
    }

    /// The on-ground flag.
    #[must_use]
    pub fn on_ground(&self) -> bool {
        self.b.on_ground
    }

    /// `isTouchingWater()`.
    #[must_use]
    pub fn in_water(&self) -> bool {
        self.b.in_water
    }

    /// The last move collided horizontally (the bobber).
    #[must_use]
    pub fn horizontal_collision(&self) -> bool {
        self.b.hcol
    }

    /// The last move collided vertically (the bobber).
    #[must_use]
    pub fn vertical_collision(&self) -> bool {
        self.b.vcol
    }

    /// The fall distance.
    #[must_use]
    pub fn fall_distance(&self) -> f32 {
        self.b.fall
    }

    /// An arrow (or the bobber) stuck in a block.
    #[must_use]
    pub fn in_ground(&self) -> bool {
        self.in_ground
    }

    /// Ticks an arrow has been in the ground.
    #[must_use]
    pub fn in_ground_time(&self) -> i32 {
        self.in_ground_time
    }

    /// An arrow's despawn timer in the ground / a stuck bobber's removal timer.
    #[must_use]
    pub fn life(&self) -> i32 {
        self.life
    }

    /// The bobber's state.
    #[must_use]
    pub fn bobbing(&self) -> BobberState {
        self.bobber
    }

    /// A hurting projectile's acceleration.
    #[must_use]
    pub fn power(&self) -> [f64; 3] {
        self.power
    }

    /// The entity was removed (by the side that ticked it).
    #[must_use]
    pub fn removed(&self) -> bool {
        self.b.removed
    }

    /// The entity's tick counter (`ticksAlive`).
    #[must_use]
    pub fn age(&self) -> i32 {
        self.b.age
    }
}

/// The water height a fishing bobber at `pos` reads (`FishingBobberEntity.tick`: the water
/// surface in the block at the position, 0 without water); above 0 a flying bobber starts
/// bobbing.
#[must_use]
pub fn bobber_liquid_height<W: BlockView<State = BlockState>>(w: &W, pos: [f64; 3]) -> f32 {
    let bp = [
        crate::math::floor(pos[0]),
        crate::math::floor(pos[1]),
        crate::math::floor(pos[2]),
    ];
    let s = state_at(w, bp[0], bp[1], bp[2]);
    if is_water(s) {
        water_surface(w, bp, s)
    } else {
        0.0
    }
}

/// One tick of a projectile (the world's entity update, then the kind's `tick`). Returns this
/// tick's block hit, if any. A removed projectile does not tick.
pub fn tick_projectile<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    world: &W,
) -> Option<ProjectileHit> {
    if p.b.removed {
        return None;
    }
    let hit = match p.kind.family() {
        Family::Thrown => thrown(p, side, world),
        Family::Hurting => hurting(p, side, world),
        Family::Arrow => arrow(p, side, world),
        Family::Bobber => bobber(p, side, world),
    };
    p.b.end_tick();
    hit
}

/// Ticks until the first block hit, the removal of the projectile, or `max_ticks` ticks; returns
/// the first hit and its tick.
pub fn run_projectile<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    world: &W,
    max_ticks: u32,
) -> Option<Impact> {
    for t in 1..=max_ticks {
        if p.b.removed {
            return None;
        }
        if let Some(hit) = tick_projectile(p, side, world) {
            return Some(Impact { tick: t, hit });
        }
    }
    None
}

pub(super) fn to_hit(h: BlockHit) -> ProjectileHit {
    ProjectileHit {
        pos: h.pos,
        face: h.face,
        location: h.location,
        inside: false,
    }
}

/// `new Vec3d(..)`: `-0.0` becomes `0.0`.
#[inline]
fn v3(v: [f64; 3]) -> [f64; 3] {
    v.map(|c| if c == 0.0 { 0.0 } else { c })
}

/// `World.rayTrace(from, to, liquids, ignoreNoBox, false)`.
pub(super) fn ray<W: BlockView<State = BlockState>>(
    w: &W,
    from: [f64; 3],
    to: [f64; 3],
    liquids: bool,
    ignore_no_box: bool,
) -> Option<BlockHit> {
    crate::pick::legacy::trace(v3(from), v3(to), false, |p| {
        if ignore_no_box && !state_at(w, p[0], p[1], p[2]).selection().has_collision_box {
            return crate::pick::legacy::Shape::Skip;
        }
        crate::pick::v1_12::shape(w, p, liquids)
    })
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// The rotation turned towards the motion: the old angles brought within 180 of the new ones,
/// then a fifth of the way (thrown items, arrows, the bobber).
fn update_rotation(b: &mut Body) {
    let v = b.vel;
    let f = f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[2] * v[2]));
    b.pitch = lerp_rotation(b.pitch_o, degrees(atan2(v[1], f)));
    b.yaw = lerp_rotation(b.yaw_o, degrees(atan2(v[0], v[2])));
}

/// `ThrowableEntity.tick`.
fn thrown<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let gravity = p.kind.gravity();
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    let hit = ray(w, b.pos, add(b.pos, b.vel), false, false);
    if hit.is_some() && side == Side::Server {
        b.removed = true;
    }
    let next = add(b.pos, b.vel);
    update_rotation(b);
    let g: f32 = if b.in_water { 0.8 } else { 0.99 };
    for v in &mut b.vel {
        *v *= f64::from(g);
    }
    if !b.no_gravity {
        b.vel[1] -= gravity;
    }
    b.set_position(next);
    hit.map(to_hit)
}

/// `ExplosiveProjectileEntity.tick`.
fn hurting<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let drag: f32 = if p.kind == ProjectileKind::WitherSkull && p.dangerous {
        0.73
    } else {
        0.95
    };
    let power = p.power;
    let b = &mut p.b;
    b.start_tick();
    let bp = b.block_pos();
    if side == Side::Server && !w.is_chunk_loaded(bp[0] >> 4, bp[2] >> 4) {
        b.removed = true;
        return None;
    }
    body::base_tick(b, w, side);
    let hit = ray(w, b.pos, add(b.pos, b.vel), false, true);
    if hit.is_some() && side == Side::Server {
        b.removed = true;
    }
    let next = add(b.pos, b.vel);
    rotate_towards_movement(b);
    let f = if b.in_water { 0.8 } else { drag };
    for a in 0..3 {
        b.vel[a] = (b.vel[a] + power[a]) * f64::from(f);
    }
    b.set_position(next);
    hit.map(to_hit)
}

/// `ProjectileUtil.setRotationFromVelocity(entity, 0.2F)`.
fn rotate_towards_movement(b: &mut Body) {
    let v = b.vel;
    let g = f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[2] * v[2]));
    let yaw = degrees(atan2(v[2], v[0])) + 90.0;
    let pitch = degrees(atan2(g, v[1])) - 90.0;
    b.pitch = lerp_rotation(b.pitch_o, pitch);
    b.yaw = lerp_rotation(b.yaw_o, yaw);
}

/// `AbstractArrowEntity.tick` (and the tipped arrow's particles).
fn arrow<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    if b.pitch_o == 0.0 && b.yaw_o == 0.0 {
        let v = b.vel;
        let f = f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[2] * v[2]));
        b.yaw = degrees(atan2(v[0], v[2]));
        b.pitch = degrees(atan2(v[1], f));
        b.yaw_o = b.yaw;
        b.pitch_o = b.pitch;
    }
    let sp = p.stuck;
    let here = state_at(w, sp[0], sp[1], sp[2]);
    if !is_air(here)
        && let Some(bx) = body::collision_bounds(w, sp[0], sp[1], sp[2])
    {
        let q = b.pos;
        if q[0] > bx.min_x
            && q[0] < bx.max_x
            && q[1] > bx.min_y
            && q[1] < bx.max_y
            && q[2] > bx.min_z
            && q[2] < bx.max_z
        {
            p.in_ground = true;
        }
    }
    let mut result = None;
    if p.in_ground {
        let same = p.stuck_block == Some((here.block().id(), here.meta()));
        if !same && !body::collides_any(w, &b.bb.grow(0.05, 0.05, 0.05)) {
            p.in_ground = false;
            for a in 0..3 {
                b.vel[a] *= f64::from(b.rng.next_float() * 0.2);
            }
            p.life = 0;
        } else {
            p.life += 1;
            if p.life >= 1200 {
                b.removed = true;
            }
        }
        p.in_ground_time += 1;
    } else {
        p.in_ground_time = 0;
        let hit = ray(w, b.pos, add(b.pos, b.vel), false, true);
        if let Some(h) = hit {
            // onHit (a block)
            p.stuck = h.pos;
            let s = state_at(w, h.pos[0], h.pos[1], h.pos[2]);
            p.stuck_block = Some((s.block().id(), s.meta()));
            for a in 0..3 {
                b.vel[a] = f64::from((h.location[a] - b.pos[a]) as f32);
            }
            let v = b.vel;
            let len = f64::from(sqrt_f64_as_f32(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]));
            for a in 0..3 {
                b.pos[a] -= v[a] / len * f64::from(0.05f32);
            }
            b.rng.next_float();
            p.in_ground = true;
            if !is_air(s) {
                body::block_touch(b, s);
            }
            result = Some(to_hit(h));
        }
        b.pos = add(b.pos, b.vel);
        update_rotation(b);
        let h: f32 = if b.in_water { 0.6 } else { 0.99 };
        for v in &mut b.vel {
            *v *= f64::from(h);
        }
        if !b.no_gravity {
            b.vel[1] -= f64::from(0.05f32);
        }
        let pos = b.pos;
        b.set_position(pos);
        body::check_block_collision(b, w);
    }
    if p.tipped && side == Side::Client {
        // ArrowEntity.spawnParticles: three doubles per particle.
        let n = if p.in_ground {
            i32::from(p.in_ground_time % 5 == 0)
        } else {
            2
        };
        for _ in 0..n * 3 {
            b.rng.next_double();
        }
    }
    result
}

/// The water surface height in a water block (`AbstractFluidBlock.method_13709`).
fn water_surface<W: BlockView<State = BlockState>>(w: &W, p: [i32; 3], s: BlockState) -> f32 {
    let level = s.meta();
    if level & 7 == 0 && is_water(state_at(w, p[0], p[1] + 1, p[2])) {
        return 1.0;
    }
    let l = if level >= 8 { 0 } else { level };
    1.0 - (f32::from(l) + 1.0) / 9.0
}

/// `FishingBobberEntity.tick`: the hooked entity with the client's input
/// ([`Projectile::set_hooked`]); the server's bite timers are not modelled (a 1.12 client has no
/// bite flag: the server moves the bobber).
fn bobber<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    let Some(owner) = p.owner else {
        b.removed = true;
        return None;
    };
    if side == Side::Server {
        let (dx, dy, dz) = (
            b.pos[0] - owner[0],
            b.pos[1] - owner[1],
            b.pos[2] - owner[2],
        );
        if !p.owner_holds_rod || dx * dx + dy * dy + dz * dz > 1024.0 {
            b.removed = true;
            return None;
        }
    }
    if p.in_ground {
        p.life += 1;
        if p.life >= 1200 {
            b.removed = true;
            return None;
        }
    }
    let bp = b.block_pos();
    let s = state_at(w, bp[0], bp[1], bp[2]);
    let water = is_water(s);
    let f = if water { water_surface(w, bp, s) } else { 0.0 };
    let mut result = None;
    match p.bobber {
        BobberState::Flying => {
            if p.hooked.is_some() {
                b.vel = [0.0; 3];
                p.bobber = BobberState::Hooked;
                return None;
            }
            if f > 0.0 {
                b.vel[0] *= 0.3;
                b.vel[1] *= 0.2;
                b.vel[2] *= 0.3;
                p.bobber = BobberState::Bobbing;
                return None;
            }
            if side == Side::Server
                && let Some(h) = ray(w, b.pos, add(b.pos, b.vel), false, true)
            {
                p.in_ground = true;
                result = Some(to_hit(h));
            }
            if p.in_ground || b.on_ground || b.hcol {
                b.vel = [0.0; 3];
            }
        }
        BobberState::Bobbing => {
            b.vel[0] *= 0.9;
            b.vel[2] *= 0.9;
            let mut d = b.pos[1] + b.vel[1] - f64::from(bp[1]) - f64::from(f);
            if d.abs() < 0.01 {
                d += signum(d) * 0.1;
            }
            let r = f64::from(b.rng.next_float());
            b.vel[1] -= d * r * 0.2;
        }
        BobberState::Hooked => {
            if let Some(h) = p.hooked {
                if h.removed {
                    p.hooked = None;
                    p.bobber = BobberState::Flying;
                } else {
                    let y = h.pos[1] + f64::from(h.height) * 0.8;
                    b.set_position([h.pos[0], y, h.pos[2]]);
                }
            }
            return None;
        }
    }
    if !water {
        b.vel[1] -= 0.03;
    }
    let v = b.vel;
    body::entity_move(b, w, v);
    update_rotation(b);
    for v in &mut b.vel {
        *v *= 0.92;
    }
    let pos = b.pos;
    b.set_position(pos);
    result
}
