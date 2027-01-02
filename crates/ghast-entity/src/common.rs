//! Parsing helpers shared by the version modules.

use bytes::Bytes;
use ghast_protocol::nbt::RawNbt;
use ghast_protocol::{DecodeError, Reader};

use crate::entity::{Effect, Entity, Item, MetaValue};
use crate::store::{Entities, Event, PlayerInfo};

pub(crate) type R<T> = Result<T, DecodeError>;

/// Vanilla's angle byte to degrees: `(float)(b * 360) / 256.0F`.
#[inline]
pub(crate) fn angle(b: i8) -> f32 {
    (i32::from(b) * 360) as f32 / 256.0
}

/// Copies NBT out of the packet buffer (so a stored item never pins a packet's memory).
pub(crate) fn own_nbt(n: Option<RawNbt>) -> Option<Bytes> {
    n.map(|n| Bytes::copy_from_slice(n.as_bytes()))
}

pub(crate) fn legacy_item(s: ghast_protocol::types::slot::legacy::Slot) -> Option<Item> {
    s.0.map(|i| Item {
        id: i32::from(i.id),
        count: i.count.into(),
        damage: i.damage,
        nbt: own_nbt(i.nbt),
    })
}

pub(crate) fn modern_item(s: ghast_protocol::types::slot::modern::Slot) -> Option<Item> {
    s.0.map(|i| Item {
        id: i.id,
        count: i.count.into(),
        damage: 0,
        nbt: own_nbt(i.nbt),
    })
}

/// A string copied out of the packet.
pub(crate) fn own_str(r: &mut Reader<'_>) -> R<Box<str>> {
    Ok(Box::from(&*r.read_string()?))
}

/// Three big-endian `i16` velocity components (1/8000 block per tick).
#[inline]
pub(crate) fn vel3(r: &mut Reader<'_>) -> R<[i16; 3]> {
    Ok([r.read_i16()?, r.read_i16()?, r.read_i16()?])
}

/// A block position as `[x, y, z]`.
pub(crate) fn block_pos(p: ghast_protocol::BlockPos) -> [i32; 3] {
    [p.x, p.y, p.z]
}

/// Which entity data a 1.8 / 1.12 tracker keeps without
/// [`Config::metadata`](crate::store::Config::metadata): what the boxes and [`Entity::item`]
/// read.
pub(crate) struct Lean {
    /// The entity's type has such data (the other types' packets are not decoded).
    pub(crate) has: fn(&Entity) -> bool,
    /// This value (of such a type) differs from what its absence means.
    pub(crate) says: fn(&Entity, u8, &MetaValue) -> bool,
}

impl Lean {
    /// Keeps the values that say something, and the ones that change a kept value; whether
    /// there were any.
    pub(crate) fn keep(&self, e: &mut Entity, entries: &mut Vec<(u8, MetaValue)>) -> bool {
        let mut any = false;
        for (i, v) in entries.drain(..) {
            if (self.says)(e, i, &v) || e.meta.get(i).is_some() {
                e.meta.set(i, v);
                any = true;
            }
        }
        any
    }
}

/// Spawns that carry metadata (1.8 – 1.12 mobs and players): the metadata is kept with
/// [`Config::metadata`](crate::store::Config::metadata) (without it what `lean` names), read by
/// the version's `read`.
pub(crate) fn spawn_with_metadata(
    s: &mut Entities,
    r: &mut Reader<'_>,
    mut e: Entity,
    read: impl FnOnce(&mut Reader<'_>, &mut Vec<(u8, MetaValue)>) -> R<()>,
    lean: &Lean,
) -> R<bool> {
    let all = s.config.metadata;
    if all || (lean.has)(&e) {
        let mut scratch = std::mem::take(&mut s.scratch);
        scratch.clear();
        let res = read(r, &mut scratch);
        if all {
            e.meta.set_from(&mut scratch, |_| true);
        } else {
            lean.keep(&mut e, &mut scratch);
        }
        s.scratch = scratch;
        res?;
    }
    s.spawn(e);
    Ok(true)
}

/// `player_info` (same layout in 1.8 and 1.16.5). Profile properties (skins) are skipped
/// without allocating.
pub(crate) fn player_info(store: &mut Entities, r: &mut Reader<'_>) -> R<()> {
    let action = r.read_varint()?;
    let n = r.read_varint()?;
    let n = r.check_count(i64::from(n), 16)?;
    for _ in 0..n {
        let uuid = r.read_uuid()?;
        match action {
            0 => {
                let name = r.read_string()?;
                let props = r.read_varint()?;
                let props = r.check_count(i64::from(props), 3)?;
                let mut textures = None;
                for _ in 0..props {
                    if store.config.skins {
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
                let game_mode = r.read_varint()?;
                let ping = r.read_varint()?;
                if store.lite_mode() {
                    if r.read_bool()? {
                        skip_string(r)?;
                    }
                    store.lite_add(uuid, &name, game_mode, 0, true);
                    continue;
                }
                let display_name = if r.read_bool()? {
                    Some(own_str(r)?)
                } else {
                    None
                };
                store.players.insert(
                    uuid,
                    PlayerInfo {
                        name: Box::from(&*name),
                        game_mode,
                        ping,
                        display_name,
                        textures,
                        display_name_nbt: None,
                        listed: true,
                        list_order: 0,
                        show_hat: true,
                        generation: 0,
                    },
                );
            }
            1 => {
                let g = r.read_varint()?;
                if let Some(p) = store.players.get_mut(&uuid) {
                    p.game_mode = g;
                }
                store.lite_game_mode(&uuid, g);
            }
            2 => {
                let ping = r.read_varint()?;
                if let Some(p) = store.players.get_mut(&uuid) {
                    p.ping = ping;
                }
            }
            3 => {
                let d = if r.read_bool()? {
                    Some(own_str(r)?)
                } else {
                    None
                };
                if let Some(p) = store.players.get_mut(&uuid) {
                    p.display_name = d;
                }
            }
            4 => {
                store.tab_remove(&uuid);
            }
            _ => return Err(DecodeError::Invalid("unknown player_info action")),
        }
    }
    store.tab_changed();
    Ok(())
}

pub(crate) fn skip_string(r: &mut Reader<'_>) -> R<()> {
    let n = r.read_len_varint(r.remaining())?;
    r.skip(n)
}

/// Reads a VarInt-counted list of VarInt ids, calling `f` for each (no allocation).
pub(crate) fn for_each_varint(r: &mut Reader<'_>, mut f: impl FnMut(i32)) -> R<()> {
    let n = r.read_varint()?;
    let n = r.check_count(i64::from(n), 1)?;
    for _ in 0..n {
        f(r.read_varint()?);
    }
    Ok(())
}

/// A set of packet ids `0..256`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct IdMask([u64; 4]);

impl IdMask {
    pub(crate) fn add(&mut self, ids: &[i32]) {
        for &id in ids {
            if (0..256).contains(&id) {
                self.0[(id >> 6) as usize] |= 1 << (id & 63);
            }
        }
    }

    #[inline]
    pub(crate) fn contains(&self, id: i32) -> bool {
        (0..256).contains(&id) && self.0[(id >> 6) as usize] & (1 << (id & 63)) != 0
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = i32> + '_ {
        (0..256).filter(|&id| self.contains(id))
    }
}

/// `entity_update_attributes` of 1.8 – 1.16.5 (wanted only with
/// [`Config::max_health`](crate::store::Config::max_health)): the entity's maximum health.
pub(crate) fn legacy_attributes(s: &mut Entities, r: &mut Reader<'_>) -> R<bool> {
    let eid = r.read_varint()?;
    let n = r.read_i32()?;
    let n = r.check_count(i64::from(n), 10)?;
    let mut found = None;
    for _ in 0..n {
        let len = r.read_len_varint(r.remaining())?;
        let key = r.take(len)?;
        // `generic.maxHealth`, from 1.16 on `minecraft:generic.max_health`
        let want = key.ends_with(b"generic.maxHealth") || key.ends_with(b"generic.max_health");
        let mut value = Attribute::new(r.read_f64()?);
        let m = r.read_varint()?;
        let m = r.check_count(i64::from(m), 25)?;
        for _ in 0..m {
            r.skip(16)?;
            value.modify(r.read_f64()?, i32::from(r.read_i8()?));
        }
        if want {
            found = Some(value);
        }
    }
    Ok(found.is_some_and(|v| set_max_health(s, eid, v)))
}

/// An attribute's value from its base and modifiers in packet order
/// (`AttributeInstance.calculateValue`: additions, multiplied-base, multiplied-total).
#[derive(Clone, Copy)]
pub(crate) struct Attribute {
    /// The base value alone.
    start: f64,
    base: f64,
    of_base: f64,
    total: f64,
}

impl Attribute {
    pub(crate) fn new(base: f64) -> Self {
        Attribute {
            start: base,
            base,
            of_base: 1.0,
            total: 1.0,
        }
    }

    pub(crate) fn modify(&mut self, amount: f64, operation: i32) {
        match operation {
            0 => self.base += amount,
            1 => self.of_base += amount,
            _ => self.total *= 1.0 + amount,
        }
    }

    pub(crate) fn get(self) -> f64 {
        self.base * self.of_base * self.total
    }
}

/// Keeps a living entity's maximum health, with its base value, when one is not the usual 20.
pub(crate) fn set_max_health(s: &mut Entities, eid: i32, a: Attribute) -> bool {
    let v = a.get();
    if !v.is_finite() {
        return false;
    }
    let [v, base] = [v, a.start].map(|v| v.clamp(0.0, 1024.0) as f32);
    match s.map.get_mut(&eid) {
        Some(e) if e.living => {
            let kept = e.links.as_ref().is_some_and(|l| l.max_health.is_some());
            if v != 20.0 || base != 20.0 || kept {
                e.links_mut().max_health = Some([v, base]);
            }
            true
        }
        _ => false,
    }
}

/// Adds or replaces a status effect of a tracked entity.
pub(crate) fn set_effect(s: &mut Entities, eid: i32, effect: Effect) -> bool {
    match s.map.get_mut(&eid) {
        Some(e) => {
            let effects = &mut e.links_mut().effects;
            match effects.iter_mut().find(|x| x.id == effect.id) {
                Some(x) => *x = effect,
                None => effects.push(effect),
            }
            s.event(Event::Effects(eid));
            true
        }
        None => false,
    }
}

/// Removes a status effect of a tracked entity.
pub(crate) fn remove_effect(s: &mut Entities, eid: i32, effect: i32) -> bool {
    match s.map.get_mut(&eid) {
        Some(e) => {
            if let Some(l) = &mut e.links {
                l.effects.retain(|x| x.id != effect);
            }
            e.tidy_links();
            s.event(Event::Effects(eid));
            true
        }
        None => false,
    }
}
