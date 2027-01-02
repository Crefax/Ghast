//! Other entities around the player: the ones it collides with (boats, shulkers) and the ones
//! whose client tick pushes it (mobs, boats).
//!
//! # As the 26.1 client does it
//!
//! * **Collision.** In its own move the player collides with the boxes of entities that
//!   `canBeCollidedWith` it (boats and rafts always, a living shulker, an adult happy ghast under
//!   conditions) like with blocks: entity boxes first, then the border, then blocks, also for the
//!   step-up and for every "does the box fit" test (poses, sneaking at edges). Pass the boxes as
//!   they are when the player ticks in [`Surroundings::entities`] to [`tick_in`](super::tick_in).
//! * **Pushing.** On the client only the local player is pushable (`EntitySelector.pushableBy`
//!   rejects every other entity there), and the player's own push finds nothing: it is the other
//!   entities' client ticks that push it. A mob's `aiStep` ends with `pushEntities` over its own
//!   box; a boat's tick pushes what is in its box grown by 0.2 horizontally (and shrunk by 0.01
//!   vertically) when the player's feet are not above the boat's bottom. Call [`push_by`] for
//!   each such entity, in the client's entity tick order, with its box after its tick (entities
//!   added after the player tick after it; the player is added first at a login).
//!   [`push_kind_26_1`] says which entity types push.
//! * Team collision rules (`set_player_team` `collisionRule`) are the caller's: with a rule other
//!   than `always` on either team, skip what it forbids.

// Vanilla's negated float comparisons are kept as written: they decide the NaN cases.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

use super::ext::PlayerExt;
use super::math::{V3, intersects};
use super::player::{PlayerState, on_climbable_ext};
use super::rules::Rules;
use crate::math::Aabb;
use crate::world::BlockView;

/// What else is around the player for one tick. Default: nothing.
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct Surroundings<'a> {
    /// Boxes of the entities the player collides with, as they are when the player ticks.
    pub entities: &'a [Aabb],
    /// Every other entity near the player (any type, not spectators), as it is when the player
    /// ticks: the riptide spin's contacts ([`OtherEntity`]). Read only while the spin counter
    /// ([`PlayerExt::auto_spin_ticks`]) runs; leave it empty otherwise.
    pub others: &'a [OtherEntity],
}

/// An entity the riptide spin can touch (`LivingEntity.checkAutoSpinAttack`): after its travel
/// the spinning player looks at the entities (`Level.getEntities`, spectators left out) in the
/// box it swept (its box before the travel united with its box after). A living one there is
/// attacked: the counter ends and the motion is scaled by -0.2 (the attack itself does not move
/// the player on the client, the target's `hurtClient` refuses). Entities there that are not
/// living end nothing, but while any entity is there a horizontal collision does not end the
/// counter either.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct OtherEntity {
    /// Its box when the player ticks (after its own tick for the ones that tick before the
    /// player, before it for the others).
    pub bb: Aabb,
    /// `instanceof LivingEntity` (mobs, armor stands, other players): the spin hits it.
    pub living: bool,
}

impl OtherEntity {
    /// An entity with this box.
    #[must_use]
    pub fn new(bb: Aabb, living: bool) -> OtherEntity {
        OtherEntity { bb, living }
    }
}

impl<'a> Surroundings<'a> {
    /// Nothing around.
    #[must_use]
    pub fn new() -> Surroundings<'a> {
        Surroundings::default()
    }

    /// With these collidable entity boxes.
    #[must_use]
    pub fn with_entities(mut self, entities: &'a [Aabb]) -> Surroundings<'a> {
        self.entities = entities;
        self
    }

    /// With these other entities (the riptide spin's contacts, see [`OtherEntity`]).
    #[must_use]
    pub fn with_others(mut self, others: &'a [OtherEntity]) -> Surroundings<'a> {
        self.others = others;
        self
    }
}

/// How an entity's client tick pushes the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PushKind {
    /// `LivingEntity.pushEntities`: the player overlaps the entity's box.
    Living,
    /// `AbstractBoat.tick`: the player overlaps the boat's box grown by 0.2 horizontally and
    /// shrunk by 0.01 vertically, and its feet are not above the boat's bottom.
    Boat,
}

/// An entity whose tick may push the player: its position and box after its tick.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct Pusher {
    /// Position (`getX()`, `getZ()` decide the direction).
    pub pos: [f64; 3],
    /// Bounding box.
    pub bb: Aabb,
    /// Push rule of its type.
    pub kind: PushKind,
}

impl Pusher {
    /// An entity at `pos` with box `bb` pushing by `kind`.
    #[must_use]
    pub fn new(pos: [f64; 3], bb: Aabb, kind: PushKind) -> Pusher {
        Pusher { pos, bb, kind }
    }
}

/// The push rule of a 26.1 entity type (registry name without namespace) for the local player,
/// or `None` when its client tick never pushes the player: living entities except bats, parrots,
/// armor stands, the ender dragon and vexes (the last two have no physics while they tick) push;
/// boats and rafts push; everything else (minecarts, items, projectiles, …) does not. `living` is `instanceof LivingEntity` of the type
/// (`ghast_data::v26_1::entity_type(id).is_living()`).
#[must_use]
pub fn push_kind_26_1(name: &str, living: bool) -> Option<PushKind> {
    if is_boat(name) {
        return Some(PushKind::Boat);
    }
    match name {
        "bat" | "parrot" | "armor_stand" | "ender_dragon" | "vex" => None,
        _ if living => Some(PushKind::Living),
        _ => None,
    }
}

/// `true` for the 26.1 entity types the player always collides with (`canBeCollidedWith`):
/// boats and rafts, and a shulker while it is alive. (An adult happy ghast collides only under
/// conditions: with a player standing at or above its top, or while it keeps still after a
/// rider got off; the caller decides that one.)
#[must_use]
pub fn collides_26_1(name: &str) -> bool {
    is_boat(name) || name == "shulker"
}

fn is_boat(name: &str) -> bool {
    name.ends_with("_boat") || name.ends_with("_raft")
}

/// The push of one entity's client tick on the player (`Entity.push(Entity)` through the entity's
/// push rule). Returns `true` when the player's velocity changed. The player is pushable when it
/// is not a spectator and not on a climbable (vanilla also: alive, not riding something it is
/// the vehicle of; the caller does not call this for a dead player).
pub fn push_by<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &PlayerExt,
    world: &W,
    other: &Pusher,
) -> bool {
    push_by_pair::<R, W>(p, x, world, other).is_some()
}

/// [`push_by`], also returning the other entity's half of the push (x, z), which vanilla adds
/// to its motion in the same `Entity.push` when it is pushable and carries no passenger (a mob:
/// `mob - player`; a boat: `boat - player`). `None`: nobody was pushed.
pub fn push_by_pair<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &PlayerExt,
    world: &W,
    other: &Pusher,
) -> Option<[f64; 2]> {
    let area = match other.kind {
        PushKind::Living => other.bb,
        PushKind::Boat => super::math::inflate(
            &other.bb,
            f64::from(0.2f32),
            f64::from(-0.01f32),
            f64::from(0.2f32),
        ),
    };
    let b = p.bb;
    if !intersects(
        &b, area.min_x, area.min_y, area.min_z, area.max_x, area.max_y, area.max_z,
    ) {
        return None;
    }
    // A boat finds what it pushes with `Level.getEntities`, which visits only the entity sections
    // around the queried box: the player is found only when the section of its position is among
    // them, however far its box reaches (a scaled-up player). Mobs ask
    // `ClientLevel.getPushableEntities`, which tests the local player's box directly.
    if other.kind == PushKind::Boat && !section_query_reaches(&area, p.pos) {
        return None;
    }
    // EntitySelector.pushableBy: no spectators, isPushable (alive, not a spectator, not on a
    // climbable).
    if p.spectator || on_climbable_ext::<R, W>(p, x, world) {
        return None;
    }
    if other.kind == PushKind::Boat && !(b.min_y <= other.bb.min_y) {
        return None;
    }
    // Entity.push(entity): the player moves away from the other entity. A mob pushes through
    // `player.push(mob)` (the player gets `-(mob - player)`), a boat through `boat.push(player)`
    // (the player gets `player - boat`): the same value, but a zero keeps its sign.
    let (mut xa, mut za) = match other.kind {
        PushKind::Living => (other.pos[0] - p.pos[0], other.pos[2] - p.pos[2]),
        PushKind::Boat => (p.pos[0] - other.pos[0], p.pos[2] - other.pos[2]),
    };
    let mut dd = xa.abs().max(za.abs());
    if !(dd >= f64::from(0.01f32)) {
        return None;
    }
    dd = dd.sqrt();
    xa /= dd;
    za /= dd;
    let pow = (1.0 / dd).min(1.0);
    xa *= pow;
    za *= pow;
    xa *= f64::from(0.05f32);
    za *= f64::from(0.05f32);
    if !(xa.is_finite() && za.is_finite()) {
        return None;
    }
    // The other entity's half: a mob gets `+(mob - player)`, a boat `-(player - boat)`.
    let other_half = match other.kind {
        PushKind::Living => [xa, za],
        PushKind::Boat => [-xa, -za],
    };
    if other.kind == PushKind::Living {
        (xa, za) = (-xa, -za);
    }
    let v = V3::of(p.vel).add(V3::new(xa, 0.0, za));
    if v.is_finite() {
        p.vel = v.arr();
    }
    Some(other_half)
}

/// A shulker whose shell opened during its client tick (`Shulker.onPeekAmountChange`).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct ShulkerOpening {
    /// The shulker's position (its block's bottom centre unless it rides).
    pub pos: [f64; 3],
    /// `getScale()` (the `minecraft:scale` attribute, at most 3).
    pub scale: f32,
    /// The attach face (a direction id: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east); the
    /// shell opens towards the opposite side.
    pub face: u8,
    /// The peek amount (`currentPeekAmountO`, `0..=1`) before the tick.
    pub open_before: f32,
    /// The peek amount (`currentPeekAmount`) after the tick.
    pub open_after: f32,
}

impl ShulkerOpening {
    /// A shulker at `pos` of scale `scale` attached to face `face` whose peek amount went from
    /// `open_before` to `open_after` in its tick.
    #[must_use]
    pub fn new(pos: [f64; 3], scale: f32, face: u8, open_before: f32, open_after: f32) -> Self {
        ShulkerOpening {
            pos,
            scale,
            face,
            open_before,
            open_after,
        }
    }
}

/// `Shulker.getPhysicalPeek`.
fn physical_peek<R: Rules>(amount: f32) -> f32 {
    0.5 - R::sin(f64::from((0.5 + amount) * std::f32::consts::PI)) * 0.5
}

/// The push of an opening shulker on the player at the end of the shulker's client tick
/// (`Shulker.onPeekAmountChange`): when the shell grew, the player in the part of the box it
/// grew into (`Shulker.getProgressDeltaAabb`; not a spectator, no `noPhysics`) moves by the growth
/// (`(physical peek - previous) * scale` in float) towards the open side with
/// `Entity.move(SHULKER, ..)`: collisions with blocks and `around`'s entity boxes, no edge
/// back-off. Call it in the client's entity tick order, after the shulker's own [`push_by`].
/// Returns `true` when the player was moved.
pub fn push_by_opening_shulker<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
    world: &W,
    s: &ShulkerOpening,
) -> bool {
    let new = physical_peek::<R>(s.open_after);
    let old = physical_peek::<R>(s.open_before);
    let dir = s.face ^ 1;
    let push = (new - old) * s.scale;
    if push <= 0.0 || push.is_nan() {
        return false;
    }
    push_open_slow::<R, W>(p, x, around, world, s, dir, old, new, push)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn push_open_slow<R: Rules, W: BlockView<State = R::State>>(
    p: &mut PlayerState,
    x: &mut PlayerExt,
    around: &Surroundings<'_>,
    world: &W,
    s: &ShulkerOpening,
    dir: u8,
    old: f32,
    new: f32,
    push: f32,
) -> bool {
    let area = crate::shulker_lid::progress_delta_box(s.scale, dir, old, new, s.pos);
    // Level.getEntities(this, area, NO_SPECTATORS): the sections of the area, a strict overlap.
    if p.spectator
        || p.no_physics
        || !section_query_reaches(&area, p.pos)
        || !intersects(
            &p.bb, area.min_x, area.min_y, area.min_z, area.max_x, area.max_y, area.max_z,
        )
    {
        return false;
    }
    let o = crate::shulker_lid::offset(dir);
    // `push * step` in float, widened.
    let d = [
        f64::from(push * o[0] as f32),
        f64::from(push * o[1] as f32),
        f64::from(push * o[2] as f32),
    ];
    let shapes = super::moving::MovingShapes::new();
    super::player::move_player_by_shulker::<R, W>(p, x, around.entities, world, &shapes, d);
    true
}

/// `true` when an entity query over `area` (`Level.getEntities` through
/// `EntitySectionStorage.forEachAccessibleNonEmptySection`) visits the entity section holding an
/// entity at `pos`. The query looks at the sections of `area` grown by 2 blocks horizontally and
/// 4 blocks downwards (not upwards); an entity is stored in the section of its block position,
/// so an entity whose box reaches farther from its position than that (a large `scale`, a large
/// mob) is not found by queries that only touch the far part of its box. Boat pushes go this way
/// (applied by [`push_by`]), and so do the player's entity collisions (`Level.getEntityCollisions`
/// over the player's box): pass only the [`Surroundings::entities`] boxes whose entity
/// position this accepts for the player's movement box. Mob pushes do not
/// (`ClientLevel.getPushableEntities` tests the local player's box directly).
#[must_use]
pub fn section_query_reaches(area: &Aabb, pos: [f64; 3]) -> bool {
    use crate::math::floor;
    let sec = |v: f64| floor(v) >> 4;
    let (sx, sy, sz) = (sec(pos[0]), sec(pos[1]), sec(pos[2]));
    sec(area.min_x - 2.0) <= sx
        && sx <= sec(area.max_x + 2.0)
        && sec(area.min_y - 4.0) <= sy
        && sy <= sec(area.max_y + 0.0)
        && sec(area.min_z - 2.0) <= sz
        && sz <= sec(area.max_z + 2.0)
}
