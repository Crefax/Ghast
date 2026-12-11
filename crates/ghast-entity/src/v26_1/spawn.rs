//! Modern spawn and position packets: spawns, relative moves, position syncs and teleports.

use super::*;

/// What a spawn did to vanilla's id-keyed tick list.
pub(super) enum TickSlot {
    None,
    /// A refused (duplicate UUID) spawn that still entered the tick list.
    Ghost(i32),
    /// A ticking spawn took its id's slot.
    Taken(i32),
}

pub(super) fn spawn(
    s: &mut Entities,
    r: &mut Reader<'_>,
    chunks: &Fast<u64, ()>,
) -> R<(Applied, TickSlot)> {
    let eid = r.read_varint()?;
    let uuid = r.read_uuid()?;
    let t = r.read_varint()?;
    let pos = [r.read_f64()?, r.read_f64()?, r.read_f64()?];
    let v = LpVec3::read(r)?.to_vec3();
    let pitch = angle(r.read_i8()?);
    let yaw = angle(r.read_i8()?);
    let head = angle(r.read_i8()?);
    let data = r.read_varint()?;
    let Some(td) = u16::try_from(t).ok().and_then(data::entity_type) else {
        return Ok((Applied::Ignored, TickSlot::None));
    };
    let ty = if td.id == data::PLAYER {
        if s.config.reads_tab_list() && !s.tab_has(&uuid) {
            // "Server attempted to add player prior to sending player info".
            return Ok((Applied::Ignored, TickSlot::None));
        }
        EntityType::Player
    } else {
        EntityType::Registry(td.id)
    };
    let mut e = Entity::new(eid, ty);
    e.living = td.is_living();
    e.uuid = uuid;
    e.m.td = Some(td);
    set_base(&mut e, pos);
    e.data = data;
    e.velocity = v;
    if td.is_living() {
        // LivingEntity.recreateFromPacket: absSnapTo, head = body = the head byte.
        e.pos = [
            pos[0].clamp(-3.0e7, 3.0e7),
            pos[1],
            pos[2].clamp(-3.0e7, 3.0e7),
        ];
        set_yrot(&mut e, yaw % 360.0);
        set_xrot(&mut e, pitch.clamp(-90.0, 90.0) % 360.0);
        e.head_yaw = head;
        e.m.body_yaw = if td.name == "shulker" { 0.0 } else { head };
        // 26.4 `ArmorStand.recreateFromPacket`: head and body snap to yRot.
        if WEIGHTS && td.flags_meta.is_some() {
            e.head_yaw = e.yaw;
            e.m.body_yaw = e.yaw;
        }
        if td.name == "warden" && data == 1 {
            e.m.pose = 13; // emerging
        }
        // yHeadRotO = yHeadRot; absSnapTo: xRotO = xRot.
        e.m.head_o = e.head_yaw;
        e.m.pitch_o = e.pitch;
    } else {
        snap_to(&mut e, pos, yaw, pitch);
        e.head_yaw = e.yaw;
    }
    let d = compute_dims(&e);
    e.m.set_dims(d);
    // Hanging entities, shulkers, interactions, wind charges: their own box and placement.
    if let Some(k) = crate::modern_boxes::kind(Some(td))
        && let Some(b) = crate::modern_boxes::spawned(&mut e, k, data)
        && FRAME_CODEC_SYNC
    {
        set_base(&mut e, b);
    }
    // ClientLevel.addEntity: the old entity with this id goes first; then the entity lookup
    // refuses a UUID that another entity already has ("Duplicate entity UUID").
    let removed = s.remove(eid);
    if s.map.values().any(|o| o.uuid == uuid && o.id != eid) {
        // The rest of TransientEntitySectionManager.addEntity still runs: a ticking entity
        // enters the tick list under its id.
        let ticks = e.is_player() || chunks.contains_key(&chunk_of(e.pos));
        let a = if removed {
            Applied::Changed
        } else {
            Applied::Ignored
        };
        return Ok((
            a,
            if ticks {
                TickSlot::Ghost(eid)
            } else {
                TickSlot::None
            },
        ));
    }
    let ticks = e.is_player() || chunks.contains_key(&chunk_of(e.pos));
    let ty = e.ty;
    s.spawn(e);
    // recreateFromPacket: the packet's motion (lerpMotion), kept for the motion types.
    if !s.config.motion_types.is_empty() {
        s.set_motion(eid, ty, v);
    }
    Ok((
        Applied::Changed,
        if ticks {
            TickSlot::Taken(eid)
        } else {
            TickSlot::None
        },
    ))
}

/// 26.3 `VecDelta.read` after the packed properties VarInt: three shorts (`steps == 0`) or
/// `steps` chained deltas, each a VarInt tick count and three shorts relative to the previous
/// step (the first to `base`); 26.4 puts the `startImmediately` flag before the steps. Returns
/// the end position and the flag; the steps land in `path` only when `keep` (a stepped
/// interpolation needs them).
fn read_vec_delta(
    r: &mut Reader<'_>,
    steps: u32,
    base: [f64; 3],
    keep: bool,
    path: &mut Vec<PathStep>,
) -> R<([f64; 3], bool)> {
    if steps == 0 {
        return Ok((
            decode_delta(base, [r.read_i16()?, r.read_i16()?, r.read_i16()?]),
            false,
        ));
    }
    let now = WEIGHTS && r.read_bool()?;
    if steps as usize > r.remaining() / 7 {
        return Err(DecodeError::Invalid("entity move: more steps than bytes"));
    }
    let mut p = base;
    for _ in 0..steps {
        let ticks = r.read_varint()?;
        p = decode_delta(p, [r.read_i16()?, r.read_i16()?, r.read_i16()?]);
        if keep {
            path.push((p, ticks));
        }
    }
    Ok((p, now))
}

#[inline]
pub(super) fn relative(s: &mut Entities, r: &mut Reader<'_>, pos: bool, look: bool) -> R<bool> {
    let eid = r.read_varint()?;
    // 26.3: a packed `on_ground | steps << 1` VarInt leads a position change, a look-only
    // packet has its on-ground flag first.
    let props = if super::PATHS && pos {
        Some(r.read_varint()? as u32)
    } else {
        None
    };
    let early_ground = if super::PATHS && !pos {
        Some(r.read_bool()?)
    } else {
        None
    };
    let mut path: Vec<PathStep> = Vec::new();
    // Before 26.3 (and for a linear 26.3 delta): the three shorts.
    let (d, stepped) = match props {
        Some(p) if p >> 1 != 0 => ([0; 3], Some(p >> 1)),
        _ if pos => ([r.read_i16()?, r.read_i16()?, r.read_i16()?], None),
        _ => ([0; 3], None),
    };
    let me = s.self_id;
    let (end, at_once) = match stepped {
        Some(n) => {
            let target = s.map.get(&eid).filter(|_| Some(eid) != me);
            let (b, keep) = target.map_or(([0.0; 3], false), |e| {
                (
                    base(e),
                    stepped_type(e.m.td) && !controlled(me, s.steered, e),
                )
            });
            let (end, now) = read_vec_delta(r, n, b, keep, &mut path)?;
            (Some(end), now)
        }
        None => (None, false),
    };
    let rot = if look {
        Some((angle(r.read_i8()?), angle(r.read_i8()?)))
    } else {
        None
    };
    let on_ground = match (props, early_ground) {
        (Some(p), _) => p & 1 != 0,
        (None, Some(g)) => g,
        (None, None) => r.read_bool()?,
    };
    if Some(eid) == me {
        return Ok(false);
    }
    let now = s.now;
    let Some(e) = s.map.get_mut(&eid) else {
        return Ok(false);
    };
    let ctl = controlled(me, s.steered, e);
    let p = if pos {
        end.unwrap_or_else(|| decode_delta(base(e), d))
    } else {
        base(e)
    };
    if ctl {
        set_base(e, p);
        return Ok(true);
    }
    e.m.set_flag(st::SETTLED, false);
    if pos {
        set_base(e, p);
        move_or_interpolate(
            e,
            &mut s.stepped,
            Some(p),
            (&path, at_once),
            rot.map(|r| r.0),
            rot.map(|r| r.1),
        );
    } else if let Some((y, x)) = rot {
        move_or_interpolate(e, &mut s.stepped, None, (&[], false), Some(y), Some(x));
    }
    e.on_ground = on_ground;
    stamp_move(e, now);
    s.event(Event::Moved(eid));
    Ok(true)
}

/// `PositionMoveRotation.STREAM_CODEC`: position, delta movement, yRot, xRot.
fn pmr(r: &mut Reader<'_>) -> R<([f64; 3], [f64; 3], f32, f32)> {
    Ok((
        [r.read_f64()?, r.read_f64()?, r.read_f64()?],
        [r.read_f64()?, r.read_f64()?, r.read_f64()?],
        r.read_f32()?,
        r.read_f32()?,
    ))
}

fn dist_sqr(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

pub(super) fn sync(
    s: &mut Entities,
    r: &mut Reader<'_>,
    (chunks, ghosts): (&Fast<u64, ()>, &Fast<i32, ()>),
) -> R<bool> {
    let eid = r.read_varint()?;
    let mut path: Vec<PathStep> = Vec::new();
    let mut at_once = false;
    let (p, y, x) = if super::PATHS {
        // 26.3: a `PositionPath` (no velocity): type 1 = stepped, any other id = linear.
        let p = if r.read_varint()? == 1 {
            let n = r.read_varint()?;
            if n <= 0 {
                // `Stepped(List)` takes the last step's position.
                return Err(DecodeError::Invalid("entity position sync: empty path"));
            }
            let n = r.check_count(i64::from(n), 25)?;
            let mut end = [0.0; 3];
            for _ in 0..n {
                end = [r.read_f64()?, r.read_f64()?, r.read_f64()?];
                path.push((end, r.read_varint()?));
            }
            // 26.4: `startImmediately` after the steps.
            at_once = WEIGHTS && r.read_bool()?;
            end
        } else {
            [r.read_f64()?, r.read_f64()?, r.read_f64()?]
        };
        (p, r.read_f32()?, r.read_f32()?)
    } else {
        let (p, _, y, x) = pmr(r)?;
        (p, y, x)
    };
    // 26.4: the head rotation (`yHeadRot`, a full float).
    let head = if WEIGHTS { Some(r.read_f32()?) } else { None };
    let on_ground = r.read_bool()?;
    let me = s.self_id;
    if Some(eid) == me {
        return Ok(false);
    }
    let now = s.now;
    let Some(e) = s.map.get_mut(&eid) else {
        return Ok(false);
    };
    let ctl = controlled(me, s.steered, e);
    set_base(e, p);
    e.m.set_flag(st::SETTLED, false);
    if !ctl {
        // 26.4: `lerpHeadTo(yHeadRot)` first (living entities turn their head over 3 ticks;
        // `Entity.lerpHeadTo` is a no-op for the others).
        if let Some(h) = head
            && living(e)
        {
            e.m.head_target = h;
            e.m.head_steps = 3;
        }
        let far = dist_sqr(e.pos, p) > 4096.0;
        let ticking =
            e.is_player() || chunks.contains_key(&chunk_of(e.pos)) || ghosts.contains_key(&eid);
        if ticking && !far {
            move_or_interpolate(
                e,
                &mut s.stepped,
                Some(p),
                (&path, at_once),
                Some(y),
                Some(x),
            );
        } else {
            let rot = (e.yaw, e.pitch);
            snap_to(e, p, y, x);
            special_snapped(e, rot);
        }
        e.on_ground = on_ground;
        stamp_move(e, now);
    }
    s.event(Event::Moved(eid));
    Ok(true)
}

pub(super) fn teleport(s: &mut Entities, r: &mut Reader<'_>) -> R<bool> {
    let eid = r.read_varint()?;
    let (cp, cd, cy, cx) = pmr(r)?;
    let flags = r.read_i32()?;
    let on_ground = r.read_bool()?;
    if Some(eid) == s.self_id {
        return Ok(false);
    }
    let now = s.now;
    let Some(e) = s.map.get_mut(&eid) else {
        return Ok(false);
    };
    let has = |bit: u32| flags & (1 << bit) != 0;
    e.m.set_flag(st::SETTLED, false);
    // PositionMoveRotation.of: the interpolation target while interpolating.
    let active = e.m.steps > 0;
    let (sp, sy, sx) = if active {
        (e.m.target, e.m.target_rot[0], e.m.target_rot[1])
    } else {
        (e.pos, e.yaw, e.pitch)
    };
    let p = [
        if has(0) { sp[0] } else { 0.0 } + cp[0],
        if has(1) { sp[1] } else { 0.0 } + cp[1],
        if has(2) { sp[2] } else { 0.0 } + cp[2],
    ];
    let y = if has(3) { sy } else { 0.0 } + cy;
    let x = (if has(4) { sx } else { 0.0 } + cx).clamp(-90.0, 90.0);
    let v = [
        if has(5) { e.velocity[0] + cd[0] } else { cd[0] },
        if has(6) { e.velocity[1] + cd[1] } else { cd[1] },
        if has(7) { e.velocity[2] + cd[2] } else { cd[2] },
    ];
    // The motion types: relative to the client copy's own motion (`getDeltaMovement`).
    let motion = (!s.config.motion_types.is_empty())
        .then(|| {
            let EntityType::Registry(t) = e.ty else {
                return None;
            };
            s.config.motion_types.contains(&t).then(|| {
                let m = s.motions.get(&eid).copied().unwrap_or([0.0; 3]);
                [
                    if has(5) { m[0] + cd[0] } else { cd[0] },
                    if has(6) { m[1] + cd[1] } else { cd[1] },
                    if has(7) { m[2] + cd[2] } else { cd[2] },
                ]
            })
        })
        .flatten();
    // Interpolated unless a non-ticking vehicle the bot controls gets an absolute teleport;
    // that case (and a jump over 64 blocks) sets the values directly.
    let far = dist_sqr(sp, p) > 4096.0;
    if far {
        let old = e.pos;
        e.pos = p;
        special_set_pos(e, Some(old));
        set_yrot(e, y);
        set_xrot(e, x);
        // setOldPosAndRot: xRotO from the old one through the same relative set.
        e.m.pitch_o = (if has(4) { e.m.pitch_o } else { 0.0 } + cx).clamp(-90.0, 90.0);
    } else {
        move_or_interpolate(e, &mut s.stepped, Some(p), (&[], false), Some(y), Some(x));
    }
    e.velocity = v;
    e.on_ground = on_ground;
    stamp_move(e, now);
    if let Some(m) = motion {
        // setValuesFromPositionPacket: setDeltaMovement(delta).
        if m.iter().all(|c| c.to_bits() == 0) {
            s.motions.remove(&eid);
        } else {
            s.motions.insert(eid, m);
        }
    }
    s.event(Event::Moved(eid));
    Ok(true)
}

/// The clocks of the client view ([`Entity::position_tick`], [`Entity::estimated_velocity`])
/// after a position packet: the position the packet moves to is the interpolation target (or
/// the position itself).
#[inline]
fn stamp_move(e: &mut Entity, now: u64) {
    let p = if e.m.steps > 0 { e.m.target } else { e.pos };
    if let Some(c) = e.client.as_deref_mut() {
        c.server_moved(p, now);
    }
}
