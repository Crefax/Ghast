//! Up to 1.20.1 the pictures of the screen are parts of sheets, and the code says which part. This is the
//! list, under the names the parts got when they became files.

use super::super::versions::AssetVersion;

/// Name, sheet (below `textures/gui/`, or a path from `textures/` on when it starts with a slash), and the
/// rectangle.
pub type Part = (String, String, [u32; 4]);

/// The containers that are 176 by 166 and how large the others are.
const SIZE: (u32, u32) = (176, 166);

struct Cuts {
    /// 8, 12 or 16.
    version: u32,
    out: Vec<Part>,
}

impl Cuts {
    fn add(&mut self, name: &str, sheet: &str, at: [u32; 4]) {
        self.out.push((name.to_string(), sheet.to_string(), at));
    }

    /// Parts of the same size: name and corner.
    fn all(&mut self, prefix: &str, sheet: &str, [w, h]: [u32; 2], parts: &[(&str, u32, u32)]) {
        for (name, x, y) in parts {
            self.add(&format!("{prefix}{name}"), sheet, [*x, *y, w, h]);
        }
    }

    fn hud(&mut self) {
        let (icons, widgets) = ("icons", "widgets");
        self.add("hud/crosshair", icons, [0, 0, 15, 15]);
        self.add("hud/hotbar", widgets, [0, 0, 182, 22]);
        self.add("hud/hotbar_selection", widgets, [0, 22, 24, 22]);
        self.all(
            "hud/",
            icons,
            [182, 5],
            &[
                ("experience_bar_background", 0, 64),
                ("experience_bar_progress", 0, 69),
                ("jump_bar_background", 0, 84),
                ("jump_bar_progress", 0, 89),
            ],
        );
        self.all(
            "hud/",
            icons,
            [9, 9],
            &[
                ("armor_empty", 16, 9),
                ("armor_half", 25, 9),
                ("armor_full", 34, 9),
                ("air", 16, 18),
                ("air_bursting", 25, 18),
                ("food_empty", 16, 27),
                ("food_empty_hunger", 133, 27),
                ("food_full", 52, 27),
                ("food_half", 61, 27),
                ("food_full_hunger", 88, 27),
                ("food_half_hunger", 97, 27),
                ("heart/vehicle_container", 52, 9),
                ("heart/vehicle_full", 88, 9),
                ("heart/vehicle_half", 97, 9),
            ],
        );
        // (the hearts of hardcore worlds are five rows further down)
        for (hard, y) in [("", 0), ("hardcore_", 45)] {
            let end = if hard.is_empty() { "" } else { "_hardcore" };
            for (blink, x) in [("", 16), ("_blinking", 25)] {
                let name = format!("hud/heart/container{end}{blink}");
                self.add(&name, icons, [x, y, 9, 9]);
            }
            for (kind, x) in [("", 52), ("poisoned_", 88), ("withered_", 124)] {
                for (part, dx) in [
                    ("full", 0),
                    ("half", 9),
                    ("full_blinking", 18),
                    ("half_blinking", 27),
                ] {
                    let name = format!("hud/heart/{kind}{hard}{part}");
                    self.add(&name, icons, [x + dx, y, 9, 9]);
                }
            }
            for (part, x) in [("full", 160), ("half", 169)] {
                // (these do not blink)
                for blink in ["", "_blinking"] {
                    let name = format!("hud/heart/absorbing_{hard}{part}{blink}");
                    self.add(&name, icons, [x, y, 9, 9]);
                }
            }
        }
        for i in 0..5 {
            self.add(
                &format!("icon/ping_{}", 5 - i),
                icons,
                [0, 176 + 8 * i, 10, 8],
            );
        }
        self.add("icon/ping_unknown", icons, [0, 216, 10, 8]);

        if self.version == 8 {
            self.all(
                "boss_bar/pink_",
                icons,
                [182, 5],
                &[("background", 0, 74), ("progress", 0, 79)],
            );
            return;
        }
        let colors = ["pink", "blue", "red", "green", "yellow", "purple", "white"];
        let notches = ["notched_6", "notched_10", "notched_12", "notched_20"];
        for (i, name) in (0..).zip(colors).chain((8..).zip(notches)) {
            for (part, y) in [("background", 0), ("progress", 5)] {
                let name = format!("boss_bar/{name}_{part}");
                self.add(&name, "bars", [0, 10 * i + y, 182, 5]);
            }
        }
        self.add("hud/hotbar_offhand_left", widgets, [24, 22, 29, 24]);
        self.add("hud/hotbar_offhand_right", widgets, [53, 22, 29, 24]);
        let indicator = "hud/crosshair_attack_indicator_";
        self.add(&format!("{indicator}full"), icons, [68, 94, 16, 16]);
        self.add(&format!("{indicator}background"), icons, [36, 94, 16, 4]);
        self.add(&format!("{indicator}progress"), icons, [52, 94, 16, 4]);
        self.all(
            "hud/hotbar_attack_indicator_",
            icons,
            [18, 18],
            &[("background", 0, 94), ("progress", 18, 94)],
        );
        self.all(
            "hud/effect_background",
            "container/inventory",
            [24, 24],
            &[("", 141, 166), ("_ambient", 165, 166)],
        );
    }

    fn backgrounds(&mut self) {
        let mut names = vec![
            "anvil",
            "brewing_stand",
            "crafting_table",
            "dispenser",
            "enchanting_table",
            "furnace",
            "horse",
            "inventory",
        ];
        if self.version >= 12 {
            names.push("shulker_box");
        }
        if self.version >= 16 {
            names.extend([
                "blast_furnace",
                "cartography_table",
                "grindstone",
                "loom",
                "smithing",
                "smoker",
                "stonecutter",
            ]);
        } else {
            names.push("villager");
        }
        for name in names {
            let name = format!("container/{name}");
            self.add(&name, &name, [0, 0, SIZE.0, SIZE.1]);
        }
        self.add("container/beacon", "container/beacon", [0, 0, 230, 219]);
        self.add("container/hopper", "container/hopper", [0, 0, 176, 133]);
        let chest = "container/generic_54";
        self.add(chest, chest, [0, 0, 176, 222]);
        for tab in ["tab_inventory", "tab_item_search", "tab_items"] {
            let name = format!("container/creative_inventory/{tab}");
            self.add(&name, &name, [0, 0, 195, 136]);
        }
        if self.version >= 16 {
            let sheet = "container/villager2";
            self.add("container/villager", sheet, [0, 0, 276, 166]);
        }
    }

    /// What lies on the backgrounds.
    fn containers(&mut self) {
        let error = [28, 21];
        let anvil = "container/anvil";
        self.add("container/anvil/text_field", anvil, [0, 166, 110, 16]);
        self.add(
            "container/anvil/text_field_disabled",
            anvil,
            [0, 182, 110, 16],
        );
        self.all("container/anvil/", anvil, error, &[("error", 176, 0)]);

        let furnaces: &[&str] = if self.version >= 16 {
            &["furnace", "blast_furnace", "smoker"]
        } else {
            &["furnace"]
        };
        for name in furnaces {
            let sheet = format!("container/{name}");
            let part = |p: &str| format!("{sheet}/{p}");
            self.add(&part("lit_progress"), &sheet, [176, 0, 14, 14]);
            self.add(&part("burn_progress"), &sheet, [176, 14, 24, 16]);
        }

        let sheet = "container/brewing_stand";
        let part = |p: &str| format!("{sheet}/{p}");
        self.add(&part("brew_progress"), sheet, [176, 0, 9, 28]);
        self.add(&part("bubbles"), sheet, [185, 0, 12, 29]);
        if self.version >= 12 {
            self.add(&part("fuel_length"), sheet, [176, 29, 18, 4]);
        }

        let sheet = "container/enchanting_table";
        self.all(
            "container/enchanting_table/enchantment_slot",
            sheet,
            [108, 19],
            &[
                ("", 0, 166),
                ("_disabled", 0, 185),
                ("_highlighted", 0, 204),
            ],
        );
        for i in 0..3 {
            let name = format!("{sheet}/level_{}", i + 1);
            self.add(&name, sheet, [16 * i, 223, 16, 16]);
            self.add(&format!("{name}_disabled"), sheet, [16 * i, 239, 16, 16]);
        }

        let sheet = "container/horse";
        self.add("container/horse/chest_slots", sheet, [0, 166, 90, 54]);
        // (with their frames in the sheet)
        let mut slots = vec![("horse_armor", 1, 221)];
        if self.version >= 12 {
            slots.extend([("saddle", 19, 221), ("llama_armor", 37, 221)]);
        }
        self.all("container/slot/", sheet, [16, 16], &slots);

        let sheet = "container/beacon";
        self.all(
            "container/beacon/button",
            sheet,
            [22, 22],
            &[
                ("", 0, 219),
                ("_selected", 22, 219),
                ("_disabled", 44, 219),
                ("_highlighted", 66, 219),
            ],
        );
        self.all(
            "container/beacon/",
            sheet,
            [18, 18],
            &[("confirm", 90, 220), ("cancel", 112, 220)],
        );
        if self.version < 16 {
            let name = "container/villager/out_of_stock";
            self.add(name, "container/villager", [212, 0, 28, 21]);
        } else {
            self.containers_1_14();
        }
        // the empty places of armour are pictures of their own
        let folder = if self.version >= 16 { "item" } else { "items" };
        let mut slots = vec!["helmet", "chestplate", "leggings", "boots"];
        if self.version >= 12 {
            slots.push("shield");
        }
        for slot in slots {
            let file = format!("/{folder}/empty_armor_slot_{slot}");
            self.add(&format!("container/slot/{slot}"), &file, [0, 0, 16, 16]);
        }
    }

    /// The work stations 1.14 brought, and its villagers.
    fn containers_1_14(&mut self) {
        let sheet = "container/cartography_table";
        let part = |p: &str| format!("{sheet}/{p}");
        self.add(&part("error"), sheet, [226, 132, 28, 21]);
        self.add(&part("map"), sheet, [176, 0, 66, 66]);
        self.add(&part("scaled_map"), sheet, [176, 66, 66, 66]);
        self.add(&part("duplicated_map"), sheet, [176, 132, 50, 66]);
        self.add(&part("locked"), sheet, [52, 214, 10, 14]);

        let sheet = "container/loom";
        self.add("container/loom/error", sheet, [176, 17, 17, 16]);
        self.all(
            "container/slot/",
            sheet,
            [16, 16],
            &[
                ("banner", 176, 0),
                ("dye", 192, 0),
                ("banner_pattern", 208, 0),
            ],
        );
        self.all(
            "container/loom/pattern",
            sheet,
            [14, 14],
            &[
                ("", 0, 166),
                ("_selected", 0, 180),
                ("_highlighted", 0, 194),
            ],
        );
        let scroller = [12, 15];
        self.all(
            "container/loom/scroller",
            sheet,
            scroller,
            &[("", 232, 0), ("_disabled", 244, 0)],
        );

        let sheet = "container/stonecutter";
        self.all(
            "container/stonecutter/scroller",
            sheet,
            scroller,
            &[("", 176, 0), ("_disabled", 188, 0)],
        );
        self.all(
            "container/stonecutter/recipe",
            sheet,
            [16, 18],
            &[
                ("", 0, 166),
                ("_selected", 0, 184),
                ("_highlighted", 0, 202),
            ],
        );
        for name in ["grindstone", "smithing"] {
            let sheet = format!("container/{name}");
            self.add(&format!("{sheet}/error"), &sheet, [176, 0, 28, 21]);
        }

        let sheet = "container/villager2";
        let part = |p: &str| format!("container/villager/{p}");
        self.add(&part("out_of_stock"), sheet, [311, 0, 28, 21]);
        self.add(&part("experience_bar_result"), sheet, [0, 181, 102, 5]);
        self.add(&part("experience_bar_background"), sheet, [0, 186, 102, 5]);
        self.add(&part("experience_bar_current"), sheet, [0, 191, 102, 5]);
        self.add(&part("scroller"), sheet, [0, 199, 6, 27]);
        self.add(&part("scroller_disabled"), sheet, [6, 199, 6, 27]);
        self.add(&part("trade_arrow"), sheet, [15, 171, 10, 9]);
        self.add(&part("trade_arrow_out_of_stock"), sheet, [25, 171, 10, 9]);
        self.add(&part("discount_strikethrough"), sheet, [0, 176, 9, 2]);
    }

    fn rest(&mut self) {
        self.add("book", "book", [0, 0, 192, 192]);
        self.all(
            "widget/page_",
            "book",
            [23, 13],
            &[
                ("forward", 0, 192),
                ("forward_highlighted", 23, 192),
                ("backward", 0, 205),
                ("backward_highlighted", 23, 205),
            ],
        );
        if self.version >= 12 {
            self.all(
                "toast/",
                "toasts",
                [160, 32],
                &[
                    ("advancement", 0, 0),
                    ("recipe", 0, 32),
                    ("system", 0, 64),
                    ("tutorial", 0, 96),
                ],
            );
        }
        // maps: 4 by 4 icons in a small sheet, later 16 by 16 in a large one
        let columns = if self.version >= 16 { 16 } else { 4 };
        let icons: &[&str] = &MAP_ICONS[..match self.version {
            8 => 4,
            12 => 10,
            _ => MAP_ICONS.len(),
        }];
        for (i, name) in (0..).zip(icons) {
            self.add(
                &format!("map/decorations/{name}"),
                "/map/map_icons",
                [i % columns * 8, i / columns * 8, 8, 8],
            );
        }
        self.add("map/background", "/map/map_background", [0, 0, 64, 64]);
        if self.version >= 16 {
            let name = "map/background_checkerboard";
            let sheet = "/map/map_background_checkerboard";
            self.add(name, sheet, [0, 0, 128, 128]);
        }
    }
}

/// In the order of their numbers on the wire.
const MAP_ICONS: [&str; 27] = [
    "player",
    "frame",
    "red_marker",
    "blue_marker",
    "target_x",
    "target_point",
    "player_off_map",
    "player_off_limits",
    "woodland_mansion",
    "ocean_monument",
    "white_banner",
    "orange_banner",
    "magenta_banner",
    "light_blue_banner",
    "yellow_banner",
    "lime_banner",
    "pink_banner",
    "gray_banner",
    "light_gray_banner",
    "cyan_banner",
    "purple_banner",
    "blue_banner",
    "brown_banner",
    "green_banner",
    "red_banner",
    "black_banner",
    "red_x",
];

/// The parts of the sheets of a version; none for the versions that have files.
#[must_use]
pub fn parts(v: &AssetVersion) -> Vec<Part> {
    let version = match v.id {
        "1.8.9" => 8,
        "1.12.2" => 12,
        "1.16.5" => 16,
        _ => return Vec::new(),
    };
    let mut cuts = Cuts {
        version,
        out: Vec::new(),
    };
    cuts.hud();
    cuts.backgrounds();
    cuts.containers();
    cuts.rest();
    cuts.out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_name_once_and_inside_its_sheet() {
        for v in AssetVersion::ALL {
            let parts = parts(v);
            let names: BTreeSet<&str> = parts.iter().map(|p| p.0.as_str()).collect();
            assert_eq!(names.len(), parts.len(), "{}", v.id);
            for (name, sheet, [x, y, w, h]) in &parts {
                let wide = if sheet == "container/villager2" {
                    512
                } else {
                    256
                };
                assert!(x + w <= wide && y + h <= 256, "{}: {name}", v.id);
            }
        }
        let has = |v: usize, name: &str| parts(AssetVersion::ALL[v]).iter().any(|p| p.0 == name);
        for (name, versions) in [
            (
                "hud/heart/withered_hardcore_half_blinking",
                [true, true, true],
            ),
            ("hud/hotbar_offhand_left", [false, true, true]),
            ("boss_bar/notched_20_progress", [false, true, true]),
            ("container/loom/pattern_selected", [false, false, true]),
            ("container/slot/shield", [false, true, true]),
            ("map/decorations/red_x", [false, false, true]),
        ] {
            assert_eq!([0, 1, 2].map(|v| has(v, name)), versions, "{name}");
        }
        assert!(parts(AssetVersion::ALL[6]).is_empty());
    }
}
