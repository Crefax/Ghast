//! An entity's metadata as `META` has it (`docs/protocol.md`): by name, the same names for every
//! version ([`Entity::named_data`]), and only what changes the look.

use ghast_client::entity_items;
use ghast_entity::{DataValue, Entity, EntityClass, MetaValue};
use serde_json::{Map, Value, json};

use crate::items2::{Items, there};
use crate::limits;
use crate::moments;

/// Fields that change nothing one sees, or that the page is told another way (flags, the age of
/// babies, the server's idea of health for those that do not show it).
fn unseen(name: &str) -> bool {
    matches!(
        name,
        "shared_flags"
            | "air_supply"
            | "silent"
            | "no_gravity"
            | "pierce_level"
            | "loyalty"
            | "command_name"
            | "last_output"
            | "response"
            | "hooked_entity"
            | "biting"
            | "from_bucket"
            | "baby"
            | "age_locked"
            | "owneruuid"
            | "trusted_0"
            | "trusted_1"
            | "trusting"
            | "home_pos"
            | "start_pos"
            | "treasure_pos"
            | "got_fish"
            | "moistness_level"
            | "can_duplicate"
            | "special_type"
            | "sound_variant"
            | "villager_finalized"
            | "score"
            | "player_absorption"
            | "is_screaming_goat"
            | "drop_seed_at_tick"
            | "stays_still"
            | "strength"
            | "boost_time"
            | "immovable"
    )
}

/// Switches that are on unless the server says otherwise.
fn on_by_default(name: &str) -> bool {
    matches!(
        name,
        "can_move" | "has_left_horn" | "has_right_horn" | "show_bottom"
    )
}

/// Kinds whose look follows their health: cracks, a tail, a bar.
fn shows_health(kind: &str) -> bool {
    matches!(
        kind.to_ascii_lowercase().as_str(),
        "iron_golem"
            | "villager_golem"
            | "villagergolem"
            | "wither"
            | "witherboss"
            | "wolf"
            | "ender_dragon"
            | "enderdragon"
    )
}

/// Adds the fields of an entity of `kind` (its name without `minecraft:`) to `out`.
pub(crate) fn fields(out: &mut Map<String, Value>, kind: &str, e: &Entity, items: &mut Items<'_>) {
    for (name, v) in e.named_data() {
        if unseen(name) || (name == "health" && !shows_health(kind)) {
            continue;
        }
        if let ("profile", DataValue::Raw(MetaValue::Raw(_, b))) = (name, &v) {
            profile(out, b, items);
        } else if let Some(v) = value(name, v, items) {
            out.insert(name.into(), v);
        }
    }
}

/// The skin of a mannequin, a player nobody plays.
fn profile(out: &mut Map<String, Value>, b: &bytes::Bytes, items: &mut Items<'_>) {
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    if let Some(raw) = ghast_inventory::look::Profile::read_modern(b).and_then(|p| p.textures)
        && let Some(t) = crate::skins::parse_textures(&raw)
        && let Some(path) = t.skin.and_then(|url| (items.skin)(&url))
    {
        out.insert("skin".into(), path.into());
        if t.slim {
            out.insert("slim".into(), true.into());
        }
    }
    let _ = (out, b, items);
}

/// The name of an entry of one of the server's registries, its number while that is not known.
fn entry(items: &Items<'_>, registry: &str, id: i32) -> Value {
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    if let Some(names) = (items.inventory).and_then(|i| i.registries_modern().names(registry))
        && let Some(name) = usize::try_from(id).ok().and_then(|i| names.get(i))
    {
        return limits::name(name).into();
    }
    let _ = (items, registry);
    id.into()
}

/// A field's value, `None` for the default.
fn value(name: &str, v: DataValue<'_>, items: &mut Items<'_>) -> Option<Value> {
    Some(match v {
        DataValue::Bool(b) if b != on_by_default(name) => b.into(),
        DataValue::Int(n) => n.into(),
        DataValue::Float(f) => limits::finite(f, 0.0).into(),
        DataValue::Str(s) => limits::name(s).into(),
        DataValue::Text(c) => {
            // (a text display has whole paragraphs)
            let chars = if name == "text" {
                limits::LONG
            } else {
                limits::SHORT
            };
            limits::text(c.to_value(), chars)
        }
        DataValue::Floats(f) => f.iter().map(|&f| limits::finite(f, 0.0)).collect(),
        DataValue::Pos(p) => json!(p),
        DataValue::Block(s) => s.into(),
        DataValue::Item(v) => items.item(there(entity_items::in_data(v).as_ref())?),
        DataValue::Registry(r, i) => entry(items, r, i),
        DataValue::Name("standing") if name == "pose" => return None,
        // (as players do it)
        DataValue::Name("crouching") => "sneaking".into(),
        DataValue::Name(n) => n.into(),
        DataValue::Villager {
            kind,
            profession,
            level,
        } => json!({"type": kind, "profession": profession, "level": level}),
        // the swirls of potions
        DataValue::Raw(MetaValue::Raw(17, b)) => moments::swirls(items.version, b)?,
        // what a cloud is of
        DataValue::Raw(MetaValue::Raw(16, b)) => {
            let (mut p, of) = moments::particle(items.version, b)?;
            if let Some(st) = there(of.as_ref()) {
                p["item"] = items.item(st);
            }
            p
        }
        // (the tracker keeps no more of it; the colour is `effect_color`)
        DataValue::Raw(MetaValue::Particle(id)) => json!({"name": moments::name_1_16(*id)?}),
        // a painting's variant: its number + 1, or 0 and one the server made up
        DataValue::Raw(MetaValue::Raw(34, b)) => {
            let id = ghast_protocol::Reader::new(b).read_varint().ok()?;
            let id = id.checked_sub(1).filter(|&i| i >= 0)?;
            entry(items, "minecraft:painting_variant", id)
        }
        _ => return None,
    })
}

/// It lies in a bed (from 1.14 on a pose, before a packet of its own says so).
pub(crate) fn sleeps(e: &Entity) -> bool {
    (e.metadata().iter()).any(|(_, v)| matches!(v, MetaValue::Pose(2)))
}

/// It uses the item in one of its hands (from 1.9 on): the byte at `index` says so.
pub(crate) fn uses_item(e: &Entity, index: u8) -> bool {
    matches!(e.class(), EntityClass::Player | EntityClass::Mob)
        && e.metadata().byte(index).is_some_and(|b| b & 1 != 0)
}
