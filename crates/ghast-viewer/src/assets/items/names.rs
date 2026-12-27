//! What the tooltip of an item needs beside the language file: the English names of 1.8.9 and 1.12.2, whose
//! translation keys do not follow from the names of the items, and the rarity, which is in the code of all
//! versions. Checked against dumps of the real clients.

use super::super::versions::{AssetVersion, Family};
use super::facts::COLORS;

/// The number of a legacy item, its registry name, its name, and those of its metadata values.
type Row = (
    u16,
    &'static str,
    &'static str,
    &'static [(u8, &'static str)],
);

/// The items of 1.8.9 or 1.12.2 as minecraft-data names them.
#[must_use]
pub fn items(v: &AssetVersion) -> Vec<Row> {
    let row = |i: &'static ghast_data::ItemInfo| (i.id, i.name, i.display_name, i.variations);
    if v.id == "1.8.9" {
        ghast_data::v1_8::Item::all()
            .map(|i| row(i.info()))
            .collect()
    } else {
        ghast_data::v1_12::Item::all()
            .map(|i| row(i.info()))
            .collect()
    }
}

/// `light_blue` → `Light Blue`.
fn title(name: &str) -> String {
    let word = |w: &str| {
        let mut letters = w.chars();
        let first = letters.next().map(|c| c.to_ascii_uppercase());
        first.into_iter().chain(letters).collect::<String>()
    };
    let words: Vec<String> = name.split(['_', ' ']).map(word).collect();
    words.join(" ")
}

/// The English name of a legacy item. `old`: the same item in 1.8.9, which has names for the metadata
/// that are missing in the table of 1.12.2.
#[must_use]
pub fn name(v: &AssetVersion, item: &Row, old: Option<&Row>, meta: u8) -> String {
    let first = v.id == "1.8.9";
    let color = |i: u8| title(COLORS[usize::from(i & 15)]);
    let fixed = match (item.1, meta) {
        ("tallgrass", 1) => "Grass",
        ("brown_mushroom" | "red_mushroom" | "brown_mushroom_block" | "red_mushroom_block", _) => {
            "Mushroom"
        }
        ("brick_block", _) => "Bricks",
        ("stone_button" | "wooden_button", _) => "Button",
        ("end_portal_frame", _) => "End Portal",
        ("daylight_detector", _) => "Daylight Sensor",
        ("quartz_ore", _) => "Nether Quartz Ore",
        ("golden_apple", _) => "Golden Apple",
        ("silver_glazed_terracotta", _) => "Light Gray Glazed Terracotta",
        ("boat", _) if !first => "Oak Boat",
        ("flower_pot", _) if !first => "Flower Pot",
        ("skull", 5) => "Dragon Head",
        // (the white ones are the plain ones there)
        ("wool", 0) if first => "Wool",
        ("carpet", 0) if first => "Carpet",
        (name, _) if name.starts_with("record_") => "Music Disc",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_string();
    }
    let dyed = match item.1 {
        "wool" => "Wool",
        "carpet" => "Carpet",
        "stained_glass" => "Stained Glass",
        "stained_glass_pane" => "Stained Glass Pane",
        "stained_hardened_clay" if first => "Stained Clay",
        "stained_hardened_clay" => "Terracotta",
        "concrete" => "Concrete",
        "concrete_powder" => "Concrete Powder",
        "bed" if !first => "Bed",
        "banner" => return format!("{} Banner", color(15 - (meta & 15))),
        _ => "",
    };
    if !dyed.is_empty() {
        return format!("{} {dyed}", color(meta));
    }
    let of = |row: &Row| row.3.iter().find(|n| n.0 == meta).map(|n| n.1.to_string());
    of(item)
        .or_else(|| old.and_then(of))
        .unwrap_or_else(|| item.2.to_string())
}

/// The names [`rarity`] is asked by: `items`, or the registry names of a legacy version.
#[must_use]
pub fn keys(v: &AssetVersion, names: &[String]) -> Vec<String> {
    if v.family != Family::Legacy {
        return names.to_vec();
    }
    let registry = items(v).into_iter().map(|i| i.1.to_string());
    registry.chain(["golden_apple:1".to_string()]).collect()
}

/// 1 uncommon, 2 rare, 3 epic; `None`: common. In the legacy family by the item's registry name, the
/// enchanted golden apple as `golden_apple:1`.
#[must_use]
pub fn rarity(v: &AssetVersion, name: &str) -> Option<u8> {
    const UNCOMMON: u8 = 1;
    const RARE: u8 = 2;
    const EPIC: u8 = 3;
    let discs = name.starts_with("record_") || name.starts_with("music_disc_");
    if v.family == Family::Legacy {
        return match name {
            "golden_apple" => Some(RARE),
            "golden_apple:1" => Some(EPIC),
            // (one without enchantments, which nobody has, is common)
            "enchanted_book" => Some(UNCOMMON),
            _ => discs.then_some(RARE),
        };
    }
    if v.family == Family::Classic {
        return Some(match name {
            "beacon" | "conduit" | "end_crystal" | "golden_apple" => RARE,
            "chain_command_block"
            | "command_block"
            | "dragon_egg"
            | "enchanted_golden_apple"
            | "jigsaw"
            | "mojang_banner_pattern"
            | "repeating_command_block"
            | "structure_block" => EPIC,
            "creeper_banner_pattern"
            | "creeper_head"
            | "dragon_breath"
            | "dragon_head"
            | "elytra"
            | "enchanted_book"
            | "experience_bottle"
            | "heart_of_the_sea"
            | "nether_star"
            | "player_head"
            | "skeleton_skull"
            | "skull_banner_pattern"
            | "totem_of_undying"
            | "wither_skeleton_skull"
            | "zombie_head" => UNCOMMON,
            _ if discs => RARE,
            _ => return None,
        });
    }
    if let Some(trim) = name.strip_suffix("_armor_trim_smithing_template") {
        return Some(match trim {
            "eye" | "spire" | "vex" | "ward" => RARE,
            "silence" => EPIC,
            _ => UNCOMMON,
        });
    }
    Some(match name {
        "beacon"
        | "enchanted_book"
        | "enchanted_golden_apple"
        | "flow_banner_pattern"
        | "guster_banner_pattern"
        | "mojang_banner_pattern"
        | "music_disc_creator"
        | "music_disc_lava_chicken"
        | "music_disc_otherside"
        | "music_disc_pigstep"
        | "nether_star"
        | "skull_banner_pattern"
        | "trident"
        | "wither_skeleton_skull" => RARE,
        "barrier"
        | "chain_command_block"
        | "command_block"
        | "command_block_minecart"
        | "debug_stick"
        | "dragon_egg"
        | "dragon_head"
        | "elytra"
        | "heavy_core"
        | "jigsaw"
        | "knowledge_book"
        | "light"
        | "mace"
        | "repeating_command_block"
        | "structure_block"
        | "structure_void"
        | "test_block"
        | "test_instance_block" => EPIC,
        "chainmail_boots"
        | "chainmail_chestplate"
        | "chainmail_helmet"
        | "chainmail_leggings"
        | "conduit"
        | "creeper_banner_pattern"
        | "creeper_head"
        | "disc_fragment_5"
        | "dragon_breath"
        | "echo_shard"
        | "experience_bottle"
        | "goat_horn"
        | "heart_of_the_sea"
        | "nautilus_shell"
        | "netherite_upgrade_smithing_template"
        | "ominous_bottle"
        | "piglin_banner_pattern"
        | "piglin_head"
        | "player_head"
        | "recovery_compass"
        | "skeleton_skull"
        | "sniffer_egg"
        | "totem_of_undying"
        | "zombie_head" => UNCOMMON,
        _ if discs || name.ends_with("_pottery_sherd") => UNCOMMON,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_with_metadata() {
        let (first, second) = (AssetVersion::ALL[0], AssetVersion::ALL[1]);
        let old = items(first);
        let of = |v: &AssetVersion, item: &str, meta: u8| {
            let all = items(v);
            let row = all.iter().find(|r| r.1 == item).unwrap();
            name(v, row, old.iter().find(|r| r.0 == row.0), meta)
        };
        for (item, meta, in_1_8, in_1_12) in [
            ("stone", 5, "Andesite", "Andesite"),
            ("wool", 0, "Wool", "White Wool"),
            ("wool", 3, "Light Blue Wool", "Light Blue Wool"),
            (
                "stained_hardened_clay",
                8,
                "Light Gray Stained Clay",
                "Light Gray Terracotta",
            ),
            ("banner", 1, "Red Banner", "Red Banner"),
            ("diamond_sword", 0, "Diamond Sword", "Diamond Sword"),
            ("record_cat", 0, "Music Disc", "Music Disc"),
        ] {
            assert_eq!(of(first, item, meta), in_1_8, "1.8.9 {item}:{meta}");
            assert_eq!(of(second, item, meta), in_1_12, "1.12.2 {item}:{meta}");
        }
        assert_eq!(of(second, "bed", 14), "Red Bed");
        assert_eq!(of(second, "concrete", 9), "Cyan Concrete");
    }

    #[test]
    fn rarities_changed() {
        let of = |v: usize, name: &str| rarity(AssetVersion::ALL[v], name).unwrap_or(0);
        for (name, want) in [
            ("elytra", [0, 0, 1, 3]),
            ("golden_apple", [2, 2, 2, 0]),
            ("enchanted_golden_apple", [0, 0, 3, 2]),
            ("golden_apple:1", [3, 3, 0, 0]),
            ("music_disc_cat", [2, 2, 2, 1]),
            ("coast_armor_trim_smithing_template", [0, 0, 0, 1]),
            ("stone", [0; 4]),
        ] {
            assert_eq!([0, 1, 2, 6].map(|v| of(v, name)), want, "{name}");
        }
    }
}
