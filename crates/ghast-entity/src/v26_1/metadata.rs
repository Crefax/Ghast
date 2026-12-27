//! Modern entity metadata (values, size keys), attributes and the player list (tab) packets.

use super::*;
use crate::modern_boxes::Kind;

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
    /// A camel's `LAST_POSE_CHANGE_TICK` (its seat follows the pose animation).
    camel_pose: Option<i64>,
    /// An entry that refreshes the dimensions without changing a size key (a cube mob's
    /// `AgeableMob.DATA_BABY_ID`).
    refresh: bool,
    /// The entries of the types with their own box (`NO_BOX`: hanging entities, shulkers,
    /// interactions).
    special: crate::modern_boxes::Keys,
}

/// `AgeableMob.DATA_BABY_ID` (26.2 on). Slimes and magma cubes are ageable mobs that are never
/// babies (`canBeABaby` is false, so ghast-data lists no baby flag for them), yet the flag's
/// `onSyncedDataUpdated` still runs `refreshDimensions`, which picks up a new scale at once.
const AGEABLE_BABY: u8 = 16;

/// `Camel.LAST_POSE_CHANGE_TICK` (after `AbstractHorse.DATA_ID_FLAGS` and `Camel.DASH`; the same
/// in 26.1 – 26.4).
const CAMEL_POSE_TICK: u8 = 20;

/// Entity data indices the types with their own box read (`HangingEntity.DATA_DIRECTION`, then
/// `ItemFrame.DATA_ITEM` / `Painting.DATA_PAINTING_VARIANT_ID`; `Interaction.DATA_WIDTH_ID` /
/// `DATA_HEIGHT_ID`; `Shulker.DATA_ATTACH_FACE_ID` / `DATA_PEEK_ID`).
mod special_meta {
    pub const DIRECTION: u8 = 8;
    pub const FRAME_ITEM: u8 = 9;
    pub const VARIANT: u8 = 9;
    pub const WIDTH: u8 = 8;
    pub const HEIGHT: u8 = 9;
    pub const ATTACH_FACE: u8 = 16;
    pub const PEEK: u8 = 17;
}

/// The kind of `td` when it has its own box (one flag test for the other types).
#[inline]
fn special(td: &EntityTypeData) -> Option<crate::modern_boxes::Kind> {
    crate::modern_boxes::kind(Some(td))
}

/// A painting variant holder (`ByteBufCodecs.holder`): registry id + 1, or 0 and the variant
/// inline (`PaintingVariant.DIRECT_STREAM_CODEC`: VarInt width, VarInt height, asset id, optional
/// title and author components). Returns the variant's size (`None`: an id the vanilla registry
/// does not have).
fn painting_variant(r: &mut Reader<'_>) -> R<Option<(u8, u8)>> {
    let id = r.read_varint()?;
    if id != 0 {
        return Ok(crate::modern_boxes::painting_size(id - 1));
    }
    let w = r.read_varint()?;
    let h = r.read_varint()?;
    skip_string(r)?;
    for _ in 0..2 {
        if r.read_bool()? {
            AnonNbt::read(r)?;
        }
    }
    // ExtraCodecs.intRange(1, 16) holds for registry data; a direct holder is not checked.
    Ok(Some((w.clamp(0, 255) as u8, h.clamp(0, 255) as u8)))
}

pub(super) fn block_pos(v: i64) -> [i32; 3] {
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
            if index == special_meta::PEEK && special(td) == Some(Kind::Shulker) {
                keys.special.peek = Some(b);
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
        2 => {
            let n = r.read_varlong()?;
            if index == CAMEL_POSE_TICK && is_camel(td) {
                keys.camel_pose = Some(n);
            }
            MetaValue::Long(n)
        }
        3 => {
            let f = r.read_f32()?;
            if !keep && live && index == meta::HEALTH {
                // Without the store, `alive` keeps this one fact.
                keys.health = Some(f);
            }
            if !live && special(td) == Some(Kind::Interaction) {
                match index {
                    special_meta::WIDTH => keys.special.width = Some(f),
                    special_meta::HEIGHT => keys.special.height = Some(f),
                    _ => {}
                }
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
            if index == special_meta::FRAME_ITEM && special(td) == Some(Kind::Frame) {
                // ItemFrame.hasFramedMap: the stack has a map_id component;
                // getFramedMapId: its value (`MapId.STREAM_CODEC`: a VarInt).
                let map = proto::types::SlotComponentType::MAP_ID.0;
                keys.special.map = Some(
                    s.as_ref()
                        .and_then(|s| s.components.get(map))
                        .map(|b| Reader::new(&b).read_varint().unwrap_or(0)),
                );
            }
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
            } else if index == AGEABLE_BABY
                && td.baby_meta.is_none()
                && td.size_meta == Some(AGEABLE_BABY + 2)
            {
                // A cube mob (size after the baby and age-lock flags).
                keys.refresh = true;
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
        12 => {
            let d = r.read_varint()?;
            if let Some(k) = special(td) {
                // Direction.STREAM_CODEC: ids wrap (floorMod 6).
                match (k, index) {
                    (Kind::Frame | Kind::Painting, special_meta::DIRECTION) => {
                        keys.special.direction = Some(d.rem_euclid(6));
                    }
                    (Kind::Shulker, special_meta::ATTACH_FACE) => {
                        keys.special.face = Some(d.rem_euclid(6));
                    }
                    _ => {}
                }
            }
            MetaValue::Direction(d)
        }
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
        34 => {
            let start = r.position();
            let size = painting_variant(r)?;
            if index == special_meta::VARIANT
                && special(td) == Some(Kind::Painting)
                && let Some(s) = size
            {
                keys.special.variant = Some(s);
            }
            if !keep {
                return Ok(None);
            }
            MetaValue::Raw(ty as u8, owned(r, start))
        }
        15 | 16 | 17 | 33 | 41 => {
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
    use super::proto::types::{GlobalPos, Particle, ResolvableProfile};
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
        41 => {
            ResolvableProfile::decode(r)?;
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub(super) fn metadata(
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
        camel_pose: None,
        refresh: false,
        special: crate::modern_boxes::Keys::default(),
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
            || keys.slime.is_some()
            || keys.refresh;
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
        if let Some(t) = keys.camel_pose {
            // The default (0) is not stored.
            if t != 0 {
                s.camel_pose.insert(eid, t);
            } else if !s.camel_pose.is_empty() {
                s.camel_pose.remove(&eid);
            }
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
        if (resize || keys.special.any())
            && let Some(k) = special(td)
            && let Some(b) = crate::modern_boxes::metadata(e, k, &keys.special, resize)
            && FRAME_CODEC_SYNC
        {
            set_base(e, b);
        }
        let before_bed = e.pos;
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
            // setPosToBed is a setPos: a shulker snaps onto its block.
            if e.pos != before_bed {
                special_set_pos(e, Some(before_bed));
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

/// Registry id of `minecraft:max_health`.
const MAX_HEALTH: i32 =
    proto::play::clientbound::EntityUpdateAttributesPropertiesKey::GENERIC_MAX_HEALTH.0;

/// The maximum health among the `n` attributes at `r` ([`Config::max_health`]).
#[cold]
#[inline(never)]
fn max_health(s: &mut Entities, eid: i32, n: usize, r: &mut Reader<'_>) -> R<()> {
    for _ in 0..n {
        let attr = r.read_varint()?;
        let mut value = crate::common::Attribute::new(r.read_f64()?);
        let m = r.read_varint()?;
        let m = r.check_count(i64::from(m), 10)?;
        for _ in 0..m {
            skip_string(r)?;
            value.modify(r.read_f64()?, r.read_varint()?);
        }
        if attr == MAX_HEALTH {
            crate::common::set_max_health(s, eid, value.get());
        }
    }
    Ok(())
}

pub(super) fn attributes(s: &mut Entities, r: &mut Reader<'_>) -> R<bool> {
    let eid = r.read_varint()?;
    let n = r.read_varint()?;
    let n = r.check_count(i64::from(n), 10)?;
    if s.config.max_health {
        max_health(s, eid, n, &mut r.clone())?;
    }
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
            // Shulker.sanitizeScale (MAX_SCALE).
            Some("shulker") => v.min(3.0),
            _ => v,
        };
        e.m.set_flag(st::SCALE_DIRTY, true);
        e.m.set_flag(st::SETTLED, false);
    }
    Ok(true)
}

pub(super) fn shrink_stack(e: &mut Entity, amount: i32) {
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
pub(super) fn player_info(s: &mut Entities, r: &mut Reader<'_>) -> R<()> {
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
                    show_hat: true,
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
        let hat = if has(7) { Some(r.read_bool()?) } else { None };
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
            if let Some(h) = hat {
                p.show_hat = h;
            }
        }
    }
    s.tab_changed();
    Ok(())
}
