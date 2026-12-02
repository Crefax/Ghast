//! Modern entity tracking: 26.1 (protocol 775) as `v26_1`, 26.2 (protocol 776) as `v26_2`,
//! 26.3 (protocol 777) as `v26_3`.
//!
//! The modules are the same source compiled over their version's protocol and data modules:
//! entity type ids, sizes and the slot codec are that version's; the behaviour below is the
//! same in all three clients (26.2 and 26.3 replay their own golden dumps,
//! `tests/golden/26.2/` and `tests/golden/26.3/`).
//!
//! The modern client no longer keeps a separate "server position": an entity *is* at
//! `Entity.position()`, and what a position packet does depends on the type
//! (`ghast_data::modern::EntityTypeData::interpolation`, from the jar):
//!
//! - **Interpolated** types (living entities, boats, minecarts, experience orbs, fishing bobbers)
//!   get a target; [`Tracker::tick`] moves them a third of the remaining way per tick
//!   (`InterpolationHandler`: `Mth.lerp` / `Mth.rotLerp` in doubles, the target follows position
//!   changes made between steps unless the moved box would collide, see [`Tracker::tick_with`]).
//!   Head rotations of living entities are lerped over 3 ticks the same way.
//! - **Other** types (items, projectiles, end crystals, ...) move at once.
//!
//! Packet coordinates: spawns and `entity_position_sync` set the `VecDeltaCodec` base (doubles);
//! a relative move decodes `round(base * 4096) + delta` per non-zero axis, divided by 4096
//! (`Math.round`, half up; an axis with delta 0 keeps the base exactly). `teleport_entity` does
//! not touch the base; its relative axes are relative to the interpolation target. Syncs farther
//! than 64 blocks, and syncs of entities in chunks the client has not loaded, snap. Spawn
//! rotations follow `recreateFromPacket` (living: `absSnapTo` with x / z clamped to ±3e7).
//!
//! **Position at pick time.** Vanilla's `Minecraft.tick` runs the crosshair pick *before*
//! `ClientLevel.tickEntities`, after the tick's packets: apply this tick's packets, pick with
//! [`Entity::position`] / [`Entity::bounding_box`], then call [`Tracker::tick`]. Proven against
//! the real client by `tests/golden/26.1/entity_tracking.jsonl.gz` (oracle `EntityTrackDump`).
//!
//! Not modelled: the client-side physics of non-interpolated entities between packets (items,
//! projectiles, experience orbs move on their own in vanilla), passenger positions (vanilla places
//! riders on their vehicle every tick), vehicles the bot controls other than boats (they ignore
//! position packets in vanilla), and the client-side decay of velocities: [`Entity::velocity`] is
//! the last velocity the server sent (a relative teleport adds to it without `ROTATE_DELTA`).
//!
//! Every packet is parsed by hand from the body; movement packets touch no allocator, and with
//! [`Config::metadata`] off metadata is walked without allocating (the size keys, sleeping
//! position and item counts are always applied).

use std::ops::Deref;

use super::data::entities::{self as data, EntityTypeData, type_flags};
use super::proto::play::clientbound::{Login, Respawn, id};
use super::read_stack;
use crate::modern_state::st;
use bytes::Bytes;
use ghast_protocol::nbt::AnonNbt;
use ghast_protocol::types::LpVec3;
use ghast_protocol::types::slot::v775::ItemStack;
use ghast_protocol::{Decode, DecodeError, RawPacket, Reader};

use crate::Applied;
use crate::common::{IdMask, R, angle, for_each_varint, own_str, skip_string};
use crate::common::{remove_effect, set_effect};
use crate::entity::{Effect, Entity, EntityClass, EntityType, Item, MetaValue};
use crate::store::{Config, Entities, Event, Fast, PlayerInfo};

/// Spawn, movement, destroy, riding, pickup, status, metadata, attribute packets, chunk loads
/// (only their coordinates are read: an entity in an unloaded chunk does not tick), plus `login`
/// / `respawn`.
pub const CORE_IDS: &[i32] = &[
    id::LOGIN,
    id::RESPAWN,
    id::SPAWN_ENTITY,
    id::ENTITY_VELOCITY,
    id::ENTITY_DESTROY,
    id::REL_ENTITY_MOVE,
    id::ENTITY_LOOK,
    id::ENTITY_MOVE_LOOK,
    id::SYNC_ENTITY_POSITION,
    id::ENTITY_TELEPORT,
    id::ENTITY_HEAD_ROTATION,
    id::ENTITY_STATUS,
    id::DAMAGE_EVENT,
    id::ATTACH_ENTITY,
    id::SET_PASSENGERS,
    id::COLLECT,
    id::ENTITY_METADATA,
    id::ENTITY_UPDATE_ATTRIBUTES,
    id::MAP_CHUNK,
    id::UNLOAD_CHUNK,
];
/// `entity_metadata` (always in [`CORE_IDS`]: poses, baby flags, sizes, sleeping positions and
/// item counts change boxes and positions).
pub const METADATA_IDS: &[i32] = &[id::ENTITY_METADATA];
/// `entity_equipment`.
pub const EQUIPMENT_IDS: &[i32] = &[id::ENTITY_EQUIPMENT];
/// `entity_effect`, `remove_entity_effect`.
pub const EFFECT_IDS: &[i32] = &[id::ENTITY_EFFECT, id::REMOVE_ENTITY_EFFECT];
/// `player_info` (update), `player_remove`. Player spawns need the tab list: vanilla skips a
/// player spawn whose profile is not in it (with [`Config::player_list`] off every spawn is kept).
pub const PLAYER_LIST_IDS: &[i32] = &[id::PLAYER_INFO, id::PLAYER_REMOVE];

/// Index of the fox flags byte (`Fox.DATA_FLAGS_ID`; 0x20 = sleeping).
const FOX_FLAGS: u8 = 19;

/// Registry id of `minecraft:scale` in this version (checked against the jar by the oracle test).
pub const SCALE_ATTRIBUTE: i32 = super::SCALE_ATTRIBUTE_ID;

/// Metadata indices shared by every entity / living entity (the same in 26.1 and 26.2).
pub mod meta {
    /// Entity flags byte (0x01 on fire, 0x02 crouching, 0x08 sprinting, 0x10 swimming,
    /// 0x20 invisible, 0x40 glowing, 0x80 fall flying).
    pub const FLAGS: u8 = 0;
    /// Air (VarInt).
    pub const AIR: u8 = 1;
    /// Custom name (optional component).
    pub const CUSTOM_NAME: u8 = 2;
    /// No gravity.
    pub const NO_GRAVITY: u8 = 5;
    /// Pose.
    pub const POSE: u8 = 6;
    /// Living: hand states.
    pub const LIVING_FLAGS: u8 = 8;
    /// Living: health (float).
    pub const HEALTH: u8 = 9;
    /// Living: sleeping position (optional block position; setting it moves the entity onto
    /// the bed: `x + 0.5, y + 0.6875, z + 0.5`).
    pub const SLEEPING_POS: u8 = 14;
    /// Item entity: the stack.
    pub const ITEM: u8 = 8;
}

/// The bot's entity view on a modern (26.1 – 26.3) connection. Dereferences to the shared [`Entities`].
#[derive(Clone, Debug)]
pub struct Tracker {
    store: Entities,
    dimension: String,
    wanted: IdMask,
    /// Loaded chunk columns (`x & 0xffffffff | z << 32`).
    chunks: Fast<u64, ()>,
    /// Ids held in vanilla's tick list by a spawn the entity lookup refused (duplicate UUID): the
    /// tick list is keyed by id, so `isTickingEntity` says yes for any entity with that id until
    /// a real one with it starts ticking.
    ghosts: Fast<i32, ()>,
    /// The client's tick list (`EntityTickList`, a linked map by id): each member's insertion
    /// number. Re-adding an id that is still a member keeps its place.
    order: Fast<i32, u32>,
    next_seq: u32,
    /// `order`'s capacity after its last insert (see `store::after_insert`).
    order_cap: usize,
    /// Entities [`Tracker::tick_early`] already ticked this client tick (the next
    /// [`Tracker::tick_with`] skips them once).
    early: Vec<i32>,
    /// Tick list membership may have changed in a way only a full re-check finds (passengers
    /// changed vehicles): re-checked at the start of the next tick.
    order_dirty: bool,
}

impl Deref for Tracker {
    type Target = Entities;
    fn deref(&self) -> &Entities {
        &self.store
    }
}

#[inline]
fn chunk_key(x: i32, z: i32) -> u64 {
    u64::from(x as u32) | (u64::from(z as u32) << 32)
}

/// `Mth.floor(double)`: `(int) v`, minus one when that is above `v` (no libm `floor` call).
#[inline]
fn mth_floor(v: f64) -> i32 {
    let i = v as i32;
    if v < f64::from(i) { i - 1 } else { i }
}

/// `Mth.floor` of a coordinate, then the chunk.
#[inline]
fn chunk_of(p: [f64; 3]) -> u64 {
    chunk_key(mth_floor(p[0]) >> 4, mth_floor(p[2]) >> 4)
}

/// Java `Math.round(double)` (half up, saturating, NaN = 0), without a libm `floor` call.
#[inline]
fn jround(x: f64) -> i64 {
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
fn base(e: &Entity) -> [f64; 3] {
    e.traced.map(|b| f64::from_bits(b as u64))
}

#[inline]
fn set_base(e: &mut Entity, p: [f64; 3]) {
    e.traced = p.map(|c| c.to_bits() as i64);
}

/// `VecDeltaCodec.decode`.
#[inline]
fn decode_delta(base: [f64; 3], d: [i16; 3]) -> [f64; 3] {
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
fn set_yrot(e: &mut Entity, y: f32) {
    if y.is_finite() {
        e.yaw = y;
    }
}

/// `Entity.setXRot`: `clamp(x % 360, -90, 90)`.
#[inline]
fn set_xrot(e: &mut Entity, x: f32) {
    if x.is_finite() {
        e.pitch = (x % 360.0).clamp(-90.0, 90.0);
    }
}

#[inline]
fn living(e: &Entity) -> bool {
    e.m.td.is_some_and(EntityTypeData::is_living)
}

/// `snapTo(pos, yRot, xRot)`.
fn snap_to(e: &mut Entity, p: [f64; 3], y: f32, x: f32) {
    e.pos = p;
    set_yrot(e, y);
    set_xrot(e, x);
}

/// One step of a 26.3 position path: an absolute position and the ticks to reach it.
type PathStep = ([f64; 3], i32);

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
fn stepped_type(td: Option<&EntityTypeData>) -> bool {
    super::PATHS && td.is_some_and(|t| t.is_living() && t.interpolation.is_some_and(|n| n > 0))
}

/// `Entity.moveOrInterpolateTo(position?, yRot?, xRot?)`. `path`: the steps of a 26.3 stepped
/// position path ending at `p` (empty: a linear one).
#[inline]
fn move_or_interpolate(
    e: &mut Entity,
    table: &mut SteppedTable,
    p: Option<[f64; 3]>,
    path: &[PathStep],
    y: Option<f32>,
    x: Option<f32>,
) {
    if stepped_type(e.m.td) {
        return stepped_interpolate_to(e, table, p, path, y, x);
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
                e.pos = p;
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
        q.queue
            .push_back(crate::modern_state::Step { pos, rot, ticks });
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
    // adjustInterpolationTargetFromDeltas.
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
    // doInterpolate: getNewPositionAndRotation.
    let (pos, rot) = loop {
        let Some(s) = q.queue.front().copied() else {
            break (e.m.target, e.m.target_rot);
        };
        let offset = s.ticks as f32;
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

/// `true` when the bot (`me`) steers `e` (a boat whose first passenger is the bot, or the mount
/// the client said it steers, `steered`).
#[inline]
fn controlled(me: Option<i32>, steered: Option<i32>, e: &Entity) -> bool {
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
fn kept(s: &Entities, eid: i32) -> bool {
    !s.config.kept_types.is_empty()
        && s.map.get(&eid).is_some_and(
            |e| matches!(e.ty, EntityType::Registry(t) if s.config.kept_types.contains(&t)),
        )
}

impl Tracker {
    /// An empty tracker.
    #[must_use]
    pub fn new(config: Config) -> Self {
        let mut wanted = IdMask::default();
        wanted.add(CORE_IDS);
        // Kept types: their packets come, the others' stop after the entity id.
        if config.equipment || !config.kept_types.is_empty() {
            wanted.add(EQUIPMENT_IDS);
        }
        if config.effects || !config.kept_types.is_empty() {
            wanted.add(EFFECT_IDS);
        }
        if config.reads_tab_list() {
            wanted.add(PLAYER_LIST_IDS);
        }
        Tracker {
            store: Entities {
                era: super::ERA,
                ..Entities::new(config)
            },
            dimension: String::new(),
            wanted,
            chunks: Fast::default(),
            ghosts: Fast::default(),
            order: Fast::default(),
            next_seq: 0,
            order_cap: 0,
            early: Vec::new(),
            order_dirty: false,
        }
    }

    /// `EntityTickList.add`: an id that is already a member keeps its place.
    fn start_ticking(&mut self, id: i32) {
        let next = &mut self.next_seq;
        let mut added = false;
        self.order.entry(id).or_insert_with(|| {
            *next += 1;
            added = true;
            *next
        });
        if added {
            self.added_to_order();
        }
    }

    /// After a new tick list entry: undoes a growth forced by deletion markers, renumbers when
    /// the numbers ran out.
    #[cold]
    #[inline(never)]
    fn added_to_order(&mut self) {
        crate::store::after_insert(&mut self.order, self.order_cap);
        self.order_cap = self.order.capacity();
        if self.next_seq == u32::MAX {
            self.renumber();
        }
    }

    /// Renumbers the tick list from 1, keeping its order (the numbers are stored as `u32`; this
    /// runs once per four billion entries).
    #[cold]
    fn renumber(&mut self) {
        let mut v: Vec<(u32, i32)> = self.order.iter().map(|(&id, &q)| (q, id)).collect();
        v.sort_unstable();
        for (n, (_, id)) in v.iter().enumerate() {
            self.order.insert(*id, n as u32 + 1);
        }
        self.next_seq = v.len() as u32;
    }

    /// The entity's place in the client's tick list (`ClientLevel.tickingEntities`, the order
    /// `tickEntities` runs them in and, within a chunk section, the order `getEntities` lists
    /// them in): a number that grows with each entity that starts ticking; `None` while it does
    /// not tick. Entities start ticking when they spawn into a loaded chunk column, when their
    /// column loads, or when they move into a loaded column; they stop when removed or when their
    /// column unloads, and re-enter at the end. The local player (its id from the login packet)
    /// enters first at login and at a dimension change, and last at a respawn in the same
    /// dimension. Several entities entering at the same moment for a column load or a move are
    /// ordered by id (vanilla's order there follows its section storage). After 2³² − 1 entries
    /// the numbers restart from 1 with the order kept.
    #[must_use]
    pub fn tick_seq(&self, id: i32) -> Option<u64> {
        self.order
            .get(&id)
            .map(|&q| u64::from(q))
            .filter(|_| self.member(id))
    }

    /// The [`Tracker::tick_seq`] the next entity to start ticking gets: a clock of entries (an
    /// entity whose `tick_seq` is below a value read earlier was ticking by then).
    #[must_use]
    pub fn next_tick_seq(&self) -> u64 {
        u64::from(self.next_seq)
    }

    /// Still in the level (removed entities leave the tick list; [`Tracker::tick`] purges them).
    fn member(&self, id: i32) -> bool {
        Some(id) == self.store.self_id
            || self.store.map.contains_key(&id)
            || self.ghosts.contains_key(&id)
    }

    /// The ids of the ticking entities (the local player included) in the client's tick order
    /// (see [`Tracker::tick_seq`]).
    #[must_use]
    pub fn tick_order(&self) -> Vec<i32> {
        let mut v: Vec<(u32, i32)> = self
            .order
            .iter()
            .filter(|&(&id, _)| self.member(id))
            .map(|(&id, &q)| (q, id))
            .collect();
        v.sort_unstable();
        v.into_iter().map(|(_, id)| id).collect()
    }

    /// The chunk that decides an entity's tick list membership: a passenger sits where its root
    /// vehicle puts it (`positionRider`; the tracker keeps a passenger's own last packet position).
    fn member_chunk(&self, e: &Entity) -> u64 {
        // `ClientLevel.tickPassenger` only positions passengers that tick already: one that does
        // not stays in its own section.
        if e.vehicle().is_some() && !self.order.contains_key(&e.id) {
            return chunk_of(e.pos);
        }
        let mut root = e;
        for _ in 0..16 {
            match root.vehicle().and_then(|v| self.store.map.get(&v)) {
                Some(v) => root = v,
                None => break,
            }
        }
        chunk_of(root.pos)
    }

    /// [`Tracker::member_chunk`] for the per-packet path: the common no-vehicle case inline,
    /// the vehicle walk out of line.
    #[inline]
    fn member_chunk_one(&self, e: &Entity) -> u64 {
        if e.vehicle().is_none() {
            return chunk_of(e.pos);
        }
        self.member_chunk_cold(e)
    }

    #[inline(never)]
    fn member_chunk_cold(&self, e: &Entity) -> u64 {
        self.member_chunk(e)
    }

    /// Re-checks tick list membership after positions changed (a move into or out of a loaded
    /// column), entering newcomers in id order.
    fn refresh_order(&mut self) {
        let me = self.store.self_id;
        let (map, ghosts) = (&self.store.map, &self.ghosts);
        self.order
            .retain(|id, _| Some(*id) == me || map.contains_key(id) || ghosts.contains_key(id));
        crate::store::shrink_map(&mut self.order);
        self.order_cap = self.order.capacity();
        let mut enter: Vec<i32> = Vec::new();
        let mut leave: Vec<i32> = Vec::new();
        for e in self.store.map.values() {
            let ticks = Some(e.id) == me
                || e.is_player()
                || self.chunks.contains_key(&self.member_chunk(e))
                || self.ghosts.contains_key(&e.id);
            match (ticks, self.order.contains_key(&e.id)) {
                (true, false) => enter.push(e.id),
                (false, true) => leave.push(e.id),
                _ => {}
            }
        }
        for id in leave {
            self.order.remove(&id);
        }
        enter.sort_unstable();
        for id in enter {
            self.start_ticking(id);
        }
    }

    /// Keeps the client view's clocks of living entities from now on (off by default):
    /// [`Entity::position_tick`], [`Entity::spawn_tick`], [`Entity::last_hurt_tick`] and
    /// [`Entity::estimated_velocity`] (set the clock with [`Entities::set_tick`]). The drawn
    /// position needs nothing: on 26.x it is [`Entity::position`].
    pub fn track_client_motion(&mut self, on: bool) {
        self.store.set_client_motion(on);
    }

    /// `true` while [`Tracker::track_client_motion`] is on.
    #[must_use]
    pub fn tracks_client_motion(&self) -> bool {
        self.store.client_motion
    }

    /// The shared store, mutable for [`Entities::drain_events`].
    pub fn store_mut(&mut self) -> &mut Entities {
        &mut self.store
    }

    /// `true` when this tracker wants packet `id` (for a `PacketFilter`).
    #[inline]
    #[must_use]
    pub fn wants(&self, id: i32) -> bool {
        self.wanted.contains(id)
    }

    /// Every packet id this tracker wants.
    pub fn packet_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.wanted.iter()
    }

    /// `true` when the chunk column holding `p` is loaded (its entities tick).
    #[must_use]
    pub fn chunk_loaded(&self, p: [f64; 3]) -> bool {
        self.chunks.contains_key(&chunk_of(p))
    }

    /// A chunk column became loaded (what a `map_chunk` packet does here; for a tracker started
    /// while chunks are already loaded): its entities tick again.
    pub fn mark_column_loaded(&mut self, x: i32, z: i32) {
        self.order_dirty = true;
        let k = chunk_key(x, z);
        let cap = self.chunks.capacity();
        let new = self.chunks.insert(k, ()).is_none();
        crate::store::after_insert(&mut self.chunks, cap);
        if new {
            let mut ids: Vec<i32> = self
                .store
                .map
                .values()
                .filter(|e| self.member_chunk(e) == k)
                .map(|e| e.id)
                .collect();
            ids.sort_unstable();
            for id in ids {
                self.start_ticking(id);
            }
        }
        if !self.ghosts.is_empty() {
            // startTicking: the column's entities take their ids' tick list slots.
            for e in self.store.map.values() {
                if chunk_of(e.pos) == k {
                    self.ghosts.remove(&e.id);
                }
            }
        }
    }

    /// A chunk column was unloaded (`unload_chunk`): its entities stop ticking.
    pub fn mark_column_unloaded(&mut self, x: i32, z: i32) {
        self.order_dirty = true;
        let k = chunk_key(x, z);
        self.chunks.remove(&k);
        self.column_unloaded(k);
    }

    fn column_unloaded(&mut self, k: u64) {
        let me = self.store.self_id;
        let leave: Vec<i32> = self
            .store
            .map
            .values()
            .filter(|e| Some(e.id) != me && !e.is_player() && self.member_chunk(e) == k)
            .map(|e| e.id)
            .collect();
        for id in leave {
            self.order.remove(&id);
        }
        crate::store::shrink_map(&mut self.order);
        self.order_cap = self.order.capacity();
        crate::store::shrink_map(&mut self.chunks);
    }

    /// `ClientLevel.isTickingEntity`: players always tick, other entities while their chunk
    /// column is loaded.
    #[must_use]
    pub fn is_ticking(&self, e: &Entity) -> bool {
        e.is_player()
            || self.chunks.contains_key(&chunk_of(e.pos))
            || self.ghosts.contains_key(&e.id)
    }

    /// Whether vanilla's crosshair pick can hit `e`: its type is pickable (`isPickable`), it is
    /// not an armor stand marker, and not a spectator (players: tab list game mode 3).
    #[must_use]
    pub fn pickable(&self, e: &Entity) -> bool {
        let Some(t) = e.m.td else { return false };
        if !t.is_pickable() {
            return false;
        }
        if t.flags_meta.is_some() && e.m.stand_flags & 0x10 != 0 {
            return false;
        }
        !(e.is_player() && self.player_spectator(e))
    }

    /// [`Tracker::is_spectator`] of a player entity, out of line: callers that test every
    /// entity pay only the player check.
    #[inline(never)]
    fn player_spectator(&self, e: &Entity) -> bool {
        game_mode(self.store.tabs(), e) == Some(3)
    }

    /// The game mode vanilla's client knows for player entity `e`
    /// (`AbstractClientPlayer.getPlayerInfo`): its tab-list entry (full list or
    /// [`Config::player_names`]); an entity that already looked its entry up keeps that entry's
    /// last game mode after the entry left the tab list. `None` for other entities, or without a
    /// tab list.
    #[must_use]
    pub fn game_mode(&self, e: &Entity) -> Option<i32> {
        if !e.is_player() {
            return None;
        }
        game_mode(self.store.tabs(), e)
    }

    /// `isSpectator` of a player entity (game mode 3, see [`Tracker::game_mode`]): spectators are
    /// not pickable, not pushable and never on the ground. `false` for other entities.
    #[must_use]
    pub fn is_spectator(&self, e: &Entity) -> bool {
        e.is_player() && self.player_spectator(e)
    }

    /// `getScoreboardName` (what team rules match): a player's profile name (the tab-list entry
    /// it spawned with, kept after the entry left), else `None`; vanilla uses the UUID string
    /// for other entities. Needs the full tab list or [`Config::player_names`].
    #[must_use]
    pub fn scoreboard_name<'a>(&'a self, e: &'a Entity) -> Option<&'a str> {
        if !e.is_player() {
            return None;
        }
        if let Some(n) = e.links.as_ref().and_then(|l| l.profile_name.as_deref()) {
            return Some(n);
        }
        let t = self.store.tab(&e.uuid)?;
        (e.m.info_gen == 0 || t.generation == e.m.info_gen).then_some(t.name)
    }

    /// One client tick of the tracked entities (`ClientLevel.tickEntities`): every entity in a
    /// loaded chunk takes one interpolation step and one head-rotation step. Call it once per
    /// client tick, **after** the tick's crosshair pick (see the module docs). Assumes the
    /// moved interpolation target never collides; use [`Tracker::tick_with`] for vanilla's check.
    pub fn tick(&mut self) {
        self.tick_with(|_, _| true);
    }

    /// [`Tracker::tick`] with vanilla's collision test: when an entity moved since its last
    /// interpolation step (a snap, a teleport, a bed position), the step first moves the target
    /// along, but only if `no_collision(entity, box)` says the entity's box at the moved target
    /// (`[min_x, min_y, min_z, max_x, max_y, max_z]`) is free (`Level.noCollision`: blocks,
    /// collidable entities, world border).
    pub fn tick_with(&mut self, no_collision: impl FnMut(&Entity, [f64; 6]) -> bool) {
        self.tick_in(no_collision, |_| None);
    }

    /// [`Tracker::tick_with`] with the world's beds (`sleep_height` as in
    /// [`Tracker::apply_body_in`]): since 26.3 a living entity's first tick wakes it up
    /// (`LivingEntity.stopSleeping`: standing pose, no sleeping position) when its sleeping
    /// position has no bed. Before 26.3 `sleep_height` is not called.
    pub fn tick_in(
        &mut self,
        mut no_collision: impl FnMut(&Entity, [f64; 6]) -> bool,
        mut sleep_height: impl FnMut([i32; 3]) -> Option<f64>,
    ) {
        // The full membership re-check, only when packets were applied since the last one.
        if std::mem::take(&mut self.order_dirty) {
            self.refresh_order();
        }
        let early = std::mem::take(&mut self.early);
        // Entities whose column changed in this tick (interpolation steps).
        let mut moved: Vec<i32> = Vec::new();
        let mut moved_vehicle = false;
        let me = self.store.self_id;
        let chunks = &self.chunks;
        // Vehicles whose first passenger is a mob (their body control skips the idle turn).
        let mut carrying: Vec<i32> = Vec::new();
        for e in self.store.map.values() {
            if let Some(v) = e.vehicle()
                && e.m.td.is_some_and(|t| t.flags & type_flags::MOB != 0)
                && self
                    .store
                    .map
                    .get(&v)
                    .is_some_and(|v| v.passengers().first() == Some(&e.id))
            {
                carrying.push(v);
            }
        }
        let mut discard: Vec<i32> = Vec::new();
        for e in self.store.map.values_mut() {
            if e.m.flag(st::SETTLED)
                || Some(e.id) == me
                || (!early.is_empty() && early.contains(&e.id))
            {
                continue;
            }
            if !e.is_player() && !chunks.contains_key(&chunk_of(e.pos)) {
                continue;
            }
            if !self.ghosts.is_empty() {
                self.ghosts.remove(&e.id);
            }
            if e.ty == EntityType::Registry(data::ITEM) && e.m.item_count <= 0 {
                // ItemEntity.tick: an empty stack discards the entity.
                discard.push(e.id);
                continue;
            }
            if e.is_player() {
                let tabs = crate::store::Tabs {
                    players: &self.store.players,
                    lite: &self.store.lite,
                    long_names: &self.store.long_names,
                };
                player_tick(e, tabs);
            }
            let c = !carrying.is_empty() && carrying.contains(&e.id);
            let before = chunk_of(e.pos);
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
            );
            tick_entity(e, side, &mut sleep_height, c, &mut no_collision);
            if chunk_of(e.pos) != before {
                moved.push(e.id);
                moved_vehicle |= !e.passengers().is_empty();
            }
        }
        for id in discard {
            self.store.remove(id);
        }
        // Moves made by the tick (interpolation): only when some entity changed its column.
        if !moved.is_empty() || moved_vehicle {
            self.refresh_order();
        }
    }

    /// Ticks entity `id` now, ahead of the rest of this client tick (a vehicle ticks before
    /// its passenger: the local player riding a vehicle the server moves reads where the vehicle
    /// is after its tick). The next [`Tracker::tick_with`] skips it once. Returns its position
    /// after the tick (`None`: not tracked).
    pub fn tick_early(
        &mut self,
        id: i32,
        mut no_collision: impl FnMut(&Entity, [f64; 6]) -> bool,
    ) -> Option<[f64; 3]> {
        let again = self.early.contains(&id);
        let e = self.store.map.get_mut(&id)?;
        if !again
            && !e.m.flag(st::SETTLED)
            && (e.is_player() || self.chunks.contains_key(&chunk_of(e.pos)))
        {
            let side = (
                &mut self.store.stepped,
                &mut self.store.sleeping,
                &mut self.store.motions,
            );
            tick_entity(e, side, &mut |_| None, false, &mut no_collision);
        }
        if !self.early.contains(&id) {
            self.early.push(id);
        }
        Some(e.pos)
    }

    /// The local player pushed entity `id` (`Entity.push(Entity)` of the player's box against
    /// the entity's, from the entity's tick): `delta` (x, z) is added to its client motion
    /// ([`Entities::client_motion`]) when its type is one of [`Config::motion_types`] (others:
    /// nothing). The caller decides whether the entity is pushable (no passengers, alive, not on
    /// a climbable).
    pub fn push_motion(&mut self, id: i32, delta: [f64; 2]) {
        self.store.push_motion(id, delta);
    }

    /// The living mount the bot steers (`None`: none): vanilla moves it on the client and only
    /// keeps the server's relative moves and position syncs of it as the packet base (as for a
    /// boat the bot steers, which the tracker knows from the passengers).
    pub fn set_steered(&mut self, id: Option<i32>) {
        self.store.steered = id;
    }

    /// The client moved its copy of vehicle `id` itself (a vehicle the bot steers): position,
    /// rotation and ground flag become the client's, so an interpolation after the bot stops
    /// steering starts from there, as in vanilla. `false`: not tracked.
    pub fn client_moved(
        &mut self,
        id: i32,
        pos: [f64; 3],
        yaw: f32,
        pitch: f32,
        on_ground: bool,
    ) -> bool {
        if !self.client_pushed(id, pos, on_ground) {
            return false;
        }
        if let Some(e) = self.store.map.get_mut(&id) {
            e.yaw = yaw;
            e.pitch = pitch;
        }
        true
    }

    /// A moving piston moved the client copy of entity `id` (`PistonMovingBlockEntity` moves the
    /// client's copies itself, outside its packets): its position becomes `pos` and its ground
    /// flag `on_ground` (a vertical piston move sets it). An interpolation in progress goes on
    /// from there: its next step moves the target by the same delta when that is free, as
    /// after any other move. `false`: not tracked.
    pub fn client_pushed(&mut self, id: i32, pos: [f64; 3], on_ground: bool) -> bool {
        let Some(e) = self.store.map.get_mut(&id) else {
            return false;
        };
        if chunk_of(e.pos) != chunk_of(pos) {
            self.order_dirty = true;
        }
        e.pos = pos;
        e.on_ground = on_ground;
        e.m.set_flag(st::SETTLED, false);
        true
    }

    /// Applies one clientbound play packet.
    ///
    /// # Errors
    /// A malformed body (multi-entry packets may be partly applied).
    pub fn apply(&mut self, raw: &RawPacket) -> Result<Applied, DecodeError> {
        self.apply_body(raw.id, &raw.body)
    }

    /// [`Tracker::apply`] with the packet id and body.
    ///
    /// # Errors
    /// See [`Tracker::apply`].
    pub fn apply_body(&mut self, packet_id: i32, body: &Bytes) -> Result<Applied, DecodeError> {
        self.apply_body_in(packet_id, body, &mut |_| None)
    }

    /// [`Tracker::apply_body`] with the world's beds: `sleep_height(bed)` is the sleep height of
    /// the bed block at `bed` (`AbstractBedBlock.getSleepHeight`: the top of its shape, 0.5625 for
    /// a bed), `None` when there is no bed there. Since 26.3 a sleeping position moves a living
    /// entity onto the bed (`y + height + 0.125`) only when a bed is there, and its first tick
    /// wakes it up when none is (see [`Tracker::tick_in`]); [`Tracker::apply_body`] assumes no
    /// beds. Before 26.3 the client puts the entity at `y + 0.6875` without looking, and
    /// `sleep_height` is not called.
    ///
    /// # Errors
    /// See [`Tracker::apply`].
    pub fn apply_body_in(
        &mut self,
        packet_id: i32,
        body: &Bytes,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    ) -> Result<Applied, DecodeError> {
        if !self.wants(packet_id) {
            return Ok(Applied::NotEntityPacket);
        }
        // A packet that moves one entity: its tick list membership follows the move at once
        // (the entity section changes in setPos), in packet order.
        let mover = matches!(
            packet_id,
            id::REL_ENTITY_MOVE
                | id::ENTITY_MOVE_LOOK
                | id::SYNC_ENTITY_POSITION
                | id::ENTITY_TELEPORT
                | id::ENTITY_LOOK
                | id::ENTITY_VELOCITY
                | id::ENTITY_METADATA
        )
        .then(|| Reader::new(body).read_varint().ok())
        .flatten();
        let out = self.apply_inner(packet_id, body, sleep_height);
        self.order_dirty = true;
        if let Some(eid) = mover {
            self.refresh_one(eid);
        }
        out
    }

    /// Tick list membership of one entity after it moved (a vehicle carries its passengers).
    fn refresh_one(&mut self, id: i32) {
        let Some(e) = self.store.map.get(&id) else {
            return;
        };

        if Some(id) == self.store.self_id || e.is_player() || self.ghosts.contains_key(&id) {
            return;
        }
        if self.chunks.contains_key(&self.member_chunk_one(e)) {
            self.start_ticking(id);
        } else {
            self.order.remove(&id);
        }
    }

    fn apply_inner(
        &mut self,
        packet_id: i32,
        body: &Bytes,
        sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    ) -> Result<Applied, DecodeError> {
        let r = &mut Reader::new(body);
        let ticking = (&self.chunks, &self.ghosts);
        let s = &mut self.store;
        let changed = match packet_id {
            id::DAMAGE_EVENT => {
                // LivingEntity.handleDamageEvent: the hurt animation (other entities: nothing).
                let eid = r.read_varint()?;
                let _source_type = r.read_varint()?;
                let cause = r.read_varint()? - 1;
                let known = s.map.get(&eid).is_some_and(|e| e.living);
                if known {
                    s.hurt(eid, (cause >= 0).then_some(cause));
                }
                known
            }
            id::REL_ENTITY_MOVE => relative(s, r, true, false)?,
            id::ENTITY_MOVE_LOOK => relative(s, r, true, true)?,
            id::ENTITY_LOOK => relative(s, r, false, true)?,
            id::SYNC_ENTITY_POSITION => sync(s, r, ticking)?,
            id::ENTITY_TELEPORT => teleport(s, r)?,
            id::ENTITY_VELOCITY => {
                let eid = r.read_varint()?;
                let v = LpVec3::read(r)?.to_vec3();
                match s.map.get_mut(&eid) {
                    Some(e) => {
                        e.velocity = v;
                        let ty = e.ty;
                        if !s.config.motion_types.is_empty() {
                            // lerpMotion -> setDeltaMovement.
                            e.m.set_flag(st::SETTLED, false);
                            s.set_motion(eid, ty, v);
                        }
                        s.event(Event::Velocity(eid));
                        true
                    }
                    None => false,
                }
            }
            id::ENTITY_HEAD_ROTATION => {
                let eid = r.read_varint()?;
                let b = r.read_i8()?;
                match s.map.get_mut(&eid) {
                    // `lerpHeadTo(yRot, 3)`; a no-op for non-living entities.
                    Some(e) if living(e) => {
                        e.m.head_target = angle(b);
                        e.m.head_steps = 3;
                        e.m.set_flag(st::SETTLED, false);
                        true
                    }
                    _ => false,
                }
            }
            id::ENTITY_DESTROY => {
                let mut any = false;
                for_each_varint(r, |eid| any |= s.remove(eid))?;
                any
            }
            id::ENTITY_STATUS => {
                let eid = r.read_i32()?;
                let status = r.read_i8()?;
                let keep = s.config.metadata;
                let known = match s.map.get_mut(&eid) {
                    Some(e) => {
                        // LivingEntity.handleEntityEvent(3): setHealth(0), die.
                        if status == 3 && e.living {
                            e.mark_dead();
                            e.m.set_flag(st::DEAD, true);
                            if keep {
                                e.meta.set(meta::HEALTH, MetaValue::Float(0.0));
                            }
                        }
                        true
                    }
                    None => false,
                };
                if known {
                    s.event(Event::Status { id: eid, status });
                }
                known
            }
            id::SPAWN_ENTITY => {
                let eid = r.clone().read_varint()?;
                let old = s.map.get(&eid).map(|e| e.uuid);
                let (applied, slot) = spawn(s, r, &self.chunks)?;
                let now = self.store.map.get(&eid).map(|e| e.uuid);
                match slot {
                    TickSlot::Ghost(id) => {
                        // A refused spawn: its id's slot (kept if already a member). An entity
                        // it replaced left the tick list first (`ClientLevel.removeEntity`), so
                        // the ghost then enters at the end.
                        if old.is_some() {
                            self.order.remove(&id);
                        }
                        self.ghosts.insert(id, ());
                        self.start_ticking(id);
                    }
                    TickSlot::Taken(id) => {
                        // A new entity enters at the end (one over a known id removes the old
                        // one first); a ghost's slot keeps its place.
                        if self.ghosts.remove(&id).is_none() {
                            self.order.remove(&id);
                        }
                        self.start_ticking(id);
                    }
                    TickSlot::None => {
                        if old.is_some() && now != old {
                            self.order.remove(&eid);
                        }
                    }
                }
                return Ok(applied);
            }
            id::ATTACH_ENTITY => {
                let eid = r.read_i32()?;
                let holder = r.read_i32()?;
                s.leash(eid, (holder != 0).then_some(holder))
            }
            id::SET_PASSENGERS => {
                let vehicle = r.read_varint()?;
                let start = r.position();
                for_each_varint(r, |_| {})?;
                let mut again = Reader::new(body);
                again.skip(start)?;
                if !s.map.contains_key(&vehicle) {
                    return Ok(Applied::Ignored);
                }
                let n = again.read_varint()?.max(0);
                let ids = (0..n).map_while(|_| again.read_varint().ok());
                let r = s.set_passengers(vehicle, ids);
                // Riding changes the body turn of mob vehicles: let every entity tick again.
                for e in s.map.values_mut() {
                    e.m.set_flag(st::SETTLED, false);
                }
                r
            }
            id::COLLECT => {
                let collected = r.read_varint()?;
                let collector = r.read_varint()?;
                let amount = r.read_varint()?;
                match s.map.get_mut(&collected) {
                    None => false,
                    Some(e) => {
                        let t = match e.ty {
                            EntityType::Registry(t) => t,
                            _ => u16::MAX,
                        };
                        let gone = match t {
                            data::ITEM => {
                                if e.m.item_count > 0 {
                                    e.m.item_count = e.m.item_count.wrapping_sub(amount);
                                    shrink_stack(e, amount);
                                }
                                e.m.item_count <= 0
                            }
                            data::EXPERIENCE_ORB => false,
                            _ => true,
                        };
                        s.event(Event::Collected {
                            collected,
                            collector,
                        });
                        if gone {
                            s.remove(collected);
                        }
                        true
                    }
                }
            }
            id::ENTITY_METADATA => metadata(s, r, sleep_height)?,
            id::ENTITY_UPDATE_ATTRIBUTES => attributes(s, r)?,
            id::ENTITY_EQUIPMENT => {
                let eid = r.read_varint()?;
                if !s.config.equipment && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let mut list: [Option<(usize, Option<Item>)>; 8] = Default::default();
                let mut n = 0;
                loop {
                    let b = r.read_u8()?;
                    let item = read_stack(r)?.map(|i| Item {
                        id: i.id,
                        count: i.count.clamp(0, 127) as i8,
                        damage: 0,
                        nbt: None,
                    });
                    if n < list.len() {
                        list[n] = Some((usize::from(b & 0x7F), item));
                        n += 1;
                    }
                    if b & 0x80 == 0 {
                        break;
                    }
                }
                match s.map.get_mut(&eid) {
                    Some(e) => {
                        let eq = e.equipment.get_or_insert_with(Default::default);
                        for (slot, item) in list.into_iter().flatten() {
                            if let Some(dst) = eq.get_mut(slot) {
                                *dst = item;
                            }
                        }
                        s.event(Event::Equipment(eid));
                        true
                    }
                    None => false,
                }
            }
            id::ENTITY_EFFECT => {
                let eid = r.read_varint()?;
                if !s.config.effects && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let effect = Effect {
                    id: r.read_varint()? as u8,
                    amplifier: r.read_varint()?.clamp(-128, 127) as i8,
                    duration: r.read_varint()?,
                    flags: r.read_u8()?,
                };
                set_effect(s, eid, effect)
            }
            id::REMOVE_ENTITY_EFFECT => {
                let eid = r.read_varint()?;
                if !s.config.effects && !kept(s, eid) {
                    return Ok(Applied::Ignored);
                }
                let eff = r.read_varint()? as u8;
                remove_effect(s, eid, eff)
            }
            id::PLAYER_INFO => {
                player_info(s, r)?;
                // Game modes feed Player.tick (spectators leave the ground).
                for e in s.map.values_mut() {
                    if e.is_player() {
                        e.m.set_flag(st::SETTLED, false);
                    }
                }
                true
            }
            id::PLAYER_REMOVE => {
                let n = r.read_varint()?;
                let n = r.check_count(i64::from(n), 16)?;
                for _ in 0..n {
                    let uuid = r.read_uuid()?;
                    let Some(t) = s.tab(&uuid) else {
                        continue;
                    };
                    let (gm, generation) = (t.game_mode, t.generation);
                    let name: Box<str> = Box::from(t.name);
                    // Player entities keep their profile (the name) and, once they looked the
                    // entry up, the tab list object (frozen game mode).
                    for e in s.map.values_mut() {
                        if e.m.info_gen == generation {
                            e.m.frozen_game_mode = gm as i8;
                        }
                        if e.is_player()
                            && e.uuid == uuid
                            && (e.m.info_gen == 0 || e.m.info_gen == generation)
                            && e.links.as_ref().is_none_or(|l| l.profile_name.is_none())
                        {
                            e.links_mut().profile_name = Some(name.clone());
                        }
                    }
                    s.tab_remove(&uuid);
                }
                s.event(Event::PlayerList);
                true
            }
            id::MAP_CHUNK => {
                let (x, z) = (r.read_i32()?, r.read_i32()?);
                self.mark_column_loaded(x, z);
                return Ok(Applied::Ignored);
            }
            id::UNLOAD_CHUNK => {
                let k = r.read_i64()? as u64;
                self.chunks.remove(&k);
                self.column_unloaded(k);
                return Ok(Applied::Ignored);
            }
            id::LOGIN => {
                let p = Login::decode(r)?;
                s.clear();
                s.set_self(p.entity_id);
                self.chunks.clear();
                self.ghosts.clear();
                self.order.clear();
                self.start_ticking(p.entity_id);
                self.dimension = p.world_state.name.to_string();
                true
            }
            id::RESPAWN => {
                let p = Respawn::decode(r)?;
                // A new client player: effects and equipment reset; metadata is copied only with
                // the keep-entity-data flag (2).
                if let Some(me) = s.self_id.and_then(|i| s.map.get_mut(&i)) {
                    me.clear_effects();
                    me.equipment = None;
                    if p.copy_metadata & 2 == 0 {
                        me.meta.clear();
                    }
                }
                let me = s.self_id;
                if *p.world_state.name != *self.dimension {
                    s.clear();
                    self.chunks.clear();
                    self.ghosts.clear();
                    self.order.clear();
                    self.dimension = p.world_state.name.to_string();
                } else if let Some(me) = me {
                    // The new player object is added after the others.
                    self.order.remove(&me);
                }
                if let Some(me) = me {
                    self.start_ticking(me);
                }
                true
            }
            _ => return Ok(Applied::NotEntityPacket),
        };
        Ok(if changed {
            Applied::Changed
        } else {
            Applied::Ignored
        })
    }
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
fn jclamp(v: f32, min: f32, max: f32) -> f32 {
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
type TickSide<'a> = (
    &'a mut SteppedTable,
    &'a mut Fast<i32, [i32; 3]>,
    &'a mut Fast<i32, [f64; 3]>,
);

fn tick_entity(
    e: &mut Entity,
    (table, sleeping, motions): TickSide<'_>,
    sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
    carrying_mob: bool,
    no_collision: &mut impl FnMut(&Entity, [f64; 6]) -> bool,
) {
    let old = e.pos;
    let was_interpolating = e.m.steps > 0;
    // 26.3 living entities: an entry outlives its queue by one tick (vanilla's `cancel`).
    let queued = super::PATHS && !table.is_empty() && table.contains_key(&e.id);
    if queued {
        stepped_tick(e, table, no_collision);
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
    }
    let sleeping = if t.name == "fox" {
        e.m.fox_flags & 0x20 != 0
    } else {
        e.m.flag(st::SLEEPING)
    };
    if sleeping {
        set_xrot(e, 0.0);
    }
    // refreshDirtyAttributes, at the end of LivingEntity.tick.
    if e.m.flag(st::SCALE_DIRTY) {
        e.m.set_flag(st::SCALE_DIRTY, false);
        {
            let d = compute_dims(e);
            e.m.set_dims(d);
        }
    }
    e.m.set_flag(st::SETTLED, settled);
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
fn player_tick(e: &mut Entity, tabs: crate::store::Tabs<'_>) {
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
fn game_mode(tabs: crate::store::Tabs<'_>, e: &Entity) -> Option<i32> {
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

/// What a spawn did to vanilla's id-keyed tick list.
enum TickSlot {
    None,
    /// A refused (duplicate UUID) spawn that still entered the tick list.
    Ghost(i32),
    /// A ticking spawn took its id's slot.
    Taken(i32),
}

fn spawn(s: &mut Entities, r: &mut Reader<'_>, chunks: &Fast<u64, ()>) -> R<(Applied, TickSlot)> {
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
        if td.name == "warden" && data == 1 {
            e.m.pose = 13; // emerging
        }
    } else {
        snap_to(&mut e, pos, yaw, pitch);
        e.head_yaw = e.yaw;
    }
    let d = compute_dims(&e);
    e.m.set_dims(d);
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
/// step (the first to `base`). Returns the end position; the steps land in `path` only when
/// `keep` (a stepped interpolation needs them).
fn read_vec_delta(
    r: &mut Reader<'_>,
    steps: u32,
    base: [f64; 3],
    keep: bool,
    path: &mut Vec<PathStep>,
) -> R<[f64; 3]> {
    if steps == 0 {
        return Ok(decode_delta(
            base,
            [r.read_i16()?, r.read_i16()?, r.read_i16()?],
        ));
    }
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
    Ok(p)
}

#[inline]
fn relative(s: &mut Entities, r: &mut Reader<'_>, pos: bool, look: bool) -> R<bool> {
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
    let end = match stepped {
        Some(n) => {
            let target = s.map.get(&eid).filter(|_| Some(eid) != me);
            let (b, keep) = target.map_or(([0.0; 3], false), |e| {
                (
                    base(e),
                    stepped_type(e.m.td) && !controlled(me, s.steered, e),
                )
            });
            Some(read_vec_delta(r, n, b, keep, &mut path)?)
        }
        None => None,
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
            &path,
            rot.map(|r| r.0),
            rot.map(|r| r.1),
        );
    } else if let Some((y, x)) = rot {
        move_or_interpolate(e, &mut s.stepped, None, &[], Some(y), Some(x));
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

fn sync(
    s: &mut Entities,
    r: &mut Reader<'_>,
    (chunks, ghosts): (&Fast<u64, ()>, &Fast<i32, ()>),
) -> R<bool> {
    let eid = r.read_varint()?;
    let mut path: Vec<PathStep> = Vec::new();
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
            end
        } else {
            [r.read_f64()?, r.read_f64()?, r.read_f64()?]
        };
        (p, r.read_f32()?, r.read_f32()?)
    } else {
        let (p, _, y, x) = pmr(r)?;
        (p, y, x)
    };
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
        let far = dist_sqr(e.pos, p) > 4096.0;
        let ticking =
            e.is_player() || chunks.contains_key(&chunk_of(e.pos)) || ghosts.contains_key(&eid);
        if ticking && !far {
            move_or_interpolate(e, &mut s.stepped, Some(p), &path, Some(y), Some(x));
        } else {
            snap_to(e, p, y, x);
        }
        e.on_ground = on_ground;
        stamp_move(e, now);
    }
    s.event(Event::Moved(eid));
    Ok(true)
}

fn teleport(s: &mut Entities, r: &mut Reader<'_>) -> R<bool> {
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
        e.pos = p;
        set_yrot(e, y);
        set_xrot(e, x);
    } else {
        move_or_interpolate(e, &mut s.stepped, Some(p), &[], Some(y), Some(x));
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

/// The value of one metadata entry: stored (owned) when wanted, else skipped. Size keys are
/// returned through `keys`.
struct Keys {
    pose: Option<u8>,
    baby: Option<bool>,
    slime: Option<i32>,
    stand: Option<u8>,
    fox: Option<u8>,
    bed: Option<Option<[i32; 3]>>,
    count: Option<i32>,
    stack: Option<Option<ItemStack>>,
    health: Option<f32>,
}

fn block_pos(v: i64) -> [i32; 3] {
    // BlockPos.of(long): x 26 bits, z 26 bits, y 12 bits.
    [
        (v >> 38) as i32,
        ((v << 52) >> 52) as i32,
        ((v << 26) >> 38) as i32,
    ]
}

/// Copies `[start, end)` of the packet out (stored values never pin a packet buffer).
fn owned(r: &Reader<'_>, start: usize) -> Bytes {
    Bytes::copy_from_slice(&r.bytes_since(start))
}

fn read_value(
    r: &mut Reader<'_>,
    index: u8,
    ty: u32,
    td: &EntityTypeData,
    keep: bool,
    keys: &mut Keys,
) -> R<Option<MetaValue>> {
    let live = td.is_living();
    let v = match ty {
        0 => {
            let b = r.read_i8()?;
            if td.flags_meta == Some(index) {
                keys.stand = Some(b as u8);
            }
            if index == FOX_FLAGS && td.name == "fox" {
                keys.fox = Some(b as u8);
            }
            MetaValue::Byte(b)
        }
        1 => {
            let n = r.read_varint()?;
            if td.size_meta == Some(index) {
                keys.slime = Some(n);
            }
            MetaValue::VarInt(n)
        }
        2 => MetaValue::Long(r.read_varlong()?),
        3 => {
            let f = r.read_f32()?;
            if !keep && live && index == meta::HEALTH {
                // Without the store, `alive` keeps this one fact.
                keys.health = Some(f);
            }
            MetaValue::Float(f)
        }
        4 => {
            if !keep {
                skip_string(r)?;
                return Ok(None);
            }
            MetaValue::String(own_str(r)?)
        }
        5 => {
            let start = r.position();
            AnonNbt::read(r)?;
            if !keep {
                return Ok(None);
            }
            MetaValue::Component(owned(r, start))
        }
        6 => {
            if r.read_bool()? {
                let start = r.position();
                AnonNbt::read(r)?;
                if !keep {
                    return Ok(None);
                }
                MetaValue::OptComponent(Some(owned(r, start)))
            } else {
                MetaValue::OptComponent(None)
            }
        }
        7 => {
            let start = r.position();
            let s = read_stack(r)?;
            let is_item = td.id == data::ITEM && index == meta::ITEM;
            if is_item {
                keys.count = Some(s.as_ref().map_or(0, |s| s.count));
            }
            if !keep && !is_item {
                return Ok(None);
            }
            // Re-read from an owned copy: the stored stack must not pin the packet buffer.
            let copy = owned(r, start);
            let s = read_stack(&mut Reader::new(&copy))?;
            if is_item {
                keys.stack = Some(s.clone());
            }
            if !keep {
                return Ok(None);
            }
            MetaValue::Stack(s)
        }
        8 => {
            let b = r.read_bool()?;
            if td.baby_meta == Some(index) {
                keys.baby = Some(b);
            }
            MetaValue::Bool(b)
        }
        9 => MetaValue::Rotation([r.read_f32()?, r.read_f32()?, r.read_f32()?]),
        10 => MetaValue::BlockPos(block_pos(r.read_i64()?)),
        11 => {
            let p = if r.read_bool()? {
                Some(block_pos(r.read_i64()?))
            } else {
                None
            };
            if live && index == meta::SLEEPING_POS {
                keys.bed = Some(p);
            }
            MetaValue::OptBlockPos(p)
        }
        12 => MetaValue::Direction(r.read_varint()?),
        13 => MetaValue::OptUuid(if r.read_bool()? {
            Some(r.read_uuid()?)
        } else {
            None
        }),
        14 => MetaValue::BlockState(r.read_varint()?),
        18 => MetaValue::VillagerData([r.read_varint()?, r.read_varint()?, r.read_varint()?]),
        19 => MetaValue::OptVarInt(r.read_varint()?),
        20 => {
            let p = r.read_varint()?;
            if index == meta::POSE {
                // Pose.BY_ID: out-of-range ids read as standing.
                keys.pose = Some(if (0..18).contains(&p) { p as u8 } else { 0 });
            }
            MetaValue::Pose(p)
        }
        21..=32 | 35..=38 | 42 => MetaValue::Enum(ty as u8, r.read_varint()?),
        // 26.3: `dye_color`.
        43 if super::PATHS => MetaValue::Enum(ty as u8, r.read_varint()?),
        39 => MetaValue::Vector3([r.read_f32()?, r.read_f32()?, r.read_f32()?]),
        40 => MetaValue::Quaternion([r.read_f32()?, r.read_f32()?, r.read_f32()?, r.read_f32()?]),
        15 | 16 | 17 | 33 | 34 | 41 => {
            let start = r.position();
            skip_complex(r, ty)?;
            if !keep {
                return Ok(None);
            }
            MetaValue::Raw(ty as u8, owned(r, start))
        }
        _ => return Err(DecodeError::Invalid("unknown metadata serializer")),
    };
    Ok(keep.then_some(v))
}

/// Skips the values with a complex layout using the generated decoders.
fn skip_complex(r: &mut Reader<'_>, ty: u32) -> R<()> {
    use super::proto::types::{
        EntityMetadataPaintingVariant, GlobalPos, Particle, ResolvableProfile,
    };
    match ty {
        15 => {
            r.read_varint()?;
        }
        16 => {
            Particle::decode(r)?;
        }
        17 => {
            let n = r.read_varint()?;
            let n = r.check_count(i64::from(n), 1)?;
            for _ in 0..n {
                Particle::decode(r)?;
            }
        }
        33 => {
            if r.read_bool()? {
                GlobalPos::decode(r)?;
            }
        }
        34 => {
            // Holder: registry id + 1, or 0 and the variant inline.
            if r.read_varint()? == 0 {
                EntityMetadataPaintingVariant::decode(r)?;
            }
        }
        41 => {
            ResolvableProfile::decode(r)?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn metadata(
    s: &mut Entities,
    r: &mut Reader<'_>,
    sleep_height: &mut dyn FnMut([i32; 3]) -> Option<f64>,
) -> R<bool> {
    let eid = r.read_varint()?;
    let Some(e) = s.map.get(&eid) else {
        return Ok(false);
    };
    let Some(td) = e.m.td.or_else(|| data::entity_type(data::PLAYER)) else {
        return Ok(false);
    };
    let keep = s.config.metadata;
    let mut keys = Keys {
        pose: None,
        baby: None,
        slime: None,
        stand: None,
        fox: None,
        bed: None,
        count: None,
        stack: None,
        health: None,
    };
    let mut scratch = std::mem::take(&mut s.scratch);
    scratch.clear();
    let res = (|| -> R<()> {
        loop {
            let index = r.read_u8()?;
            if index == 0xFF {
                return Ok(());
            }
            let ty = r.read_varint()? as u32;
            if let Some(v) = read_value(r, index, ty, td, keep, &mut keys)? {
                scratch.push((index, v));
            }
        }
    })();
    if res.is_ok()
        && let Some(e) = s.map.get_mut(&eid)
    {
        e.meta.set_from(&mut scratch, |_| true);
        e.m.set_flag(st::SETTLED, false);
        let resize = keys.pose.is_some()
            || keys.baby.is_some()
            || keys.stand.is_some()
            || keys.slime.is_some();
        if let Some(p) = keys.pose {
            e.m.pose = p;
        }
        if let Some(b) = keys.baby {
            e.m.set_flag(st::BABY, b);
        }
        if let Some(f) = keys.stand {
            e.m.stand_flags = f;
        }
        if let Some(f) = keys.fox {
            e.m.fox_flags = f;
        }
        if let Some(n) = keys.slime {
            e.m.slime_size = n;
            // Slime.onSyncedDataUpdated: setYRot(yHeadRot), yBodyRot = yHeadRot.
            set_yrot(e, e.head_yaw);
            e.m.body_yaw = e.head_yaw;
        }
        if resize {
            {
                let d = compute_dims(e);
                e.m.set_dims(d);
            }
        }
        if let Some(b) = keys.bed {
            e.m.set_flag(st::SLEEPING, b.is_some());
            if super::PATHS {
                // 26.3 LivingEntity.setPosToBed: only onto a bed block; the first tick checks
                // the bed again (and wakes the entity up without one).
                match b {
                    Some(b) => {
                        if let Some(h) = sleep_height(b) {
                            e.pos = [
                                f64::from(b[0]) + 0.5,
                                f64::from(b[1]) + h + 0.125,
                                f64::from(b[2]) + 0.5,
                            ];
                        }
                        if !e.m.flag(st::TICKED) {
                            s.sleeping.insert(eid, b);
                        }
                    }
                    None => {
                        if !s.sleeping.is_empty() {
                            s.sleeping.remove(&eid);
                        }
                    }
                }
            } else if let Some(b) = b {
                // LivingEntity.setPosToBed.
                e.pos = [
                    f64::from(b[0]) + 0.5,
                    f64::from(b[1]) + 0.6875,
                    f64::from(b[2]) + 0.5,
                ];
            }
        }
        if let Some(h) = keys.health {
            // LivingEntity.isAlive: getHealth() > 0 (NaN is not alive).
            let alive = h > 0.0;
            e.m.set_flag(st::DEAD, !alive);
        }
        if let Some(c) = keys.count {
            e.m.item_count = c;
            if !keep && let Some(st) = keys.stack.take() {
                e.meta.set(meta::ITEM, MetaValue::Stack(st));
            }
        }
        s.event(Event::Metadata(eid));
    }
    s.scratch = scratch;
    res?;
    Ok(true)
}

fn attributes(s: &mut Entities, r: &mut Reader<'_>) -> R<bool> {
    let eid = r.read_varint()?;
    let n = r.read_varint()?;
    let n = r.check_count(i64::from(n), 10)?;
    let mut scale = None;
    for _ in 0..n {
        let attr = r.read_varint()?;
        let base = r.read_f64()?;
        let m = r.read_varint()?;
        let m = r.check_count(i64::from(m), 10)?;
        let (mut add, mut mul_base, mut mul_total) = (Vec::new(), Vec::new(), Vec::new());
        let want = attr == SCALE_ATTRIBUTE;
        for _ in 0..m {
            skip_string(r)?;
            let amount = r.read_f64()?;
            let op = r.read_varint()?;
            if want {
                match op {
                    0 => add.push(amount),
                    1 => mul_base.push(amount),
                    _ => mul_total.push(amount),
                }
            }
        }
        if want {
            // AttributeInstance.calculateValue (modifiers in packet order), then the
            // RangedAttribute clamp [0.0625, 16].
            let mut b = base;
            for a in &add {
                b += a;
            }
            let mut v = b;
            for a in &mul_base {
                v += b * a;
            }
            for a in &mul_total {
                v *= 1.0 + a;
            }
            let v = if v.is_nan() {
                0.0625
            } else {
                v.clamp(0.0625, 16.0)
            };
            scale = Some(v as f32);
        }
    }
    let Some(e) = s.map.get_mut(&eid) else {
        return Ok(false);
    };
    if !living(e) {
        return Ok(false);
    }
    if let Some(v) = scale {
        e.m.scale = match e.m.td.map(|t| t.name) {
            Some("ender_dragon") => 1.0,
            Some("happy_ghast") => v.min(1.0),
            _ => v,
        };
        e.m.set_flag(st::SCALE_DIRTY, true);
        e.m.set_flag(st::SETTLED, false);
    }
    Ok(true)
}

fn shrink_stack(e: &mut Entity, amount: i32) {
    if let Some(MetaValue::Stack(Some(st))) = e
        .meta
        .entries_mut()
        .find(|(i, _)| *i == meta::ITEM)
        .map(|(_, v)| v)
    {
        st.count = st.count.wrapping_sub(amount);
    }
}

/// 26.1 `player_info` (update): an action bitset (enum order), then per entry the fields of every
/// set action. `ADD_PLAYER` only adds unknown profiles (`putIfAbsent`); the other actions apply
/// to the entry the client has.
fn player_info(s: &mut Entities, r: &mut Reader<'_>) -> R<()> {
    let actions = r.read_u8()?;
    let n = r.read_varint()?;
    let n = r.check_count(i64::from(n), 16)?;
    let has = |bit: u8| actions & (1 << bit) != 0;
    for _ in 0..n {
        let uuid = r.read_uuid()?;
        if has(0) {
            let name = r.read_string()?;
            let props = r.read_varint()?;
            let props = r.check_count(i64::from(props), 3)?;
            let mut textures = None;
            for _ in 0..props {
                if s.config.skins {
                    let key = r.read_string()?;
                    let value = r.read_string()?;
                    if &*key == "textures" {
                        textures = Some(Box::<str>::from(&*value));
                    }
                } else {
                    skip_string(r)?;
                    skip_string(r)?;
                }
                if r.read_bool()? {
                    skip_string(r)?;
                }
            }
            let next = s.generations.wrapping_add(1).max(1);
            let fresh = !s.tab_has(&uuid);
            if fresh {
                s.generations = next;
            }
            if s.lite_mode() {
                s.lite_add(uuid, &name, 0, next, false);
            } else {
                s.players.entry(uuid).or_insert(PlayerInfo {
                    name: Box::from(&*name),
                    game_mode: 0,
                    ping: 0,
                    display_name: None,
                    textures,
                    display_name_nbt: None,
                    listed: false,
                    list_order: 0,
                    generation: next,
                });
            }
        }
        if has(1) && r.read_bool()? {
            // Chat session: id, key expiry, key bytes, key signature.
            r.read_uuid()?;
            r.read_i64()?;
            let k = r.read_len_varint(r.remaining())?;
            r.skip(k)?;
            let k = r.read_len_varint(r.remaining())?;
            r.skip(k)?;
        }
        // GameType.byId: out-of-range ids read as survival.
        let gm = if has(2) {
            Some(
                Some(r.read_varint()?)
                    .filter(|g| (0..4).contains(g))
                    .unwrap_or(0),
            )
        } else {
            None
        };
        let listed = if has(3) { Some(r.read_bool()?) } else { None };
        let ping = if has(4) { Some(r.read_varint()?) } else { None };
        let display = if has(5) {
            Some(if r.read_bool()? {
                let start = r.position();
                AnonNbt::read(r)?;
                Some(owned(r, start))
            } else {
                None
            })
        } else {
            None
        };
        let order = if has(6) { Some(r.read_varint()?) } else { None };
        if has(7) {
            r.read_bool()?;
        }
        if let Some(g) = gm {
            s.lite_game_mode(&uuid, g);
        }
        if let Some(p) = s.players.get_mut(&uuid) {
            if let Some(g) = gm {
                p.game_mode = g;
            }
            if let Some(l) = listed {
                p.listed = l;
            }
            if let Some(l) = ping {
                p.ping = l;
            }
            if let Some(d) = display {
                p.display_name_nbt = d;
            }
            if let Some(o) = order {
                p.list_order = o;
            }
        }
    }
    s.event(Event::PlayerList);
    Ok(())
}

/// The packet coordinates of a 26.1 entity (`VecDeltaCodec` base: the last spawn, relative move
/// or position sync; teleports do not change it).
#[must_use]
pub fn server_position(e: &Entity) -> [f64; 3] {
    base(e)
}

/// The interpolation target and its `(yRot, xRot)` while an interpolation is active.
#[must_use]
pub fn interpolation_target(e: &Entity) -> Option<([f64; 3], [f32; 2])> {
    (e.m.steps > 0).then_some((e.m.target, e.m.target_rot))
}

/// The type facts from ghast-data.
#[must_use]
pub fn entity_type(e: &Entity) -> Option<&'static EntityTypeData> {
    e.m.td
}

/// Pick radius (`getPickRadius`, 0 for every 26.1 type).
#[must_use]
pub fn pick_radius(e: &Entity) -> f32 {
    e.m.td
        .and_then(|t| t.size)
        .map_or(0.0, |s| s.targeting_margin)
}

/// `yBodyRot` of mobs with the default body control and armor stands (exact); other entities
/// keep their spawn value (players turn their body from movement, not modelled).
#[must_use]
pub fn body_yaw(e: &Entity) -> f32 {
    e.m.body_yaw
}

/// The pose id (`Pose`: 0 standing, 2 sleeping, 3 swimming, 5 crouching, 10 sitting, ...).
#[must_use]
pub fn pose(e: &Entity) -> u8 {
    e.m.pose
}

/// The `minecraft:scale` value the client uses for the entity's size.
#[must_use]
pub fn scale(e: &Entity) -> f32 {
    e.m.scale
}

/// Stack size of an item entity (0 before its stack arrived).
#[must_use]
pub fn item_count(e: &Entity) -> i32 {
    e.m.item_count
}

/// The stack of an item entity (always kept for item entities).
#[must_use]
pub fn item_stack(e: &Entity) -> Option<&ItemStack> {
    match e.meta.get(meta::ITEM)? {
        MetaValue::Stack(s) if e.ty == EntityType::Registry(data::ITEM) => s.as_ref(),
        _ => None,
    }
}

/// 26.1 health of a living entity (with [`Config::metadata`]).
#[must_use]
pub fn health(e: &Entity) -> Option<f32> {
    e.metadata().float(meta::HEALTH)
}

/// Vanilla `LivingEntity.isAlive` as far as the packets tell (removed entities are not
/// tracked): `false` once the server sent a health that is not above 0 (NaN included), `true`
/// for other entities and before any health arrived. Kept with and without [`Config::metadata`].
#[must_use]
pub fn alive(e: &Entity) -> bool {
    if !living(e) {
        return true;
    }
    match health(e) {
        Some(h) => h > 0.0,
        None => !e.m.flag(st::DEAD),
    }
}

/// 26.1 entity flags byte (0 when unknown).
#[must_use]
pub fn flags(e: &Entity) -> u8 {
    e.metadata().byte(meta::FLAGS).unwrap_or(0) as u8
}

/// 26.1 custom name (raw network NBT text component).
#[must_use]
pub fn custom_name(e: &Entity) -> Option<&Bytes> {
    match e.metadata().get(meta::CUSTOM_NAME)? {
        MetaValue::OptComponent(Some(b)) => Some(b),
        _ => None,
    }
}

/// Static type information from ghast-data.
#[must_use]
pub fn info(t: EntityType) -> Option<&'static ghast_data::EntityInfo> {
    match t {
        EntityType::Registry(id) => super::data::entity(id),
        EntityType::Player => super::data::entity(data::PLAYER),
        _ => None,
    }
}

pub(crate) fn class(e: &Entity) -> EntityClass {
    match e.ty {
        EntityType::Player => EntityClass::Player,
        EntityType::Registry(data::ITEM) => EntityClass::Item,
        EntityType::Registry(data::EXPERIENCE_ORB) => EntityClass::ExperienceOrb,
        EntityType::Registry(data::PAINTING) => EntityClass::Painting,
        _ if e.living => EntityClass::Mob,
        _ => EntityClass::Object,
    }
}

pub(crate) fn vanilla_size(e: &Entity) -> Option<&'static ghast_data::VanillaEntitySize> {
    e.m.td.and_then(|t| t.size)
}

/// The client's cached dimensions (`Entity.dimensions`).
pub(crate) fn dimensions(e: &Entity) -> Option<ghast_data::EntityDimensions> {
    e.m.dims()
}

/// `getDimensions(getPose())`: variant (baby flag, slime size, armor stand flags), pose, scale.
fn compute_dims(e: &Entity) -> Option<ghast_data::EntityDimensions> {
    let t = e.m.td?;
    let m = &e.m;
    let (variant, slime) = if t.size_meta.is_some() {
        ("default", Some(m.slime_size))
    } else if t.flags_meta.is_some() {
        let f = m.stand_flags;
        let v = match (f & 0x01 != 0, f & 0x10 != 0) {
            (true, true) => "small_marker",
            (false, true) => "marker",
            (true, false) => "small",
            _ => "default",
        };
        (v, None)
    } else if t.baby_meta.is_some() && m.flag(st::BABY) {
        ("baby", None)
    } else {
        ("default", None)
    };
    let d = t.dimensions(variant, slime, i32::from(m.pose))?;
    if t.is_living() && m.pose != 2 {
        let fixed = t.flags & type_flags::FIXED != 0
            || variant.ends_with("marker")
            || t.fixed_poses & (1 << m.pose) != 0;
        return Some(EntityTypeData::scaled(d, m.scale, fixed));
    }
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client motion of the motion types stays bounded: entries go when the entity is
    /// removed, respawned under its id or has run out, however many come and go.
    #[test]
    fn client_motions_stay_bounded() {
        use bytes::BufMut;
        use ghast_protocol::codec::McWrite as _;
        let pig = data::entity_by_name("pig").unwrap().id;
        static TYPES: std::sync::OnceLock<[u16; 1]> = std::sync::OnceLock::new();
        let types = TYPES.get_or_init(|| [pig]);
        let mut t = Tracker::new(Config::default().with_motion_types(types));
        for x in -2..=2 {
            for z in -2..=2 {
                let mut b = bytes::BytesMut::new();
                b.put_i32(x);
                b.put_i32(z);
                t.apply_body(id::MAP_CHUNK, &b.freeze()).unwrap();
            }
        }
        let spawn = |t: &mut Tracker, eid: i32| {
            let mut b = bytes::BytesMut::new();
            b.put_varint(eid);
            b.put_u128(0x7000 + eid as u128);
            b.put_varint(i32::from(pig));
            for v in [f64::from(eid % 20), 64.0, 0.5] {
                b.put_f64(v);
            }
            LpVec3::from_vec3([0.2, -0.0784, 0.1]).write(&mut b);
            b.put_slice(&[0, 0, 0]);
            b.put_varint(0);
            t.apply_body(id::SPAWN_ENTITY, &b.freeze()).unwrap();
        };
        let remove = |t: &mut Tracker, ids: &[i32]| {
            let mut b = bytes::BytesMut::new();
            b.put_varint(ids.len() as i32);
            for &i in ids {
                b.put_varint(i);
            }
            t.apply_body(id::ENTITY_DESTROY, &b.freeze()).unwrap();
        };
        for round in 0..50 {
            let ids: Vec<i32> = (0..100).map(|k| 10 + round * 100 + k).collect();
            for &i in &ids {
                spawn(&mut t, i);
            }
            // Some respawn under the same id, some are pushed.
            for &i in ids.iter().step_by(7) {
                spawn(&mut t, i);
                t.push_motion(i, [0.05, 0.05]);
            }
            assert!(t.store.motions.len() <= 100, "{}", t.store.motions.len());
            t.tick();
            remove(&mut t, &ids[..50]);
            assert!(t.store.motions.len() <= 50);
            remove(&mut t, &ids[50..]);
            assert!(t.store.motions.is_empty());
        }
        // Left alone, a motion runs out and its entry goes.
        spawn(&mut t, 1);
        for _ in 0..400 {
            t.tick();
        }
        assert!(t.store.motions.is_empty());
        assert_eq!(t.client_motion(1), Some([0.0; 3]));
    }

    #[test]
    fn java_round_and_delta_codec() {
        assert_eq!(jround(2.5), 3);
        assert_eq!(jround(-2.5), -2);
        assert_eq!(jround(-2.500_000_1), -3);
        assert_eq!(jround(0.499_999_999_999_999_94), 0);
        assert_eq!(jround(f64::NAN), 0);
        assert_eq!(jround(-0.5), 0);
        assert_eq!(jround(-0.500_000_000_000_000_1), -1);
        assert_eq!(jround(1e300), i64::MAX);
        assert_eq!(jround(-4.5e15 - 1.0), -4_500_000_000_000_001);
        for i in -2000..2000 {
            let x = f64::from(i) * 0.137_5 + 1e-3 * f64::from(i % 7);
            assert_eq!(jround(x), (x + 0.5).floor() as i64, "{x}");
            assert_eq!(mth_floor(x), x.floor() as i32, "{x}");
        }
        let b = [1.0 / 3.0, -7.25, 1e-9];
        assert_eq!(decode_delta(b, [0; 3]), b);
        let d = decode_delta(b, [4096, 0, -1]);
        assert_eq!(d[0], (1365.0 + 4096.0) / 4096.0);
        assert_eq!(d[1].to_bits(), b[1].to_bits());
        assert_eq!(d[2], -1.0 / 4096.0);
    }

    fn varint(out: &mut Vec<u8>, v: i32) {
        let mut v = v as u32;
        loop {
            if v < 0x80 {
                out.push(v as u8);
                return;
            }
            out.push((v as u8 & 0x7F) | 0x80);
            v >>= 7;
        }
    }

    /// Spawns `eid` (type `ty`) and sends it `entries` as one metadata packet.
    fn spawn_with(t: &mut Tracker, eid: i32, ty: u16, entries: &[u8]) {
        let mut b = Vec::new();
        varint(&mut b, eid);
        b.extend_from_slice(&(0x1000_u128 + eid as u128).to_be_bytes());
        varint(&mut b, i32::from(ty));
        for c in [0.5, 64.0, 0.5_f64] {
            b.extend_from_slice(&c.to_be_bytes());
        }
        b.extend_from_slice(&[0, 0, 0, 0]); // zero LpVec3, pitch, yaw, head
        varint(&mut b, 0);
        let spawned = t.apply_body(id::SPAWN_ENTITY, &Bytes::from(b)).unwrap();
        assert_eq!(spawned, Applied::Changed);
        let mut m = Vec::new();
        varint(&mut m, eid);
        m.extend_from_slice(entries);
        m.push(0xFF);
        assert_eq!(
            t.apply_body(id::ENTITY_METADATA, &Bytes::from(m)).unwrap(),
            Applied::Changed
        );
    }

    /// Pins what one tracked entity costs (map slot + heap) so a change cannot silently grow
    /// it. A player with what a server sends at spawn (health, skin parts), a zombie with its
    /// health.
    #[test]
    fn bytes_per_tracked_entity() {
        // Health (index 9, float 20.0) and the skin parts byte (index 16).
        let mut player = vec![9, 3];
        player.extend_from_slice(&20.0_f32.to_be_bytes());
        player.extend_from_slice(&[16, 0, 0x7F]);
        let mut zombie = vec![9, 3];
        zombie.extend_from_slice(&20.0_f32.to_be_bytes());
        let mut t = Tracker::new(Config::default().with_player_list(false));
        spawn_with(&mut t, 10, data::PLAYER, &player);
        let ty = |n| data::entity_by_name(n).unwrap().id;
        spawn_with(&mut t, 11, ty("zombie"), &zombie);
        let slot = std::mem::size_of::<(i32, Entity)>();
        let p = t.get(10).unwrap();
        let z = t.get(11).unwrap();
        assert_eq!(p.metadata().len(), 2);
        let (pb, zb) = (slot + p.heap_bytes(), slot + z.heap_bytes());
        eprintln!(
            "slot {slot} B; player {pb} B ({} heap), zombie {zb} B ({} heap)",
            p.heap_bytes(),
            z.heap_bytes()
        );
        // 0.4.3: slot 240 B, metadata block 448 B (four-entry capacity), state 120 B: 808 B.
        // 0.4.8: + 8 B (the client view's pointer).
        assert!(slot <= 184, "{slot}");
        assert!(pb <= 528, "player {pb}");
        assert!(zb <= 416, "zombie {zb}");
        // Without the metadata store (`Config::metadata` off): slot and state only.
        let mut t = Tracker::new(
            Config::default()
                .with_player_list(false)
                .with_metadata(false),
        );
        spawn_with(&mut t, 10, data::PLAYER, &player);
        let p = t.get(10).unwrap();
        assert!(p.metadata().is_empty());
        let lean = slot + p.heap_bytes();
        eprintln!("without the metadata store: player {lean} B");
        assert!(lean <= 304, "player {lean}");
    }

    fn destroy(t: &mut Tracker, ids: &[i32]) {
        let mut b = Vec::new();
        varint(&mut b, ids.len() as i32);
        for &id in ids {
            varint(&mut b, id);
        }
        t.apply_body(id::ENTITY_DESTROY, &Bytes::from(b)).unwrap();
    }

    /// A steady crowd with fresh ids does not grow the tables (deletion markers would double
    /// them), and a crowd that leaves gives the memory back.
    #[test]
    fn tables_follow_the_live_crowd() {
        let zombie = data::entity_by_name("zombie").unwrap().id;
        let mut t = Tracker::new(Config::default().with_metadata(false));
        for x in -2..=2 {
            for z in -2..=2 {
                t.mark_column_loaded(x, z);
            }
        }
        let health = [9, 3, 0x41, 0xA0, 0, 0];
        for id in 0..150 {
            spawn_with(&mut t, 100 + id, zombie, &health);
        }
        for id in 150..6000 {
            spawn_with(&mut t, 100 + id, zombie, &health);
            destroy(&mut t, &[100 + id - 150]);
            if id % 97 == 0 {
                t.tick();
            }
        }
        t.tick();
        assert_eq!(t.len(), 150);
        assert!(t.map.capacity() <= 224, "entity map {}", t.map.capacity());
        assert!(
            t.order.capacity() <= 224,
            "tick order {}",
            t.order.capacity()
        );
        for id in 6000..8000 {
            spawn_with(&mut t, 100 + id, zombie, &health);
        }
        let gone: Vec<i32> = (5850..7899).map(|i| 100 + i).collect();
        destroy(&mut t, &gone);
        t.tick();
        assert_eq!(t.len(), 101);
        assert!(t.map.capacity() <= 224, "entity map {}", t.map.capacity());
        assert!(
            t.order.capacity() <= 224,
            "tick order {}",
            t.order.capacity()
        );
    }

    /// `alive` follows the health with the metadata store off; the store stays empty.
    #[test]
    fn alive_without_metadata_store() {
        let zombie = data::entity_by_name("zombie").unwrap().id;
        let mut t = Tracker::new(Config::default().with_metadata(false));
        spawn_with(&mut t, 7, zombie, &[9, 3, 0x41, 0xA0, 0, 0]); // 20.0
        assert!(alive(t.get(7).unwrap()));
        let mut zero = vec![9, 3];
        zero.extend_from_slice(&0.0_f32.to_be_bytes());
        let mut m = Vec::new();
        varint(&mut m, 7);
        m.extend_from_slice(&zero);
        m.push(0xFF);
        t.apply_body(id::ENTITY_METADATA, &Bytes::from(m)).unwrap();
        let e = t.get(7).unwrap();
        assert!(!alive(e));
        assert_eq!(health(e), None);
        assert!(e.metadata().is_empty());
        let mut t = Tracker::new(Config::default());
        spawn_with(&mut t, 7, zombie, &zero);
        assert!(!alive(t.get(7).unwrap()));
        assert_eq!(health(t.get(7).unwrap()), Some(0.0));
    }

    fn mc_string(out: &mut Vec<u8>, v: &str) {
        varint(out, v.len() as i32);
        out.extend_from_slice(v.as_bytes());
    }

    /// `player_info` adding `(uuid, name, game mode)` entries (actions: add player, game mode).
    fn tab_add(t: &mut Tracker, entries: &[(u128, &str, i32)]) {
        let mut b = vec![0b101];
        varint(&mut b, entries.len() as i32);
        for &(u, name, gm) in entries {
            b.extend_from_slice(&u.to_be_bytes());
            mc_string(&mut b, name);
            varint(&mut b, 0); // no properties
            varint(&mut b, gm);
        }
        t.apply_body(id::PLAYER_INFO, &Bytes::from(b)).unwrap();
    }

    fn tab_game_mode(t: &mut Tracker, u: u128, gm: i32) {
        let mut b = vec![0b100];
        varint(&mut b, 1);
        b.extend_from_slice(&u.to_be_bytes());
        varint(&mut b, gm);
        t.apply_body(id::PLAYER_INFO, &Bytes::from(b)).unwrap();
    }

    fn tab_remove(t: &mut Tracker, u: u128) {
        let mut b = Vec::new();
        varint(&mut b, 1);
        b.extend_from_slice(&u.to_be_bytes());
        t.apply_body(id::PLAYER_REMOVE, &Bytes::from(b)).unwrap();
    }

    /// What the entity and tab-list accessors answer, for comparing two trackers.
    fn tab_view(t: &Tracker) -> Vec<String> {
        let mut v = vec![format!("len {} tab {}", t.len(), t.tab_len())];
        for id in [10, 11, 12, 13] {
            v.push(match t.get(id) {
                Some(e) => format!(
                    "{id}: name {:?} sb {:?} gm {:?} spec {} pick {} ground {}",
                    t.player_name(id),
                    t.scoreboard_name(e),
                    t.game_mode(e),
                    t.is_spectator(e),
                    t.pickable(e),
                    e.on_ground()
                ),
                None => format!("{id}: none"),
            });
        }
        for u in [0x100A_u128, 0x100B, 0x100C, 0x100D] {
            let u = uuid::Uuid::from_u128(u);
            v.push(format!(
                "{u}: {:?} {:?}",
                t.tab_name(&u),
                t.tab_game_mode(&u)
            ));
        }
        v
    }

    /// The names-only tab list answers every entity question the full list answers.
    #[test]
    fn names_only_tab_list_matches_the_full_one() {
        let long = "a_very_long_offline_mode_name_x";
        let full = Config::default().with_metadata(false);
        let lite = full.with_player_list(false).with_player_names(true);
        let mut views = Vec::new();
        for config in [full, lite] {
            let mut t = Tracker::new(config);
            assert!(t.wants(id::PLAYER_INFO) && t.wants(id::PLAYER_REMOVE));
            tab_add(&mut t, &[(0x100A, "Alice", 0), (0x100B, long, 1)]);
            spawn_with(&mut t, 10, data::PLAYER, &[]);
            spawn_with(&mut t, 11, data::PLAYER, &[]);
            // No tab entry: vanilla refuses the spawn.
            let mut b = Vec::new();
            varint(&mut b, 12);
            b.extend_from_slice(&0x100C_u128.to_be_bytes());
            varint(&mut b, i32::from(data::PLAYER));
            b.extend_from_slice(&[0; 28]);
            varint(&mut b, 0);
            t.apply_body(id::SPAWN_ENTITY, &Bytes::from(b)).unwrap();
            let mut steps = vec![tab_view(&t)];
            tab_game_mode(&mut t, 0x100A, 3);
            t.tick();
            steps.push(tab_view(&t));
            tab_remove(&mut t, 0x100A);
            tab_remove(&mut t, 0x100B);
            steps.push(tab_view(&t));
            // A new entry with the same UUID: the entity keeps its profile and old entry.
            tab_add(&mut t, &[(0x100A, "Bob", 0)]);
            t.tick();
            steps.push(tab_view(&t));
            views.push(steps);
        }
        for (a, b) in views[0].iter().zip(&views[1]) {
            assert_eq!(a, b);
        }
        let s = &views[1];
        assert!(s[0][3].contains("12: none"), "{:?}", s[0]);
        assert!(s[1][1].contains("spec true pick false"), "{:?}", s[1]);
        assert!(
            s[2][1].contains("sb Some(\"Alice\") gm Some(3)"),
            "{:?}",
            s[2]
        );
        assert!(s[2][2].contains(long), "{:?}", s[2]);
        assert!(
            s[3][1].contains("name Some(\"Bob\") sb Some(\"Alice\") gm Some(3)"),
            "{:?}",
            s[3]
        );
    }

    /// Bytes per names-only tab entry (map slot, with the table's spare room at 100 entries).
    #[test]
    fn bytes_per_names_only_tab_entry() {
        let slot = std::mem::size_of::<(uuid::Uuid, crate::store::TabLite)>();
        let full = std::mem::size_of::<(uuid::Uuid, PlayerInfo)>();
        let mut t = Tracker::new(
            Config::default()
                .with_player_list(false)
                .with_player_names(true),
        );
        let names: Vec<String> = (0..100).map(|i| format!("Player_{i:04}")).collect();
        let entries: Vec<(u128, &str, i32)> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (0x5000 + i as u128, n.as_str(), 0))
            .collect();
        tab_add(&mut t, &entries);
        assert_eq!(t.tab_len(), 100);
        assert!(t.store.long_names.is_empty() && t.store.players.is_empty());
        let buckets = (t.store.lite.capacity() * 8 / 7).next_power_of_two();
        let per = (buckets * (slot + 1) + 16) / 100;
        eprintln!(
            "names-only slot {slot} B (full list slot {full} B + heap), {per} B per entry at 100"
        );
        assert!(slot <= 48, "{slot}");
        assert!(per <= 64, "{per}");
    }

    #[test]
    fn tick_order_renumbers_without_reordering() {
        let mut t = Tracker::new(Config::default());
        for id in [5, 3, 9] {
            t.start_ticking(id);
        }
        t.next_seq = u32::MAX - 2;
        t.start_ticking(1);
        t.start_ticking(7); // takes the last number: renumbers after
        let mut v: Vec<(u32, i32)> = t.order.iter().map(|(&i, &q)| (q, i)).collect();
        v.sort_unstable();
        assert_eq!(v, [(1, 5), (2, 3), (3, 9), (4, 1), (5, 7)]);
        t.start_ticking(3); // a member keeps its place
        assert_eq!(t.order[&3], 2);
    }

    #[test]
    fn block_pos_unpacks() {
        let pack = |x: i64, y: i64, z: i64| {
            ((x & 0x3FF_FFFF) << 38) | ((z & 0x3FF_FFFF) << 12) | (y & 0xFFF)
        };
        assert_eq!(block_pos(pack(-5, 70, 123)), [-5, 70, 123]);
        assert_eq!(
            block_pos(pack(30_000_000, -64, -30_000_000)),
            [30_000_000, -64, -30_000_000]
        );
    }
}
