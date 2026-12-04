//! Projectiles of 1.16.5: thrown items, arrows and tridents, hurting projectiles (fireballs,
//! wither skulls) and the fishing bobber, each ticked as the server and as a client tick it,
//! checked bit for bit against the vanilla oracle (`tests/golden/1.16.5/projectiles.jsonl.gz`).
//!
//! A [`Projectile`] is the entity's state; [`tick_projectile`] runs one tick of it in a world for
//! a [`Side`] and returns the block hit of that tick (the block, face and exact point of vanilla's
//! block ray); [`run_projectile`] ticks until the first block hit (or removal). No entity is hit:
//! which entity a projectile hits is the server's decision and needs the other entities, which
//! this module does not see.
//!
//! What the sides do differently (all from the vanilla tick):
//!
//! * thrown items and hurting projectiles: the server removes them on their first block hit; a
//!   client keeps ticking its copy, which moves on by its whole motion every tick (through the
//!   block) until the server's removal arrives;
//! * arrows: only the server counts the despawn timer in the ground; both sides stick on a hit
//!   and both let an arrow fall when its block is gone;
//! * tipped arrows: a client's particles draw from the entity random;
//! * hurting projectiles: the server removes one whose chunk is not loaded;
//! * the fishing bobber: the server removes it when the owner does not hold a rod or is more
//!   than 32 blocks away; in water only the client's bobbing is modelled (the server's bite
//!   timers draw from the same random every tick).

use ghast_data::FluidKind;
use ghast_data::v1_16_5::BlockState;

use super::blocks::{fluid, state_at};
use super::body::{self, Body, horizontal_len, mul};
use super::fluid::{V3, height};
use crate::math::Aabb;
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
    /// `experience_bottle` (gravity 0.07).
    ExperienceBottle,
    /// `potion` thrown as a splash potion (gravity 0.05).
    SplashPotion,
    /// `potion` thrown as a lingering potion (gravity 0.05).
    LingeringPotion,
    /// `arrow` (gravity 0.05, water inertia 0.6; a tipped arrow is [`Projectile::with_tipped`]).
    Arrow,
    /// `spectral_arrow`.
    SpectralArrow,
    /// `trident` (water inertia 0.99; not the loyalty return).
    Trident,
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
    pub const ALL: [ProjectileKind; 14] = [
        ProjectileKind::Snowball,
        ProjectileKind::Egg,
        ProjectileKind::EnderPearl,
        ProjectileKind::ExperienceBottle,
        ProjectileKind::SplashPotion,
        ProjectileKind::LingeringPotion,
        ProjectileKind::Arrow,
        ProjectileKind::SpectralArrow,
        ProjectileKind::Trident,
        ProjectileKind::SmallFireball,
        ProjectileKind::LargeFireball,
        ProjectileKind::DragonFireball,
        ProjectileKind::WitherSkull,
        ProjectileKind::FishingBobber,
    ];

    /// The name used for the kind (the entity type id without namespace; the two potion kinds
    /// are `"splash_potion"` and `"lingering_potion"`).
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
            ProjectileKind::Trident => "trident",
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
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow | ProjectileKind::Trident => {
                Family::Arrow
            }
            ProjectileKind::FishingBobber => Family::Bobber,
        }
    }

    /// Box width and height of the entity type.
    #[must_use]
    pub const fn dimensions(self) -> (f32, f32) {
        match self {
            ProjectileKind::SmallFireball | ProjectileKind::WitherSkull => (0.3125, 0.3125),
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow | ProjectileKind::Trident => {
                (0.5, 0.5)
            }
            ProjectileKind::LargeFireball | ProjectileKind::DragonFireball => (1.0, 1.0),
            _ => (0.25, 0.25),
        }
    }

    fn eye_height(self) -> f32 {
        match self.family() {
            Family::Arrow => 0.13,
            _ => self.dimensions().1 * 0.85,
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
            ProjectileKind::Arrow | ProjectileKind::SpectralArrow | ProjectileKind::Trident => 0.05,
            ProjectileKind::FishingBobber => 0.03,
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

/// A bobber's bite and hooked entity: `velocityRandom` (seeded from the UUID's least
/// significant bits and the world time at the start of each tick), `caughtFish` and
/// `hookedEntity`.
#[derive(Clone, Debug)]
struct Fish {
    uuid_lsb: i64,
    game_time: i64,
    sync: LegacyRandom,
    biting: bool,
    hooked: Option<HookedEntity>,
}

impl Default for Fish {
    fn default() -> Fish {
        Fish {
            uuid_lsb: 0,
            game_time: 0,
            sync: LegacyRandom::new(0),
            biting: false,
            hooked: None,
        }
    }
}

/// A projectile's state. Create it with [`Projectile::new`] from the spawn packet's position and
/// motion (or a launch, [`super::launch`]); tick it with [`tick_projectile`].
#[derive(Clone, Debug)]
pub struct Projectile {
    kind: ProjectileKind,
    b: Body,
    power: V3,
    dangerous: bool,
    tipped: bool,
    in_ground: bool,
    in_ground_time: i32,
    life: i32,
    /// `inBlockState` of an arrow (the state id it stuck in).
    last_state: Option<u16>,
    bobber: BobberState,
    owner: Option<[f64; 3]>,
    owner_holds_rod: bool,
    /// A bobber's fishing extras (boxed: the other kinds pay one pointer).
    fish: Option<Box<Fish>>,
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
    /// The segment started inside the block's shape.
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
        let p = V3::new(pos[0], pos[1], pos[2]);
        let v = V3::new(vel[0], vel[1], vel[2]);
        let b = Body::new(p, v, w, h, kind.eye_height());
        let power = if kind.family() == Family::Hurting {
            let d = f64::from(crate::math::sqrt_f64_as_f32(v.length_sq()));
            if d == 0.0 {
                V3::ZERO
            } else {
                V3::new(v.x / d * 0.1, v.y / d * 0.1, v.z / d * 0.1)
            }
        } else {
            V3::ZERO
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
            last_state: None,
            bobber: BobberState::Flying,
            owner: None,
            owner_holds_rod: true,
            fish: None,
        }
    }

    fn fish(&mut self) -> &mut Fish {
        self.fish.get_or_insert_with(Box::default)
    }

    /// A bobber's UUID (its least significant bits, from the spawn packet): with the world time
    /// it seeds the random of the bite's jerk ([`Projectile::set_biting`]).
    #[must_use]
    pub fn with_uuid_lsb(mut self, lsb: i64) -> Projectile {
        self.fish().uuid_lsb = lsb;
        self
    }

    /// The world's time this tick (`world.getTime()` when the bobber ticks; call before each
    /// tick of a bobber: it seeds the bite's random at the start of the tick).
    pub fn set_game_time(&mut self, time: i64) {
        self.fish().game_time = time;
    }

    /// The tracked `CAUGHT_FISH` changed (`onTrackedDataSet`, between ticks): a bite jerks the
    /// bobber down (`-0.4 * nextFloat(0.6, 1.0)` from `velocityRandom` as the last tick left it:
    /// exact once the bobber ticked; before its first tick vanilla's draw is unseeded), and while
    /// it bites, each tick in water pulls it down a little more.
    pub fn set_biting(&mut self, biting: bool) {
        let f = self.fish();
        f.biting = biting;
        if biting {
            let r = f.sync.next_float();
            let y = -0.4f32 * (r * (1.0f32 - 0.6f32) + 0.6f32);
            self.b.vel = V3::new(self.b.vel.x, f64::from(y), self.b.vel.z);
        }
    }

    /// The bobber's hooked entity this tick (`hookedEntity`: `None` when the tracked id is 0 or
    /// names no entity the client has). A flying bobber that gets one stops and follows it (at
    /// its feet plus 0.8 of its height, `getBodyY(0.8)`); when it is removed the bobber flies
    /// again and forgets it. Call before each tick with the entity's current position.
    pub fn set_hooked(&mut self, hooked: Option<HookedEntity>) {
        if hooked.is_none() && self.fish.is_none() {
            return;
        }
        self.fish().hooked = hooked;
    }

    /// A bobber's hooked entity as the last tick left it (`None` after it let go).
    #[must_use]
    pub fn hooked(&self) -> Option<HookedEntity> {
        self.fish.as_ref().and_then(|f| f.hooked)
    }

    /// The bobber's tracked bite flag.
    #[must_use]
    pub fn biting(&self) -> bool {
        self.fish.as_ref().is_some_and(|f| f.biting)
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

    /// A hurting projectile's acceleration (`powerX`, `powerY`, `powerZ`; a server sets it when
    /// it shoots).
    #[must_use]
    pub fn with_power(mut self, power: [f64; 3]) -> Projectile {
        self.power = V3::new(power[0], power[1], power[2]);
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

    /// The seed of the entity's random: an arrow's sounds and fall, the bobber's bobbing and the
    /// water splash draw from it. A server's seed is unknown to a client.
    #[must_use]
    pub fn with_random_seed(mut self, seed: i64) -> Projectile {
        self.b.rng = LegacyRandom::new(seed);
        self
    }

    /// The on-ground flag (projectiles other than the bobber never change it).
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

    /// Sets the position (`setPosition`: the box follows), keeping the rest of the state: what a
    /// client copy does when a server packet moves the entity between its ticks.
    pub fn set_pos(&mut self, pos: [f64; 3]) {
        self.b.set_position(v3(pos));
    }

    /// Sets the motion (`setVelocity`), keeping the rest of the state.
    pub fn set_vel(&mut self, vel: [f64; 3]) {
        self.b.vel = v3(vel);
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

    /// The world's entity tick without the entity's own tick: the previous position and
    /// rotation become the current ones (`ClientWorld.tickEntity` of an entity in a loaded
    /// column that is not filed in it yet).
    pub fn skip_tick(&mut self) {
        let b = &mut self.b;
        b.old = b.pos;
        b.yaw_o = b.yaw;
        b.pitch_o = b.pitch;
    }

    /// A velocity packet on a client (`ProjectileEntity.setVelocityClient`): the motion, and while
    /// the previous rotation is still 0 / 0 (a fresh spawn) the rotation turns to the motion's
    /// direction (previous rotation too); an arrow's despawn timer restarts.
    pub fn set_velocity_client(&mut self, vel: [f64; 3]) {
        let b = &mut self.b;
        let v = v3(vel);
        b.vel = v;
        if b.pitch_o == 0.0 && b.yaw_o == 0.0 {
            let f = horizontal_len(v);
            b.pitch = degrees(atan2(v.y, f));
            b.yaw = degrees(atan2(v.x, v.z));
            b.pitch_o = b.pitch;
            b.yaw_o = b.yaw;
            // refreshPositionAndAngles: the box is rebuilt at the position.
            let p = b.pos;
            b.set_position(p);
        }
        if self.kind.family() == Family::Arrow {
            self.life = 0;
        }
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
        [self.b.pos.x, self.b.pos.y, self.b.pos.z]
    }

    /// Motion per tick.
    #[must_use]
    pub fn vel(&self) -> [f64; 3] {
        [self.b.vel.x, self.b.vel.y, self.b.vel.z]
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

    /// `isTouchingWater()` (as of the last fluid update).
    #[must_use]
    pub fn in_water(&self) -> bool {
        self.b.in_water
    }

    /// The last move collided horizontally (the bobber; other kinds do not move by collision).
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

    /// An arrow stuck in a block.
    #[must_use]
    pub fn in_ground(&self) -> bool {
        self.in_ground
    }

    /// Ticks an arrow has been in the ground.
    #[must_use]
    pub fn in_ground_time(&self) -> i32 {
        self.in_ground_time
    }

    /// An arrow's despawn timer (server: counts in the ground) / a bobber's ticks on the ground.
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
        [self.power.x, self.power.y, self.power.z]
    }

    /// The entity was removed (by the side that ticked it).
    #[must_use]
    pub fn removed(&self) -> bool {
        self.b.removed
    }

    /// The entity's tick counter (`age`).
    #[must_use]
    pub fn age(&self) -> i32 {
        self.b.age
    }
}

/// The water height a fishing bobber at `pos` reads (`FishingBobberEntity.tick`: the water
/// fluid's height in the block at the position, 0 without water); above 0 a flying bobber
/// starts bobbing.
#[must_use]
pub fn bobber_liquid_height<W: BlockView<State = BlockState>>(w: &W, pos: [f64; 3]) -> f32 {
    let bp = [
        crate::math::floor(pos[0]),
        crate::math::floor(pos[1]),
        crate::math::floor(pos[2]),
    ];
    fluid(state_at(w, bp[0], bp[1], bp[2]))
        .filter(|f| f.kind == FluidKind::Water)
        .map_or(0.0, |f| height(w, bp[0], bp[1], bp[2], f))
}

/// One tick of a projectile (the world's entity tick, then the kind's `tick`). Returns this
/// tick's block hit, if any. A removed projectile does not tick.
pub fn tick_projectile<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    world: &W,
) -> Option<ProjectileHit> {
    if p.b.removed {
        return None;
    }
    match p.kind.family() {
        Family::Thrown => thrown(p, side, world),
        Family::Hurting => hurting(p, side, world),
        Family::Arrow => arrow(p, side, world),
        Family::Bobber => bobber(p, side, world),
    }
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

pub(super) fn to_hit(h: BlockHit) -> Option<ProjectileHit> {
    h.is_block().then_some(ProjectileHit {
        pos: h.pos,
        face: h.face,
        location: h.location,
        inside: h.inside,
    })
}

#[inline]
fn v3(a: [f64; 3]) -> V3 {
    V3::new(a[0], a[1], a[2])
}

/// `ProjectileEntity.method_26962`: the rotation lerped towards the motion.
fn update_rotation(b: &mut Body) {
    let v = b.vel;
    let f = horizontal_len(v);
    b.pitch = lerp_rotation(b.pitch_o, degrees(atan2(v.y, f)));
    b.yaw = lerp_rotation(b.yaw_o, degrees(atan2(v.x, v.z)));
}

/// `ThrownEntity.tick`.
fn thrown<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let gravity = p.kind.gravity();
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    let ctx = b.ctx();
    let hit = body::clip(w, b.pos, b.pos.add(b.vel), &ctx, false);
    if hit.is_block() && side == Side::Server {
        b.removed = true;
    }
    body::check_block_collision(b, w);
    let v = b.vel;
    let next = b.pos.add(v);
    update_rotation(b);
    let k: f32 = if b.in_water { 0.8 } else { 0.99 };
    b.vel = v.scale(f64::from(k));
    if !b.no_gravity {
        b.vel = V3::new(b.vel.x, b.vel.y - gravity, b.vel.z);
    }
    b.set_position(next);
    to_hit(hit)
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
    let ctx = b.ctx();
    let hit = body::clip(w, b.pos, b.pos.add(b.vel), &ctx, false);
    if hit.is_block() && side == Side::Server {
        b.removed = true;
    }
    body::check_block_collision(b, w);
    let v = b.vel;
    let next = b.pos.add(v);
    rotate_towards_movement(b);
    let g = if b.in_water { 0.8 } else { drag };
    b.vel = v.add(power).scale(f64::from(g));
    b.set_position(next);
    to_hit(hit)
}

/// `ProjectileUtil.method_7484(entity, 0.2F)`.
fn rotate_towards_movement(b: &mut Body) {
    let v = b.vel;
    if v.length_sq() == 0.0 {
        return;
    }
    let f = horizontal_len(v);
    let yaw = degrees(atan2(v.z, v.x)) + 90.0;
    let pitch = degrees(atan2(f, v.y)) - 90.0;
    while pitch - b.pitch_o < -180.0 {
        b.pitch_o -= 360.0;
    }
    while pitch - b.pitch_o >= 180.0 {
        b.pitch_o += 360.0;
    }
    while yaw - b.yaw_o < -180.0 {
        b.yaw_o -= 360.0;
    }
    while yaw - b.yaw_o >= 180.0 {
        b.yaw_o += 360.0;
    }
    b.pitch = b.pitch_o + 0.2 * (pitch - b.pitch_o);
    b.yaw = b.yaw_o + 0.2 * (yaw - b.yaw_o);
}

/// `PersistentProjectileEntity.tick` (and the arrow's and trident's own parts).
fn arrow<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    let water_drag: f32 = if p.kind == ProjectileKind::Trident {
        0.99
    } else {
        0.6
    };
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    let mut v = b.vel;
    if b.pitch_o == 0.0 && b.yaw_o == 0.0 {
        let f = horizontal_len(v);
        b.yaw = degrees(atan2(v.x, v.z));
        b.pitch = degrees(atan2(v.y, f));
        b.yaw_o = b.yaw;
        b.pitch_o = b.pitch;
    }
    let bp = b.block_pos();
    let bs = state_at(w, bp[0], bp[1], bp[2]);
    if !bs.is_air() && body::collision_holds(bs, bp, b.pos) {
        p.in_ground = true;
    }
    let mut result = None;
    if p.in_ground {
        let probe = Aabb::new(
            b.pos.x - 0.06,
            b.pos.y - 0.06,
            b.pos.z - 0.06,
            b.pos.x + 0.06,
            b.pos.y + 0.06,
            b.pos.z + 0.06,
        );
        if p.last_state != Some(bs.id()) && body::space_empty(w, &probe) {
            p.in_ground = false;
            let (fx, fy, fz) = (
                b.rng.next_float() * 0.2,
                b.rng.next_float() * 0.2,
                b.rng.next_float() * 0.2,
            );
            b.vel = mul(b.vel, f64::from(fx), f64::from(fy), f64::from(fz));
            p.life = 0;
        } else if side == Side::Server {
            p.life += 1;
            if p.life >= 1200 {
                b.removed = true;
            }
        }
        p.in_ground_time += 1;
    } else {
        p.in_ground_time = 0;
        let from = b.pos;
        let ctx = b.ctx();
        let hit = body::clip(w, from, from.add(v), &ctx, false);
        if hit.is_block() && !b.removed {
            // onBlockHit
            p.last_state = Some(state_at(w, hit.pos[0], hit.pos[1], hit.pos[2]).id());
            let d = V3::new(
                hit.location[0] - b.pos.x,
                hit.location[1] - b.pos.y,
                hit.location[2] - b.pos.z,
            );
            b.vel = d;
            let off = d.normalize().scale(f64::from(0.05f32));
            // setPos: the box stays where it was.
            b.pos = V3::new(b.pos.x - off.x, b.pos.y - off.y, b.pos.z - off.z);
            b.rng.next_float();
            p.in_ground = true;
            result = to_hit(hit);
        }
        v = b.vel;
        let next = b.pos.add(v);
        let f = horizontal_len(v);
        let yaw = degrees(atan2(v.x, v.z));
        let pitch = degrees(atan2(v.y, f));
        b.pitch = lerp_rotation(b.pitch_o, pitch);
        b.yaw = lerp_rotation(b.yaw_o, yaw);
        let m = if b.in_water { water_drag } else { 0.99f32 };
        b.vel = v.scale(f64::from(m));
        if !b.no_gravity {
            b.vel = V3::new(b.vel.x, b.vel.y - f64::from(0.05f32), b.vel.z);
        }
        b.set_position(next);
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

/// `FishingBobberEntity.tick`: the hooked entity and the bite with the client's inputs
/// ([`Projectile::set_hooked`], [`Projectile::set_biting`]); the server's bite timers are not
/// modelled.
fn bobber<W: BlockView<State = BlockState>>(
    p: &mut Projectile,
    side: Side,
    w: &W,
) -> Option<ProjectileHit> {
    if let Some(f) = p.fish.as_deref_mut() {
        // velocityRandom.setSeed(uuid.lsb ^ world.getTime()), before everything else
        f.sync = LegacyRandom::new(f.uuid_lsb ^ f.game_time);
    }
    let b = &mut p.b;
    b.start_tick();
    body::base_tick(b, w, side);
    let Some(owner) = p.owner else {
        b.removed = true;
        return None;
    };
    if side == Side::Server {
        let (dx, dy, dz) = (b.pos.x - owner[0], b.pos.y - owner[1], b.pos.z - owner[2]);
        if !p.owner_holds_rod || dx * dx + dy * dy + dz * dz > 1024.0 {
            b.removed = true;
            return None;
        }
    }
    if b.on_ground {
        p.life += 1;
        if p.life >= 1200 {
            b.removed = true;
            return None;
        }
    } else {
        p.life = 0;
    }
    let bp = b.block_pos();
    let water = fluid(state_at(w, bp[0], bp[1], bp[2])).filter(|f| f.kind == FluidKind::Water);
    let f = water.map_or(0.0, |f| height(w, bp[0], bp[1], bp[2], f));
    let in_water = f > 0.0;
    let hooked = p.fish.as_ref().and_then(|f| f.hooked);
    let mut result = None;
    match p.bobber {
        BobberState::Flying => {
            if hooked.is_some() {
                b.vel = V3::ZERO;
                p.bobber = BobberState::Hooked;
                return None;
            }
            if in_water {
                b.vel = mul(b.vel, 0.3, 0.2, 0.3);
                p.bobber = BobberState::Bobbing;
                return None;
            }
            let ctx = b.ctx();
            let hit = body::clip(w, b.pos, b.pos.add(b.vel), &ctx, false);
            if hit.is_block() {
                let l = v3(hit.location);
                let (dx, dy, dz) = (l.x - b.pos.x, l.y - b.pos.y, l.z - b.pos.z);
                let d = dx * dx + dy * dy + dz * dz;
                b.vel = b.vel.normalize().scale(d);
                result = to_hit(hit);
            }
        }
        BobberState::Bobbing => {
            let v = b.vel;
            let mut d = b.pos.y + v.y - f64::from(bp[1]) - f64::from(f);
            if d.abs() < 0.01 {
                d += signum(d) * 0.1;
            }
            let r = f64::from(b.rng.next_float());
            b.vel = V3::new(v.x * 0.9, v.y - d * r * 0.2, v.z * 0.9);
            if in_water
                && let Some(f) = p.fish.as_deref_mut()
                && f.biting
            {
                let r1 = f64::from(f.sync.next_float());
                let r2 = f64::from(f.sync.next_float());
                b.vel = b.vel.add(V3::new(0.0, -0.1 * r1 * r2, 0.0));
            }
        }
        BobberState::Hooked => {
            if let Some(h) = hooked {
                if h.removed {
                    if let Some(f) = p.fish.as_deref_mut() {
                        f.hooked = None;
                    }
                    p.bobber = BobberState::Flying;
                } else {
                    let y = h.pos[1] + f64::from(h.height) * 0.8;
                    b.set_position(V3::new(h.pos[0], y, h.pos[2]));
                }
            }
            return None;
        }
    }
    if water.is_none() {
        b.vel = b.vel.add(V3::new(0.0, -0.03, 0.0));
    }
    let v = b.vel;
    body::entity_move(b, w, v);
    update_rotation(b);
    if p.bobber == BobberState::Flying && (b.on_ground || b.hcol) {
        b.vel = V3::ZERO;
    }
    b.vel = b.vel.scale(0.92);
    let pos = b.pos;
    b.set_position(pos);
    result
}
