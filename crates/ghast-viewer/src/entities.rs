//! What the page needs to know about an entity: its 1.8 name, kind, size, the stack it shows,
//! its model variant, looks (baby, armour, armour stand pose) and state flags.
//!
//! Names are the 1.8 entity list names (`"PigZombie"`, `"MinecartChest"`, …), which the page's
//! models are keyed by. Angles on the wire are in the page's convention: radians, yaw 0 looks
//! towards −z and grows to the left (see [`yaw_rad`]).

use std::f64::consts::{PI, TAU};

use crate::ModernMap;
use ghast_entity::{Entity, EntityClass, EntityType, MetaValue};

use crate::protocol::{Looks, NO_COLOR, kind, look};

/// Yaw in degrees (Minecraft) → the page's radians: `(π − yaw·π/180) mod 2π`.
#[must_use]
pub fn yaw_rad(deg: f32) -> f32 {
    (PI - f64::from(deg).to_radians()).rem_euclid(TAU) as f32
}

/// Pitch in degrees (Minecraft, down positive) → the page's radians (up positive) in `[−π, π)`.
#[must_use]
pub fn pitch_rad(deg: f32) -> f32 {
    ((-f64::from(deg)).to_radians() + PI).rem_euclid(TAU) as f32 - PI as f32
}

/// 1.8 object type → entity list name, width, height (each class's `setSize`).
const OBJECTS: &[(u8, &str, f32, f32)] = &[
    (1, "Boat", 1.5, 0.6),
    (2, "Item", 0.25, 0.25),
    (10, "MinecartRideable", 0.98, 0.7),
    (50, "PrimedTnt", 0.98, 0.98),
    (51, "EnderCrystal", 2.0, 2.0),
    (60, "Arrow", 0.5, 0.5),
    (61, "Snowball", 0.25, 0.25),
    (62, "ThrownEgg", 0.25, 0.25),
    (63, "Fireball", 1.0, 1.0),
    (64, "SmallFireball", 0.3125, 0.3125),
    (65, "ThrownEnderpearl", 0.25, 0.25),
    (66, "WitherSkull", 0.3125, 0.3125),
    (70, "FallingSand", 0.98, 0.98),
    (71, "ItemFrame", 0.5, 0.5),
    (72, "EyeOfEnderSignal", 0.25, 0.25),
    (73, "ThrownPotion", 0.25, 0.25),
    (75, "ThrownExpBottle", 0.25, 0.25),
    (76, "FireworksRocketEntity", 0.25, 0.25),
    (77, "LeashKnot", 0.5, 0.5),
    (78, "ArmorStand", 0.5, 1.975),
    (90, "FishingHook", 0.25, 0.25),
];

/// Minecart object data → class (the minecart type enum).
const MINECARTS: [&str; 7] = [
    "MinecartRideable",
    "MinecartChest",
    "MinecartFurnace",
    "MinecartTNT",
    "MinecartSpawner",
    "MinecartHopper",
    "MinecartCommandBlock",
];

/// A 1.8 object's name and size.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ObjectInfo {
    pub name: String,
    pub width: f32,
    pub height: f32,
    pub ty: u8,
    pub data: i32,
}

/// The object an entity was spawned as (1.8 `spawn_entity`), `None` for anything else.
#[must_use]
pub fn object_info(e: &Entity) -> Option<ObjectInfo> {
    let EntityType::LegacyObject(ty) = e.entity_type() else {
        return None;
    };
    let data = e.data();
    Some(match OBJECTS.iter().find(|o| o.0 == ty) {
        Some(&(_, name, w, h)) => ObjectInfo {
            name: if ty == 10 {
                usize::try_from(data)
                    .ok()
                    .and_then(|i| MINECARTS.get(i))
                    .copied()
                    .unwrap_or(name)
                    .to_string()
            } else {
                name.to_string()
            },
            width: w,
            height: h,
            ty,
            data,
        },
        None => ObjectInfo {
            name: format!("object{ty}"),
            width: 0.5,
            height: 0.5,
            ty,
            data,
        },
    })
}

/// The modern mapping the public helpers read registry entity types with (26.1, the first
/// modern version; a session uses its own version's mapping). A player's type does not say its
/// version: these helpers read it as 1.8's.
fn default_modern(e: &Entity) -> Option<&'static ModernMap> {
    crate::modern_map(ghast_client::GameVersion::V26_1)
        .filter(|_| e.entity_type() != EntityType::Player)
}

/// The entity's 1.8 name: an object's class name, a mob's entity list name, `"player"`,
/// `"XPOrb"`, `"Painting"`. Registry types are read as 26.1's.
#[must_use]
pub fn name_of(e: &Entity) -> String {
    name_of_in(e, default_modern(e))
}

/// [`name_of`] with the session's modern mapping.
pub(crate) fn name_of_in(e: &Entity, m: Option<&ModernMap>) -> String {
    if let Some(o) = object_info(e) {
        return o.name;
    }
    match (e.entity_type(), modern(e, m)) {
        (EntityType::Player, _) => "player".into(),
        (EntityType::ExperienceOrb, _) => "XPOrb".into(),
        (EntityType::Painting, _) => "Painting".into(),
        (t, Some(m)) => (m.info)(t).map_or_else(String::new, |i| (m.entity_name)(i.name)),
        (t, _) => ghast_entity::v1_8::info(t).map_or_else(String::new, |i| i.name.to_string()),
    }
}

/// Types read through the session's mapping (players, registry types; on 1.12.2 the legacy mob
/// and object ids too): the item ids are the version's ids, the metadata is its own.
fn modern<'m>(e: &Entity, m: Option<&'m ModernMap>) -> Option<&'m ModernMap> {
    m.filter(|m| {
        matches!(
            e.entity_type(),
            EntityType::Registry(_) | EntityType::Player
        ) || (m.legacy_types
            && matches!(
                e.entity_type(),
                EntityType::LegacyMob(_) | EntityType::LegacyObject(_)
            ))
    })
}

/// An entity's item `(id, damage)` as the page's 1.8 `(id, meta)`.
fn page_item(e: &Entity, m: Option<&ModernMap>, id: i32, damage: i16) -> (u16, u16) {
    if let Some(m) = modern(e, m) {
        return (m.item)(id, damage);
    }
    (id as u16, damage as u16)
}

/// The English display name of a mob (the page's fallback label). Registry types are read as
/// 26.1's.
#[must_use]
pub fn display_name(e: &Entity) -> &'static str {
    display_name_in(e, default_modern(e))
}

/// [`display_name`] with the session's modern mapping.
pub(crate) fn display_name_in(e: &Entity, m: Option<&ModernMap>) -> &'static str {
    match (e.entity_type(), modern(e, m)) {
        (_, Some(m)) if e.class() == EntityClass::Mob => {
            (m.info)(e.entity_type()).map_or("", |i| i.display_name)
        }
        (EntityType::LegacyMob(_), None) => {
            ghast_entity::v1_8::info(e.entity_type()).map_or("", |i| i.display_name)
        }
        _ => "",
    }
}

/// The `SPAWN` kind.
#[must_use]
pub fn kind_of(e: &Entity) -> u8 {
    match e.class() {
        EntityClass::Player => kind::PLAYER,
        EntityClass::ExperienceOrb => kind::ORB,
        EntityClass::Item => kind::ITEM,
        EntityClass::Mob => kind::MOB,
        EntityClass::Object => kind::OBJECT,
        EntityClass::Painting => kind::OTHER,
        // Classes added for newer versions: drawn as a plain box.
        _ => kind::OTHER,
    }
}

/// Width and height for the page (the page draws a box of this size when it has no model).
/// Registry types are read as 26.1's.
#[must_use]
pub fn size_of_entity(e: &Entity) -> (f32, f32) {
    size_of_entity_in(e, default_modern(e))
}

/// [`size_of_entity`] with the session's modern mapping.
pub(crate) fn size_of_entity_in(e: &Entity, m: Option<&ModernMap>) -> (f32, f32) {
    if let Some(o) = object_info(e) {
        return (o.width, o.height);
    }
    if e.class() == EntityClass::Player {
        return (0.6, 1.8);
    }
    e.size()
        .or_else(|| {
            if let Some(m) = modern(e, m) {
                return (m.info)(e.entity_type()).and_then(|i| Some((i.width?, i.height?)));
            }
            ghast_entity::v1_8::info(e.entity_type()).and_then(|i| Some((i.width?, i.height?)))
        })
        .unwrap_or((0.6, 1.8))
}

/// A metadata value as a number (0 when missing or not numeric).
fn num(v: Option<&MetaValue>) -> i32 {
    match v {
        Some(MetaValue::Byte(b)) => i32::from(*b),
        Some(MetaValue::Short(s)) => i32::from(*s),
        Some(MetaValue::Int(i) | MetaValue::VarInt(i)) => *i,
        Some(MetaValue::Float(f)) if f.is_finite() => *f as i32,
        Some(MetaValue::Bool(b)) => i32::from(*b),
        _ => 0,
    }
}

/// The shown stack of an entity: a dropped item's stack (`id, meta`), a falling block's block,
/// primed TNT, an orb's value (as the meta), else the held item. Registry types are read as
/// 26.1's.
#[must_use]
pub fn stack_of(e: &Entity) -> (u16, u16) {
    stack_of_in(e, default_modern(e))
}

/// [`stack_of`] with the session's modern mapping.
pub(crate) fn stack_of_in(e: &Entity, m: Option<&ModernMap>) -> (u16, u16) {
    match e.class() {
        EntityClass::ExperienceOrb => return (0, e.data().clamp(0, 0xffff) as u16),
        EntityClass::Item => {
            if let Some(m) = modern(e, m) {
                return (m.item_entity)(e)
                    .filter(|it| it.0 > 0)
                    .map_or((0, 0), |it| (m.item)(it.0, it.1));
            }
            return e
                .item()
                .filter(|it| it.id > 0)
                .map_or((0, 0), |it| page_item(e, m, it.id, it.damage));
        }
        _ => {}
    }
    if let Some(o) = object_info(e) {
        match o.ty {
            70 if modern(e, m).is_some() => {
                // 1.12.2: the version's block, mapped
                let raw = modern(e, m).map_or(0, |m| {
                    (m.block)((((o.data & 0xfff) << 4) | ((o.data >> 12) & 15)) as u32)
                });
                return (raw >> 4, raw & 15);
            }
            70 => return ((o.data & 0xfff) as u16, ((o.data >> 12) & 15) as u16),
            50 => return (46, 0),
            _ => {}
        }
    }
    if let (EntityClass::Object, Some(m)) = (e.class(), modern(e, m)) {
        match (m.info)(e.entity_type()).map_or("", |i| i.name) {
            "falling_block" => {
                let raw = (m.block)(e.data() as u32);
                return (raw >> 4, raw & 15);
            }
            "tnt" => return (46, 0),
            _ => {}
        }
    }
    e.equipment(0)
        .filter(|it| it.id > 0)
        .map_or((0, 0), |it| page_item(e, m, it.id, it.damage))
}

/// Minecart display blocks by class (each class's default display tile, facing north).
fn cart_block(name: &str) -> u16 {
    match name {
        "MinecartChest" => (54 << 4) | 2,
        "MinecartFurnace" => (61 << 4) | 2,
        "MinecartTNT" => 46 << 4,
        "MinecartSpawner" => 52 << 4,
        "MinecartHopper" => 154 << 4,
        "MinecartCommandBlock" => 137 << 4,
        _ => 0,
    }
}

/// The `SPAWN` variant of a mob or object from its 1.8 metadata (`at(index)` as a number):
/// slime size, villager profession, sheep fleece | 16 sheared, horse type << 8 | colour,
/// wither skeleton, zombie villager, wolf flags | collar << 4, ocelot / rabbit type, hanging bat,
/// shooting ghast, elder guardian, armour stand flags, a minecart's block. 0 otherwise.
#[must_use]
pub fn mob_variant(name: &str, at: impl Fn(u8) -> i32) -> u16 {
    let v = match name {
        "Slime" | "LavaSlime" | "Villager" => at(16).clamp(0, 255),
        "Sheep" => at(16) & 31,
        "EntityHorse" => ((at(19) & 7) << 8) | (at(20) & 0xff),
        "Skeleton" | "Zombie" => at(13) & 1,
        "Wolf" => (at(16) & 7) | ((at(20) & 15) << 4),
        "Ozelot" => at(18) & 3,
        "Rabbit" => {
            if at(18) == 99 {
                99
            } else {
                at(18) & 7
            }
        }
        "Bat" | "Ghast" => at(16) & 1,
        "Guardian" => i32::from(at(16) & 4 != 0),
        "ArmorStand" => at(10) & 31,
        _ if name.starts_with("Minecart") => {
            if at(22) != 0 {
                let s = at(20);
                (((s & 0xfff) << 4) | ((s >> 12) & 15)) & 0xffff
            } else if name == "MinecartFurnace" && at(16) & 1 != 0 {
                (62 << 4) | 2
            } else {
                i32::from(cart_block(name))
            }
        }
        _ => 0,
    };
    v as u16
}

/// The variant of a tracked entity (mobs and objects only).
#[must_use]
pub fn variant_of(e: &Entity) -> u16 {
    if matches!(e.entity_type(), EntityType::Registry(_))
        || (!matches!(e.class(), EntityClass::Mob) && object_info(e).is_none())
    {
        // 26.1: the variant indices are 1.8's (not read: the plain model).
        return 0;
    }
    let m = e.metadata();
    mob_variant(&name_of(e), |i| num(m.get(i)))
}

/// [`variant_of`] with the session's mapping: types read through it keep the plain model (their
/// metadata indices are not 1.8's), minecarts their class's block.
pub(crate) fn variant_of_in(e: &Entity, m: Option<&ModernMap>) -> u16 {
    if let Some(m) = modern(e, m) {
        if let Some(o) = object_info(e) {
            return cart_block(&o.name);
        }
        return (m.info)(e.entity_type())
            .filter(|i| i.name.ends_with("_minecart"))
            .map_or(0, |i| cart_block(&(m.entity_name)(i.name)));
    }
    variant_of(e)
}

/// Mobs that are babies when the byte at 12 (the growing age) is negative.
const AGEABLE: [&str; 10] = [
    "Pig",
    "Sheep",
    "Cow",
    "MushroomCow",
    "Chicken",
    "Wolf",
    "Ozelot",
    "EntityHorse",
    "Rabbit",
    "Villager",
];

/// Leather armour colour from an entity item's raw NBT bytes (`display.color`), else
/// [`NO_COLOR`].
#[must_use]
pub fn leather_color(nbt: Option<&bytes::Bytes>) -> u32 {
    nbt.and_then(|b| ghast_protocol::nbt::RawNbt::from_bytes(b.clone()).ok())
        .map_or(NO_COLOR, |n| leather_color_nbt(&n))
}

/// Leather armour colour from an inventory stack's NBT, else [`NO_COLOR`].
#[must_use]
pub fn leather_color_nbt(nbt: &ghast_protocol::nbt::RawNbt) -> u32 {
    use ghast_protocol::nbt::Tag;
    let Ok(Some(root)) = nbt.parse() else {
        return NO_COLOR;
    };
    let color = root
        .tag
        .as_compound()
        .and_then(|c| c.get("display"))
        .and_then(Tag::as_compound)
        .and_then(|d| d.get("color"));
    match color {
        Some(Tag::Int(c)) => (*c as u32) & 0xff_ffff,
        _ => NO_COLOR,
    }
}

/// An armour stand's default rotations when the server sent none.
const STAND_POSE: [[f32; 3]; 6] = [
    [0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0],
    [-10.0, 0.0, -10.0],
    [-15.0, 0.0, 10.0],
    [-1.0, 0.0, -1.0],
    [1.0, 0.0, 1.0],
];

/// The `LOOKS` of an entity, `None` when plain: baby, the armour it wears (equipment 1..4) and an
/// armour stand's pose (metadata 11..16). Registry types are read as 26.1's.
#[must_use]
pub fn looks_of(e: &Entity) -> Option<Looks> {
    looks_of_in(e, default_modern(e))
}

/// [`looks_of`] with the session's modern mapping.
pub(crate) fn looks_of_in(e: &Entity, mm: Option<&ModernMap>) -> Option<Looks> {
    let name = name_of_in(e, mm);
    let m = e.metadata();
    let at = |i: u8| num(m.get(i));
    if modern(e, mm).is_some() {
        // 1.9 and later: the armour only (baby flags and stand poses sit at other indices). The
        // equipment slots: 0 main hand, 1 off hand, 2 feet, 3 legs, 4 chest, 5 head.
        let mut armour = Vec::new();
        for slot in 1..=4u8 {
            if let Some(it) = e.equipment(usize::from(slot) + 1).filter(|it| it.id > 0) {
                let (id, meta) = page_item(e, mm, it.id, it.damage);
                armour.push((slot, id, meta, leather_color(it.nbt.as_ref())));
            }
        }
        let l = Looks {
            flags: 0,
            armour,
            pose: None,
        };
        return (!l.is_plain()).then_some(l);
    }
    let baby = if AGEABLE.contains(&name.as_str()) {
        at(12) < 0
    } else if name == "Zombie" || name == "PigZombie" {
        at(12) == 1
    } else {
        name == "ArmorStand" && at(10) & 1 != 0
    };
    let mut armour = Vec::new();
    for slot in 1..=4u8 {
        if let Some(it) = e.equipment(usize::from(slot)).filter(|it| it.id > 0) {
            armour.push((
                slot,
                it.id as u16,
                it.damage as u16,
                leather_color(it.nbt.as_ref()),
            ));
        }
    }
    let pose = (name == "ArmorStand").then(|| {
        let mut p = [0f32; 18];
        for (i, def) in STAND_POSE.iter().enumerate() {
            let r = match m.get(11 + i as u8) {
                Some(MetaValue::Rotation(r)) => *r,
                _ => *def,
            };
            p[i * 3..i * 3 + 3].copy_from_slice(&r);
        }
        p
    });
    let l = Looks {
        flags: if baby { look::BABY } else { 0 },
        armour,
        pose,
    };
    (!l.is_plain()).then_some(l)
}

/// The `ESTATE` flags byte of an entity (metadata 0 bits plus [`crate::protocol::eflag::SLEEP`]).
/// Registry types are read as 26.1's.
#[must_use]
pub fn estate_flags(e: &Entity, sleeping: bool) -> u8 {
    estate_flags_in(e, default_modern(e), sleeping)
}

/// [`estate_flags`] with the session's modern mapping.
pub(crate) fn estate_flags_in(e: &Entity, m: Option<&ModernMap>, sleeping: bool) -> u8 {
    use crate::protocol::eflag;
    if let Some(m) = modern(e, m) {
        // The modern bit 4 is swimming, not using an item.
        let meta = (m.flags)(e);
        return (meta & (eflag::FIRE | eflag::SNEAK | eflag::SPRINT | eflag::INVISIBLE))
            | if sleeping { eflag::SLEEP } else { 0 };
    }
    let meta = ghast_entity::v1_8::flags(e);
    (meta & (eflag::FIRE | eflag::SNEAK | eflag::SPRINT | eflag::USE | eflag::INVISIBLE))
        | if sleeping { eflag::SLEEP } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The entity a `spawn_entity` packet of 1.16.5 or 26.x makes.
    fn spawned(game: ghast_client::GameVersion, name: &str, data: i32) -> Entity {
        let varint = |b: &mut Vec<u8>, mut v: u32| {
            while v >= 0x80 {
                b.push(v as u8 | 0x80);
                v >>= 7;
            }
            b.push(v as u8);
        };
        let map = crate::modern_map(game).unwrap();
        let ty = (0..400)
            .find(|&i| (map.info)(EntityType::Registry(i)).is_some_and(|x| x.name == name))
            .unwrap();
        let mut b = vec![7];
        b.extend([1; 16]);
        varint(&mut b, u32::from(ty));
        b.extend([0; 24]);
        let config = ghast_entity::Config::default();
        macro_rules! spawn {
            ($v:ident) => {{
                let mut t = ghast_entity::$v::Tracker::new(config);
                let id = ghast_protocol::$v::play::clientbound::id::SPAWN_ENTITY;
                t.apply_body(id, &b.into()).unwrap();
                t.get(7).unwrap().clone()
            }};
        }
        if game == ghast_client::GameVersion::V1_16_5 {
            // pitch, yaw, data, velocity
            b.extend([0; 2]);
            b.extend(data.to_be_bytes());
            b.extend([0; 6]);
            return spawn!(v1_16_5);
        }
        // no velocity, pitch, yaw, head yaw, data
        b.extend([0; 4]);
        varint(&mut b, data as u32);
        match game {
            #[cfg(feature = "v26_1")]
            ghast_client::GameVersion::V26_1 => spawn!(v26_1),
            #[cfg(feature = "v26_2")]
            ghast_client::GameVersion::V26_2 => spawn!(v26_2),
            #[cfg(feature = "v26_3")]
            ghast_client::GameVersion::V26_3 => spawn!(v26_3),
            #[cfg(feature = "v26_4")]
            ghast_client::GameVersion::V26_4 => spawn!(v26_4),
            _ => unreachable!(),
        }
    }

    /// Falling blocks, lit TNT and what a minecart carries, by registry type.
    #[test]
    fn blocks_of_modern_entities() {
        use ghast_client::GameVersion as G;
        for game in [G::V1_16_5, G::V26_1, G::V26_2, G::V26_3, G::V26_4] {
            let Some(map) = crate::modern_map(game) else {
                continue;
            };
            let m = Some(map);
            let stack = |name, data| stack_of_in(&spawned(game, name, data), m);
            // the first state drawn as red sand (12:1)
            let sand = (0..40_000)
                .find(|&s| (map.block)(s) == 12 << 4 | 1)
                .unwrap();
            assert_eq!(stack("falling_block", sand as i32), (12, 1), "{game:?}");
            assert_eq!(stack("tnt", 0), (46, 0), "{game:?}");
            assert_eq!(stack("arrow", 5), (0, 0), "{game:?}");
            for (name, block) in [
                ("minecart", 0),
                ("chest_minecart", 54 << 4 | 2),
                ("furnace_minecart", 61 << 4 | 2),
                ("tnt_minecart", 46 << 4),
                ("spawner_minecart", 52 << 4),
                ("hopper_minecart", 154 << 4),
                ("command_block_minecart", 137 << 4),
                ("falling_block", 0),
                ("zombie", 0),
            ] {
                let e = spawned(game, name, 0);
                assert_eq!(variant_of_in(&e, m), block, "{game:?} {name}");
            }
        }
    }

    /// Player 7 of a session with `worn` = `(slot, item, count, nbt)`.
    fn player(game: ghast_client::GameVersion, worn: &[(u8, i32, &[u8])]) -> Entity {
        use ghast_client::GameVersion as G;
        let mut config = ghast_entity::Config::default();
        // (26.x wants a player in the tab list first)
        config.player_list = false;
        let varint = |b: &mut Vec<u8>, v: i32| {
            assert!((0..1 << 14).contains(&v));
            if v >= 0x80 {
                b.push(v as u8 | 0x80);
                b.push((v >> 7) as u8);
            } else {
                b.push(v as u8);
            }
        };
        let stack = |item: i32, nbt: &[u8]| {
            let mut b = Vec::new();
            match game {
                G::V1_12_2 => {
                    b.extend((item as i16).to_be_bytes());
                    b.extend([1, 0, 0]);
                    b.extend(if nbt.is_empty() { &[0] } else { nbt });
                }
                G::V1_16_5 => {
                    b.push(1);
                    varint(&mut b, item);
                    b.push(1);
                    b.extend(if nbt.is_empty() { &[0] } else { nbt });
                }
                _ => {
                    // count, item, no components
                    b.push(1);
                    varint(&mut b, item);
                    b.extend([0, 0]);
                }
            }
            b
        };
        // id, UUID, (type,) position
        let mut spawn = vec![7];
        spawn.extend([1; 16]);
        macro_rules! dressed {
            ($v:ident, $spawn:ident) => {
                dressed!($v, $v, $spawn)
            };
            ($v:ident, $protocol:ident, $spawn:ident) => {{
                use ghast_protocol::$protocol::play::clientbound::id;
                let mut t = ghast_entity::$v::Tracker::new(config);
                t.apply_body(id::$spawn, &spawn.into()).unwrap();
                for &(slot, item, nbt) in worn {
                    let mut b = vec![7, slot];
                    b.extend(stack(item, nbt));
                    t.apply_body(id::ENTITY_EQUIPMENT, &b.into()).unwrap();
                }
                t.get(7).unwrap().clone()
            }};
        }
        #[allow(unused_macros)] // (a build without 26.x)
        macro_rules! modern {
            ($v:ident) => {{
                let ty = (ghast_data::$v::entities().iter())
                    .find(|e| e.name == "player")
                    .unwrap();
                varint(&mut spawn, i32::from(ty.id));
                // position; no velocity, pitch, yaw, head yaw, data
                spawn.extend([0; 24 + 5]);
                dressed!($v, SPAWN_ENTITY)
            }};
        }
        match game {
            G::V1_12_2 => {
                // position, yaw, pitch, no metadata
                spawn.extend([0; 26]);
                spawn.push(0xff);
                dressed!(v1_12, v1_12_2, NAMED_ENTITY_SPAWN)
            }
            G::V1_16_5 => {
                spawn.extend([0; 26]);
                dressed!(v1_16_5, NAMED_ENTITY_SPAWN)
            }
            #[cfg(feature = "v26_1")]
            G::V26_1 => modern!(v26_1),
            #[cfg(feature = "v26_2")]
            G::V26_2 => modern!(v26_2),
            #[cfg(feature = "v26_3")]
            G::V26_3 => modern!(v26_3),
            #[cfg(feature = "v26_4")]
            G::V26_4 => modern!(v26_4),
            _ => unreachable!(),
        }
    }

    /// Other players' armour and held items: the version's slots (from 1.9 on the off hand is
    /// slot 1) and item ids.
    #[test]
    fn players_wear_what_the_server_says() {
        use ghast_client::GameVersion as G;
        // {display:{color:0x123456}}, with the root name of these versions
        const RED: &[u8] = b"\x0a\x00\x00\x0a\x00\x07display\x03\x00\x05color\x00\x12\x34\x56\0\0";
        for game in [
            G::V1_12_2,
            G::V1_16_5,
            G::V26_1,
            G::V26_2,
            G::V26_3,
            G::V26_4,
        ] {
            let Some(map) = crate::modern_map(game) else {
                continue;
            };
            let id = |name: &str, old: u16| {
                if game == G::V1_12_2 {
                    return i32::from(old);
                }
                (1..3000)
                    .find(|&i| {
                        let st = ghast_inventory::Stack::new(i, 1, 0);
                        (map.stack_text)(&st, &|_| None)["id"] == format!("minecraft:{name}")
                    })
                    .unwrap_or_else(|| panic!("{game:?} {name}"))
            };
            let dyed = if matches!(game, G::V1_12_2 | G::V1_16_5) {
                RED
            } else {
                &[]
            };
            let e = player(
                game,
                &[
                    (0, id("diamond_sword", 276), &[]),
                    (1, id("shield", 442), &[]),
                    (2, id("diamond_boots", 313), &[]),
                    (3, id("iron_leggings", 308), &[]),
                    (4, id("leather_chestplate", 299), dyed),
                    (5, id("golden_helmet", 314), &[]),
                ],
            );
            let m = Some(map);
            assert_eq!(name_of_in(&e, m), "player");
            assert_eq!(stack_of_in(&e, m), (276, 0), "{game:?}: held");
            let looks = looks_of_in(&e, m).unwrap();
            let colour = if dyed.is_empty() { NO_COLOR } else { 0x12_3456 };
            assert_eq!(
                looks.armour,
                [
                    (1, 313, 0, NO_COLOR),
                    (2, 308, 0, NO_COLOR),
                    (3, 299, 0, colour),
                    (4, 314, 0, NO_COLOR),
                ],
                "{game:?}"
            );
            // without a session: a player is read as 1.8's
            assert!(default_modern(&e).is_none());
        }
    }

    #[test]
    fn angles_match_the_page_convention() {
        // yaw 0 (south, +z) is π on the page; yaw 90 (west) is π/2; pitch 90 (down) is −π/2
        assert!((yaw_rad(0.0) - PI as f32).abs() < 1e-6);
        assert!((yaw_rad(90.0) - (PI / 2.0) as f32).abs() < 1e-6);
        assert!((yaw_rad(180.0)).abs() < 1e-6);
        assert!((pitch_rad(90.0) + (PI / 2.0) as f32).abs() < 1e-6);
        assert!((pitch_rad(-30.0) - (PI / 6.0) as f32).abs() < 1e-6);
    }
}
