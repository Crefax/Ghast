//! The 26.x entity types whose client box is not the centred dimensions box
//! (`ghast_data::modern::type_flags::NO_BOX`), and where the client puts them:
//!
//! - **Item frames, glow item frames, paintings** (`HangingEntity`): the client keeps the block the
//!   entity hangs on (`BlockAttachedEntity.pos`: the block containing the position a spawn or
//!   move gives) and builds the box from it, the facing (spawn data, then the direction entity
//!   data) and, for frames, whether a map is framed (a stack with a `map_id` component: a 1 x 1
//!   box instead of 0.75 x 0.75), for paintings the variant's size (an even size moves the box by
//!   half a block to the left of the facing and up). The entity's position is the box centre
//!   (`AABB.getCenter`); an item frame also resets its `VecDeltaCodec` base to it.
//! - **Leash knots**: on their block's centre, 0.375 above its bottom; the type's 0.375 x 0.5 box.
//! - **Shulkers**: snapped onto the block centre (bottom) unless riding; the box grows from the
//!   attach face by the lid's opening (`Shulker.getProgressAabb` with the physical peek of the
//!   peek amount the client animates in steps of 0.05 per tick towards the peek entity data, and
//!   the `minecraft:scale` value at the last box rebuild).
//! - **Interaction entities**: the width / height entity data as the dimensions.
//! - **Wind charges** (and the breeze's): the type's box lowered by 0.15.
//!
//! Only these types run any of this: the tracker calls in after testing the type's `NO_BOX`
//! flag. Their state lives in fields of the boxed modern state the other types use for
//! something else ([`State::target`] is unused by types without an interpolation, `slime_size`
//! by types without a size entry), so no entity grows.
//!
//! Proof: `tests/golden/<26.x>/entity_boxes.jsonl.gz` (oracle `EntityBoxDump`).

use crate::entity::Entity;
use crate::modern_state::{State, st};
use ghast_data::modern::{EntityTypeData, type_flags};

/// The types with their own box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Frame,
    Painting,
    Knot,
    Shulker,
    Interaction,
    WindCharge,
}

/// The kind of a type with the `NO_BOX` flag (`None` for the others).
#[inline]
pub(crate) fn kind(td: Option<&EntityTypeData>) -> Option<Kind> {
    let t = td?;
    if t.flags & type_flags::NO_BOX == 0 {
        return None;
    }
    kind_of(t.name)
}

#[cold]
fn kind_of(name: &str) -> Option<Kind> {
    Some(match name {
        "item_frame" | "glow_item_frame" => Kind::Frame,
        "painting" => Kind::Painting,
        "leash_knot" => Kind::Knot,
        "shulker" => Kind::Shulker,
        "interaction" => Kind::Interaction,
        "wind_charge" | "breeze_wind_charge" => Kind::WindCharge,
        _ => return None,
    })
}

// ------------------------------------------------------------------------------- state layout
//
// Hanging entities (frames, paintings, knots): `target` = the block, `slime_size` = facing
// (3-D id, bits 0 - 2) | width << 8 | height << 16 (painting variant, blocks) | 1 << 24 (a frame
// holds a map); for frames `item_count` = the framed map's id (`MapId`, valid with the map bit).
// Shulkers: `target` = [scale at the last box rebuild, current peek amount, peek entity data],
// `slime_size` = attach face (3-D id), `item_count` = the peek amount before the last tick
// (`f32` bits; 0 = 0.0 for a new one).
// Interactions: `target` = [width, height, 0].

const MAP: i32 = 1 << 24;

fn facing(m: &State) -> usize {
    (m.slime_size & 7) as usize % 6
}

fn block(m: &State) -> [f64; 3] {
    m.target
}

/// `Direction.from3DDataValue`: down, up, north, south, west, east.
fn from_3d(v: i32) -> i32 {
    (v % 6).abs()
}

/// `(x, y, z)` unit vectors of the 3-D direction ids.
const STEP: [[i32; 3]; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

/// `Direction.getCounterClockWise()` of a horizontal 3-D id (north -> west -> south -> east).
fn counter_clockwise(d: usize) -> usize {
    match d {
        2 => 4,
        4 => 3,
        3 => 5,
        5 => 2,
        other => other,
    }
}

/// `Direction.getOpposite()`.
fn opposite(d: usize) -> usize {
    d ^ 1
}

/// Java `Math.min(double, double)`.
fn jmin(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if a == 0.0 && b == 0.0 && b.is_sign_negative() {
        return b;
    }
    if a <= b { a } else { b }
}

/// Java `Math.max(double, double)`.
fn jmax(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        return a;
    }
    if a == 0.0 && b == 0.0 && a.is_sign_negative() {
        return b;
    }
    if a >= b { a } else { b }
}

/// `new AABB(x1, y1, z1, x2, y2, z2)` (each axis ordered).
fn aabb(a: [f64; 3], b: [f64; 3]) -> [f64; 6] {
    [
        jmin(a[0], b[0]),
        jmin(a[1], b[1]),
        jmin(a[2], b[2]),
        jmax(a[0], b[0]),
        jmax(a[1], b[1]),
        jmax(a[2], b[2]),
    ]
}

/// `AABB.ofSize(centre, sx, sy, sz)`.
fn of_size(c: [f64; 3], s: [f64; 3]) -> [f64; 6] {
    aabb(
        [c[0] - s[0] / 2.0, c[1] - s[1] / 2.0, c[2] - s[2] / 2.0],
        [c[0] + s[0] / 2.0, c[1] + s[1] / 2.0, c[2] + s[2] / 2.0],
    )
}

/// `AABB.getCenter()` (`Mth.lerp(0.5, min, max)` per axis).
fn center(b: [f64; 6]) -> [f64; 3] {
    [
        b[0] + 0.5 * (b[3] - b[0]),
        b[1] + 0.5 * (b[4] - b[1]),
        b[2] + 0.5 * (b[5] - b[2]),
    ]
}

/// `Vec3.relative(direction, distance)`.
fn relative(p: [f64; 3], d: usize, len: f64) -> [f64; 3] {
    let s = STEP[d];
    [
        p[0] + len * f64::from(s[0]),
        p[1] + len * f64::from(s[1]),
        p[2] + len * f64::from(s[2]),
    ]
}

/// `Mth.floor(double)`.
fn floor(v: f64) -> i32 {
    let i = v as i32;
    // Java's int subtraction wraps below i32::MIN (no panic on a far-off server position).
    if v < f64::from(i) {
        i.wrapping_sub(1)
    } else {
        i
    }
}

/// `Mth.sin(double)` (26.x: the 65536-entry table, indexed through a `long`). One entry is
/// computed as the table computes it.
pub(crate) fn mth_sin(v: f64) -> f32 {
    let i = (v * 10_430.378_350_470_453) as i64 & 0xFFFF;
    (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32
}

/// `Mth.cos(double)`: the same table a quarter turn on.
pub(crate) fn mth_cos(v: f64) -> f32 {
    let i = (v * 10_430.378_350_470_453 + 16_384.0) as i64 & 0xFFFF;
    (i as f64 * std::f64::consts::PI * 2.0 / 65536.0).sin() as f32
}

/// One entry of 26.4's `Mth.SIN` table: `(float) Math.sin(i / 10430.378350470453)`, with the
/// quarter turns forced to 0, 1, 0, -1.
fn sin_entry_264(i: i64) -> f32 {
    match i {
        0 | 32_768 => 0.0,
        16_384 => 1.0,
        49_152 => -1.0,
        _ => (i as f64 / 10_430.378_350_470_453).sin() as f32,
    }
}

/// 26.4 `Mth.sin(double)`: the index is rounded (`+ 0.5`) and taken from `|v|`; odd.
pub(crate) fn mth_sin_264(v: f64) -> f32 {
    if v >= 0.0 {
        sin_entry_264((v * 10_430.378_350_470_453 + 0.5) as i64 & 0xFFFF)
    } else {
        -sin_entry_264((-v * 10_430.378_350_470_453 + 0.5) as i64 & 0xFFFF)
    }
}

/// 26.4 `Mth.cos(double)`: rounded index of `|v|` a quarter turn on; even.
pub(crate) fn mth_cos_264(v: f64) -> f32 {
    let a = if v >= 0.0 { v } else { -v };
    sin_entry_264((a * 10_430.378_350_470_453 + 16_384.0 + 0.5) as i64 & 0xFFFF)
}

/// The box of a hanging entity on its block (`HangingEntity.calculateBoundingBox`).
fn hanging_box(e: &Entity, k: Kind) -> [f64; 6] {
    let m = &*e.m;
    let b = block(m);
    let d = facing(m);
    let wall = relative([b[0] + 0.5, b[1] + 0.5, b[2] + 0.5], d, -0.46875);
    let axis = STEP[d];
    if k == Kind::Frame {
        let s = if m.slime_size & MAP != 0 { 1.0 } else { 0.75 };
        let size = |a: i32| if a != 0 { 0.0625 } else { s };
        return of_size(wall, [size(axis[0]), size(axis[1]), size(axis[2])]);
    }
    let w = (m.slime_size >> 8) & 0xFF;
    let h = (m.slime_size >> 16) & 0xFF;
    let off = |n: i32| if n % 2 == 0 { 0.5 } else { 0.0 };
    let p = relative(wall, counter_clockwise(d), off(w));
    let p = relative(p, 1, off(h));
    let (w, h) = (f64::from(w), f64::from(h));
    of_size(
        p,
        [
            if axis[0] != 0 { 0.0625 } else { w },
            h,
            if axis[2] != 0 { 0.0625 } else { w },
        ],
    )
}

/// The client box of entity `e` of kind `k` at its position.
pub(crate) fn bounding_box(e: &Entity, k: Kind) -> Option<[f64; 6]> {
    let [x, y, z] = e.pos;
    let m = &*e.m;
    Some(match k {
        Kind::Frame | Kind::Painting => hanging_box(e, k),
        Kind::Knot => {
            let s = m.td?.size?.registered?;
            let hw = f64::from(s.0) / 2.0;
            let h = f64::from(s.1);
            aabb([x - hw, y, z - hw], [x + hw, y + h, z + hw])
        }
        Kind::WindCharge => {
            let s = m.td?.size?.registered?;
            let w = f64::from(s.0 / 2.0);
            let y0 = y - f64::from(0.15_f32);
            aabb([x - w, y0, z - w], [x + w, y0 + f64::from(s.1), z + w])
        }
        Kind::Interaction => {
            // EntityDimensions.scalable(width, height).makeBoundingBox.
            let w = f64::from(m.target[0] as f32 / 2.0);
            let h = f64::from(m.target[1] as f32);
            aabb([x - w, y, z - w], [x + w, y + h, z + w])
        }
        Kind::Shulker => shulker_box(e, m.target[1] as f32),
    })
}

/// A shulker's box with the peek amount `peek` (`Shulker.makeBoundingBox`).
pub(crate) fn shulker_box(e: &Entity, peek: f32) -> [f64; 6] {
    shulker_box_scaled(e, peek, e.m.target[0] as f32)
}

/// A shulker's box with the peek amount `peek` and the scale `size`.
pub(crate) fn shulker_box_scaled(e: &Entity, peek: f32, size: f32) -> [f64; 6] {
    let [x, y, z] = e.pos;
    let m = &*e.m;
    let a = f64::from((0.5_f32 + peek) * std::f32::consts::PI);
    let sin = if e.era == crate::entity::Era::V26_4 {
        mth_sin_264(a)
    } else {
        mth_sin(a)
    };
    let phys = 0.5_f32 - sin * 0.5;
    let d = STEP[opposite(m.slime_size as usize % 6)];
    let s = f64::from(size);
    // getProgressDeltaAabb(size, direction, -1, phys, position).
    let mut lo = [-s * 0.5, 0.0, -s * 0.5];
    let mut hi = [s * 0.5, s, s * 0.5];
    let max = f64::from((-1.0_f32).max(phys));
    for i in 0..3 {
        let a = f64::from(d[i]) * max * s;
        if a < 0.0 {
            lo[i] += a;
        } else if a > 0.0 {
            hi[i] += a;
        }
    }
    let b = aabb(lo, hi);
    // contract(-step * (1 + min) * size) with min = -1: a zero (no change); then move.
    aabb(
        [b[0] + x, b[1] + y, b[2] + z],
        [b[3] + x, b[4] + y, b[5] + z],
    )
}

// ------------------------------------------------------------------------------- tracker hooks

/// Painting variants of a vanilla registry, `(width, height)` in blocks by network id (the
/// registry order a vanilla server syncs: by name; every 26.x version has these 51).
const PAINTINGS: [(u8, u8); 51] = [
    (1, 1), // alban
    (1, 1), // aztec
    (1, 1), // aztec2
    (3, 4), // backyard
    (2, 2), // baroque
    (1, 1), // bomb
    (3, 3), // bouquet
    (4, 4), // burning_skull
    (2, 2), // bust
    (3, 3), // cavebird
    (4, 2), // changing
    (3, 3), // cotan
    (2, 1), // courbet
    (2, 1), // creebet
    (3, 3), // dennis
    (4, 3), // donkey_kong
    (2, 2), // earth
    (3, 3), // endboss
    (3, 3), // fern
    (4, 2), // fighters
    (4, 2), // finding
    (2, 2), // fire
    (1, 2), // graham
    (2, 2), // humble
    (1, 1), // kebab
    (4, 2), // lowmist
    (2, 2), // match
    (1, 1), // meditative
    (4, 4), // orb
    (3, 3), // owlemons
    (4, 2), // passage
    (4, 4), // pigscene
    (1, 1), // plant
    (4, 4), // pointer
    (3, 4), // pond
    (2, 1), // pool
    (1, 2), // prairie_ride
    (2, 1), // sea
    (4, 3), // skeleton
    (2, 2), // skull_and_roses
    (2, 2), // stage
    (3, 3), // sunflowers
    (2, 1), // sunset
    (3, 3), // tides
    (4, 4), // unpacked
    (2, 2), // void
    (1, 2), // wanderer
    (1, 1), // wasteland
    (2, 2), // water
    (2, 2), // wind
    (2, 2), // wither
];

/// The size of a registered painting variant (`None`: an id the vanilla registry does not have).
pub(crate) fn painting_size(id: i32) -> Option<(u8, u8)> {
    PAINTINGS.get(usize::try_from(id).ok()?).copied()
}

/// The map an item frame or glow item frame shows: its stack's `map_id` component
/// (`ItemFrame.getFramedMapId`), `None` for other entities and frames without one.
#[inline]
pub(crate) fn framed_map(e: &Entity) -> Option<i32> {
    (kind(e.m.td) == Some(Kind::Frame) && e.m.slime_size & MAP != 0).then_some(e.m.item_count)
}

/// An item frame's facing (3-D id), `None` for other entities.
#[inline]
pub(crate) fn frame_facing(e: &Entity) -> Option<u8> {
    (kind(e.m.td) == Some(Kind::Frame)).then(|| facing(&e.m) as u8)
}

/// What a metadata packet changed for these types.
#[derive(Default, Clone, Copy)]
pub(crate) struct Keys {
    /// Hanging entities: the direction entry (3-D id as sent).
    pub(crate) direction: Option<i32>,
    /// Frames: the new stack's `map_id` component (`Some(None)`: a stack without one).
    pub(crate) map: Option<Option<i32>>,
    /// Paintings: the variant's size (`None` inside: an unknown registry id, kept).
    pub(crate) variant: Option<(u8, u8)>,
    /// Shulkers: the attach face and the peek byte.
    pub(crate) face: Option<i32>,
    pub(crate) peek: Option<i8>,
    /// Interactions: width and height.
    pub(crate) width: Option<f32>,
    pub(crate) height: Option<f32>,
}

impl Keys {
    pub(crate) fn any(&self) -> bool {
        self.direction.is_some()
            || self.map.is_some()
            || self.variant.is_some()
            || self.face.is_some()
            || self.peek.is_some()
            || self.width.is_some()
            || self.height.is_some()
    }
}

/// `BlockAttachedEntity.setPos` / `Shulker.setPos` after the tracker put the entity at the raw
/// position `e.pos` (a spawn, a move, a sync or teleport). `old`: the position before, for a
/// plain `setPos`; `None` at a spawn and through `Entity.snapTo` (`setPosRaw` runs first, so a
/// shulker sees no block change). Returns the new `VecDeltaCodec` base when the type resets it
/// (item frames).
#[cold]
#[inline(never)]
pub(crate) fn set_pos(e: &mut Entity, k: Kind, old: Option<[f64; 3]>) -> Option<[f64; 3]> {
    match k {
        Kind::Frame | Kind::Painting | Kind::Knot => {
            let p = e.pos;
            e.m.target = [
                f64::from(floor(p[0])),
                f64::from(floor(p[1])),
                f64::from(floor(p[2])),
            ];
            recalc(e, k)
        }
        Kind::Shulker => {
            shulker_set_pos(e, old);
            None
        }
        Kind::Interaction | Kind::WindCharge => None,
    }
}

/// The rotation `setDirection` gives a frame or painting: horizontal facings turn yRot to
/// `get2DDataValue * 90` (frames also xRot 0); a frame facing up / down gets xRot -90 / 90 and
/// yRot 0.
fn direction_rotation(e: &mut Entity, k: Kind) {
    let d = facing(&e.m);
    // get2DDataValue of the 3-D ids (south 0, west 1, north 2, east 3).
    let horizontal = [None, None, Some(2), Some(0), Some(1), Some(3)][d];
    match horizontal {
        Some(h) => {
            e.yaw = (h * 90) as f32;
            if k == Kind::Frame {
                e.pitch = 0.0;
            }
        }
        None if k == Kind::Frame => {
            e.pitch = if d == 1 { -90.0 } else { 90.0 };
            e.yaw = 0.0;
        }
        // Painting.setDirection refuses vertical facings (a server never sends one).
        None => {}
    }
}

/// `recalculateBoundingBox` of a hanging entity: the position becomes the box centre (knots: the
/// block centre, 0.375 up). Returns the item frame's new codec base.
fn recalc(e: &mut Entity, k: Kind) -> Option<[f64; 3]> {
    let b = block(&e.m);
    if k == Kind::Knot {
        e.pos = [b[0] + 0.5, b[1] + 0.375, b[2] + 0.5];
        return None;
    }
    let c = center(hanging_box(e, k));
    e.pos = c;
    (k == Kind::Frame).then_some(c)
}

fn shulker_set_pos(e: &mut Entity, old: Option<[f64; 3]>) {
    let raw = e.pos;
    if e.vehicle().is_none() {
        e.pos = [
            f64::from(floor(raw[0])) + 0.5,
            f64::from(floor(raw[1] + 0.5)),
            f64::from(floor(raw[2])) + 0.5,
        ];
    }
    // tickCount != 0 and a new block: the client zeroes its copy of the peek entry.
    let block = |p: [f64; 3]| [floor(p[0]), floor(p[1]), floor(p[2])];
    if let Some(o) = old
        && e.m.flag(st::TICKED)
        && block(o) != block(e.pos)
    {
        e.m.target[2] = 0.0;
    }
    e.m.target[0] = f64::from(e.m.scale);
}

/// A spawn of a type with its own box: its state, then `setPos` at the spawn position (`data`:
/// the spawn data, a hanging entity's facing). Returns the item frame's codec base.
#[cold]
#[inline(never)]
pub(crate) fn spawned(e: &mut Entity, k: Kind, data: i32) -> Option<[f64; 3]> {
    match k {
        Kind::Frame | Kind::Painting | Kind::Knot => {
            // Default variant: the registry's first (1 x 1 in vanilla).
            let (w, h) = PAINTINGS[0];
            e.m.slime_size = from_3d(data) | i32::from(w) << 8 | i32::from(h) << 16;
            if k == Kind::Knot {
                e.m.slime_size = 0;
            } else {
                // recreateFromPacket: setDirection(from3DDataValue(data)) after the snap
                // (Painting.snapTo ignores the packet's rotation).
                if k == Kind::Painting {
                    e.yaw = 0.0;
                    e.pitch = 0.0;
                }
                direction_rotation(e, k);
            }
        }
        Kind::Shulker => {
            e.m.slime_size = 0; // attach face: down
            e.m.target = [f64::from(e.m.scale), 0.0, 0.0];
        }
        Kind::Interaction => e.m.target = [1.0, 1.0, 0.0],
        Kind::WindCharge => {}
    }
    set_pos(e, k, None)
}

/// A metadata packet of a type with its own box (`resize`: the pose or another size key
/// changed: `refreshDimensions`). Returns the item frame's new codec base.
#[cold]
#[inline(never)]
pub(crate) fn metadata(e: &mut Entity, k: Kind, keys: &Keys, resize: bool) -> Option<[f64; 3]> {
    match k {
        Kind::Frame | Kind::Painting => {
            let mut changed = false;
            if let Some(d) = keys.direction {
                e.m.slime_size = (e.m.slime_size & !7) | from_3d(d);
                direction_rotation(e, k);
                changed = true;
            }
            if let Some(m) = keys.map {
                e.m.slime_size = (e.m.slime_size & !MAP) | if m.is_some() { MAP } else { 0 };
                if let Some(id) = m {
                    e.m.item_count = id;
                }
                changed = true;
            }
            if let Some((w, h)) = keys.variant {
                e.m.slime_size =
                    (e.m.slime_size & !0x00FF_FF00) | i32::from(w) << 8 | i32::from(h) << 16;
                changed = true;
            }
            if changed {
                return recalc(e, k);
            }
        }
        Kind::Shulker => {
            if let Some(p) = keys.peek {
                e.m.target[2] = f64::from(p);
            }
            if let Some(f) = keys.face {
                e.m.slime_size = from_3d(f);
            }
            // The face rebuilds the box; a pose change refreshes the dimensions (setPos again).
            if keys.face.is_some() || resize {
                shulker_set_pos(e, None);
            }
        }
        Kind::Interaction => {
            if let Some(w) = keys.width {
                e.m.target[0] = f64::from(w);
            }
            if let Some(h) = keys.height {
                e.m.target[1] = f64::from(h);
            }
        }
        Kind::Knot | Kind::WindCharge => {}
    }
    None
}

/// The shulker's part of its client tick (`Shulker.tick` after `LivingEntity.tick`): the peek
/// amount steps 0.05 towards the peek entry; a change rebuilds the box (`reapplyPosition`).
/// Returns whether it is still moving (the entity cannot settle).
#[cold]
#[inline(never)]
pub(crate) fn shulker_tick(e: &mut Entity) -> bool {
    e.m.set_flag(st::TICKED, true);
    let current = e.m.target[1] as f32;
    // `currentPeekAmountO`.
    e.m.item_count = current.to_bits() as i32;
    let target = e.m.target[2] as f32 * 0.01;
    if current == target {
        return false;
    }
    let next = if e.era == crate::entity::Era::V26_4 {
        // 26.4: Mth.approach(current, target, 0.05) with `Math.clamp`.
        if current < target {
            java_clamp(current + 0.05, current, target)
        } else {
            java_clamp(current - 0.05, target, current)
        }
    } else if current > target {
        clamp_f(current - 0.05, target, 1.0)
    } else {
        clamp_f(current + 0.05, 0.0, target)
    };
    e.m.target[1] = f64::from(next);
    shulker_set_pos(e, None);
    true
}

/// Before a shulker's client tick: the scale its box was built with, kept until the next tick
/// (a scale attribute rebuilds the box only in `refreshDirtyAttributes` at the end of
/// `LivingEntity.tick`, after the crowding push used the old box). Shulkers have no default
/// body rotation control, so `last_stable_head` is free for it.
pub(crate) fn shulker_note_box_scale(e: &mut Entity) {
    e.m.last_stable_head = e.m.target[0] as f32;
}

/// A shulker's box before its last client tick: the peek amount and the scale it had then.
pub(crate) fn shulker_box_before(e: &Entity) -> Option<[f64; 6]> {
    let m = &*e.m;
    let (open, before) = (m.target[1] as f32, f32::from_bits(m.item_count as u32));
    let scale = if m.flag(st::TICKED) {
        m.last_stable_head
    } else {
        m.target[0] as f32
    };
    if open == before && scale.to_bits() == (m.target[0] as f32).to_bits() {
        e.bounding_box()
    } else {
        Some(shulker_box_scaled(e, before, scale))
    }
}

/// A shulker's attach face (3-D id) and its peek amount after and before its last client tick
/// (`currentPeekAmount`, `currentPeekAmountO`).
pub(crate) fn shulker_opening(e: &Entity) -> (u8, f32, f32) {
    (
        facing(&e.m) as u8,
        e.m.target[1] as f32,
        f32::from_bits(e.m.item_count as u32),
    )
}

/// `Math.clamp(float, float, float)`: `Math.min(max, Math.max(value, min))` (NaN stays NaN;
/// `-0.0` below `0.0`).
fn java_clamp(v: f32, lo: f32, hi: f32) -> f32 {
    let jmax = |a: f32, b: f32| {
        if a.is_nan() {
            a
        } else if a == b {
            // Equal (incl. -0.0 vs 0.0): the positive one.
            if a.is_sign_negative() { b } else { a }
        } else if a > b {
            a
        } else {
            b
        }
    };
    let jmin = |a: f32, b: f32| {
        if a.is_nan() {
            a
        } else if a == b {
            if a.is_sign_negative() { a } else { b }
        } else if a < b {
            a
        } else {
            b
        }
    };
    jmin(hi, jmax(v, lo))
}

/// `Mth.clamp(float, float, float)`: `value < min ? min : Math.min(value, max)`.
fn clamp_f(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v.is_nan() || v <= hi {
        v
    } else {
        hi
    }
}

/// The scale changed and the dimensions were refreshed (`refreshDirtyAttributes`): a shulker
/// rebuilds its box with the new scale.
#[cold]
#[inline(never)]
pub(crate) fn rescaled(e: &mut Entity, k: Kind) {
    if k == Kind::Shulker {
        shulker_set_pos(e, None);
    }
}
