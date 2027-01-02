//! 1.12.2 sessions on the page (also 1.12.1): 1.12 states are still `id << 4 | meta` and every
//! block, item and mob 1.8 has keeps its id, so they are drawn as they are; what 1.9 – 1.12
//! added becomes a 1.8 look-alike (purpur → quartz, concrete and glazed terracotta → stained
//! clay, concrete powder and shulker boxes → wool, observer → dispenser, beetroots → wheat …;
//! shields, elytra, the new boats and arrows → a 1.8 item of the same kind), flagged as a
//! stand-in in the text the page shows. Mobs are named by their 1.12 type (strays as skeletons,
//! husks as zombies, the split horses as horses …; parrots, llamas' spit, shulkers … are a box
//! of their size).
//!
//! The world is 256 blocks high (`0..256`), so the page shows it whole (`worldMinY` 0).

use ghast_data::v1_8 as d18;
use ghast_data::v1_12 as d12;
use ghast_entity::v1_12 as ent;
use ghast_protocol::codec::decode_exact;
use ghast_protocol::v1_12_2::play::clientbound::id as cb;

/// The inventory version of this mapping.
const INV: ghast_inventory::Version = ghast_inventory::Version::V1_12;

/// Bit 15 of a mapped state: a stand-in (1.8 states use 12 bits).
const STAND_IN: u16 = 1 << 15;

/// A 1.8 raw state if 1.8 has this `id:meta`.
fn raw_1_8(id: u16, meta: u16) -> Option<u16> {
    if id > 255 {
        return None;
    }
    let raw = (id << 4) | meta;
    let s = d18::BlockState::from_raw_vanilla(raw);
    (s.raw() == raw && (raw == 0 || !s.is_air())).then_some(raw)
}

/// A pillar's axis (`meta & 12`: 0 y, 4 x, 8 z) as a 1.8 quartz pillar.
fn quartz_pillar(meta: u16) -> u16 {
    (155 << 4)
        | match meta & 12 {
            4 => 3,
            8 => 4,
            _ => 2,
        }
}

/// A 1.12 state on the page, with [`STAND_IN`] when 1.8 has no such block.
fn map_state(state: u32) -> u16 {
    let Ok(state) = u16::try_from(state) else {
        return STAND_IN | (1 << 4);
    };
    let (id, meta) = (state >> 4, state & 15);
    if let Some(raw) = raw_1_8(id, meta) {
        return raw;
    }
    let raw = match id {
        // a meta 1.8 does not have
        0..=197 => raw_1_8(id, 0).unwrap_or(1 << 4),
        // end rod → a standing torch
        198 => (50 << 4) | 5,
        // chorus plant and flower → purple stained clay
        199 | 200 => (159 << 4) | 10,
        // purpur → quartz
        201 => 155 << 4,
        202 => quartz_pillar(meta),
        203 => (156 << 4) | meta,
        204 => (43 << 4) | 7,
        205 => (44 << 4) | 7 | (meta & 8),
        // end stone bricks → end stone
        206 => 121 << 4,
        // beetroots (age 0..=3) → wheat (age 0..=7)
        207 => (59 << 4) | [0, 2, 5, 7][usize::from(meta & 3)],
        // grass path → dirt
        208 => 3 << 4,
        // end gateway → end portal
        209 => 119 << 4,
        // repeating, chain and structure blocks → a command block
        210 | 211 | 255 => 137 << 4,
        // frosted ice → ice
        212 => 79 << 4,
        // magma block → netherrack
        213 => 87 << 4,
        // nether wart block → red wool
        214 => (35 << 4) | 14,
        // red nether bricks → nether bricks
        215 => 112 << 4,
        // bone block → a quartz pillar
        216 => quartz_pillar(meta),
        // structure void: nothing to draw
        217 => return 0,
        // observer → a dispenser facing the same way
        218 => (23 << 4) | (meta & 7),
        // shulker boxes → wool of their colour
        219..=234 => (35 << 4) | (id - 219),
        // glazed terracotta → stained clay of its colour
        235..=250 => (159 << 4) | (id - 235),
        // concrete → stained clay, concrete powder → wool
        251 => (159 << 4) | meta,
        252 => (35 << 4) | meta,
        _ => 1 << 4,
    };
    raw | STAND_IN
}

/// The 1.8 state (`id << 4 | meta`) the page draws for a 1.12 state.
#[must_use]
pub fn block(state: u32) -> u16 {
    map_state(state) & !STAND_IN
}

/// Whether a 1.12 state is drawn with a stand-in (1.8 has no such block).
#[must_use]
pub fn block_is_stand_in(state: u32) -> bool {
    map_state(state) & STAND_IN != 0
}

/// Items 1.9 – 1.12 added → a 1.8 `(id, meta)` of the same kind.
const ITEM_LOOKALIKES: &[(u16, (u16, u16))] = &[
    (432, (260, 0)),     // chorus fruit → apple
    (433, (260, 0)),     // popped chorus fruit → apple
    (434, (260, 0)),     // beetroot → apple
    (435, (295, 0)),     // beetroot seeds → wheat seeds
    (436, (282, 0)),     // beetroot soup → mushroom stew
    (437, (374, 0)),     // dragon's breath → glass bottle
    (438, (373, 16384)), // splash potion → a 1.8 splash potion
    (439, (262, 0)),     // spectral arrow → arrow
    (440, (262, 0)),     // tipped arrow → arrow
    (441, (373, 16384)), // lingering potion → a 1.8 splash potion
    (442, (323, 0)),     // shield → sign
    (443, (299, 0)),     // elytra → leather tunic
    (444, (333, 0)),     // spruce … dark oak boats → boat
    (445, (333, 0)),
    (446, (333, 0)),
    (447, (333, 0)),
    (448, (333, 0)),
    (449, (266, 0)), // totem of undying → gold ingot
    (450, (406, 0)), // shulker shell → nether quartz
    (452, (371, 0)), // iron nugget → gold nugget
    (453, (340, 0)), // knowledge book → book
];

/// Paper: what an item 1.8 has no look-alike for is shown as.
const UNKNOWN_ITEM: (u16, u16) = (339, 0);

/// The 1.8 `(id, meta)` the page draws for a 1.12 item id with this damage.
#[must_use]
pub fn item(id: i32, damage: i16) -> (u16, u16) {
    item_drawn(id, damage).0
}

/// [`item`] and whether the icon is a stand-in (1.8 has no such item).
#[must_use]
pub fn item_drawn(id: i32, damage: i16) -> ((u16, u16), bool) {
    let Ok(id) = u16::try_from(id) else {
        return ((0, 0), false);
    };
    if id == 0 {
        return ((0, 0), false);
    }
    let meta = damage.max(0) as u16;
    if id < 256 {
        // a block item: its block on the page
        let st = (u32::from(id) << 4) | u32::from(meta & 15);
        if d18::Item::from_id(id).is_some() && !block_is_stand_in(st) {
            return ((id, meta), false);
        }
        let raw = block(st);
        return if raw == 0 {
            (UNKNOWN_ITEM, true)
        } else {
            ((raw >> 4, raw & 15), true)
        };
    }
    if d18::Item::from_id(id).is_some() {
        return ((id, meta), false);
    }
    match ITEM_LOOKALIKES.iter().find(|l| l.0 == id) {
        Some(&(_, v)) => (v, true),
        None => (UNKNOWN_ITEM, true),
    }
}

/// The entity statuses that are hurts: any, by thorns, under water, by fire.
pub(crate) const HURTS: &[u8] = &[2, 33, 36, 37];

/// The page event of an `animation` / `entity_status` packet: `(entity id, protocol::event
/// kind)`.
pub(crate) fn fx(id: i32, body: &bytes::Bytes) -> Option<(i32, u8)> {
    use crate::protocol::event;
    let mut r = ghast_protocol::Reader::new(body);
    match id {
        // main hand 0, off hand 3
        cb::ANIMATION => {
            let e = r.read_varint().ok()?;
            matches!(r.read_u8().ok()?, 0 | 3).then_some((e, event::SWING))
        }
        // `int` entity id, status (3 = death)
        cb::ENTITY_STATUS => {
            let b = r.take(5).ok()?;
            let e = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
            match b[4] {
                n if HURTS.contains(&n) => Some((e, event::HURT)),
                3 => Some((e, event::DEATH)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The truth about a 1.12 item for text: its registry id and English name, count, damage,
/// enchantments, custom name, and whether its icon is a stand-in (with the 1.8 `[id, meta]`
/// drawn).
#[must_use]
pub fn stack_text<'a>(
    st: &ghast_inventory::Stack,
    _enchantment_name: impl Fn(i32) -> Option<&'a str>,
) -> serde_json::Value {
    let ((did, dmeta), stand_in) = item_drawn(st.id(), st.damage());
    let info = u16::try_from(st.id())
        .ok()
        .and_then(d12::Item::from_id)
        .map(d12::Item::info);
    let ench: Vec<serde_json::Value> = st
        .enchantments(INV)
        .iter()
        .map(|e| match &e.id {
            ghast_inventory::EnchantmentId::Legacy(i) => {
                match u16::try_from(*i).ok().and_then(d12::enchantment) {
                    Some(n) => {
                        serde_json::json!({ "id": format!("minecraft:{}", n.name), "legacy": i, "level": e.level })
                    }
                    None => serde_json::json!({ "legacy": i, "level": e.level }),
                }
            }
            ghast_inventory::EnchantmentId::Name(n) => {
                serde_json::json!({ "id": n, "level": e.level })
            }
            _ => serde_json::json!({ "level": e.level }),
        })
        .collect();
    let mut j = serde_json::json!({
        "id": info.map_or_else(|| format!("#{}", st.id()), |i| format!("minecraft:{}", i.name)),
        "name": info.map_or("", |i| i.display_name),
        "count": st.count(),
        "standIn": stand_in,
        "drawn": [did, dmeta],
    });
    if st.is_damageable(INV) {
        j["damage"] = st.damage_value(INV).into();
        j["maxDamage"] = st.max_damage(INV).into();
    }
    if !ench.is_empty() {
        j["enchantments"] = ench.into();
    }
    if let Some(n) = st.custom_name(INV) {
        j["customName"] = n.to_plain().into();
    }
    j
}

/// The truth about a 1.12 entity for text: registry id, English name, whether its model is a
/// stand-in, and a dropped item's real item.
#[must_use]
pub fn entity_text(e: &ghast_entity::Entity) -> Option<serde_json::Value> {
    let info = ent::info(e.entity_type())?;
    let mut j = serde_json::json!({
        "id": e.id(),
        "type": format!("minecraft:{}", info.name),
        "name": info.display_name,
        "standIn": entity_is_stand_in(info.name),
    });
    if let Some(it) = e.item().filter(|it| it.id > 0) {
        let name = u16::try_from(it.id)
            .ok()
            .and_then(d12::Item::from_id)
            .map(d12::Item::info);
        let (_, stand_in) = item_drawn(it.id, it.damage);
        j["item"] = serde_json::json!({
            "id": name.map_or_else(|| format!("#{}", it.id), |i| format!("minecraft:{}", i.name)),
            "name": name.map_or("", |i| i.display_name),
            "count": it.count,
            "standIn": stand_in,
        });
    }
    Some(j)
}

/// 1.12 mob and object names → 1.8 entity list names where the CamelCase rule does not give
/// one; `true`: the same entity in 1.8.
const ENTITY_NAMES: &[(&str, &str, bool)] = &[
    ("zombie_pigman", "PigZombie", true),
    ("magma_cube", "LavaSlime", true),
    ("mooshroom", "MushroomCow", true),
    ("villager_golem", "VillagerGolem", true),
    ("snowman", "SnowMan", true),
    ("ocelot", "Ozelot", true),
    ("horse", "EntityHorse", true),
    ("wither", "WitherBoss", true),
    ("ender_dragon", "EnderDragon", true),
    ("cave_spider", "CaveSpider", true),
    ("donkey", "EntityHorse", false),
    ("mule", "EntityHorse", false),
    ("skeleton_horse", "EntityHorse", false),
    ("zombie_horse", "EntityHorse", false),
    ("llama", "EntityHorse", false),
    ("elder_guardian", "Guardian", false),
    ("wither_skeleton", "Skeleton", false),
    ("stray", "Skeleton", false),
    ("husk", "Zombie", false),
    ("zombie_villager", "Zombie", false),
    ("evocation_illager", "Villager", false),
    ("vindication_illager", "Villager", false),
    ("illusion_illager", "Villager", false),
];

/// Whether a 1.12 entity type is drawn with a stand-in model (or a plain box).
#[must_use]
pub fn entity_is_stand_in(name: &str) -> bool {
    match ENTITY_NAMES.iter().find(|n| n.0 == name) {
        Some(n) => !n.2,
        None => entity_name(name).is_empty(),
    }
}

/// The 1.8 entity list name the page draws a 1.12 entity type with (`""`: a plain box).
#[must_use]
pub fn entity_name(name: &str) -> String {
    if let Some(n) = ENTITY_NAMES.iter().find(|n| n.0 == name) {
        return n.1.to_string();
    }
    let camel: String = name
        .split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect();
    if d18::entity_by_name(&camel).is_some() {
        camel
    } else {
        String::new()
    }
}

/// A dropped item's `(id, damage, count)`.
fn item_entity(e: &ghast_entity::Entity) -> Option<(i32, i16, i32)> {
    e.item().map(|it| (it.id, it.damage, it.count))
}

/// The column of a chunk packet or of a block entity the page may draw (a sign's text …).
fn column_of(id: i32, body: &bytes::Bytes) -> Option<(i32, i32)> {
    use ghast_protocol::v1_12_2::play::clientbound::TileEntityData;
    match id {
        cb::MAP_CHUNK => crate::chunk_column(body),
        cb::TILE_ENTITY_DATA => {
            let at = decode_exact::<TileEntityData>(body).ok()?.location;
            Some((at.x >> 4, at.z >> 4))
        }
        _ => None,
    }
}

/// This version's mapping, for the session code.
pub(crate) const MAP: crate::ModernMap = crate::ModernMap {
    block,
    item,
    entity_text,
    stack_text: |st, names| stack_text(st, names),
    entity_name,
    info: ent::info,
    item_entity,
    flags: ent::flags,
    legacy_types: true,
    height: (0, 256),
    inventory: INV,
    column_of,
    tile_at: |_, _| None,
    tile: None,
    fx,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::event;

    #[test]
    fn old_blocks_are_exact() {
        for (st, raw) in [
            (0, 0),
            (1 << 4, 1 << 4),
            ((1 << 4) | 1, (1 << 4) | 1),
            (2 << 4, 2 << 4),
            ((35 << 4) | 14, (35 << 4) | 14),
            ((53 << 4) | 5, (53 << 4) | 5),
            ((17 << 4) | 4, (17 << 4) | 4),
        ] {
            assert_eq!(block(st), raw);
            assert!(!block_is_stand_in(st));
        }
    }

    #[test]
    fn new_blocks_look_alike() {
        for (st, raw) in [
            (201 << 4, 155 << 4),
            ((202 << 4) | 4, (155 << 4) | 3),
            ((205 << 4) | 8, (44 << 4) | 15),
            ((207 << 4) | 3, (59 << 4) | 7),
            ((218 << 4) | 3, (23 << 4) | 3),
            (224 << 4, (35 << 4) | 5),
            (249 << 4, (159 << 4) | 14),
            ((251 << 4) | 11, (159 << 4) | 11),
            ((252 << 4) | 4, (35 << 4) | 4),
        ] {
            assert_eq!(block(st), raw, "{}:{}", st >> 4, st & 15);
            assert!(block_is_stand_in(st));
        }
        assert_eq!(block(217 << 4), 0);
        // every 1.12 block id is drawn with a 1.8 state
        for id in 1..=255u32 {
            let raw = block(id << 4);
            assert!(
                raw == 0 || raw_1_8(raw >> 4, raw & 15).is_some(),
                "{id}: {raw}"
            );
        }
    }

    #[test]
    fn items() {
        assert_eq!(item_drawn(276, 7), ((276, 7), false));
        assert_eq!(item_drawn(1, 3), ((1, 3), false));
        assert_eq!(item_drawn(251, 4), ((159, 4), true));
        assert_eq!(item_drawn(442, 0), ((323, 0), true));
        assert_eq!(item_drawn(443, 12), ((299, 0), true));
        assert_eq!(item_drawn(451, 0), (UNKNOWN_ITEM, true));
        let st = ghast_inventory::Stack::new(443, 1, 0);
        let j = stack_text(&st, |_| None);
        assert_eq!(j["id"], "minecraft:elytra");
        assert_eq!(j["name"], "Elytra");
        assert_eq!(j["standIn"], true);
    }

    #[test]
    fn entity_events() {
        let f = |id: i32, body: &[u8]| fx(id, &bytes::Bytes::copy_from_slice(body));
        assert_eq!(f(cb::ANIMATION, &[9, 0]), Some((9, event::SWING)));
        assert_eq!(f(cb::ANIMATION, &[9, 1]), None);
        for n in [2, 33, 36, 37] {
            assert_eq!(
                f(cb::ENTITY_STATUS, &[0, 0, 0, 7, n]),
                Some((7, event::HURT))
            );
        }
        assert_eq!(f(cb::ENTITY_STATUS, &[0, 0, 0, 7, 35]), None);
        assert_eq!(
            f(cb::ENTITY_STATUS, &[0, 0, 1, 0, 3]),
            Some((256, event::DEATH))
        );
    }

    #[test]
    fn entities() {
        assert_eq!(entity_name("zombie"), "Zombie");
        assert_eq!(entity_name("zombie_pigman"), "PigZombie");
        assert_eq!(entity_name("stray"), "Skeleton");
        assert!(entity_is_stand_in("stray"));
        assert!(!entity_is_stand_in("creeper"));
        assert_eq!(entity_name("parrot"), "");
        assert!(entity_is_stand_in("polar_bear"));
    }
}
