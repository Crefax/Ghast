//! 1.12.2: the auto-jump test of a new client player's first tick.
//!
//! `ClientPlayerEntity.move` runs the auto-jump test (`method_13426`) after every move while
//! `field_14951` is set. That field starts `true` on every new client player (the join, a
//! respawn) and copies the auto-jump option only at the end of the first `sendMovementPackets`,
//! so with the option off the test still runs after the first tick's move. A step 0.5 to 1.2
//! high (more with jump boost) in the walking direction sets `field_14952 = 1`, which presses
//! jump in the next tick's input. [`super::tick`] never runs the test (the option is off from
//! the second tick on); the caller runs [`first_tick_auto_jump`] after the first tick of a new
//! player and holds jump in the next tick when it returns `true`.

use ghast_data::v1_12::BlockState;

use super::PlayerState;
use super::blocks::{BoxList, BoxSink, add_collision_boxes, state_at};
use super::body::collision_bounds;
use crate::math::{self, Aabb, BoxOps, floor, sorted_box};
use crate::world::BlockView;

/// `(float) (PI / 180)`.
const DEG_TO_RAD: f32 = (std::f64::consts::PI / 180.0) as f32;

const STONE: BlockState = ghast_data::v1_12::Block::STONE.default_state();

/// The auto-jump test of `ClientPlayerEntity.move` after a move of `(dx, dz)` (the move's
/// horizontal change, `float`), on the state right after that move. `movement_speed` is the
/// player's movement speed field when the move ran (`LivingEntity.getMovementSpeed`: the
/// attribute value the previous tick stored; 0 on a new player's first tick). `entities` are the
/// boxes of the boats and live shulkers around the player (the entity part of the world's
/// collision query). The caller checks the rest of the gate: the test runs only on a new
/// player's first ticked move, not while riding.
///
/// Returns whether vanilla would set `field_14952` (a jump forced into the next tick). Like the
/// world's collision query it updates the player's world-border flag.
///
/// Approximations: a block's single collision box (`getCollisionBoundingBox`, for the head room
/// and the blocks over the step) is the bounding box of its collision boxes (fences, walls and
/// gates cut at the block top), and blocks a piston moves add no boxes.
#[allow(clippy::too_many_lines, clippy::neg_cmp_op_on_partial_ord)]
pub fn first_tick_auto_jump<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    world: &W,
    entities: &[Aabb],
    dx: f32,
    dz: f32,
    movement_speed: f32,
) -> bool {
    let (sideways, forward) = (p.input.sideways, p.input.forward);
    if !p.on_ground || p.input.sneak || (sideways == 0.0 && forward == 0.0) {
        return false;
    }
    let (x, min_y, z) = (p.pos[0], p.bb.min_y, p.pos[2]);
    let mut dir = [f64::from(dx), 0.0, f64::from(dz)];
    let h = movement_speed;
    let mut i = sq(dir) as f32;
    if i <= 0.001 {
        let j = h * sideways;
        let k = h * forward;
        let l = math::sin(p.yaw * DEG_TO_RAD);
        let m = math::cos(p.yaw * DEG_TO_RAD);
        dir = [f64::from(j * m - k * l), dir[1], f64::from(k * m + j * l)];
        i = sq(dir) as f32;
        if i <= 0.001 {
            return false;
        }
    }
    let n = fast_inverse_sqrt(f64::from(i)) as f32;
    let unit = [
        dir[0] * f64::from(n),
        dir[1] * f64::from(n),
        dir[2] * f64::from(n),
    ];
    let look = look_vector(p.yaw, p.pitch);
    let o = (look[0] * unit[0] + look[2] * unit[2]) as f32;
    if o < -0.15 {
        return false;
    }
    let (hx, mut hy, hz) = (floor(x), floor(p.bb.max_y), floor(z));
    if collision_bounds(world, hx, hy, hz).is_some() {
        return false;
    }
    hy += 1;
    if collision_bounds(world, hx, hy, hz).is_some() {
        return false;
    }
    let mut q = 1.2f32;
    if let Some(amp) = p.effects.jump_boost {
        q += (amp + 1) as f32 * 0.75;
    }
    let r = (h * 7.0).max(1.0 / n);
    let end = [
        x + f64::from(dx) + unit[0] * f64::from(r),
        min_y + unit[1] * f64::from(r),
        z + f64::from(dz) + unit[2] * f64::from(r),
    ];
    let (s, t) = (f64::from(p.width), f64::from(p.height));
    let raw = sorted_box(x, min_y, z, end[0], end[1] + t, end[2]);
    let search = Aabb::new(
        raw.min_x - s,
        raw.min_y,
        raw.min_z - s,
        raw.max_x + s,
        raw.max_y,
        raw.max_z + s,
    );
    let lift = f64::from(0.51f32);
    let start = [x, min_y + lift, z];
    let end = [end[0], end[1] + lift, end[2]];
    // unit × (0, 1, 0), scaled by half the width.
    let half = f64::from(p.width * 0.5);
    let side = [
        (unit[1] * 0.0 - unit[2] * 1.0) * half,
        (unit[2] * 0.0 - unit[0] * 0.0) * half,
        (unit[0] * 1.0 - unit[1] * 0.0) * half,
    ];
    let sub = |a: [f64; 3]| [a[0] - side[0], a[1] - side[1], a[2] - side[2]];
    let add = |a: [f64; 3]| [a[0] + side[0], a[1] + side[1], a[2] + side[2]];
    let (a0, a1, b0, b1) = (sub(start), sub(end), add(start), add(end));
    let mut boxes = BoxList::new();
    gather(p, world, search, &mut boxes);
    for e in entities {
        if e.intersects(&search) {
            boxes.push(*e);
        }
    }
    // Java's Float.MIN_VALUE (the smallest subnormal) marks "nothing hit".
    let none = f32::from_bits(1);
    let mut u = none;
    for b in boxes.as_slice() {
        if !(segment_hits(b, a0, a1) || segment_hits(b, b0, b1)) {
            continue;
        }
        u = b.max_y as f32;
        let (cx, cy, cz) = (
            floor(b.min_x + (b.max_x - b.min_x) * 0.5),
            floor(b.min_y + (b.max_y - b.min_y) * 0.5),
            floor(b.min_z + (b.max_z - b.min_z) * 0.5),
        );
        let mut v = 1;
        while (v as f32) < q {
            let ty = cy + v;
            if let Some(top) = collision_bounds(world, cx, ty, cz) {
                // The block-local box's top plus the block's y, in `float`.
                u = (top.max_y - f64::from(ty)) as f32 + ty as f32;
                if f64::from(u) - min_y > f64::from(q) {
                    return false;
                }
            }
            if v > 1 {
                hy += 1;
                if collision_bounds(world, hx, hy, hz).is_some() {
                    return false;
                }
            }
            v += 1;
        }
        break;
    }
    if u == none {
        return false;
    }
    let w = (f64::from(u) - min_y) as f32;
    !(w <= 0.5) && !(w > q)
}

fn sq(v: [f64; 3]) -> f64 {
    v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
}

/// `Box.intersects(Vec3d, Vec3d)`: the box overlaps the box spanned by the two points.
fn segment_hits(b: &Aabb, u: [f64; 3], v: [f64; 3]) -> bool {
    b.min_x < u[0].max(v[0])
        && b.max_x > u[0].min(v[0])
        && b.min_y < u[1].max(v[1])
        && b.max_y > u[1].min(v[1])
        && b.min_z < u[2].max(v[2])
        && b.max_z > u[2].min(v[2])
}

/// `MathHelper.fastInverseSqrt(double)`.
fn fast_inverse_sqrt(x: f64) -> f64 {
    let d = 0.5 * x;
    let l = 6_910_469_410_427_058_090_i64 - ((x.to_bits() as i64) >> 1);
    let x = f64::from_bits(l as u64);
    x * (1.5 - d * x * x)
}

/// `Entity.getRotationVecClient` (`Vec3d.fromPolar(pitch, yaw)`, float sine table).
fn look_vector(yaw: f32, pitch: f32) -> [f64; 3] {
    const PI: f32 = std::f64::consts::PI as f32;
    let f = math::cos(-yaw * DEG_TO_RAD - PI);
    let g = math::sin(-yaw * DEG_TO_RAD - PI);
    let h = -math::cos(-pitch * DEG_TO_RAD);
    let i = math::sin(-pitch * DEG_TO_RAD);
    [f64::from(g * h), f64::from(i), f64::from(f * h)]
}

/// `World.getCollisionBoxes(entity, query)`'s block part for the player: the block boxes
/// intersecting `query` in the scan order of the move's query (one block wider on x / z without
/// the corner columns and the top layer of the edge columns; outside the world border blocks
/// collide like stone while the player is inside), with the border flag update.
fn gather<W: BlockView<State = BlockState>>(
    p: &mut PlayerState,
    w: &W,
    query: Aabb,
    out: &mut BoxList,
) {
    let border = w.world_border();
    let (x0, x1) = (floor(query.min_x) - 1, ceil(query.max_x) + 1);
    let (y0, y1) = (floor(query.min_y) - 1, ceil(query.max_y) + 1);
    let (z0, z1) = (floor(query.min_z) - 1, ceil(query.max_z) + 1);
    let was_outside = p.outside_world_border;
    let m = if was_outside { 1.0 } else { -1.0 };
    let (px, pz) = (p.pos[0], p.pos[2]);
    let inside = px > border.west() + m
        && px < border.east() - m
        && pz > border.north() + m
        && pz < border.south() - m;
    let mut visited = false;
    let mut sink = BoxSink { query, out };
    for bx in x0..x1 {
        let edge_x = bx == x0 || bx == x1 - 1;
        for bz in z0..z1 {
            let edge_z = bz == z0 || bz == z1 - 1;
            if edge_x && edge_z {
                continue;
            }
            let substitute = inside && !border.contains_block(bx, bz);
            for by in y0..y1 {
                if (edge_x || edge_z) && by == y1 - 1 {
                    continue;
                }
                visited = true;
                let s = if substitute {
                    STONE
                } else {
                    state_at(w, bx, by, bz)
                };
                add_collision_boxes(w, bx, by, bz, s, &mut sink);
            }
        }
    }
    if visited {
        if was_outside && inside {
            p.outside_world_border = false;
        } else if !was_outside && !inside {
            p.outside_world_border = true;
        }
    }
}

fn ceil(v: f64) -> i32 {
    let i = v as i32;
    if v > f64::from(i) {
        i.wrapping_add(1)
    } else {
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v1_12::{PlayerState, memory_world};

    /// A player on a stone floor at y 64 that walked `dz` towards +z, with stone at `step`.
    fn walked(dz: f64, step: Option<(i32, i32, i32)>) -> (PlayerState, crate::v1_12::MemoryWorld) {
        let mut w = memory_world();
        w.load_chunks(-1, -1, 1, 1);
        for x in -3..=3 {
            for z in -3..=6 {
                w.set_raw(x, 63, z, 1 << 4);
            }
        }
        if let Some((x, y, z)) = step {
            w.set_raw(x, y, z, 1 << 4);
        }
        let mut p = PlayerState::new([0.5, 64.0, 0.5 + dz], 0.0, 0.0);
        p.on_ground = true;
        p.input.forward = 1.0;
        (p, w)
    }

    #[test]
    fn a_one_block_step_ahead_forces_a_jump() {
        let (mut p, w) = walked(0.8, Some((0, 64, 2)));
        assert!(first_tick_auto_jump(&mut p, &w, &[], 0.0, 0.8, 0.0));
    }

    #[test]
    fn no_step_or_a_short_move_does_not() {
        let (mut p, w) = walked(0.8, None);
        assert!(!first_tick_auto_jump(&mut p, &w, &[], 0.0, 0.8, 0.0));
        // A new player's movement speed field is 0: a short move has no fallback direction.
        let (mut p, w) = walked(0.02, Some((0, 64, 1)));
        assert!(!first_tick_auto_jump(&mut p, &w, &[], 0.0, 0.02, 0.0));
    }

    #[test]
    fn a_two_block_wall_or_a_blocked_head_does_not() {
        let (mut p, mut w) = walked(0.8, Some((0, 64, 2)));
        w.set_raw(0, 65, 2, 1 << 4);
        w.set_raw(0, 66, 2, 1 << 4);
        assert!(!first_tick_auto_jump(&mut p, &w, &[], 0.0, 0.8, 0.0));
        let (mut p, mut w) = walked(0.8, Some((0, 64, 2)));
        w.set_raw(0, 66, 1, 1 << 4);
        assert!(!first_tick_auto_jump(&mut p, &w, &[], 0.0, 0.8, 0.0));
    }
}
