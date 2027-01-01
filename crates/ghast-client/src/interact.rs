//! The client-side result of a right click on an entity, per hand (`doUse` / `doItemUse`):
//! whether `interactAt` or `interact` handle it (the item use does not follow) and whether
//! the hand swings. Oracle: the legacy `interact_*` Combat cases; 26.x: the `EntityClicks`
//! table ([`modern`]).

use crate::hands::{Interact, InteractEffect as Fx};
use crate::version::DataSet;
#[cfg(ghast_modern)]
pub(crate) mod modern;
use ghast_entity::Entities;
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
use ghast_entity::{Entity, EntityType};

/// The entity types whose equipment or effects the version's click answers read (26.x; the
/// tracker keeps them even with equipment and effects decoding off). Empty elsewhere.
pub(crate) fn kept_types(data: DataSet) -> &'static [u16] {
    #[cfg(ghast_modern)]
    return modern::kept_types(data);
    #[cfg(not(ghast_modern))]
    {
        let _ = data;
        &[]
    }
}

/// The outcome for the main hand and the off hand on a version with the data set `data` (a
/// sub-version answers with its row's), with what the click does to that hand's stack on the
/// client. `items`: the raw item ids and damage values in the hands; `named`: the stacks have
/// a custom name (26.x name tags); `name`: the player's profile name (26.x: its tab list uuid
/// is the owner of its tamed animals). Unknown entities: not handled. `creative`: the stack
/// effects are left out (vanilla keeps the counts in creative mode; oracle-checked on 26.x).
#[allow(clippy::too_many_arguments)]
#[cold]
#[inline(never)]
pub(crate) fn outcome(
    ents: &Entities,
    data: DataSet,
    id: i32,
    name: &str,
    spectator: bool,
    sneaking: bool,
    creative: bool,
    items: [Option<(u16, i16)>; 2],
    named: [bool; 2],
) -> [(Interact, Fx); 2] {
    let Some(e) = ents.get(id) else {
        return [(Interact::NotHandled, Fx::None); 2];
    };
    #[cfg(ghast_modern)]
    if let Some(t) = modern::table(data) {
        let held = |k: usize| {
            items[k].map(|(id, _)| modern::Held {
                id,
                named: named[k],
            })
        };
        return modern::outcome(
            t,
            ents,
            e,
            name,
            spectator,
            sneaking,
            creative,
            [held(0), held(1)],
        );
    }
    let _ = name;
    let one = |held: Option<(u16, i16)>, named: bool| {
        let item = held.map(|h| h.0);
        let (kind, fx) = match data {
            #[cfg(feature = "v1_8")]
            DataSet::V1_8 => mob_1_8(ents, e, spectator, sneaking, held, named)
                .unwrap_or((legacy_1_8(ents, e, spectator), Fx::None)),
            #[cfg(feature = "v1_12_2")]
            DataSet::V1_12 => mob_1_12(ents, e, spectator, sneaking, held, named)
                .unwrap_or((legacy_1_12(e, spectator, sneaking, item), Fx::None)),
            #[cfg(feature = "v1_16_5")]
            DataSet::V1_16_5 => mob_1_16(e, spectator, item)
                .unwrap_or((v1_16_5(e, spectator, sneaking, item), Fx::None)),
            _ => {
                let _ = (e, spectator, sneaking, item, held, named);
                (Interact::NotHandled, Fx::None)
            }
        };
        (kind, if creative { Fx::None } else { fx })
    };
    [one(items[0], named[0]), one(items[1], named[1])]
}

/// 1.8 / 1.12 raw ids of the mobs and items the mob table knows.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
// Each version's table uses its own subset.
#[allow(dead_code)]
mod legacy_ids {
    pub(super) const HORSE: u8 = 100;
    pub(super) const SKELETON_HORSE: u8 = 28;
    pub(super) const ZOMBIE_HORSE: u8 = 29;
    pub(super) const DONKEY: u8 = 31;
    pub(super) const MULE: u8 = 32;
    pub(super) const LLAMA: u8 = 103;
    pub(super) const PIG: u8 = 90;
    pub(super) const SHEEP: u8 = 91;
    pub(super) const COW: u8 = 92;
    pub(super) const WOLF: u8 = 95;
    pub(super) const VILLAGER: u8 = 120;
    pub(super) const LEAD: u16 = 420;
    pub(super) const SADDLE: u16 = 329;
    pub(super) const SHEARS: u16 = 359;
    pub(super) const DYE: u16 = 351;
    pub(super) const WHEAT: u16 = 296;
    pub(super) const BUCKET: u16 = 325;
    pub(super) const NAME_TAG: u16 = 421;
    pub(super) const COOKED_BEEF: u16 = 364;
    pub(super) const BONE: u16 = 352;
    pub(super) const SPAWN_EGG: u16 = 383;
}

/// The mob state the outcome depends on, from the entity data the tracker keeps. Without
/// metadata tracking ([`crate::Interests::ENTITIES`]) only a 1.8 / 1.12 baby is kept (its box
/// needs it) and every mob reads as fresh: untamed, unsheared, white, unsaddled
/// ([`crate::TickContext::mob_state_known`]).
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
// Each version's table reads its own subset.
#[allow(dead_code)]
#[derive(Clone, Copy, Default)]
struct MobState {
    baby: bool,
    sheared: bool,
    /// Sheep colour (`DyeColor` id, 0 white).
    color: u8,
    saddled: bool,
    tamed: bool,
}

/// Reads [`MobState`] at the version's indices: `baby` and the mob byte / boolean.
#[cfg(any(feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
fn mob_state(e: &Entity, baby: u8, baby_is_age: bool, mob: u8) -> MobState {
    use ghast_entity::MetaValue;
    let m = e.metadata();
    let flag = |i: u8| match m.get(i) {
        Some(MetaValue::Bool(b)) => Some(*b),
        Some(MetaValue::Byte(b)) => Some(*b != 0),
        _ => None,
    };
    let byte = m.byte(mob).unwrap_or(0) as u8;
    MobState {
        baby: if baby_is_age {
            m.byte(baby).is_some_and(|a| a < 0)
        } else {
            flag(baby).unwrap_or(false)
        },
        sheared: byte & 0x10 != 0,
        color: byte & 0x0F,
        saddled: flag(mob).unwrap_or(false),
        tamed: byte & 0x04 != 0,
    }
}

/// 1.8.9 right clicks on a mob that its `interactMob` / the item's `useOnEntity` handle on the
/// client (oracle `mob_*` cases, fresh and not); `None`: not a case of the table.
#[cfg(feature = "v1_8")]
fn mob_1_8(
    ents: &Entities,
    e: &Entity,
    spectator: bool,
    sneaking: bool,
    held: Option<(u16, i16)>,
    named: bool,
) -> Option<(Interact, Fx)> {
    use legacy_ids::*;
    let EntityType::LegacyMob(m) = e.entity_type() else {
        return None;
    };
    if spectator {
        return None;
    }
    if m == HORSE {
        return horse_1_8(ents, e, sneaking, held.map(|h| h.0), named);
    }
    // Age byte 12, the mob's byte 16.
    let st = mob_state(e, 12, true, 16);
    let (item, damage) = held.unwrap_or((0, 0));
    Some(match (m, item) {
        (PIG, LEAD) if !st.baby => (Interact::Handled, Fx::Take),
        // A saddled pig is ridden instead.
        (PIG, SADDLE) if st.saddled => (Interact::Handled, Fx::None),
        (PIG, SADDLE) if !st.baby => (Interact::Handled, Fx::Take),
        // SheepEntity: shears hurt the shears (an adult, unsheared sheep) and fall through.
        (SHEEP, SHEARS) if !st.sheared && !st.baby => (Interact::NotHandled, Fx::Damage),
        (SHEEP, SHEARS) => (Interact::NotHandled, Fx::None),
        // DyeItem: another colour takes one dye (dye d is colour 15 - d); the same colour is
        // still handled.
        (SHEEP, DYE) if i32::from(st.color) != 15 - i32::from(damage) => {
            (Interact::Handled, Fx::Take)
        }
        (SHEEP, DYE) => (Interact::Handled, Fx::None),
        // AnimalEntity breeding (1.8 judges the love on the client too); a baby grows.
        (COW | SHEEP, WHEAT) | (WOLF, COOKED_BEEF) => (Interact::Handled, Fx::Take),
        (COW, BUCKET) if !st.baby => (Interact::Handled, Fx::IntoMilk),
        (WOLF, BONE) if !st.tamed => (Interact::Handled, Fx::Take),
        (WOLF, BONE) => (Interact::NotHandled, Fx::None),
        (VILLAGER, i) if i != SPAWN_EGG => (Interact::Handled, Fx::None),
        _ => return None,
    })
}

/// 1.12.2: as [`mob_1_8`], but a breeding food on an adult is not handled on the client (its
/// age reads 1), a baby takes it.
#[cfg(feature = "v1_12_2")]
fn mob_1_12(
    ents: &Entities,
    e: &Entity,
    spectator: bool,
    sneaking: bool,
    held: Option<(u16, i16)>,
    named: bool,
) -> Option<(Interact, Fx)> {
    use legacy_ids::*;
    let EntityType::LegacyMob(m) = e.entity_type() else {
        return None;
    };
    if spectator {
        return None;
    }
    let kind = match m {
        HORSE => Some(Kind12::Horse),
        DONKEY | MULE => Some(Kind12::Chested { llama: false }),
        LLAMA => Some(Kind12::Chested { llama: true }),
        ZOMBIE_HORSE | SKELETON_HORSE => Some(Kind12::Undead),
        _ => None,
    };
    if let Some(kind) = kind {
        return horse_1_12(ents, e, kind, sneaking, held.map(|h| h.0), named);
    }
    // Baby boolean 12, the mob's byte / boolean 13.
    let st = mob_state(e, 12, false, 13);
    let (item, damage) = held.unwrap_or((0, 0));
    Some(match (m, item) {
        (PIG, LEAD) if !st.baby => (Interact::Handled, Fx::Take),
        (PIG, SADDLE) if st.saddled => (Interact::Handled, Fx::None),
        (PIG, SADDLE) if !st.baby => (Interact::Handled, Fx::Take),
        (PIG, NAME_TAG) => (Interact::Handled, Fx::None),
        (SHEEP, SHEARS) if !st.sheared && !st.baby => (Interact::NotHandled, Fx::Damage),
        (SHEEP, SHEARS) => (Interact::NotHandled, Fx::None),
        (SHEEP, DYE) if i32::from(st.color) != 15 - i32::from(damage) => {
            (Interact::Handled, Fx::Take)
        }
        (SHEEP, DYE) => (Interact::Handled, Fx::None),
        (COW | SHEEP, WHEAT) if st.baby => (Interact::Handled, Fx::Take),
        (COW, BUCKET) if !st.baby => (Interact::Handled, Fx::IntoMilk),
        (WOLF, BONE) if !st.tamed => (Interact::Handled, Fx::Take),
        (VILLAGER, i) if i != SPAWN_EGG => (Interact::Handled, Fx::None),
        _ => return None,
    })
}

/// 1.8 / 1.12 horse foods: wheat, sugar, a hay bale, an apple, a golden carrot, a golden apple.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
const HORSE_FOODS: [u16; 6] = [296, 353, 170, 260, 396, 322];
/// 1.8 / 1.12 hay bale and chest item ids.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
const HAY: u16 = 170;
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
const CHEST: u16 = 54;

/// The checks `MobEntity.interact` makes before the horse's own (1.8 / 1.12): the player's own
/// leash comes off (handled), a lead takes a mob that can be leashed (not undead, not leashed
/// already: handled, one lead less).
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
fn leash_first(
    ents: &Entities,
    e: &Entity,
    item: Option<u16>,
    undead: bool,
) -> Option<(Interact, Fx)> {
    let holder = e.leash_holder();
    if holder.is_some() && holder == ents.self_id() {
        return Some((Interact::Handled, Fx::None));
    }
    if item == Some(legacy_ids::LEAD) && !undead && holder.is_none() {
        return Some((Interact::Handled, Fx::Take));
    }
    None
}

/// A horse's health below its maximum (`getHealth() < getMaxHealth()`, the feeding test). The
/// maximum comes with the server's attributes, which the tracker does not keep: every horse
/// family maximum is 15 – 30 (llamas 15 – 30 too), so a health below 15 is hurt; above that
/// the horse is taken as full (where it is not, the client feeds and ghast does not).
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
fn hurt_horse(health: f32) -> bool {
    health < 15.0
}

/// A horse's click that falls back to the item's own use on the entity: only a name tag with a
/// custom name takes it (`NameTagItem`), else not handled.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
fn tag_or_pass(item: Option<u16>, named: bool) -> (Interact, Fx) {
    if item == Some(legacy_ids::NAME_TAG) && named {
        (Interact::Handled, Fx::Take)
    } else {
        (Interact::NotHandled, Fx::None)
    }
}

/// 1.8.9 `HorseBaseEntity.interact` after `MobEntity`'s leash checks. A spawn egg is handled
/// (nothing on the client); an untamed undead horse refuses; a tamed adult opens its inventory
/// to a sneaking player; with an item: horse armour on a horse (any age) is handled, a food
/// feeds when the horse is a baby, hurt, untamed (not hay) or tamed with a golden food and age
/// 0 (one item less), a chest goes on a tamed donkey or mule without one (one less), an
/// untamed horse answers anything else with its angry sound, a saddle goes on a tamed adult
/// (handled, the server takes it); else an adult without a rider takes the player
/// (`putPlayerOnBack`: the look snaps to the horse's on the client, the server seats it).
/// Entity data: 6 the health ([`hurt_horse`]), 12 the age, 16 the horse flags (2 tame, 4
/// saddled, 8 chest), 19 the type (1 donkey, 2 mule, 3, 4 undead).
#[cfg(feature = "v1_8")]
fn horse_1_8(
    ents: &Entities,
    e: &Entity,
    sneaking: bool,
    item: Option<u16>,
    named: bool,
) -> Option<(Interact, Fx)> {
    use ghast_entity::MetaValue;
    use legacy_ids::*;
    let m = e.metadata();
    let flags = match m.get(16) {
        Some(MetaValue::Int(f)) => *f,
        _ => 0,
    };
    let (tame, saddled, chest) = (flags & 2 != 0, flags & 4 != 0, flags & 8 != 0);
    let ty = m.byte(19).unwrap_or(0);
    let undead = matches!(ty, 3 | 4);
    let age = m.byte(12).unwrap_or(0);
    let adult = age >= 0;
    let ridden = !e.passengers().is_empty();
    let hurt = m.float(6).is_some_and(hurt_horse);
    if let Some(r) = leash_first(ents, e, item, undead) {
        return Some(r);
    }
    if item == Some(SPAWN_EGG) {
        return Some((Interact::Handled, Fx::None));
    }
    if !tame && undead {
        return Some(tag_or_pass(item, named));
    }
    if tame && adult && sneaking {
        return Some((Interact::Handled, Fx::None));
    }
    if adult && ridden {
        return Some(tag_or_pass(item, named));
    }
    if let Some(i) = item {
        if ty == 0 && (417..=419).contains(&i) {
            return Some((Interact::Handled, Fx::None));
        }
        let mut fed = false;
        if !undead && HORSE_FOODS.contains(&i) {
            let golden = matches!(i, 396 | 322);
            fed = !adult || (golden && tame && age == 0) || (i != HAY && !tame) || hurt;
        }
        if !tame && !fed {
            return Some(if i == NAME_TAG && named {
                (Interact::Handled, Fx::Take)
            } else {
                (Interact::Handled, Fx::None)
            });
        }
        if !fed && matches!(ty, 1 | 2) && !chest && i == CHEST {
            fed = true;
        }
        if !fed && adult && !saddled && i == SADDLE {
            return Some((Interact::Handled, Fx::None));
        }
        if fed {
            return Some((Interact::Handled, Fx::Take));
        }
    }
    if !adult || ridden {
        return Some(tag_or_pass(item, named));
    }
    if item == Some(NAME_TAG) && named {
        return Some((Interact::Handled, Fx::Take));
    }
    Some((Interact::Handled, Fx::Mount))
}

/// The 1.12 horse family by its `interactMob`.
#[cfg(feature = "v1_12_2")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind12 {
    /// `HorseBaseEntity`.
    Horse,
    /// Donkeys, mules (horse foods) and llamas (wheat and hay only): `AbstractDonkeyEntity`.
    Chested { llama: bool },
    /// Zombie and skeleton horses: no food, armour or chest.
    Undead,
}

/// 1.12.2 `interactMob` of the horse family after `MobEntity`'s leash checks. A spawn egg is
/// handled (nothing on the client). Undead horses: an untamed one or a baby refuses, a sneaking
/// player opens the inventory, a ridden one refuses, a saddle goes on (handled). The others: a
/// tamed adult opens its inventory to a sneaking player, a ridden adult refuses; with an item a
/// food feeds a baby, a hurt or an untamed one (horse foods but hay; a llama both of its foods)
/// (one item less; the love branches never run on the client, whose ages read -1 / 1), an
/// untamed one answers anything else with its angry sound, horse armour (a horse) or a saddle
/// (an adult without one) is handled, a chest goes on a donkey, mule or llama without one (one
/// less); else a baby refuses and an adult takes the player (`mountTo`: the look snaps to the
/// mount's on the client). Entity data: 7 the health ([`hurt_horse`]), 12 baby, 13 the flags
/// (2 tame, 4 saddled), 15 the chest (donkeys, mules, llamas).
#[cfg(feature = "v1_12_2")]
fn horse_1_12(
    ents: &Entities,
    e: &Entity,
    kind: Kind12,
    sneaking: bool,
    item: Option<u16>,
    named: bool,
) -> Option<(Interact, Fx)> {
    use ghast_entity::MetaValue;
    use legacy_ids::*;
    let m = e.metadata();
    let flags = m.byte(13).unwrap_or(0);
    let (tame, saddled) = (flags & 2 != 0, flags & 4 != 0);
    let baby = matches!(m.get(12), Some(MetaValue::Bool(true)));
    let chest = matches!(m.get(15), Some(MetaValue::Bool(true)));
    let ridden = !e.passengers().is_empty();
    let hurt = m.float(7).is_some_and(hurt_horse);
    if let Some(r) = leash_first(ents, e, item, kind == Kind12::Undead) {
        return Some(r);
    }
    if item == Some(SPAWN_EGG) {
        return Some((Interact::Handled, Fx::None));
    }
    if kind == Kind12::Undead {
        return Some(if !tame || baby {
            tag_or_pass(item, named)
        } else if sneaking {
            (Interact::Handled, Fx::None)
        } else if ridden {
            tag_or_pass(item, named)
        } else if item == Some(SADDLE) && !saddled {
            (Interact::Handled, Fx::None)
        } else if item == Some(NAME_TAG) && named {
            (Interact::Handled, Fx::Take)
        } else {
            (Interact::Handled, Fx::Mount)
        });
    }
    if !baby {
        if tame && sneaking {
            return Some((Interact::Handled, Fx::None));
        }
        if ridden {
            return Some(tag_or_pass(item, named));
        }
    }
    if let Some(i) = item {
        let llama = kind == (Kind12::Chested { llama: true });
        let food = if llama {
            matches!(i, 296 | HAY)
        } else {
            HORSE_FOODS.contains(&i)
        };
        let mut fed = false;
        if food {
            fed = baby || (!tame && (llama || i != HAY)) || hurt;
        }
        if kind == Kind12::Horse {
            if fed || (i == NAME_TAG && named) {
                return Some((Interact::Handled, Fx::Take));
            }
            if !tame || (417..=419).contains(&i) || (!baby && !saddled && i == SADDLE) {
                return Some((Interact::Handled, Fx::None));
            }
        } else {
            if !fed && !tame {
                return Some(if i == NAME_TAG && named {
                    (Interact::Handled, Fx::Take)
                } else {
                    (Interact::Handled, Fx::None)
                });
            }
            if !fed && !chest && i == CHEST {
                fed = true;
            }
            if !fed && !baby && !saddled && i == SADDLE {
                return Some((Interact::Handled, Fx::None));
            }
            if fed {
                return Some((Interact::Handled, Fx::Take));
            }
        }
    }
    if baby {
        return Some(tag_or_pass(item, named));
    }
    if item == Some(NAME_TAG) && named {
        return Some((Interact::Handled, Fx::Take));
    }
    Some((Interact::Handled, Fx::Mount))
}

/// 1.16.5 (ActionResult: SUCCESS swings, CONSUME does not; the server does most stack
/// changes).
#[cfg(feature = "v1_16_5")]
fn mob_1_16(e: &Entity, spectator: bool, item: Option<u16>) -> Option<(Interact, Fx)> {
    if spectator || e.class() != ghast_entity::EntityClass::Mob {
        return None;
    }
    let mob = ghast_entity::v1_16_5::info(e.entity_type())?.name;
    let name = item
        .and_then(ghast_data::v1_16_5::Item::from_id)
        .map_or("", |i| i.info().name);
    // Baby boolean 15, the mob's byte / boolean 16 (sheep colour, pig saddle, tame flags).
    let st = mob_state(e, 15, false, 16);
    Some(match (mob, name) {
        ("pig", "lead") if !st.baby => (Interact::HandledSwing, Fx::Take),
        ("pig", "saddle") => (Interact::HandledSwing, Fx::None),
        // The same colour: PASS (the dye's use follows).
        ("sheep", "red_dye") if st.color == 14 => return None,
        ("sheep", "red_dye") => (Interact::HandledSwing, Fx::None),
        // A baby grows: SUCCESS, one food less.
        ("cow" | "sheep", "wheat") if st.baby => (Interact::HandledSwing, Fx::Take),
        ("sheep", "shears") | ("cow" | "sheep", "wheat") | ("wolf", "bone") => {
            (Interact::Handled, Fx::None)
        }
        ("cow", "bucket") if !st.baby => (Interact::HandledSwing, Fx::IntoMilk),
        ("villager", n) if !n.ends_with("spawn_egg") => (Interact::HandledSwing, Fx::None),
        _ => return None,
    })
}

/// 1.8.9: `interactAt`, then `PlayerEntity.interact` (`openInventory`).
#[cfg(feature = "v1_8")]
fn legacy_1_8(ents: &Entities, e: &Entity, spectator: bool) -> Interact {
    let EntityType::LegacyObject(t) = e.entity_type() else {
        // Players and mobs: openInventory false (mob-specific interactions and items used on
        // entities are not modelled).
        return Interact::NotHandled;
    };
    match t {
        // ArmorStandEntity.interactAt: true on the client unless a marker (whose empty box the
        // pick never hits).
        78 => Interact::AtHandled,
        // PlayerEntity.interact: a spectator opens no entity.
        _ if spectator => Interact::NotHandled,
        // Boats, item frames, leash knots: openInventory true.
        1 | 71 | 77 => Interact::Handled,
        // Minecarts by kind: rideable (unless another entity, not a player, rides it), chest,
        // furnace, hopper handle it; TNT, spawner and command block do not.
        10 => match e.data() {
            0 => {
                let other = e
                    .passengers()
                    .first()
                    .copied()
                    .filter(|r| Some(*r) != ents.self_id());
                if other.is_some_and(|r| !ents.get(r).is_some_and(Entity::is_player)) {
                    Interact::NotHandled
                } else {
                    Interact::Handled
                }
            }
            1 | 2 | 5 => Interact::Handled,
            _ => Interact::NotHandled,
        },
        _ => Interact::NotHandled,
    }
}

/// 1.12.2 name tag item id.
#[cfg(feature = "v1_12_2")]
const NAME_TAG_1_12: u16 = 421;

/// 1.12.2: `interactAt` (SUCCESS ends the click), then `interact` (true: SUCCESS); no swing.
/// A spectator's manager answers PASS to both.
#[cfg(feature = "v1_12_2")]
fn legacy_1_12(e: &Entity, spectator: bool, sneaking: bool, item: Option<u16>) -> Interact {
    let EntityType::LegacyObject(t) = e.entity_type() else {
        return Interact::NotHandled;
    };
    if spectator {
        return Interact::NotHandled;
    }
    match t {
        // ArmorStandEntity.interactAt: PASS with a name tag (or a marker), else SUCCESS.
        78 if item == Some(NAME_TAG_1_12) => Interact::NotHandled,
        78 => Interact::AtHandled,
        // Boats and rideable minecarts: false while sneaking.
        1 => handled_unless(sneaking),
        10 => match e.data() {
            0 => handled_unless(sneaking),
            1 | 2 | 5 => Interact::Handled,
            _ => Interact::NotHandled,
        },
        71 | 77 => Interact::Handled,
        _ => Interact::NotHandled,
    }
}

#[cfg(feature = "v1_12_2")]
fn handled_unless(sneaking: bool) -> Interact {
    if sneaking {
        Interact::NotHandled
    } else {
        Interact::Handled
    }
}

/// 1.16.5: `interactAt`, then `interact` (`ActionResult`: accepted ends the click, SUCCESS
/// swings, CONSUME does not). A spectator's manager answers PASS to both.
#[cfg(feature = "v1_16_5")]
fn v1_16_5(e: &Entity, spectator: bool, sneaking: bool, item: Option<u16>) -> Interact {
    if spectator || !matches!(e.entity_type(), EntityType::Registry(_)) {
        return Interact::NotHandled;
    }
    let Some(info) = ghast_entity::v1_16_5::info(e.entity_type()) else {
        return Interact::NotHandled;
    };
    let name_of = |id: u16| ghast_data::v1_16_5::Item::from_id(id).map(|i| i.info().name);
    match info.name {
        // ArmorStandEntity.interactAt: PASS with a name tag (or a marker), CONSUME on the
        // client.
        "armor_stand" if item.and_then(name_of) == Some("name_tag") => Interact::NotHandled,
        "armor_stand" => Interact::AtHandled,
        // Boats: PASS while sneaking, else SUCCESS (the time under water is not modelled).
        "boat" if sneaking => Interact::NotHandled,
        "boat" => Interact::HandledSwing,
        // A rideable minecart: PASS while sneaking or ridden.
        "minecart" if sneaking || !e.passengers().is_empty() => Interact::NotHandled,
        "minecart" | "chest_minecart" | "hopper_minecart" | "furnace_minecart" | "leash_knot" => {
            Interact::HandledSwing
        }
        // ItemFrameEntity.interact on the client: PASS with an empty hand on an empty frame,
        // else SUCCESS.
        "item_frame" if item.is_none() && ghast_entity::v1_16_5::item(e).is_none() => {
            Interact::NotHandled
        }
        "item_frame" => Interact::HandledSwing,
        // Command block minecarts need an operator; TNT / spawner minecarts, players, mobs.
        _ => Interact::NotHandled,
    }
}
