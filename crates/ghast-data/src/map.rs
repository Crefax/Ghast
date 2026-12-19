//! Map items: the colour of each map colour byte and the names of the map icon types, per
//! version, as the real clients have them (oracle dumps `tests/golden/<version>/map_data.jsonl.gz`,
//! checked by `tests/oracle_map_colors.rs`).
//!
//! A map's 128 × 128 pixels are bytes `base << 2 | shade`. The base colour is one entry of the
//! game's map colour table (1.8.9 `MaterialColor`, 1.16.5 / 26.x `MapColor`); every version's
//! table is a prefix of the next one's, so one table serves all of them with a per-version
//! length. The shade scales the three channels by 180, 220, 255 or 135 / 255 (integer
//! division), the same on every version.
//!
//! What a client draws for a byte whose base colour is 0 differs: 1.8.9 and 1.12.2 draw a faint
//! black checker pattern (alpha 16 on even pixel indices, 24 on odd ones), 1.16.5 and 26.x a
//! transparent pixel. A base colour past the version's table is transparent here; 26.x draws
//! it transparent too, the legacy clients fail on it (a server never sends one).
//!
//! ```
//! # #[cfg(feature = "v1_16_5")] {
//! use ghast_data::map;
//! // Base colour 1 (grass), shade 2 (full brightness).
//! assert_eq!(map::V1_16_5.color(1 << 2 | 2), Some(0xFF7F_B238));
//! assert_eq!(map::V1_16_5.color(0), None);
//! assert_eq!(map::V1_16_5.decoration_name(26), Some("red_x"));
//! # }
//! ```

/// The base colours (RGB) of every version's table, by id; 0 is "no colour". 1.8.9 has ids
/// 0 – 35, 1.12.2 0 – 51, 1.16.5 0 – 58, 26.x 0 – 61.
const BASE: [u32; 62] = [
    0x000000, 0x7FB238, 0xF7E9A3, 0xC7C7C7, 0xFF0000, 0xA0A0FF, 0xA7A7A7, 0x007C00, 0xFFFFFF,
    0xA4A8B8, 0x976D4D, 0x707070, 0x4040FF, 0x8F7748, 0xFFFCF5, 0xD87F33, 0xB24CD8, 0x6699D8,
    0xE5E533, 0x7FCC19, 0xF27FA5, 0x4C4C4C, 0x999999, 0x4C7F99, 0x7F3FB2, 0x334CB2, 0x664C33,
    0x667F33, 0x993333, 0x191919, 0xFAEE4D, 0x5CDBD5, 0x4A80FF, 0x00D93A, 0x815631, 0x700200,
    0xD1B1A1, 0x9F5224, 0x95576C, 0x706C8A, 0xBA8524, 0x677535, 0xA04D4E, 0x392923, 0x876B62,
    0x575C5C, 0x7A4958, 0x4C3E5C, 0x4C3223, 0x4C522A, 0x8E3C2E, 0x251610, 0xBD3031, 0x943F61,
    0x5C191D, 0x167E86, 0x3A8E8C, 0x562C3E, 0x14B485, 0x646464, 0xD8AF93, 0x7FA796,
];

/// The shade multipliers (out of 255) of the low two bits: low, normal, high, lowest.
pub const SHADES: [u32; 4] = [180, 220, 255, 135];

/// The map icon (decoration) types by id: 1.12.2 has ids 0 – 9, 1.16.5 0 – 26, 26.1 / 26.2
/// 0 – 34, 26.3+ 0 – 39 (26.x registry paths; the legacy enum constants lower-cased, which are
/// the same words: `mansion`, `banner_white`, …). 1.8.9 icons are bare numbers 0 – 15 that
/// pick a sprite (0 the player, 1 an item frame).
const DECORATIONS: [&str; 40] = [
    "player",
    "frame",
    "red_marker",
    "blue_marker",
    "target_x",
    "target_point",
    "player_off_map",
    "player_off_limits",
    "mansion",
    "monument",
    "banner_white",
    "banner_orange",
    "banner_magenta",
    "banner_light_blue",
    "banner_yellow",
    "banner_lime",
    "banner_pink",
    "banner_gray",
    "banner_light_gray",
    "banner_cyan",
    "banner_purple",
    "banner_blue",
    "banner_brown",
    "banner_green",
    "banner_red",
    "banner_black",
    "red_x",
    "village_desert",
    "village_plains",
    "village_savanna",
    "village_snowy",
    "village_taiga",
    "jungle_temple",
    "swamp_hut",
    "trial_chambers",
    "abandoned_camp",
    "ancient_city",
    "desert_pyramid",
    "mineshaft",
    "ocean_ruin_warm",
];

/// One version's map colours and icon types (the constants below).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapPalette {
    colors: u8,
    decorations: u8,
    checker: bool,
}

impl MapPalette {
    /// Number of base colour ids the version has (id 0, "no colour", included).
    #[must_use]
    pub const fn base_colors(&self) -> usize {
        self.colors as usize
    }

    /// The RGB of base colour `id` (`None` past the version's table; id 0 is black, never drawn).
    #[must_use]
    pub const fn base_rgb(&self, id: u8) -> Option<u32> {
        if (id as usize) < self.colors as usize {
            Some(BASE[id as usize])
        } else {
            None
        }
    }

    /// The opaque ARGB colour of a pixel byte (`base << 2 | shade`), or `None` when the client
    /// draws no colour (base colour 0, or one past the version's table).
    #[must_use]
    pub const fn color(&self, packed: u8) -> Option<u32> {
        let id = packed >> 2;
        if id == 0 || id as usize >= self.colors as usize {
            return None;
        }
        let rgb = BASE[id as usize];
        let m = SHADES[(packed & 3) as usize];
        let r = (rgb >> 16 & 0xFF) * m / 255;
        let g = (rgb >> 8 & 0xFF) * m / 255;
        let b = (rgb & 0xFF) * m / 255;
        Some(0xFF00_0000 | r << 16 | g << 8 | b)
    }

    /// The ARGB value the client's map texture gets for pixel `index` (`x + z * 128`) holding
    /// `packed`: [`MapPalette::color`], else (no colour) 0, or on 1.8.9 / 1.12.2 the checker
    /// pattern (`0x10000000` on even indices of a row pair, `0x18000000` on odd ones).
    #[must_use]
    pub const fn argb(&self, packed: u8, index: usize) -> u32 {
        match self.color(packed) {
            Some(c) => c,
            None if self.checker && packed >> 2 == 0 => {
                (((index + index / 128) & 1) as u32 * 8 + 16) << 24
            }
            None => 0,
        }
    }

    /// The name of icon type `id` (`None` for an unknown id, and on 1.8.9, whose icon types
    /// have no names).
    #[must_use]
    pub const fn decoration_name(&self, id: i32) -> Option<&'static str> {
        if id >= 0 && (id as usize) < self.decorations as usize {
            Some(DECORATIONS[id as usize])
        } else {
            None
        }
    }

    /// Number of icon types the version names (0 on 1.8.9).
    #[must_use]
    pub const fn decoration_types(&self) -> usize {
        self.decorations as usize
    }
}

/// 1.8.9 (and 1.8 – 1.8.8).
#[cfg(feature = "v1_8")]
pub const V1_8: MapPalette = MapPalette {
    colors: 36,
    decorations: 0,
    checker: true,
};

/// 1.12.2 (and 1.12, 1.12.1).
#[cfg(feature = "v1_12")]
pub const V1_12: MapPalette = MapPalette {
    colors: 52,
    decorations: 10,
    checker: true,
};

/// 1.16.5 (and 1.16.2 – 1.16.4).
#[cfg(feature = "v1_16_5")]
pub const V1_16_5: MapPalette = MapPalette {
    colors: 59,
    decorations: 27,
    checker: false,
};

/// 26.1.
#[cfg(feature = "v26_1")]
pub const V26_1: MapPalette = MapPalette {
    colors: 62,
    decorations: 35,
    checker: false,
};

/// 26.2.
#[cfg(feature = "v26_2")]
pub const V26_2: MapPalette = MapPalette {
    colors: 62,
    decorations: 35,
    checker: false,
};

/// 26.3 (five more structure icons than 26.2).
#[cfg(feature = "v26_3")]
pub const V26_3: MapPalette = MapPalette {
    colors: 62,
    decorations: 40,
    checker: false,
};

/// 26.4.
#[cfg(feature = "v26_4")]
pub const V26_4: MapPalette = MapPalette {
    colors: 62,
    decorations: 40,
    checker: false,
};
