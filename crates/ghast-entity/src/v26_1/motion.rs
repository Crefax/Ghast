//! Modern entity movement: the `VecDeltaCodec`, rotation maths, interpolation (linear and
//! 26.3's stepped paths) and the per-entity client tick.

use super::*;

#[inline]
pub(super) fn chunk_key(x: i32, z: i32) -> u64 {
    u64::from(x as u32) | (u64::from(z as u32) << 32)
}

/// `Mth.floor(double)`: `(int) v`, minus one when that is above `v` (no libm `floor` call).
/// Below `i32::MIN` the Java `int` subtraction wraps before 26.4; 26.4's `(int) Math.floor(v)`
/// saturates.
#[inline]
pub(super) fn mth_floor(v: f64) -> i32 {
    let i = v as i32;
    if v < f64::from(i) {
        if WEIGHTS {
            i.saturating_sub(1)
        } else {
            i.wrapping_sub(1)
        }
    } else {
        i
    }
}

/// `Mth.floor` of a coordinate, then the chunk.
#[inline]
pub(super) fn chunk_of(p: [f64; 3]) -> u64 {
    chunk_key(mth_floor(p[0]) >> 4, mth_floor(p[2]) >> 4)
}

/// Java `Math.round(double)` (half up, saturating, NaN = 0), without a libm `floor` call.
#[inline]
pub(super) fn jround(x: f64) -> i64 {
    if x.is_nan() || x.abs() >= 4.5e15 {
        // Integral already (or NaN / out of range): the saturating cast is Java's result.
        return x as i64;
    }
    let t = x as i64;
    let f = if x < t as f64 { t - 1 } else { t };
    if x - f as f64 >= 0.5 { f + 1 } else { f }
}

/// The `VecDeltaCodec` base (the last absolute packet position), kept inline in the entity's
/// version-specific `traced` slot (as `f64` bits) so a move needs no second cache line for it.
#[inline]
pub(super) fn base(e: &Entity) -> [f64; 3] {
    e.traced.map(|b| f64::from_bits(b as u64))
}

#[inline]
pub(super) fn set_base(e: &mut Entity, p: [f64; 3]) {
    e.traced = p.map(|c| c.to_bits() as i64);
}

/// `VecDeltaCodec.decode`.
#[inline]
pub(super) fn decode_delta(base: [f64; 3], d: [i16; 3]) -> [f64; 3] {
    if d == [0; 3] {
        return base;
    }
    let ax = |b: f64, d: i16| {
        if d == 0 {
            b
        } else {
            jround(b * 4096.0).wrapping_add(i64::from(d)) as f64 / 4096.0
        }
    };
    [ax(base[0], d[0]), ax(base[1], d[1]), ax(base[2], d[2])]
}

/// `Float.equals` / `Double.compare == 0` (bits, NaN equal to NaN).
#[inline]
fn same_f32(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

#[inline]
fn same_f64(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// `Mth.wrapDegrees(double)`.
#[inline]
fn wrap_degrees(a: f64) -> f64 {
    let mut r = a % 360.0;
    if r >= 180.0 {
        r -= 360.0;
    }
    if r < -180.0 {
        r += 360.0;
    }
    r
}

/// `Entity.setYRot` (non-finite values are discarded).
#[inline]
pub(super) fn set_yrot(e: &mut Entity, y: f32) {
    if y.is_finite() {
        e.yaw = y;
    }
}

/// `Entity.setXRot`: `clamp(x % 360, -90, 90)`.
#[inline]
pub(super) fn set_xrot(e: &mut Entity, x: f32) {
    if x.is_finite() {
        e.pitch = (x % 360.0).clamp(-90.0, 90.0);
    }
}

#[inline]
pub(super) fn living(e: &Entity) -> bool {
    e.m.td.is_some_and(EntityTypeData::is_living)
}

/// `snapTo(pos, yRot, xRot)`.
pub(super) fn snap_to(e: &mut Entity, p: [f64; 3], y: f32, x: f32) {
    e.pos = p;
    set_yrot(e, y);
    set_xrot(e, x);
    // setOldPosAndRot: xRotO = xRot.
    e.m.pitch_o = e.pitch;
}

/// `setPos` of the types with their own box and placement (hanging entities, shulkers), after
/// the raw position was written to `e.pos` (`old`: the position before; `None` through
/// `snapTo`). Nothing for other types.
#[inline]
pub(super) fn special_set_pos(e: &mut Entity, old: Option<[f64; 3]>) {
    if let Some(k) = crate::modern_boxes::kind(e.m.td)
        && let Some(b) = crate::modern_boxes::set_pos(e, k, old)
        && FRAME_CODEC_SYNC
    {
        set_base(e, b);
    }
}

/// [`special_set_pos`] after a `snapTo` (`rot`: the rotation before it; `Painting.snapTo` only
/// sets the position).
#[inline]
pub(super) fn special_snapped(e: &mut Entity, rot: (f32, f32)) {
    if let Some(k) = crate::modern_boxes::kind(e.m.td) {
        if k == crate::modern_boxes::Kind::Painting {
            (e.yaw, e.pitch) = rot;
        }
        if let Some(b) = crate::modern_boxes::set_pos(e, k, None)
            && FRAME_CODEC_SYNC
        {
            set_base(e, b);
        }
    }
}

/// One step of a 26.3 position path: an absolute position and the ticks to reach it.
pub(super) type PathStep = ([f64; 3], i32);

/// The 26.3 stepped interpolations, by entity id (see [`crate::modern_state::Stepped`]).
type SteppedTable = Fast<i32, crate::modern_state::Stepped>;

/// Rotation equality of the interpolation handler's "same target" test: `Objects.equals` on
/// boxed floats before 26.3, `PositionAndRotation.is` (`==`) since.
#[inline]
fn same_rot(a: f32, b: f32) -> bool {
    if super::PATHS { a == b } else { same_f32(a, b) }
}

/// `Mth.rotLerp(float, float, float)`.
#[inline]
fn rot_lerp_f32(a: f32, from: f32, to: f32) -> f32 {
    from + a * wrap_f32(to - from)
}

/// `Math.max(float, float)` (NaN wins).
#[inline]
fn jmax_f32(a: f32, b: f32) -> f32 {
    if a.is_nan() || a > b { a } else { b }
}

/// `true` when entity type `td` interpolates with 26.3's `SteppedInterpolationHandler`
/// (living entities with an interpolation handler).
#[inline]
pub(super) fn stepped_type(td: Option<&EntityTypeData>) -> bool {
    super::PATHS && td.is_some_and(|t| t.is_living() && t.interpolation.is_some_and(|n| n > 0))
}

/// `Entity.moveOrInterpolateTo(position?, yRot?, xRot?)`. `path`: the steps of a 26.3 stepped
/// position path ending at `p` (empty: a linear one) and its 26.4 `startImmediately` flag.
#[inline]
pub(super) fn move_or_interpolate(
    e: &mut Entity,
    table: &mut SteppedTable,
    p: Option<[f64; 3]>,
    path: (&[PathStep], bool),
    y: Option<f32>,
    x: Option<f32>,
) {
    if stepped_type(e.m.td) {
        if WEIGHTS {
            return weighted_interpolate_to(e, table, p, path, y, x);
        }
        return stepped_interpolate_to(e, table, p, path.0, y, x);
    }
    let _ = (table, path);
    // One borrow of the boxed state for the whole update.
    let m = &mut *e.m;
    match m.td.and_then(|t| t.interpolation) {
        Some(n) => {
            let active = m.steps > 0;
            let p = p.unwrap_or(if active { m.target } else { e.pos });
            let y = y.unwrap_or(if active { m.target_rot[0] } else { e.yaw });
            let x = x.unwrap_or(if active { m.target_rot[1] } else { e.pitch });
            if n == 0 {
                m.steps = 0;
                m.set_flag(st::HAS_PREV, false);
                snap_to(e, p, y, x);
            } else if !active
                || !same_rot(m.target_rot[0], y)
                || !same_rot(m.target_rot[1], x)
                || !(0..3).all(|i| same_f64(m.target[i], p[i]))
            {
                m.steps = n;
                m.target = p;
                m.target_rot = [y, x];
                m.prev = e.pos;
                m.prev_rot = [e.pitch, e.yaw];
                m.set_flag(st::HAS_PREV, true);
            }
        }
        None => {
            if let Some(p) = p {
                let old = e.pos;
                e.pos = p;
                if m.td.is_some_and(|t| t.flags & type_flags::NO_BOX != 0) {
                    special_set_pos(e, Some(old));
                }
            }
            if let Some(y) = y {
                set_yrot(e, y % 360.0);
            }
            if let Some(x) = x {
                set_xrot(e, x % 360.0);
            }
        }
    }
}

/// 26.3 `AbstractInterpolationHandler.interpolateTo` with `SteppedInterpolationHandler`'s
/// `startInterpolating`: the path's steps join the entity's queue, each with the ticks it takes
/// (a linear path or an unchanged end: one step of the type's update interval); a turn is spread
/// over a stepped path by its tick counts. Out of line: only 26.3 living entities get here.
#[inline(never)]
fn stepped_interpolate_to(
    e: &mut Entity,
    table: &mut SteppedTable,
    p: Option<[f64; 3]>,
    path: &[PathStep],
    y: Option<f32>,
    x: Option<f32>,
) {
    let n = e.m.td.and_then(|t| t.interpolation).unwrap_or(0);
    let m = &mut *e.m;
    let active = m.steps > 0;
    let end = p.unwrap_or(if active { m.target } else { e.pos });
    let y = y.unwrap_or(if active { m.target_rot[0] } else { e.yaw });
    let x = x.unwrap_or(if active { m.target_rot[1] } else { e.pitch });
    if active
        && same_rot(m.target_rot[0], y)
        && same_rot(m.target_rot[1], x)
        && (0..3).all(|i| same_f64(m.target[i], end[i]))
    {
        return;
    }
    let q = table
        .entry(e.id)
        .or_insert_with(|| crate::modern_state::Stepped {
            speed: 1.0,
            ..Default::default()
        });
    if !active {
        // setStartingPoint.
        q.last = e.pos;
        q.last_rot = [e.yaw, e.pitch];
        q.current = 1.0;
    }
    let mut add = |pos: [f64; 3], rot: [f32; 2], ticks: i32| {
        q.queue.push_back(crate::modern_state::Step {
            pos,
            rot,
            weight: ticks as f32,
        });
        q.remaining += ticks as f32;
    };
    let same_end = (0..3).all(|i| same_f64(m.target[i], end[i]));
    if same_end || path.is_empty() {
        add(end, [y, x], i32::from(n));
    } else if m.target_rot[0] == y && m.target_rot[1] == x {
        for &(pos, ticks) in path {
            add(pos, [y, x], ticks);
        }
    } else {
        let total = path.iter().fold(0i32, |t, s| t.wrapping_add(s.1));
        let mut offset = 0i32;
        let from = m.target_rot;
        for &(pos, ticks) in path {
            offset = offset.wrapping_add(ticks);
            let a = offset as f32 / total as f32;
            let ry = rot_lerp_f32(a, from[0], y);
            let rx = from[1] + a * (x - from[1]);
            add(pos, [ry, rx], ticks);
        }
    }
    m.target = end;
    m.target_rot = [y, x];
    m.steps = 1;
    // setLastPositionAndRotation.
    m.prev = e.pos;
    m.prev_rot = [e.pitch, e.yaw];
    m.set_flag(st::HAS_PREV, true);
}

/// One 26.3 `SteppedInterpolationHandler` tick (`AbstractInterpolationHandler.interpolate`):
/// an entity with an empty queue drops its entry (`cancel`); otherwise the queue follows moves
/// made since the last step, the entity moves along the current step, and the pace adapts to
/// the ticks still queued.
#[inline(never)]
fn stepped_tick(
    e: &mut Entity,
    table: &mut SteppedTable,
    no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool,
) {
    let Some(q) = table.get_mut(&e.id) else {
        return;
    };
    if q.queue.is_empty() {
        table.remove(&e.id);
        e.m.steps = 0;
        return;
    }
    let n = e.m.td.and_then(|t| t.interpolation).unwrap_or(1);
    adjust_from_deltas(e, q, no_collision);
    // doInterpolate: getNewPositionAndRotation.
    let (pos, rot) = loop {
        let Some(s) = q.queue.front().copied() else {
            break (e.m.target, e.m.target_rot);
        };
        let offset = s.weight;
        if q.current < offset {
            let a = q.current / offset;
            let lerp = |from: f64, to: f64| from + f64::from(a) * (to - from);
            break (
                [
                    lerp(q.last[0], s.pos[0]),
                    lerp(q.last[1], s.pos[1]),
                    lerp(q.last[2], s.pos[2]),
                ],
                [
                    rot_lerp_f32(a, q.last_rot[0], s.rot[0]),
                    q.last_rot[1] + a * (s.rot[1] - q.last_rot[1]),
                ],
            );
        }
        q.current -= offset;
        q.last = s.pos;
        q.last_rot = s.rot;
        q.queue.pop_front();
    };
    e.pos = pos;
    set_yrot(e, rot[0] % 360.0);
    set_xrot(e, rot[1] % 360.0);
    // advance(getRelativeTickSpeed() = 1 at 20 ticks per second).
    let steps = f32::from(n);
    let target_speed = jmax_f32(q.remaining / steps, 1.0);
    q.speed += (1.0 / steps) * (target_speed - q.speed);
    let mut ticks = 1.0_f32;
    if ticks * q.speed < q.remaining {
        ticks *= q.speed;
    } else {
        ticks = q.remaining;
        q.speed = 1.0;
    }
    q.current += ticks;
    q.remaining -= ticks;
    e.m.steps = u8::from(!q.queue.is_empty());
    e.m.prev = e.pos;
    e.m.prev_rot = [e.pitch, e.yaw];
    e.m.set_flag(st::HAS_PREV, true);
}

/// `AbstractInterpolationHandler.adjustInterpolationTargetFromDeltas` of a stepped handler:
/// a move or turn of the entity since the last interpolation step (a push, a vehicle) shifts
/// the target, every queued step and the current step's start alike (the move only when the
/// entity's box fits at the shifted target).
fn adjust_from_deltas(
    e: &mut Entity,
    q: &mut crate::modern_state::Stepped,
    no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool,
) {
    let d = [
        e.pos[0] - e.m.prev[0],
        e.pos[1] - e.m.prev[1],
        e.pos[2] - e.m.prev[2],
    ];
    if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > f64::from(1.0e-5_f32) {
        let t = e.m.target;
        let moved = [t[0] + d[0], t[1] + d[1], t[2] + d[2]];
        let bb = dimensions(e).map(|dm| {
            let b = dm.bounding_box(moved[0], moved[1], moved[2]);
            [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]
        });
        if bb.is_none_or(|bb| no_collision(&*e, bb)) {
            let add = |p: &mut [f64; 3]| {
                for i in 0..3 {
                    p[i] += d[i];
                }
            };
            add(&mut e.m.target);
            for s in &mut q.queue {
                add(&mut s.pos);
            }
            add(&mut q.last);
        }
    }
    let dy = e.yaw - e.m.prev_rot[1];
    let dx = e.pitch - e.m.prev_rot[0];
    let turn = |r: &mut [f32; 2]| {
        r[0] += dy;
        r[1] += dx;
    };
    turn(&mut e.m.target_rot);
    for s in &mut q.queue {
        turn(&mut s.rot);
    }
    turn(&mut q.last_rot);
}

/// The update interval of a player (`EntityType.PLAYER`'s `updateInterval(2)`): the weight of a
/// linear step of a 26.4 player, whose handler interpolates over 3 steps
/// (`Player.createInterpolationHandler`: `SteppedInterpolationHandler.create(this, 3)`). Every
/// other living type's handler takes its update interval for both.
const PLAYER_UPDATE_INTERVAL: u8 = 2;

/// 26.4 `AbstractInterpolationHandler.interpolateTo` with `SteppedInterpolationHandler`'s
/// `startInterpolating`: a stepped path with `startImmediately` cancels the interpolation in
/// progress; the path's steps join the queue, each weighing its tick count (a linear path or an
/// unchanged end: one step weighing the type's update interval; a turn is spread over a stepped
/// path by its tick counts); `remainingTicks` restarts at the handler's steps. Out of line:
/// only 26.4 living entities get here.
#[inline(never)]
fn weighted_interpolate_to(
    e: &mut Entity,
    table: &mut SteppedTable,
    p: Option<[f64; 3]>,
    (path, now): (&[PathStep], bool),
    y: Option<f32>,
    x: Option<f32>,
) {
    let n = e.m.td.and_then(|t| t.interpolation).unwrap_or(0);
    let weight = f32::from(if e.is_player() {
        PLAYER_UPDATE_INTERVAL
    } else {
        n
    });
    let m = &mut *e.m;
    let active = m.steps > 0;
    let end = p.unwrap_or(if active { m.target } else { e.pos });
    let y = y.unwrap_or(if active { m.target_rot[0] } else { e.yaw });
    let x = x.unwrap_or(if active { m.target_rot[1] } else { e.pitch });
    if active
        && same_rot(m.target_rot[0], y)
        && same_rot(m.target_rot[1], x)
        && (0..3).all(|i| same_f64(m.target[i], end[i]))
    {
        return;
    }
    let q = table.entry(e.id).or_default();
    if now {
        // cancel.
        q.queue.clear();
        q.remaining = 0.0;
        q.total = 0.0;
    }
    if q.remaining <= 0.0 {
        // setStartingPoint (`hasActiveInterpolation`: `remainingTicks > 0`).
        q.last = e.pos;
        q.last_rot = [e.yaw, e.pitch];
    }
    let mut add = |pos: [f64; 3], rot: [f32; 2], weight: f32| {
        q.queue
            .push_back(crate::modern_state::Step { pos, rot, weight });
        q.total += weight;
    };
    let same_end = (0..3).all(|i| same_f64(m.target[i], end[i]));
    if same_end || path.is_empty() {
        add(end, [y, x], weight);
    } else if m.target_rot[0] == y && m.target_rot[1] == x {
        for &(pos, ticks) in path {
            add(pos, [y, x], ticks as f32);
        }
    } else {
        let total = path.iter().fold(0i32, |t, s| t.wrapping_add(s.1));
        let mut offset = 0i32;
        let from = m.target_rot;
        for &(pos, ticks) in path {
            offset = offset.wrapping_add(ticks);
            let a = offset as f32 / total as f32;
            let ry = rot_lerp_f32(a, from[0], y);
            let rx = from[1] + a * (x - from[1]);
            add(pos, [ry, rx], ticks as f32);
        }
    }
    m.target = end;
    m.target_rot = [y, x];
    q.remaining = f32::from(n);
    m.steps = u8::from(q.remaining > 0.0);
    // setLastPositionAndRotation.
    m.prev = e.pos;
    m.prev_rot = [e.pitch, e.yaw];
    m.set_flag(st::HAS_PREV, true);
}

/// One 26.4 `SteppedInterpolationHandler` tick (`AbstractInterpolationHandler.interpolate`):
/// without ticks left the entry goes (`cancel`); otherwise the queue follows moves made since
/// the last step, then `advance(1)` moves the current point by `totalWeight / remainingTicks`
/// worth of weight along the queue (whole steps it passes are dropped; a step it stops in
/// keeps the rest of its weight) and the entity takes that point. A queue that runs out resets
/// the handler.
#[inline(never)]
fn weighted_tick(
    e: &mut Entity,
    table: &mut SteppedTable,
    no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool,
) {
    let Some(q) = table.get_mut(&e.id) else {
        return;
    };
    if q.remaining <= 0.0 {
        table.remove(&e.id);
        e.m.steps = 0;
        return;
    }
    adjust_from_deltas(e, q, no_collision);
    // advance(getRelativeTickSpeed() = 1 at 20 ticks per second).
    let ticks = 1.0_f32;
    let mut by = ticks * q.total / q.remaining;
    q.total -= by;
    q.remaining -= ticks;
    let mut inside = false;
    while let Some(s) = q.queue.front_mut() {
        let w = s.weight;
        if by < w {
            let a = by / w;
            if a > 0.0 {
                let a64 = f64::from(a);
                for i in 0..3 {
                    q.last[i] += a64 * (s.pos[i] - q.last[i]);
                }
                q.last_rot = [
                    rot_lerp_f32(a, q.last_rot[0], s.rot[0]),
                    q.last_rot[1] + a * (s.rot[1] - q.last_rot[1]),
                ];
            }
            s.weight -= by;
            inside = true;
            break;
        }
        by -= w;
        q.last = s.pos;
        q.last_rot = s.rot;
        q.queue.pop_front();
    }
    if !inside {
        // reset.
        q.queue.clear();
        q.remaining = 0.0;
        q.total = 0.0;
    }
    // doInterpolate: setPos / setRot of the current point.
    e.pos = q.last;
    set_yrot(e, q.last_rot[0] % 360.0);
    set_xrot(e, q.last_rot[1] % 360.0);
    e.m.steps = u8::from(q.remaining > 0.0);
    e.m.prev = e.pos;
    e.m.prev_rot = [e.pitch, e.yaw];
    e.m.set_flag(st::HAS_PREV, true);
}

/// `EntityAttachments.transformPoint`: `point.yRot(-yRot * DEG_TO_RAD)` with the `Mth` table.
fn turn(p: [f64; 3], yaw: f32) -> [f64; 3] {
    let a = f64::from(-yaw * (std::f64::consts::PI / 180.0) as f32);
    // 26.4 rounds the table index (`Mth.sin` / `Mth.cos`).
    let (c, s) = if WEIGHTS {
        (
            crate::modern_boxes::mth_cos_264(a),
            crate::modern_boxes::mth_sin_264(a),
        )
    } else {
        (
            crate::modern_boxes::mth_cos(a),
            crate::modern_boxes::mth_sin(a),
        )
    };
    let (c, s) = (f64::from(c), f64::from(s));
    [p[0] * c + p[2] * s, p[1], p[2] * c - p[0] * s]
}

/// `Entity.positionRider`: where vehicle `v` puts its passenger `p` (index `i` in its list):
/// `getPassengerRidingPosition(p) - p.getVehicleAttachmentPoint(v)`, with the attachment points
/// of the jar ([`Attach`]; an entity without them: the vehicle's height and the passenger's
/// feet, the fallbacks). Cube mobs (slime, magma cube, sulfur cube) override the vehicle's point
/// (`getPassengerAttachmentPoint`: `height - 0.015625 * size * scale`, not turned), and so do
/// camels (`clock`: their sit / stand animation, see [`camel_seat`]), boats and rafts (see
/// [`boat_seat`]) and minecarts (villagers and wandering traders sit on the minecart's origin).
/// Horses (stand animation), llamas and striders override it too and are not modelled yet.
pub(super) fn seat(v: &Entity, i: usize, p: &Entity, clock: PoseClock) -> [f64; 3] {
    let a = match v.m.td {
        Some(t) if t.size_meta.is_some() => cube_seat(v),
        Some(t) if is_camel(t) => camel_seat(v, i, p, clock),
        Some(t) if boat_kind(t).is_some() => boat_seat(v, i, p),
        // AbstractMinecart.getPassengerAttachmentPoint: LOWERED_PASSENGER_ATTACHMENT.
        Some(t)
            if t.name.ends_with("minecart")
                && p.m
                    .td
                    .is_some_and(|q| matches!(q.name, "villager" | "wandering_trader")) =>
        {
            [0.0; 3]
        }
        _ => turn(
            Attach::of(v).map_or_else(
                || [0.0, dimensions(v).map_or(0.0, |d| f64::from(d.height)), 0.0],
                |a| a.passenger(i),
            ),
            v.yaw,
        ),
    };
    let o = turn(Attach::of(p).map_or([0.0; 3], |a| a.vehicle()), p.yaw);
    [
        v.pos[0] + a[0] - o[0],
        v.pos[1] + a[1] - o[1],
        v.pos[2] + a[2] - o[2],
    ]
}

/// The passenger point of a cube mob vehicle (`AbstractCubeMob` / 26.1 `Slime`
/// `.getPassengerAttachmentPoint`): `(0, height - 0.015625 * size * scale, 0)` with the
/// dimensions of its pose (`getDimensions(getPose())`) and the scale attribute (no age scale).
fn cube_seat(v: &Entity) -> [f64; 3] {
    let h = compute_dims(v).map_or(0.0, |d| f64::from(d.height));
    let size = f64::from(v.m.slime_size);
    [0.0, h - 0.015625 * size * f64::from(v.m.scale), 0.0]
}

/// A boat or raft type (`AbstractBoat`): whether it is a raft (`Raft` / `ChestRaft` ride at
/// `height * 0.8888889`, `Boat` / `ChestBoat` at `height / 3`) and whether it has a chest
/// (`AbstractChestBoat`: a single passenger sits 0.15 ahead, one passenger at most).
#[inline]
pub(super) fn boat_kind(t: &EntityTypeData) -> Option<(bool, bool)> {
    let n = t.name;
    if n.ends_with("_chest_raft") {
        Some((true, true))
    } else if n.ends_with("_raft") {
        Some((true, false))
    } else if n.ends_with("_chest_boat") {
        Some((false, true))
    } else if n.ends_with("_boat") {
        Some((false, false))
    } else {
        None
    }
}

/// The passenger point of a boat or raft (`AbstractBoat.getPassengerAttachmentPoint`):
/// `(0, rideHeight, offset)` turned by the boat's yaw. The offset is the single passenger's (0,
/// 0.15 with a chest); with more than one passenger the first sits 0.2 ahead and the others 0.6
/// behind, an animal 0.2 further ahead.
#[cold]
#[inline(never)]
fn boat_seat(v: &Entity, i: usize, p: &Entity) -> [f64; 3] {
    let (raft, chest) = v.m.td.and_then(boat_kind).unwrap_or_default();
    let h = compute_dims(v).map_or(0.0, |d| d.height);
    let ride = f64::from(if raft { h * 0.888_888_9_f32 } else { h / 3.0 });
    let mut offset = if chest { 0.15_f32 } else { 0.0 };
    if v.passengers().len() > 1 {
        offset = if i == 0 { 0.2 } else { -0.6 };
        if p.m.td.is_some_and(is_animal) {
            offset += 0.2;
        }
    }
    turn([0.0, ride, f64::from(offset)], v.yaw)
}

/// The turn a boat or raft gives its passenger `p` after seating it (`AbstractBoat.positionRider`
/// for a passenger the client does not move itself and not of `#can_turn_in_boats`). An animal
/// in a full boat sits sideways (+90 degrees for an even id, +270 for an odd one).
/// - 26.3 on (`clampRotation` after the boat's `deltaRotation` turn, which only the moving
///   client applies): the body faces the boat (or sideways); a mob also faces that way and its
///   head stays within its `getMaxHeadYRot` (`Mob.clampHeadRotationToBody`), any other entity
///   keeps its yaw within 105 degrees of the body.
/// - 26.1 / 26.2: yaw and head turn by the boat's `deltaRotation` (0 on a copy the client does
///   not steer, but still added); `clampRotation` faces the body to the boat, keeps the yaw
///   within 105 degrees of the boat's and the head on the yaw; then the sideways animal turns
///   body and head.
///
/// `boat`: the vehicle's type, yaw and passenger count.
#[cold]
#[inline(never)]
pub(super) fn boat_turn(boat: (&EntityTypeData, f32, usize), p: &mut Entity) {
    let (vt, yaw, riders) = boat;
    let Some(pt) = p.m.td else {
        return;
    };
    let Some((_, chest)) = boat_kind(vt) else {
        return;
    };
    if pt.name == "breeze" {
        return;
    }
    let max_passengers = if chest { 1 } else { 2 };
    let sideways = (is_animal(pt) && riders == max_passengers).then_some(if p.id % 2 == 0 {
        90.0_f32
    } else {
        270.0
    });
    if !BOAT_CLAMP_TO_BODY {
        // deltaRotation: 0 here, but the addition turns -0.0 into 0.0.
        let delta_rotation = 0.0_f32;
        set_yrot(p, p.yaw + delta_rotation);
        set_head_rot(p, p.head_yaw + delta_rotation);
        // clampRotation.
        set_body_rot(p, yaw);
        let delta = wrap_f32(p.yaw - yaw);
        let target = jclamp(delta, -105.0, 105.0);
        set_yrot(p, p.yaw + target - delta);
        set_head_rot(p, p.yaw);
        if let Some(off) = sideways {
            set_body_rot(p, p.m.body_yaw + off);
            set_head_rot(p, p.head_yaw + off);
        }
        return;
    }
    let body = sideways.map_or(yaw, |off| yaw + off);
    set_body_rot(p, body);
    if pt.flags & type_flags::MOB != 0 {
        set_yrot(p, body);
        // Mob.clampHeadRotationToBody.
        let max = f32::from(pt.max_head_y_rot);
        let head = p.head_yaw;
        let delta = wrap_f32(p.m.body_yaw - head);
        let target = jclamp(wrap_f32(p.m.body_yaw - head), -max, max);
        set_head_rot(p, head + delta - target);
    } else {
        let delta = wrap_f32(p.yaw - body);
        let target = jclamp(delta, -105.0, 105.0);
        set_yrot(p, p.yaw + target - delta);
    }
}

/// `setYBodyRot` with its overrides: nothing for an entity that is not living, an armor stand
/// snaps its head instead ([`ARMOR_STAND_SNAP`]: its body too), silverfish and endermites turn
/// their yaw too.
#[inline]
pub(super) fn set_body_rot(e: &mut Entity, b: f32) {
    if !e.living {
        return;
    }
    match e.m.td.map(|t| t.name) {
        Some("armor_stand") => armor_stand_snap(e, b),
        Some("silverfish" | "endermite") => {
            set_yrot(e, b);
            e.m.body_yaw = b;
        }
        _ => e.m.body_yaw = b,
    }
}

/// `setYHeadRot` with its overrides: nothing for an entity that is not living, an armor stand
/// snaps as for [`set_body_rot`], a goat keeps its head within its `getMaxHeadYRot` of the body.
#[inline]
pub(super) fn set_head_rot(e: &mut Entity, h: f32) {
    if !e.living {
        return;
    }
    match e.m.td {
        Some(t) if t.name == "armor_stand" => armor_stand_snap(e, h),
        Some(t) if t.name == "goat" => {
            let max = f32::from(t.max_head_y_rot);
            // Mth.degreesDifference(yBodyRot, h).
            let d = jclamp(wrap_f32(h - e.m.body_yaw), -max, max);
            e.head_yaw = e.m.body_yaw + d;
        }
        _ => e.head_yaw = h,
    }
}

/// An armor stand's `setYBodyRot` / `setYHeadRot`: the head (and its previous value) becomes
/// `r`; from 26.4 on (`snapToYRot`) the body too.
fn armor_stand_snap(e: &mut Entity, r: f32) {
    e.head_yaw = r;
    e.m.head_o = r;
    if ARMOR_STAND_SNAP {
        e.m.body_yaw = r;
    }
}

/// What a camel's seat reads besides the entities: the level's game time and the camel's
/// `Camel.LAST_POSE_CHANGE_TICK` (negative: sitting; its absolute value is the game time of the
/// last pose change).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct PoseClock {
    pub(super) game_time: i64,
    pub(super) last_change: i64,
}

/// `instanceof Camel` (camels and camel husks).
#[inline]
pub(super) fn is_camel(t: &EntityTypeData) -> bool {
    matches!(t.name, "camel" | "camel_husk")
}

/// `instanceof Animal` in 26.1 – 26.4 (the same 35 types in every version): a second camel
/// passenger that is an animal sits 0.2 further ahead.
fn is_animal(t: &EntityTypeData) -> bool {
    matches!(
        t.name,
        "armadillo"
            | "axolotl"
            | "bee"
            | "camel"
            | "camel_husk"
            | "cat"
            | "chicken"
            | "cow"
            | "donkey"
            | "fox"
            | "frog"
            | "goat"
            | "happy_ghast"
            | "hoglin"
            | "horse"
            | "llama"
            | "mooshroom"
            | "mule"
            | "nautilus"
            | "ocelot"
            | "panda"
            | "parrot"
            | "pig"
            | "polar_bear"
            | "rabbit"
            | "sheep"
            | "skeleton_horse"
            | "sniffer"
            | "strider"
            | "trader_llama"
            | "turtle"
            | "wolf"
            | "zombie_horse"
            | "zombie_nautilus"
    )
}

/// The passenger point of a camel (`Camel.getPassengerAttachmentPoint`): the height of its body
/// anchor (`getBodyAnchorAnimationYOffset` at partial tick 0, which follows the sit-down /
/// stand-up animation by the time since the last pose change), 0.5 ahead along its yaw, or with
/// more than one passenger the second one 0.7 behind (an animal 0.2 further ahead), times the
/// scale (scale attribute × age scale: 0.6 for a baby camel, camel husks are never babies). The
/// anchor starts at the height minus `0.375 * scale` in 26.1, minus a fixed 0.375 (a baby:
/// 0.09375) from 26.2 on.
#[cold]
#[inline(never)]
fn camel_seat(v: &Entity, i: usize, p: &Entity, clock: PoseClock) -> [f64; 3] {
    let baby = v.m.flag(st::BABY) && v.m.td.is_some_and(|t| t.name == "camel");
    let scale = v.m.scale * if baby { 0.6_f32 } else { 1.0 };
    let height = compute_dims(v).map_or(0.0, |d| d.height);
    let driver = i == 0;
    // getBodyAnchorAnimationYOffset(driver, 0, dimensions, scale).
    let mut y = if CAMEL_AGE_SIT_OFFSET {
        f64::from(height) - if baby { 0.09375 } else { 0.375 }
    } else {
        f64::from(height - 0.375 * scale)
    };
    let sit_diff = scale * 1.43;
    let drop = sit_diff - scale * 0.2;
    let bottom = sit_diff - drop;
    let sitting = clock.last_change < 0;
    // getPoseTime: gameTime - |LAST_POSE_CHANGE_TICK| (Java long arithmetic).
    let pose_time = clock
        .game_time
        .wrapping_sub(clock.last_change.wrapping_abs());
    let duration: i32 = if sitting { 40 } else { 52 };
    let moving = pose_time < i64::from(duration);
    if moving {
        let (half, flex_off): (i32, f32) = if sitting {
            (28, if driver { 0.5 } else { 0.1 })
        } else if driver {
            (24, 0.6)
        } else {
            (32, 0.35)
        };
        let t = jclamp(pose_time as f32, 0.0, duration as f32);
        let first = t < half as f32;
        let part = if first {
            t / half as f32
        } else {
            (t - half as f32) / (duration - half) as f32
        };
        let flex = sit_diff - flex_off * drop;
        let (a, b) = match (sitting, first) {
            (true, true) => (sit_diff, flex),
            (true, false) => (flex, bottom),
            (false, true) => (bottom - sit_diff, bottom - flex),
            (false, false) => (bottom - flex, 0.0),
        };
        // Mth.lerp(float).
        y += f64::from(a + part * (b - a));
    }
    if sitting && !moving {
        y += f64::from(bottom);
    }
    let mut offset = 0.5_f32;
    if v.passengers().len() > 1 {
        if !driver {
            offset = -0.7;
        }
        if p.m.td.is_some_and(is_animal) {
            offset += 0.2;
        }
    }
    turn([0.0, f64::from(y as f32), f64::from(offset * scale)], v.yaw)
}

/// `Camel.refuseToMove`: sitting, or in a pose change (`getPoseTime` below 40 ticks after sitting
/// down, 52 after standing up).
fn camel_refuses(clock: PoseClock) -> bool {
    let sitting = clock.last_change < 0;
    let pose_time = clock
        .game_time
        .wrapping_sub(clock.last_change.wrapping_abs());
    sitting || pose_time < 52
}

/// A camel's turn in its client tick: `Mob.tickHeadTurn` through `CamelBodyRotationControl`
/// (the default `BodyRotationControl.clientTick` unless the camel refuses to move), then in
/// `Camel.tick` `clampHeadRotationToBody` while it refuses to move (the head at most
/// `getMaxHeadYRot` = 30 degrees from the body).
/// Returns `true` when the camel refuses to move: its head is clamped after the living tick
/// ([`camel_clamp_head`]).
#[cold]
#[inline(never)]
fn camel_turn(e: &mut Entity, old: [f64; 3], carrying_mob: bool, clock: PoseClock) -> bool {
    let max = 30.0_f32;
    let m = &mut e.m;
    if camel_refuses(clock) {
        return true;
    }
    let (xd, zd) = (e.pos[0] - old[0], e.pos[2] - old[2]);
    if xd * xd + zd * zd > f64::from(2.500_000_3e-7_f32) {
        m.body_yaw = e.yaw;
        e.head_yaw = rotate_if_necessary(e.head_yaw, m.body_yaw, max);
        m.last_stable_head = e.head_yaw;
        m.head_stable_time = 0;
    } else if !carrying_mob {
        if (e.head_yaw - m.last_stable_head).abs() > 15.0 {
            m.head_stable_time = 0;
            m.last_stable_head = e.head_yaw;
            m.body_yaw = rotate_if_necessary(m.body_yaw, e.head_yaw, max);
        } else {
            m.head_stable_time = m.head_stable_time.saturating_add(1).min(30);
            if m.head_stable_time > 10 {
                let since = m.head_stable_time - 10;
                let frac = (since as f32 / 10.0).clamp(0.0, 1.0);
                m.body_yaw = rotate_if_necessary(m.body_yaw, e.head_yaw, max * (1.0 - frac));
            }
        }
    }
    false
}

/// `Mob.clampHeadRotationToBody` with a camel's `getMaxHeadYRot` (30).
#[cold]
#[inline(never)]
fn camel_clamp_head(e: &mut Entity) {
    let max = 30.0_f32;
    let head = e.head_yaw;
    let delta = wrap_f32(e.m.body_yaw - head);
    let target = jclamp(wrap_f32(e.m.body_yaw - head), -max, max);
    e.head_yaw = head + delta - target;
}

/// One side of `LivingEntity.tick`'s range checks: `o` moved by whole turns to within
/// `[-180, 180)` degrees below `now` (bounded: vanilla's loops never end on huge angles).
#[inline]
fn near(now: f32, mut o: f32) -> f32 {
    let mut n = 0;
    while now - o < -180.0 && n < 64 {
        o -= 360.0;
        n += 1;
    }
    while now - o >= 180.0 && n < 64 {
        o += 360.0;
        n += 1;
    }
    o
}

/// `Chicken.positionRider` / `AbstractHorse.positionRider` (camels and llamas too): a living
/// passenger's body turns with the vehicle's (`yBodyRot` copied after the seat).
pub(super) fn copies_body(v: &Entity) -> bool {
    v.m.td.is_some_and(|t| t.name == "chicken") || horse(v)
}

/// `instanceof AbstractHorse` (horses, donkeys, mules, llamas, camels).
pub(super) fn horse(v: &Entity) -> bool {
    v.m.td.is_some_and(|t| {
        matches!(
            t.name,
            "horse"
                | "donkey"
                | "mule"
                | "skeleton_horse"
                | "zombie_horse"
                | "llama"
                | "trader_llama"
                | "camel"
                | "camel_husk"
        )
    })
}

/// The view rotation of `v` at the frame start (`LivingEntity.getViewYRot(0)` =
/// `Mth.rotLerp(0, yHeadRotO, yHeadRot)`, `getViewXRot(0)` = `Mth.lerp(0, xRotO, xRot)`).
pub(super) fn view_at_frame_start(v: &Entity) -> (f32, f32) {
    let (ho, po) = (v.m.head_o, v.m.pitch_o);
    (
        ho + 0.0 * wrap_f32(v.head_yaw - ho),
        po + 0.0 * (v.pitch - po),
    )
}

/// `AbstractHorse.addPassenger`: the new passenger `p` snaps to the vehicle's view rotation of
/// the frame start (`absSnapRotationTo(getViewYRot(0), getViewXRot(0))`: its head yaw and pitch
/// at the start of its last tick, see [`view_at_frame_start`]).
#[cold]
#[inline(never)]
pub(super) fn snap_to_vehicle(p: &mut Entity, head: f32, pitch: f32) {
    set_yrot(p, head % 360.0);
    set_xrot(p, jclamp(pitch, -90.0, 90.0) % 360.0);
    // xRotO = xRot.
    p.m.pitch_o = p.pitch;
}

/// `true` when the bot (`me`) steers `e` (a boat whose first passenger is the bot, or the mount
/// the client said it steers, `steered`).
#[inline]
pub(super) fn controlled(me: Option<i32>, steered: Option<i32>, e: &Entity) -> bool {
    // The mount the client says it steers (it may not know the passengers yet).
    if steered == Some(e.id) {
        return true;
    }
    // Entities without links (nearly all) leave at the first test.
    let Some(l) = &e.links else {
        return false;
    };
    me.is_some()
        && l.passengers.first().copied() == me
        && e.m
            .td
            .is_some_and(|t| t.name.ends_with("_boat") || t.name.ends_with("_raft"))
}

/// `eid` is tracked and of a [`Config::kept_types`] type (its equipment and effects are kept
/// with those groups off).
pub(super) fn kept(s: &Entities, eid: i32) -> bool {
    !s.config.kept_types.is_empty()
        && s.map.get(&eid).is_some_and(
            |e| matches!(e.ty, EntityType::Registry(t) if s.config.kept_types.contains(&t)),
        )
}

/// `Mth.wrapDegrees(float)`.
#[inline]
fn wrap_f32(a: f32) -> f32 {
    let mut r = a % 360.0;
    if r >= 180.0 {
        r -= 360.0;
    }
    if r < -180.0 {
        r += 360.0;
    }
    r
}

/// `Mth.clamp(float)`: `v < min ? min : Math.min(v, max)`.
#[inline]
pub(super) fn jclamp(v: f32, min: f32, max: f32) -> f32 {
    if v < min {
        min
    } else if v.is_nan() {
        v
    } else if v == 0.0 && max == 0.0 {
        if v.is_sign_negative() || max.is_sign_negative() {
            -0.0
        } else {
            0.0
        }
    } else if v <= max {
        v
    } else {
        max
    }
}

/// `Mth.rotateIfNecessary`.
#[inline]
fn rotate_if_necessary(base: f32, target: f32, max: f32) -> f32 {
    target - jclamp(wrap_f32(target - base), -max, max)
}

/// One `ClientLevel.tickNonPassenger` of a 26.1 entity, as far as it changes tracked state:
/// dirty attributes (`baseTick`), the interpolation and head-rotation steps (`aiStep`), the mob
/// body / head turn (`tickHeadTurn`: `BodyRotationControl.clientTick`).
/// The store's side tables a tick reads: stepped paths, sleeping positions, client motions.
/// The camels' pose-change ticks and the game time (camels' turn while sitting or changing pose).
type TickSide<'a> = (
    &'a mut SteppedTable,
    &'a mut Fast<i32, [i32; 3]>,
    &'a mut Fast<i32, [f64; 3]>,
    (&'a Fast<i32, i64>, i64),
);

pub(super) fn tick_entity(
    e: &mut Entity,
    (table, sleeping, motions, camels): TickSide<'_>,
    sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    carrying_mob: bool,
    no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool,
) {
    let old = e.pos;
    // LivingEntity.baseTick: yHeadRotO = yHeadRot, xRotO = xRot.
    e.m.head_o = e.head_yaw;
    e.m.pitch_o = e.pitch;
    let was_interpolating = e.m.steps > 0;
    // 26.3 living entities: an entry outlives its queue by one tick (vanilla's `cancel`).
    let queued = super::PATHS && !table.is_empty() && table.contains_key(&e.id);
    if queued {
        if WEIGHTS {
            weighted_tick(e, table, no_collision);
        } else {
            stepped_tick(e, table, no_collision);
        }
    } else if e.m.steps > 0 {
        step(e, no_collision);
    }
    if super::PATHS && !e.m.flag(st::TICKED) {
        e.m.set_flag(st::TICKED, true);
        if !sleeping.is_empty()
            && let Some(bed) = sleeping.remove(&e.id)
            && e.m.flag(st::SLEEPING)
            && sleep_height(bed).is_none()
        {
            wake_up(e);
        }
    }
    // LivingEntity.aiStep: the client copy's own motion slows down on a tick without an
    // interpolation (26.1 / 26.2: one active before the step; 26.3 steps it in commonTick and
    // asks after) and is cut under 0.003 per axis.
    // An unridden boat's client tick (AbstractBoat.tick, not authoritative): no motion left.
    if !motions.is_empty()
        && e.m
            .td
            .is_some_and(|t| t.name.ends_with("_boat") || t.name.ends_with("_raft"))
    {
        motions.remove(&e.id);
    }
    let moving = !motions.is_empty()
        && motion_step(
            e.id,
            motions,
            if super::PATHS {
                e.m.steps > 0
            } else {
                was_interpolating
            },
        );
    if e.m.head_steps > 0 {
        let a = 1.0 / f64::from(e.m.head_steps);
        let from = f64::from(e.head_yaw);
        e.head_yaw = (from + a * wrap_degrees(f64::from(e.m.head_target) - from)) as f32;
        e.m.head_steps -= 1;
    }
    let Some(t) = e.m.td else {
        e.m.set_flag(st::SETTLED, true);
        return;
    };
    let mut settled = e.m.steps == 0
        && !moving
        && e.m.head_steps == 0
        && !(t.id == data::ITEM && e.m.item_count <= 0)
        && !(queued && table.contains_key(&e.id));
    let mut clamp_camel = false;
    if t.flags & (type_flags::MOB | type_flags::DEFAULT_BODY)
        == (type_flags::MOB | type_flags::DEFAULT_BODY)
    {
        let max = f32::from(t.max_head_y_rot);
        let (xd, zd) = (e.pos[0] - old[0], e.pos[2] - old[2]);
        let m = &mut e.m;
        if xd * xd + zd * zd > f64::from(2.500_000_3e-7_f32) {
            m.body_yaw = e.yaw;
            e.head_yaw = rotate_if_necessary(e.head_yaw, m.body_yaw, max);
            m.last_stable_head = e.head_yaw;
            m.head_stable_time = 0;
            settled = false;
        } else if carrying_mob {
            // Idle turning resumes once the mob passenger is gone: keep ticking.
            settled = false;
        } else {
            if (e.head_yaw - m.last_stable_head).abs() > 15.0 {
                m.head_stable_time = 0;
                m.last_stable_head = e.head_yaw;
                m.body_yaw = rotate_if_necessary(m.body_yaw, e.head_yaw, max);
                settled = false;
            } else {
                m.head_stable_time = m.head_stable_time.saturating_add(1).min(30);
                if m.head_stable_time > 10 {
                    let since = m.head_stable_time - 10;
                    let frac = (since as f32 / 10.0).clamp(0.0, 1.0);
                    let angle = max * (1.0 - frac);
                    m.body_yaw = rotate_if_necessary(m.body_yaw, e.head_yaw, angle);
                }
                settled &= m.head_stable_time >= 20 && m.body_yaw.to_bits() == e.head_yaw.to_bits();
            }
        }
    } else if t.flags_meta.is_some() {
        // ArmorStand.tickHeadTurn: the body follows yRot.
        e.m.body_yaw = e.yaw;
    } else if t.flags & type_flags::MOB != 0 && is_camel(t) {
        let clock = PoseClock {
            game_time: camels.1,
            last_change: camels.0.get(&e.id).copied().unwrap_or(0),
        };
        clamp_camel = camel_turn(e, old, carrying_mob, clock);
        // The pose animation runs on the game time: keep ticking.
        settled = false;
    }
    // LivingEntity.tick's range checks: yHeadRotO / xRotO within 180 degrees of the values now.
    if e.living {
        e.m.head_o = near(e.head_yaw, e.m.head_o);
        e.m.pitch_o = near(e.pitch, e.m.pitch_o);
    }
    let sleeping = if t.name == "fox" {
        e.m.fox_flags & 0x20 != 0
    } else {
        e.m.flag(st::SLEEPING)
    };
    if sleeping {
        set_xrot(e, 0.0);
    }
    if clamp_camel {
        // Camel.tick, after LivingEntity.tick: the head stays near the body.
        camel_clamp_head(e);
    }
    // refreshDirtyAttributes, at the end of LivingEntity.tick.
    let rescaled = e.m.flag(st::SCALE_DIRTY);
    if rescaled {
        e.m.set_flag(st::SCALE_DIRTY, false);
        {
            let d = compute_dims(e);
            e.m.set_dims(d);
        }
    }
    // Shulkers: the box follows the rescale and the lid's client-side opening.
    if t.flags & type_flags::NO_BOX != 0
        && let Some(k) = crate::modern_boxes::kind(Some(t))
    {
        if k == crate::modern_boxes::Kind::Shulker {
            crate::modern_boxes::shulker_note_box_scale(e);
        }
        if rescaled {
            crate::modern_boxes::rescaled(e, k);
            // One more tick, so the next one notes the new box scale.
            settled = false;
        }
        if k == crate::modern_boxes::Kind::Shulker && crate::modern_boxes::shulker_tick(e) {
            settled = false;
        }
    }
    if settled {
        // The ticks it now skips would each start with yHeadRotO / xRotO = the current values.
        e.m.head_o = e.head_yaw;
        e.m.pitch_o = e.pitch;
    }
    e.m.set_flag(st::SETTLED, settled);
}

/// `Entity.startRiding` on the client: `setPose(STANDING)`, and through the synched-data
/// callback the dimensions of the new pose. Types with their own box (`NO_BOX`: hanging
/// entities, shulkers, interactions, wind charges) keep theirs.
#[cold]
#[inline(never)]
pub(super) fn stand_up(e: &mut Entity) {
    if e.m.td.is_some_and(|t| t.flags & type_flags::NO_BOX != 0) {
        return;
    }
    e.m.pose = 0;
    if !e.meta.is_empty() {
        e.meta.set(meta::POSE, MetaValue::Pose(0));
    }
    let d = compute_dims(e);
    e.m.set_dims(d);
}

/// One tick of a motion-type entity's client motion (`LivingEntity.aiStep` of a copy the
/// client does not simulate): x 0.98 unless `interpolating`, then each axis under 0.003 becomes
/// 0. Returns `true` while some motion is left (the entry goes when it is all zero).
#[inline(never)]
fn motion_step(id: i32, motions: &mut Fast<i32, [f64; 3]>, interpolating: bool) -> bool {
    let Some(v) = motions.get_mut(&id) else {
        return false;
    };
    if !interpolating {
        *v = [v[0] * 0.98, v[1] * 0.98, v[2] * 0.98];
    }
    for c in v.iter_mut() {
        if c.abs() < 0.003 {
            *c = 0.0;
        }
    }
    if v.iter().all(|c| c.to_bits() == 0) {
        motions.remove(&id);
        return false;
    }
    true
}

/// 26.3 `LivingEntity.stopSleeping` without a bed (the first tick of an entity whose sleeping
/// position has no bed block): standing pose, no sleeping position.
#[inline(never)]
fn wake_up(e: &mut Entity) {
    e.m.set_flag(st::SLEEPING, false);
    e.m.pose = 0;
    if !e.meta.is_empty() {
        e.meta.set(meta::POSE, MetaValue::Pose(0));
        e.meta.set(meta::SLEEPING_POS, MetaValue::OptBlockPos(None));
    }
    let d = compute_dims(e);
    e.m.set_dims(d);
}

/// The tab-list part of `Player.tick` for a remote player: the entity caches its tab-list
/// object on first use; spectators and passengers are never on the ground. Out of line: the
/// tick loop over all entities only pays the player check.
#[inline(never)]
pub(super) fn player_tick(e: &mut Entity, tabs: crate::store::Tabs<'_>) {
    if e.m.info_gen == 0
        && let Some(p) = tabs.get(&e.uuid)
    {
        e.m.info_gen = p.generation;
    }
    if e.vehicle().is_some() || game_mode(tabs, e) == Some(3) {
        e.on_ground = false;
    }
}

/// The game mode a player entity sees (`AbstractClientPlayer.getPlayerInfo` caches the tab list
/// object on first use; it stays frozen once the server removes the entry).
pub(super) fn game_mode(tabs: crate::store::Tabs<'_>, e: &Entity) -> Option<i32> {
    let cur = tabs.get(&e.uuid);
    if e.m.info_gen == 0 {
        return cur.map(|p| p.game_mode);
    }
    match cur {
        Some(p) if p.generation == e.m.info_gen => Some(p.game_mode),
        _ => Some(i32::from(e.m.frozen_game_mode)),
    }
}

/// One `InterpolationHandler.interpolate()` step.
fn step(e: &mut Entity, no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool) {
    let alpha = 1.0 / f64::from(e.m.steps);
    if e.m.flag(st::HAS_PREV) {
        let d = [
            e.pos[0] - e.m.prev[0],
            e.pos[1] - e.m.prev[1],
            e.pos[2] - e.m.prev[2],
        ];
        let t = e.m.target;
        let moved = [t[0] + d[0], t[1] + d[1], t[2] + d[2]];
        // Before 26.3 any delta moves the target; adding +0.0 changes nothing (but -0.0): skip
        // the collision test then. 26.3 ignores deltas with `lengthSqr() <= 1.0E-5F`.
        let skip = if super::PATHS {
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= f64::from(1.0e-5_f32)
        } else {
            (0..3).all(|i| moved[i].to_bits() == t[i].to_bits())
        };
        if !skip {
            let bb = dimensions(e).map(|dm| {
                let b = dm.bounding_box(moved[0], moved[1], moved[2]);
                [b.min_x, b.min_y, b.min_z, b.max_x, b.max_y, b.max_z]
            });
            if bb.is_none_or(|bb| no_collision(&*e, bb)) {
                e.m.target = moved;
            }
        }
        // previousTickRot = (xRot, yRot).
        e.m.target_rot[0] += e.yaw - e.m.prev_rot[1];
        e.m.target_rot[1] += e.pitch - e.m.prev_rot[0];
    }
    let t = e.m.target;
    let lerp = |a: f64, b: f64| a + alpha * (b - a);
    let p = [
        lerp(e.pos[0], t[0]),
        lerp(e.pos[1], t[1]),
        lerp(e.pos[2], t[2]),
    ];
    let y0 = f64::from(e.yaw);
    let ny = (y0 + alpha * wrap_degrees(f64::from(e.m.target_rot[0]) - y0)) as f32;
    let nx = lerp(f64::from(e.pitch), f64::from(e.m.target_rot[1])) as f32;
    e.pos = p;
    // setRot: setYRot(y % 360), setXRot(x % 360).
    set_yrot(e, ny % 360.0);
    set_xrot(e, nx % 360.0);
    e.m.steps -= 1;
    e.m.prev = p;
    e.m.prev_rot = [e.pitch, e.yaw];
    e.m.set_flag(st::HAS_PREV, true);
}
