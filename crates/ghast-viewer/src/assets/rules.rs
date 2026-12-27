//! What the client decides by block in code, not in its data files: tints, and which blocks its entity
//! renderer draws.

use ghast_data::Aabb;

use super::data::Tint;
use super::versions::Family;

const SPRUCE: Tint = Tint::Color(0x61_9961);
const BIRCH: Tint = Tint::Color(0x80_a755);
const LILY_PAD: Tint = Tint::Color(0x20_8030);
const GROWN_STEM: Tint = Tint::Color(0xe0_c71c);

/// The colour of a redstone wire.
#[must_use]
pub fn redstone(power: u8) -> u32 {
    let p = f32::from(power) / 15.0;
    let red = p * 0.6 + if power > 0 { 0.4 } else { 0.3 };
    let (green, blue) = (p * p * 0.7 - 0.5, p * p * 0.6 - 0.7);
    [red, green, blue]
        .iter()
        .fold(0, |rgb, c| rgb << 8 | (c.clamp(0.0, 1.0) * 255.0) as u32)
}

/// The colour of a growing melon or pumpkin stem.
#[must_use]
pub fn stem(age: u8) -> u32 {
    let age = u32::from(age);
    (age * 32) << 16 | (255 - age * 8) << 8 | (age * 4)
}

/// The tints of a block by tint index. `meta` counts in the legacy family only.
#[must_use]
pub fn tints(family: Family, name: &str, meta: u8) -> Vec<Tint> {
    let rule = |r| vec![Tint::Rule(r)];
    if family == Family::Legacy {
        return match name {
            "grass" => rule("grass_block"),
            "tallgrass" | "reeds" | "flower_pot" => rule("grass"),
            "double_plant" => rule("double_plant"),
            "leaves" => match meta & 3 {
                1 => vec![SPRUCE],
                2 => vec![BIRCH],
                _ => rule("foliage"),
            },
            "leaves2" | "vine" => rule("foliage"),
            "water" | "flowing_water" => rule("water"),
            "redstone_wire" => vec![Tint::Color(redstone(meta))],
            "melon_stem" | "pumpkin_stem" => vec![Tint::Color(stem(meta & 7))],
            "waterlily" => vec![LILY_PAD],
            _ => Vec::new(),
        };
    }
    match name {
        "grass_block" => rule("grass_block"),
        "grass" | "short_grass" | "fern" | "potted_fern" | "bush" | "sugar_cane" => rule("grass"),
        "tall_grass" | "large_fern" => rule("double_plant"),
        "pink_petals" | "wildflowers" => vec![Tint::None(()), Tint::Rule("grass")],
        "spruce_leaves" => vec![SPRUCE],
        "birch_leaves" => vec![BIRCH],
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
        | "mangrove_leaves" | "vine" => rule("foliage"),
        "leaf_litter" => rule("dry_foliage"),
        "water" | "bubble_column" | "water_cauldron" => rule("water"),
        "cauldron" if family == Family::Classic => rule("water"),
        "redstone_wire" => rule("redstone"),
        "melon_stem" | "pumpkin_stem" => rule("stem"),
        "attached_melon_stem" | "attached_pumpkin_stem" => vec![GROWN_STEM],
        "lily_pad" => vec![LILY_PAD],
        _ => Vec::new(),
    }
}

/// How the entity renderer calls a block it draws; `whole`: the block's own models are empty.
#[must_use]
pub fn entity(name: &str, whole: bool) -> Option<&'static str> {
    let ends = |e: &str| name.ends_with(e);
    Some(match name {
        "conduit" => "conduit",
        "decorated_pot" => "decorated_pot",
        "end_portal" => "end_portal",
        "end_gateway" => "end_gateway",
        "moving_piston" | "piston_extension" => "moving_piston",
        "bell" => "bell",
        "enchanting_table" => "enchanting_table",
        "lectern" => "lectern",
        "beacon" => "beacon",
        "campfire" | "soul_campfire" => "campfire",
        "spawner" | "mob_spawner" => "spawner",
        "trial_spawner" => "trial_spawner",
        "vault" => "vault",
        "suspicious_sand" | "suspicious_gravel" => "brushable",
        "bookshelf" | "chiseled_bookshelf" | "piston_head" => return None,
        "skull" => "head",
        _ if ends("chest") => "chest",
        _ if ends("hanging_sign") => "hanging_sign",
        _ if ends("_sign") => "sign",
        _ if ends("bed") && whole => "bed",
        _ if ends("banner") => "banner",
        _ if ends("_skull") || ends("_head") => "head",
        _ if ends("shulker_box") => "shulker_box",
        _ if ends("copper_golem_statue") => "copper_golem_statue",
        _ if ends("_shelf") => "shelf",
        _ => return None,
    })
}

/// The boxes of a state that stop the third-person camera since 1.13: its collision, but for blocks one
/// sees through and a few with another shape for this.
#[must_use]
pub fn camera(name: &str, collision: &'static [Aabb], outline: &'static [Aabb]) -> &'static [Aabb] {
    static FULL: [Aabb; 1] = [Aabb::FULL];
    let ends = |e: &str| name.ends_with(e);
    match name {
        "glass" | "tinted_glass" | "iron_bars" | "powder_snow" => &[],
        // (its shape depends on where the player stands)
        "scaffolding" => &[],
        "soul_sand" | "mud" => &FULL,
        "snow" => outline,
        _ if ends("stained_glass") || ends("glass_pane") => &[],
        _ if ends("copper_grate") || ends("copper_bars") => &[],
        _ if ends("_fence") => outline,
        _ => collision,
    }
}

/// The fluid a block is.
#[must_use]
pub fn fluid(name: &str) -> Option<&'static str> {
    match name {
        "water" | "flowing_water" => Some("water"),
        "lava" | "flowing_lava" => Some("lava"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_by_state() {
        assert_eq!(redstone(0), 0x4c_0000);
        // (0.7 - 0.5 is a little less than 0.2, as in the client)
        assert_eq!(redstone(15), 0xff_3200);
        assert_eq!(stem(0), 0x00_ff00);
        assert_eq!(stem(7), 0xe0_c71c, "a grown stem");
        let leaves = |meta| tints(Family::Legacy, "leaves", meta);
        assert_eq!(leaves(5), [SPRUCE], "whatever the decay bits say");
        assert_eq!(leaves(3), [Tint::Rule("foliage")]);
        assert_eq!(
            tints(Family::Legacy, "grass", 0),
            tints(Family::Modern, "grass_block", 0)
        );
        assert_eq!(tints(Family::Modern, "cauldron", 0), []);
    }

    #[test]
    fn blocks_of_the_entity_renderer() {
        for (name, whole, want) in [
            ("waxed_exposed_copper_chest", true, Some("chest")),
            ("oak_wall_hanging_sign", false, Some("hanging_sign")),
            ("standing_sign", true, Some("sign")),
            ("red_bed", true, Some("bed")),
            ("red_bed", false, None),
            ("piston_head", false, None),
            ("dragon_wall_head", true, Some("head")),
            ("oak_shelf", false, Some("shelf")),
            ("bookshelf", false, None),
            ("stone", false, None),
        ] {
            assert_eq!(entity(name, whole), want, "{name}");
        }
    }
}
