//! What the client has about items in code and not in its files: the colours of effects, potions and spawn
//! eggs, tints before 26.x, what glitters, and what looks how when it is worn. Checked against dumps of the
//! real clients.

use super::super::versions::{AssetVersion, Family};
use super::data::{Named, Tint};

/// The 16 dyes in the order of wool's metadata (dyes and banners count the other way round).
pub const COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

// ---- effects and potions -----------------------------------------------------------------------

/// An effect.
#[derive(Debug)]
pub struct Effect {
    pub name: &'static str,
    /// Before 26.x, and from then on.
    colors: [u32; 2],
    /// Column and row of the icon in the inventory sheet of 1.12.2.
    icon: Option<(u32, u32)>,
}

impl Effect {
    /// Column and row of the icon in the inventory sheet, before the icons became files.
    #[must_use]
    pub fn icon(&self, v: &AssetVersion) -> Option<(u32, u32)> {
        match (self.name, v.id) {
            ("health_boost", "1.8.9") => Some((2, 2)), // that of absorption
            _ => self.icon,
        }
    }
}

const fn effect(name: &'static str, colors: [u32; 2], icon: Option<(u32, u32)>) -> Effect {
    Effect { name, colors, icon }
}

/// In the order of their numeric ids, from 1 on.
pub static EFFECTS: [Effect; 41] = [
    effect("speed", [0x7cafc6, 0x33ebff], Some((0, 0))),
    effect("slowness", [0x5a6c81, 0x8bafe0], Some((1, 0))),
    effect("haste", [0xd9c043; 2], Some((2, 0))),
    effect("mining_fatigue", [0x4a4217; 2], Some((3, 0))),
    effect("strength", [0x932423, 0xffc700], Some((4, 0))),
    effect("instant_health", [0xf82423; 2], None),
    effect("instant_damage", [0x430a09, 0xa9656a], None),
    effect("jump_boost", [0x22ff4c, 0xfdff84], Some((2, 1))),
    effect("nausea", [0x551d4a; 2], Some((3, 1))),
    effect("regeneration", [0xcd5cab; 2], Some((7, 0))),
    effect("resistance", [0x99453a, 0x9146f0], Some((6, 1))),
    effect("fire_resistance", [0xe49a3a, 0xff9900], Some((7, 1))),
    effect("water_breathing", [0x2e5299, 0x98dac0], Some((0, 2))),
    effect("invisibility", [0x7f8392, 0xf6f6f6], Some((0, 1))),
    effect("blindness", [0x1f1f23; 2], Some((5, 1))),
    effect("night_vision", [0x1f1fa1, 0xc2ff66], Some((4, 1))),
    effect("hunger", [0x587653; 2], Some((1, 1))),
    effect("weakness", [0x484d48; 2], Some((5, 0))),
    effect("poison", [0x4e9331, 0x87a363], Some((6, 0))),
    effect("wither", [0x352a27, 0x736156], Some((1, 2))),
    effect("health_boost", [0xf87d23; 2], Some((7, 2))),
    effect("absorption", [0x2552a5; 2], Some((2, 2))),
    effect("saturation", [0xf82423; 2], None),
    effect("glowing", [0x94a061; 2], Some((4, 2))),
    effect("levitation", [0xceffff; 2], Some((3, 2))),
    effect("luck", [0x339900, 0x59c106], Some((5, 2))),
    effect("unluck", [0xc0a44d; 2], Some((6, 2))),
    effect("slow_falling", [0xffefd1, 0xf3cfb9], None),
    effect("conduit_power", [0x1dc2d1; 2], None),
    effect("dolphins_grace", [0x88a3be; 2], None),
    effect("bad_omen", [0x0b6138; 2], None),
    effect("hero_of_the_village", [0x44ff44; 2], None),
    effect("darkness", [0x292721; 2], None),
    effect("trial_omen", [0x16a6a6; 2], None),
    effect("raid_omen", [0xde4058; 2], None),
    effect("wind_charged", [0xbdc9ff; 2], None),
    effect("weaving", [0x78695a; 2], None),
    effect("oozing", [0x99ffa3; 2], None),
    effect("infested", [0x8c9b8c; 2], None),
    effect("breath_of_the_nautilus", [0x00ffee; 2], None),
    effect("freezing", [0x9eeeee; 2], None),
];

/// The effects a version has.
#[must_use]
pub fn effects(v: &AssetVersion) -> &'static [Effect] {
    let count = match v.id {
        "1.8.9" => 23,
        "1.12.2" => 27,
        "1.16.5" => 32,
        "26.1.2" | "26.2" | "26.3" => 40,
        _ => EFFECTS.len(),
    };
    &EFFECTS[..count]
}

fn color_of(v: &AssetVersion, effect: &str) -> Option<u32> {
    let e = effects(v).iter().find(|e| e.name == effect)?;
    Some(e.colors[usize::from(v.family == Family::Modern)])
}

#[must_use]
pub fn effect_colors(v: &AssetVersion) -> Named<u32> {
    let color = |e: &Effect| Some((e.name.to_string(), color_of(v, e.name)?));
    effects(v).iter().filter_map(color).collect()
}

/// The colour of a potion without effects.
pub const WATER: u32 = 0x38_5dc6;
/// The colour of a potion that does not say which it is, from 1.9 to 1.16.5.
const NO_POTION: u32 = 0xf8_00f8;

/// A potion: its name, its effects with their levels, and those of its long and strong variants (0: there is
/// none).
type Potion = (&'static str, &'static [(&'static str, [u32; 3])]);

/// The long variants have the levels of the plain ones.
const POTIONS: [Potion; 23] = [
    ("night_vision", &[("night_vision", [1, 1, 0])]),
    ("invisibility", &[("invisibility", [1, 1, 0])]),
    ("leaping", &[("jump_boost", [1, 1, 2])]),
    ("fire_resistance", &[("fire_resistance", [1, 1, 0])]),
    ("swiftness", &[("speed", [1, 1, 2])]),
    ("slowness", &[("slowness", [1, 1, 4])]),
    (
        "turtle_master",
        &[("slowness", [4, 4, 6]), ("resistance", [3, 3, 4])],
    ),
    ("water_breathing", &[("water_breathing", [1, 1, 0])]),
    ("healing", &[("instant_health", [1, 0, 2])]),
    ("harming", &[("instant_damage", [1, 0, 2])]),
    ("poison", &[("poison", [1, 1, 2])]),
    ("regeneration", &[("regeneration", [1, 1, 2])]),
    ("strength", &[("strength", [1, 1, 2])]),
    ("weakness", &[("weakness", [1, 1, 0])]),
    ("luck", &[("luck", [1, 0, 0])]),
    ("slow_falling", &[("slow_falling", [1, 1, 0])]),
    ("wind_charged", &[("wind_charged", [1, 0, 0])]),
    ("weaving", &[("weaving", [1, 0, 0])]),
    ("oozing", &[("oozing", [1, 0, 0])]),
    ("infested", &[("infested", [1, 0, 0])]),
    ("freezing", &[("freezing", [1, 1, 0])]),
    ("mundane", &[]),
    ("awkward", &[]),
];

/// The mean of the effects' colours, each counted as often as its level. The versions before 26.x add up
/// floats, which now and then ends one below.
fn mixed(v: &AssetVersion, effects: &[(u32, u32)]) -> u32 {
    let total: u32 = effects.iter().map(|e| e.1).sum();
    [16, 8, 0].iter().fold(0, |rgb, shift| {
        let part = |color: u32| color >> shift & 255;
        let mean = if v.family == Family::Modern {
            effects.iter().map(|(c, n)| part(*c) * n).sum::<u32>() / total.max(1)
        } else {
            let sum = effects
                .iter()
                .fold(0.0f32, |sum, (c, n)| sum + (n * part(*c)) as f32 / 255.0);
            (sum / total as f32 * 255.0) as u32
        };
        rgb << 8 | mean
    })
}

/// The colours of the potions of a version, by name; in 1.8.9 by the low bits of the metadata.
#[must_use]
pub fn potion_colors(v: &AssetVersion) -> Named<u32> {
    if v.id == "1.8.9" {
        let brewed = [
            (1, "regeneration"),
            (2, "speed"),
            (3, "fire_resistance"),
            (4, "poison"),
            (5, "instant_health"),
            (6, "night_vision"),
            (8, "weakness"),
            (9, "strength"),
            (10, "slowness"),
            (11, "jump_boost"),
            (12, "instant_damage"),
            (13, "water_breathing"),
            (14, "invisibility"),
        ];
        let color = |(bits, effect): (u32, &str)| Some((bits.to_string(), color_of(v, effect)?));
        return brewed.into_iter().filter_map(color).collect();
    }
    let mut out = Named::new();
    if v.family != Family::Modern {
        // (these versions tell them from a stack without a potion)
        for name in ["water", "mundane", "thick", "awkward"] {
            out.insert(name.to_string(), WATER);
        }
    }
    for (name, effects) in POTIONS {
        for (i, prefix) in ["", "long_", "strong_"].iter().enumerate() {
            // (these two came with 1.13)
            if v.id == "1.12.2" && (name == "turtle_master" || (name, i) == ("slowness", 2)) {
                continue;
            }
            let level = |(effect, levels): &(&str, [u32; 3])| {
                Some((color_of(v, effect)?, Some(levels[i]).filter(|l| *l > 0)?))
            };
            let effects: Option<Vec<_>> = effects.iter().map(level).collect();
            if let Some(effects) = effects.filter(|e| !e.is_empty()) {
                out.insert(format!("{prefix}{name}"), mixed(v, &effects));
            }
        }
    }
    out
}

/// The colour of the potion tint when the stack names no potion.
#[must_use]
pub fn no_potion(v: &AssetVersion) -> u32 {
    match v.id {
        "1.12.2" | "1.16.5" => NO_POTION,
        _ => WATER,
    }
}

// ---- spawn eggs --------------------------------------------------------------------------------

/// Entity, colour of the egg, colour of the spots (up to 1.21.4; then every egg has its own texture).
const EGGS: [(&str, u32, u32); 64] = [
    ("bat", 0x4c3e30, 0x0f0f0f),
    ("bee", 0xedc343, 0x43241b),
    ("blaze", 0xf6b201, 0xfff87e),
    ("cat", 0xefc88e, 0x957256),
    ("cave_spider", 0x0c424e, 0xa80e0e),
    ("chicken", 0xa1a1a1, 0xff0000),
    ("cod", 0xc1a76a, 0xe5c48b),
    ("cow", 0x443626, 0xa1a1a1),
    ("creeper", 0x0da70b, 0x000000),
    ("dolphin", 0x223b4d, 0xf9f9f9),
    ("donkey", 0x534539, 0x867566),
    ("drowned", 0x8ff1d7, 0x799c65),
    ("elder_guardian", 0xceccba, 0x747693),
    ("enderman", 0x161616, 0x000000),
    ("endermite", 0x161616, 0x6e6e6e),
    ("evoker", 0x959b9b, 0x1e1c1a),
    ("fox", 0xd5b69f, 0xcc6920),
    ("ghast", 0xf9f9f9, 0xbcbcbc),
    ("guardian", 0x5a8272, 0xf17d30),
    ("hoglin", 0xc66e55, 0x5f6464),
    ("horse", 0xc09e7d, 0xeee500),
    ("husk", 0x797061, 0xe6cc94),
    ("llama", 0xc09e7d, 0x995f40),
    ("magma_cube", 0x340000, 0xfcfc00),
    ("mooshroom", 0xa00f10, 0xb7b7b7),
    ("mule", 0x1b0200, 0x51331d),
    ("ocelot", 0xefde7d, 0x564434),
    ("panda", 0xe7e7e7, 0x1b1b22),
    ("parrot", 0x0da70b, 0xff0000),
    ("phantom", 0x43518a, 0x88ff00),
    ("pig", 0xf0a5a2, 0xdb635f),
    ("piglin", 0x995f40, 0xf9f3a4),
    ("piglin_brute", 0x592a10, 0xf9f3a4),
    ("pillager", 0x532f36, 0x959b9b),
    ("polar_bear", 0xf2f2f2, 0x959590),
    ("pufferfish", 0xf6b201, 0x37c3f2),
    ("rabbit", 0x995f40, 0x734831),
    ("ravager", 0x757470, 0x5b5049),
    ("salmon", 0xa00f10, 0x0e8474),
    ("sheep", 0xe7e7e7, 0xffb5b5),
    ("shulker", 0x946794, 0x4d3852),
    ("silverfish", 0x6e6e6e, 0x303030),
    ("skeleton", 0xc1c1c1, 0x494949),
    ("skeleton_horse", 0x68684f, 0xe5e5d8),
    ("slime", 0x51a03e, 0x7ebf6e),
    ("spider", 0x342d27, 0xa80e0e),
    ("squid", 0x223b4d, 0x708899),
    ("stray", 0x617677, 0xddeaea),
    ("strider", 0x9c3436, 0x4d494d),
    ("trader_llama", 0xeaa430, 0x456296),
    ("tropical_fish", 0xef6915, 0xfff9ef),
    ("turtle", 0xe7e7e7, 0x00afaf),
    ("vex", 0x7a90a4, 0xe8edf1),
    ("villager", 0x563c33, 0xbd8b72),
    ("vindicator", 0x959b9b, 0x275e61),
    ("wandering_trader", 0x456296, 0xeaa430),
    ("witch", 0x340000, 0x51a03e),
    ("wither_skeleton", 0x141414, 0x474d4d),
    ("wolf", 0xd7d3d3, 0xceaf96),
    ("zoglin", 0xc66e55, 0xe6e6e6),
    ("zombie", 0x00afaf, 0x799c65),
    ("zombie_horse", 0x315234, 0x97c284),
    ("zombie_villager", 0x563c33, 0x799c65),
    ("zombified_piglin", 0xea9393, 0x4c7129),
];

/// Metadata of the eggs of 1.8.9 (the entity's id) and the entity as the later versions call it.
const EGG_IDS: [(u32, &str); 27] = [
    (50, "creeper"),
    (51, "skeleton"),
    (52, "spider"),
    (54, "zombie"),
    (55, "slime"),
    (56, "ghast"),
    (57, "zombified_piglin"),
    (58, "enderman"),
    (59, "cave_spider"),
    (60, "silverfish"),
    (61, "blaze"),
    (62, "magma_cube"),
    (65, "bat"),
    (66, "witch"),
    (67, "endermite"),
    (68, "guardian"),
    (90, "pig"),
    (91, "sheep"),
    (92, "cow"),
    (93, "chicken"),
    (94, "squid"),
    (95, "wolf"),
    (96, "mooshroom"),
    (98, "ocelot"),
    (100, "horse"),
    (101, "rabbit"),
    (120, "villager"),
];

/// Entities 1.12.2 has under another name.
const RENAMED: [(&str, &str); 3] = [
    ("evocation_illager", "evoker"),
    ("vindication_illager", "vindicator"),
    ("zombie_pigman", "zombified_piglin"),
];

#[must_use]
pub fn egg(entity: &str) -> Option<[u32; 2]> {
    let i = EGGS.binary_search_by_key(&entity, |e| e.0).ok()?;
    Some([EGGS[i].1, EGGS[i].2])
}

/// The eggs that are one item for all entities; from 1.13 on each is an item with its own colours.
#[must_use]
pub fn eggs(v: &AssetVersion) -> Named<[u32; 2]> {
    let named = |key: &str, entity: &str| Some((key.to_string(), egg(entity)?));
    match v.id {
        "1.8.9" => EGG_IDS
            .iter()
            .filter_map(|(id, entity)| named(&id.to_string(), entity))
            .collect(),
        "1.12.2" => EGGS
            .iter()
            .filter_map(|e| named(e.0, e.0))
            .chain(RENAMED.iter().filter_map(|(old, new)| named(old, new)))
            .collect(),
        _ => Named::new(),
    }
}

// ---- tints before 26.x -------------------------------------------------------------------------

/// The colours of leaves and lily pads as items.
const FOLIAGE: u32 = 0x48_b518;
const SPRUCE: u32 = 0x61_9961;
const BIRCH: u32 = 0x80_a755;
const LILY_PAD: u32 = 0x71_c35c;
const LEATHER: u32 = 0xa0_6540;
const FIREWORK: u32 = 0x8a_8a8a;
const MAP: u32 = 0x46_402e;
const WHITE: u32 = 0xff_ffff;

/// The tints of an item by its name; `grass` is the colour of grass items.
#[must_use]
pub fn tints(v: &AssetVersion, name: &str, grass: u32) -> Vec<Tint> {
    let by = |kind: &str, default: u32| Tint::By {
        kind: kind.to_string(),
        default,
        index: None,
    };
    let legacy = v.family == Family::Legacy;
    if let Some([base, spots]) = name.strip_suffix("_spawn_egg").and_then(egg) {
        return vec![Tint::Color(base), Tint::Color(spots)];
    }
    match name {
        // (`grass` is the block in the legacy family, the plant after it)
        "grass" | "grass_block" | "fern" | "tall_grass" | "large_fern" => vec![Tint::Color(grass)],
        "double_grass" | "double_fern" if legacy => vec![Tint::Color(grass)],
        "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves" | "vine" => {
            vec![Tint::Color(FOLIAGE)]
        }
        "spruce_leaves" => vec![Tint::Color(SPRUCE)],
        "birch_leaves" => vec![Tint::Color(BIRCH)],
        "waterlily" | "lily_pad" => vec![Tint::Color(LILY_PAD)],
        _ if name.starts_with("leather_") => vec![by("dye", LEATHER)],
        "potion" | "splash_potion" | "lingering_potion" | "tipped_arrow" | "bottle_drinkable"
        | "bottle_splash" | "bottle_lingering" => vec![by("potion", no_potion(v))],
        "firework_charge" | "firework_star" => vec![Tint::Color(WHITE), by("firework", FIREWORK)],
        "filled_map" if v.id != "1.8.9" => vec![Tint::Color(WHITE), by("map_color", MAP)],
        "spawn_egg" => [0, 1]
            .map(|index| Tint::By {
                kind: "spawn_egg".to_string(),
                default: WHITE,
                index: Some(index),
            })
            .to_vec(),
        _ => Vec::new(),
    }
}

// ---- glitter and clothes -----------------------------------------------------------------------

/// Items that glitter without an enchantment.
#[must_use]
pub fn foil(v: &AssetVersion) -> Vec<String> {
    let all: &[&str] = match v.id {
        // (the enchanted golden apple looks like the plain one otherwise)
        "1.8.9" => &[
            "322:1",
            "golden_apple:1",
            "enchanted_book",
            "experience_bottle",
            "nether_star",
            "written_book",
        ],
        "1.12.2" => &[
            "322:1",
            "golden_apple:1",
            "enchanted_book",
            "end_crystal",
            "experience_bottle",
            "nether_star",
            "written_book",
        ],
        _ => &[
            "debug_stick",
            "enchanted_book",
            "enchanted_golden_apple",
            "end_crystal",
            "experience_bottle",
            "nether_star",
            "written_book",
        ],
    };
    all.iter().map(|n| (*n).to_string()).collect()
}

/// Where an item is worn, and as what.
#[must_use]
pub fn wear(v: &AssetVersion, name: &str) -> Option<(&'static str, String)> {
    let modern = v.family == Family::Modern;
    let material = |m: &str| {
        Some(match m {
            "golden" => "gold".to_string(),
            "turtle" if modern => "turtle_scute".to_string(),
            "leather" | "chainmail" | "iron" | "diamond" | "turtle" | "netherite" | "copper" => {
                m.to_string()
            }
            _ => return None,
        })
    };
    let colored = |thing: &str| {
        let color = name.strip_suffix(thing)?.strip_suffix('_')?;
        let color = if color == "silver" {
            "light_gray"
        } else {
            color
        };
        COLORS.contains(&color).then(|| format!("{color}_{thing}"))
    };
    let of = |slot: &'static str, end: &str| {
        let material = material(name.strip_suffix(end)?.strip_suffix('_')?)?;
        Some((slot, material))
    };
    match name {
        "elytra" => return Some(("chest", "elytra".to_string())),
        "saddle" => return Some(("saddle", "saddle".to_string())),
        "wolf_armor" => return Some(("body", "armadillo_scute".to_string())),
        _ => {}
    }
    of("head", "helmet")
        .or_else(|| of("chest", "chestplate"))
        .or_else(|| of("legs", "leggings"))
        .or_else(|| of("feet", "boots"))
        .or_else(|| of("body", "horse_armor"))
        .or_else(|| of("body", "nautilus_armor"))
        .or_else(|| Some(("body", colored("harness")?)))
        // (llamas came with 1.11)
        .or_else(|| Some(("body", colored("carpet").filter(|_| v.id != "1.8.9")?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&AssetVersion; 7] = AssetVersion::ALL;

    #[test]
    fn potions_mix_their_effects() {
        let of = |v: usize, name: &str| potion_colors(ALL[v]).get(name).copied();
        assert_eq!(of(0, "2"), Some(0x7cafc6), "swiftness of 1.8.9");
        assert_eq!(of(0, "7"), None);
        assert_eq!(of(1, "strong_swiftness"), Some(0x7cafc6));
        assert_eq!(of(1, "strong_slowness"), None);
        assert_eq!(of(1, "turtle_master"), None, "came with 1.13");
        assert_eq!(of(2, "turtle_master"), Some(0x755b62));
        assert_eq!(of(2, "strong_turtle_master"), Some(0x735c64));
        assert_eq!(of(6, "long_turtle_master"), Some(0x8d82e6));
        assert_eq!(of(6, "strong_turtle_master"), Some(0x8d85e6));
        assert_eq!((of(2, "water"), of(6, "water")), (Some(WATER), None));
        assert_eq!(
            (of(5, "freezing"), of(6, "freezing")),
            (None, Some(0x9eeeee))
        );
        let counts = [13, 36, 42, 42, 42, 42, 44];
        for (v, count) in ALL.into_iter().zip(counts) {
            assert_eq!(potion_colors(v).len(), count, "{}", v.id);
        }
    }

    #[test]
    fn eggs_by_what_the_stack_says() {
        assert!(EGGS.is_sorted_by_key(|e| e.0));
        let pig = [0xf0a5a2, 0xdb635f];
        assert_eq!(eggs(ALL[0])["90"], pig);
        assert_eq!(eggs(ALL[0]).len(), EGG_IDS.len());
        assert_eq!(eggs(ALL[1])["pig"], pig);
        assert_eq!(eggs(ALL[1])["zombie_pigman"], [0xea9393, 0x4c7129]);
        assert!(eggs(ALL[2]).is_empty());
        let tints = tints(ALL[2], "pig_spawn_egg", 0);
        assert_eq!(tints, pig.map(Tint::Color));
    }

    #[test]
    fn clothes() {
        let of = |v: usize, name: &str| wear(ALL[v], name);
        let is = |slot, asset: &str| Some((slot, asset.to_string()));
        assert_eq!(of(0, "golden_helmet"), is("head", "gold"));
        assert_eq!(of(0, "red_carpet"), None);
        assert_eq!(of(1, "silver_carpet"), is("body", "light_gray_carpet"));
        assert_eq!(of(2, "turtle_helmet"), is("head", "turtle"));
        assert_eq!(of(6, "turtle_helmet"), is("head", "turtle_scute"));
        assert_eq!(of(6, "copper_nautilus_armor"), is("body", "copper"));
        assert_eq!(
            of(6, "light_blue_harness"),
            is("body", "light_blue_harness")
        );
        for no in ["moss_carpet", "helmet", "iron_ingot", "stone"] {
            assert_eq!(of(6, no), None, "{no}");
        }
    }
}
