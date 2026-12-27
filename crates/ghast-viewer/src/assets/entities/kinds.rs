//! The page's words for what the client's code calls otherwise: conditions, render types and the layers
//! over a body. The other side of these lists is in `web/src/shared/entity-data.ts`.

use super::data::Draw;

/// The page's name of a field of a render state, `None` for those that change no texture or model but
/// how or whether something is drawn.
#[must_use]
pub fn condition(field: &str) -> Option<String> {
    Some(
        match field {
            "isInvisible" | "isInvisibleToPlayer" | "hasRedOverlay" | "isSpectator" => return None,
            "parrotOnRightShoulder" => return None,
            "parrotOnLeftShoulder" => "variant",
            "isSuffocating" => "cold",
            "invulnerableTicks" => "invulnerable",
            "puffState" => "size",
            "woolColor" | "collarColor" => "color",
            _ => {
                let rest = ["is", "has"].iter().find_map(|p| {
                    let rest = field.strip_prefix(p)?;
                    rest.starts_with(|c: char| c.is_ascii_uppercase())
                        .then_some(rest)
                });
                return Some(super::snake(rest.unwrap_or(field)));
            }
        }
        .to_string(),
    )
}

/// Names of the values 0, 1, … of a number in a render state.
#[must_use]
pub fn numbers(field: &str) -> &'static [&'static str] {
    match field {
        "puffState" => &["small", "medium", "big"],
        _ => &[],
    }
}

/// What a model is for, by the name of the field that holds it.
#[must_use]
pub fn role(field: &str) -> String {
    match field {
        "model" | "adultModel" | "bigModel" | "normalModel" | "modelSet" | "normal" => "adult",
        "elytraModel" => "adult",
        "babyModel" | "babyModelSet" | "elytraBabyModel" => "baby",
        "head" => "helmet",
        "chest" => "chestplate",
        "legs" => "leggings",
        "feet" => "boots",
        _ => return super::snake(field.strip_suffix("Model").unwrap_or(field)),
    }
    .to_string()
}

/// How a render type of the client draws; `None` for one that is not known.
#[must_use]
pub fn draw(render_type: &str) -> Option<Draw> {
    Some(match render_type {
        "entityCutout"
        | "entityCutoutNoCull"
        | "entityCutoutZOffset"
        | "entityCutoutDissolve"
        | "entityCutoutNoCullZOffset"
        | "armorCutoutNoCull"
        | "endCrystalBeam" => Draw::Cutout,
        "entityCutoutCull" => Draw::CutoutCull,
        "entitySolid" | "entitySolidGlint" | "entitySolidZOffsetForward" => Draw::Solid,
        "entityTranslucent" | "breezeWind" | "bannerPattern" => Draw::Translucent,
        "entityTranslucentCull" => Draw::TranslucentCull,
        "entityTranslucentEmissive" => Draw::Emissive,
        "eyes" | "breezeEyes" => Draw::Eyes,
        "energySwirl" => Draw::Swirl,
        _ => return None,
    })
}

/// What a renderer draws after the body, by the render type.
#[must_use]
pub fn of_draw(render_type: Option<&str>) -> &'static str {
    match render_type {
        Some("eyes") => "eyes",
        Some("energySwirl") => "swirl",
        Some("entityTranslucentEmissive") => "emissive",
        Some("waterMask") => "water_mask",
        _ => "overlay",
    }
}

/// What the enum is about by which an extra has its textures in a map.
#[must_use]
pub fn map_key(extra: &str) -> &'static str {
    match extra {
        "markings" => "markings",
        _ => "crackiness",
    }
}

/// How the versions before 26.1 draw a layer over the body, where it is not cut out.
#[must_use]
pub fn draw_of_extra(kind: &str) -> Option<Draw> {
    match kind {
        "eyes" => Some(Draw::Eyes),
        "swirl" => Some(Draw::Swirl),
        "slime_outer" | "markings" => Some(Draw::Translucent),
        _ => None,
    }
}

/// The kind of a layer over the body, by its class in snake case without `Layer`.
#[must_use]
pub fn extra(class: &str) -> &str {
    match class {
        "humanoid_armor" => "armor",
        "deadmau5_ears" => "ears",
        "item_in_hand"
        | "player_item_in_hand"
        | "fox_held_item"
        | "panda_holds_item"
        | "dolphin_carrying_item"
        | "crossed_arms_item"
        | "witch_item" => "held_item",
        "custom_head" => "head_item",
        "simple_equipment" | "llama_decor" => "equipment",
        "sheep_wool" => "wool",
        "sheep_wool_undercoat" => "wool_undercoat",
        "cat_collar" | "wolf_collar" => "collar",
        "horse_marking" => "markings",
        "ender_eyes" | "spider_eyes" | "phantom_eyes" | "breeze_eyes" => "eyes",
        "living_entity_emissive" => "emissive",
        "drowned_outer" | "skeleton_clothing" | "frostbite_outer" => "outer",
        "sulfur_cube_inner" => "inner",
        "tropical_fish_pattern" => "pattern",
        "creeper_power" | "wither_armor" => "swirl",
        "villager_profession" => "profession",
        "iron_golem_crackiness" => "cracks",
        "iron_golem_flower" => "flower",
        "mushroom_cow_mushroom" => "mushrooms",
        "snow_golem_head" => "pumpkin",
        "breeze_wind" => "wind",
        "spin_attack_effect" => "spin_attack",
        "arrow" => "arrows",
        "bee_stinger" => "stingers",
        "parrot_on_shoulder" => "parrots",
        "block_decoration" => "decoration",
        // cape, carried_block, ropes, slime_outer, wings, wolf_armor, and whatever is new
        _ => class,
    }
}
