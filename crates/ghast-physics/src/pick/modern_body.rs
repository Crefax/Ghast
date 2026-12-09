// The body of the modern crosshair pick modules (`pick::v26_1` ... `pick::v26_4`), included by
// each with its own `ver` (the version's `ghast_data` module) and its own `sin` / `cos` (26.4
// rounds the sine table index).

use ver::{Block, BlockState};

use ghast_data::Aabb;

use super::{
    BlockHit, Direction, EntityHit, HitKind, PickEntity, PlacedShape, Target, clip_box, contains,
    entity_hit, intersects, length_sqr, search_box,
};
use crate::modern::collide::model_offset;
use crate::modern::math::DEG_TO_RAD;
use crate::world::BlockView;

/// `Entity.getEyePosition(1.0F)`: the eye at the current position, interpolated from the old one
/// (`lerp(1, old, pos)`, which is not always exactly `pos`) plus the pose's eye height.
#[must_use]
pub fn eye_position(pos: [f64; 3], old: [f64; 3], eye_height: f32) -> [f64; 3] {
    let lerp = |o: f64, p: f64| o + 1.0 * (p - o);
    [
        lerp(old[0], pos[0]),
        lerp(old[1], pos[1]) + f64::from(eye_height),
        lerp(old[2], pos[2]),
    ]
}

/// `Entity.calculateViewVector(pitch, yaw)`: the unit look vector.
#[must_use]
pub fn view_vector(yaw: f32, pitch: f32) -> [f64; 3] {
    let x_rot = pitch * DEG_TO_RAD;
    let y_rot = -yaw * DEG_TO_RAD;
    let y_cos = cos(f64::from(y_rot));
    let y_sin = sin(f64::from(y_rot));
    let x_cos = cos(f64::from(x_rot));
    let x_sin = sin(f64::from(x_rot));
    [
        f64::from(y_sin * x_cos),
        f64::from(-x_sin),
        f64::from(y_cos * x_cos),
    ]
}

/// The shapes the pick tests at a block: the outline (the held-item variant when the player holds
/// this block's own item; moved by the model offset where the block does that) and the
/// interaction shape.
// (inlined into each ray: the crosshair's pick keeps its code with the item ray as a second user)
#[must_use]
#[inline(always)]
pub fn shapes(
    state: BlockState,
    pos: [i32; 3],
    held_block: Option<Block>,
) -> (PlacedShape, PlacedShape) {
    placed(state, pos, outline(state, held_block))
}

/// The unshifted outline of [`shapes`].
#[inline(always)]
fn outline(state: BlockState, held_block: Option<Block>) -> &'static ghast_data::SelectionShape {
    if held_block == Some(state.block()) {
        state.outline_shape_holding_own_item()
    } else {
        state.outline_shape()
    }
}

/// [`shapes`] from the outline: the model offset and the interaction shape.
#[inline(always)]
fn placed(
    state: BlockState,
    pos: [i32; 3],
    outline: &'static ghast_data::SelectionShape,
) -> (PlacedShape, PlacedShape) {
    let shift = state
        .outline_offset()
        .then(|| model_offset(state.block().data().offset, pos[0], pos[2]));
    (
        PlacedShape {
            shape: outline,
            shift,
        },
        PlacedShape::fixed(state.interaction_shape()),
    )
}

/// The block ray `from -> to` (vanilla `Level.clip` with `ClipContext.Block.OUTLINE`,
/// `Fluid.NONE` and the player's collision context).
///
/// `held_block` is the block form of the main-hand item (`None` for an empty hand or a non-block
/// item); it only matters for blocks that show a different outline to a player holding them.
/// The world must read as air outside its build height (as vanilla's void air) and in columns it
/// does not have (the client's empty chunks).
pub fn clip<W: BlockView<State = BlockState>>(
    world: &W,
    from: [f64; 3],
    to: [f64; 3],
    held_block: Option<Block>,
) -> BlockHit {
    let hit = super::clip(from, to, |pos| {
        // The empty outline first: the ray crosses mostly air, which needs no offset or
        // interaction shape.
        let state = world.block(pos[0], pos[1], pos[2]);
        let o = outline(state, held_block);
        (!o.empty).then(|| placed(state, pos, o))
    });
    if NEAREST_26_4 && hit.kind == HitKind::Miss {
        // The miss at `to` faces back along the ray by 26.4's nearest direction.
        let face = nearest(from[0] - to[0], from[1] - to[1], from[2] - to[2]);
        return BlockHit::miss(to, face);
    }
    hit
}

/// `Direction.getApproximateNearest` of this version (26.4 starts the search from negative
/// infinity, see [`Direction::approximate_nearest_26_4`]).
#[inline]
fn nearest(dx: f64, dy: f64, dz: f64) -> Direction {
    if NEAREST_26_4 {
        Direction::approximate_nearest_26_4(dx, dy, dz)
    } else {
        Direction::approximate_nearest(dx, dy, dz)
    }
}

/// The crosshair target with no entity in reach: the block ray from `eye` along `view` to
/// `max(block_range, entity_range)`, filtered to `block_range` (vanilla `LocalPlayer.pick` /
/// `filterHitResult`).
pub fn pick<W: BlockView<State = BlockState>>(
    world: &W,
    eye: [f64; 3],
    view: [f64; 3],
    block_range: f64,
    entity_range: f64,
    held_block: Option<Block>,
) -> BlockHit {
    // Math.max (no NaN in attribute values).
    let max = if block_range >= entity_range {
        block_range
    } else {
        entity_range
    };
    let to = [
        eye[0] + view[0] * max,
        eye[1] + view[1] * max,
        eye[2] + view[2] * max,
    ];
    let hit = clip(world, eye, to, held_block);
    filter(hit, eye, block_range)
}

/// `LocalPlayer.filterHitResult`: a hit (or miss point) not closer than `range` becomes a miss
/// there, facing along the ray.
#[must_use]
pub fn filter(hit: BlockHit, from: [f64; 3], range: f64) -> BlockHit {
    let l = hit.location;
    let (dx, dy, dz) = (from[0] - l[0], from[1] - l[1], from[2] - l[2]);
    if dx * dx + dy * dy + dz * dz < range * range {
        return hit;
    }
    let face = nearest(l[0] - from[0], l[1] - from[1], l[2] - from[2]);
    BlockHit::miss(l, face)
}

/// The crosshair target (vanilla `LocalPlayer.pick`): the block pick as [`pick`], unless an
/// entity of `entities` is hit nearer than the block (or the miss point) along the ray; that
/// entity then counts if it is closer than `entity_range` (else a miss at its hit point).
/// `player_bb` is the player's bounding box (it bounds the entity search).
#[allow(clippy::too_many_arguments)]
pub fn pick_target<W: BlockView<State = BlockState>>(
    world: &W,
    player_bb: &Aabb,
    eye: [f64; 3],
    view: [f64; 3],
    block_range: f64,
    entity_range: f64,
    held_block: Option<Block>,
    entities: &[PickEntity],
) -> Target {
    let max = if block_range >= entity_range {
        block_range
    } else {
        entity_range
    };
    let to = [
        eye[0] + view[0] * max,
        eye[1] + view[1] * max,
        eye[2] + view[2] * max,
    ];
    let block = clip(world, eye, to, held_block);
    target(
        block,
        player_bb,
        eye,
        view,
        block_range,
        entity_range,
        entities,
    )
}

/// [`pick_target`] from an already computed block ray: `block` = [`clip`] from `eye` along `view`
/// to `max(block_range, entity_range)` (unfiltered). The entity search, the entity-vs-block
/// decision and the final range filter, as `LocalPlayer.pick`.
#[must_use]
pub fn target(
    block: BlockHit,
    player_bb: &Aabb,
    eye: [f64; 3],
    view: [f64; 3],
    block_range: f64,
    entity_range: f64,
    entities: &[PickEntity],
) -> Target {
    let mut max = if block_range >= entity_range {
        block_range
    } else {
        entity_range
    };
    let mut max_sq = max * max;
    let block_sq = length_sqr(block.location, eye);
    if block.is_block() {
        max_sq = block_sq;
        max = block_sq.sqrt();
    }
    let delta = [view[0] * max, view[1] * max, view[2] * max];
    let to = [eye[0] + delta[0], eye[1] + delta[1], eye[2] + delta[2]];
    let search = search_box(player_bb, delta);
    if let Some(e) = entity_hit(eye, to, &search, entities, max_sq)
        && length_sqr(e.location, eye) < block_sq
    {
        if length_sqr(e.location, eye) < entity_range * entity_range {
            return Target::Entity(e);
        }
        let l = e.location;
        let face = nearest(l[0] - eye[0], l[1] - eye[1], l[2] - eye[2]);
        return Target::Block(BlockHit::miss(l, face));
    }
    Target::Block(filter(block, eye, block_range))
}

/// The reach of an item with an `attack_range` component for the player who holds it (vanilla
/// `AttackRange.effectiveMinRange` / `effectiveMaxRange` of a player: the creative pair in
/// creative mode) and its `hitbox_margin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttackReach {
    /// Minimum reach (blocks from the eyes).
    pub min: f32,
    /// Maximum reach.
    pub max: f32,
    /// How much the targets' boxes grow.
    pub margin: f32,
}

/// The crosshair while the active item (the item in use, else the main hand) has an
/// `attack_range` component (vanilla `LocalPlayer.raycastHitResult` with
/// `AttackRange.getClosesetHit` over `ProjectileUtil.getHitEntitiesAlong`).
///
/// The ray starts at `eye_now` (`getEyePosition()`: the current position, no interpolation)
/// along `head_look` (`getHeadLookAngle`: the pitch with the head yaw, which the player tick
/// set to the yaw of the last tick), from `reach.min` to `reach.max` plus the part of
/// `motion` (`getKnownMovement`: the player's velocity) along the look. A block on the ray
/// nearer than the minimum reach is the target; else every entity of `entities` whose box the
/// segment meets (the box itself, or the box grown by the margin when a ray from that point
/// toward the box's centre reaches the box before a block) is hit, and the one nearest to
/// `eye` (`getEyePosition(1.0F)`, the interpolated eye) is the target — with no entity range
/// check. Without one the block ray's result is filtered to `block_range` (from `eye`).
///
/// `None`: vanilla falls back to the normal pick ([`pick_target`]) — the result was a miss.
#[allow(clippy::too_many_arguments)]
#[must_use]
pub fn attack_range_target<W: BlockView<State = BlockState>>(
    world: &W,
    eye_now: [f64; 3],
    eye: [f64; 3],
    head_look: [f64; 3],
    motion: [f64; 3],
    reach: AttackReach,
    block_range: f64,
    held_block: Option<Block>,
    entities: &[PickEntity],
) -> Option<Target> {
    let along = |d: f64| {
        [
            eye_now[0] + head_look[0] * d,
            eye_now[1] + head_look[1] * d,
            eye_now[2] + head_look[2] * d,
        ]
    };
    let from = along(f64::from(reach.min));
    let movement = motion[0] * head_look[0] + motion[1] * head_look[1] + motion[2] * head_look[2];
    // Math.max(0.0, movement)
    let extra = if movement > 0.0 { movement } else { 0.0 };
    let mut to = along(f64::from(reach.max) + extra);
    let block = clip(world, eye_now, to, held_block);
    let mut best: Option<EntityHit> = None;
    let near_block = block.kind != HitKind::Miss && {
        to = block.location;
        length_sqr(to, eye_now) < length_sqr(from, eye_now)
    };
    if !near_block {
        let m = f64::from(reach.margin);
        let around = Aabb::new(
            from[0] - m / 2.0,
            from[1] - m / 2.0,
            from[2] - m / 2.0,
            from[0] + m / 2.0,
            from[1] + m / 2.0,
            from[2] + m / 2.0,
        );
        let area = search_box(&around, [to[0] - from[0], to[1] - from[1], to[2] - from[2]]);
        let mut nearest = f64::MAX;
        for (index, e) in entities.iter().enumerate() {
            if !intersects(&e.bb, &area) {
                continue;
            }
            let location = if contains(&e.bb, from) {
                Some(from)
            } else if let Some(p) = clip_box(&e.bb, from, to) {
                Some(p)
            } else if m > 0.0 {
                margin_hit(world, &e.bb, m, from, to, held_block)
            } else {
                None
            };
            if let Some(location) = location {
                let d = length_sqr(location, eye);
                if d < nearest {
                    nearest = d;
                    best = Some(EntityHit { index, location });
                }
            }
        }
    }
    if let Some(e) = best {
        return Some(Target::Entity(e));
    }
    let hit = filter(block, eye, block_range);
    (hit.kind != HitKind::Miss).then_some(Target::Block(hit))
}

/// The margin part of `ProjectileUtil.getManyEntityHitResult`: the segment meets the box grown
/// by `m` at `outside`; a block ray from there toward the box's centre (stopped by a block) must
/// still reach the box, and the point where it does is the hit.
#[cold]
#[inline(never)]
fn margin_hit<W: BlockView<State = BlockState>>(
    world: &W,
    bb: &Aabb,
    m: f64,
    from: [f64; 3],
    to: [f64; 3],
    held_block: Option<Block>,
) -> Option<[f64; 3]> {
    let grown = Aabb::new(
        bb.min_x - m,
        bb.min_y - m,
        bb.min_z - m,
        bb.max_x + m,
        bb.max_y + m,
        bb.max_z + m,
    );
    let outside = clip_box(&grown, from, to)?;
    // Mth.lerp(0.5, min, max)
    let mid = |lo: f64, hi: f64| lo + 0.5 * (hi - lo);
    let mut toward = [
        mid(bb.min_x, bb.max_x),
        mid(bb.min_y, bb.max_y),
        mid(bb.min_z, bb.max_z),
    ];
    let b = clip(world, outside, toward, held_block);
    if b.kind != HitKind::Miss {
        toward = b.location;
    }
    clip_box(bb, outside, toward)
}
