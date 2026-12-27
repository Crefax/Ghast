//! Blocks the entity renderer draws: which model layers and textures of the version they are made of. The
//! names are the client's own; a version that has no such layer or texture has no such block.

use super::data::*;
use super::stock::Stock;
use super::tables::{COLORS, when};

/// A model of a block: block, the model's name, its layer, pose, draw. From the bell on, blocks that show
/// it beside their own model.
type Model = (&'static str, &'static str, &'static str, &'static str, Draw);

const MODELS: [Model; 36] = {
    use Draw::{CutoutCull, Solid, Translucent};
    const CUTOUT: Draw = Draw::Cutout;
    [
        ("chest", "single", "chest#main", "chest", CutoutCull),
        (
            "chest",
            "left",
            "double_chest_left#main",
            "chest",
            CutoutCull,
        ),
        (
            "chest",
            "right",
            "double_chest_right#main",
            "chest",
            CutoutCull,
        ),
        ("chest", "double", "double_chest#main", "chest", CutoutCull),
        (
            "sign",
            "standing",
            "sign/standing/oak#main",
            "static",
            CUTOUT,
        ),
        ("sign", "wall", "sign/wall/oak#main", "static", CUTOUT),
        (
            "hanging_sign",
            "ceiling",
            "hanging_sign/oak/ceiling#main",
            "static",
            CUTOUT,
        ),
        (
            "hanging_sign",
            "ceiling_middle",
            "hanging_sign/oak/ceiling_middle#main",
            "static",
            CUTOUT,
        ),
        (
            "hanging_sign",
            "wall",
            "hanging_sign/oak/wall#main",
            "static",
            CUTOUT,
        ),
        ("bed", "head", "bed_head#main", "static", Solid),
        ("bed", "foot", "bed_foot#main", "static", Solid),
        (
            "banner",
            "standing",
            "standing_banner#main",
            "static",
            Solid,
        ),
        ("banner", "wall", "wall_banner#main", "static", Solid),
        (
            "banner",
            "standing_flag",
            "standing_banner#flag",
            "banner_flag",
            Solid,
        ),
        (
            "banner",
            "wall_flag",
            "wall_banner#flag",
            "banner_flag",
            Solid,
        ),
        ("head", "skeleton", "skeleton_skull#main", "skull", CUTOUT),
        (
            "head",
            "wither_skeleton",
            "wither_skeleton_skull#main",
            "skull",
            CUTOUT,
        ),
        ("head", "zombie", "zombie_head#main", "skull", CUTOUT),
        ("head", "creeper", "creeper_head#main", "skull", CUTOUT),
        ("head", "player", "player_head#main", "skull", Translucent),
        ("head", "piglin", "piglin_head#main", "piglin_head", CUTOUT),
        ("head", "dragon", "dragon_skull#main", "dragon_head", CUTOUT),
        (
            "shulker_box",
            "main",
            "shulker_box#main",
            "shulker_box",
            CUTOUT,
        ),
        ("conduit", "shell", "conduit#shell", "static", Solid),
        ("conduit", "cage", "conduit#cage", "static", CUTOUT),
        ("conduit", "eye", "conduit#eye", "static", CUTOUT),
        ("conduit", "wind", "conduit#wind", "static", CUTOUT),
        (
            "decorated_pot",
            "base",
            "decorated_pot_base#main",
            "static",
            Solid,
        ),
        (
            "decorated_pot",
            "sides",
            "decorated_pot_sides#main",
            "static",
            Solid,
        ),
        (
            "copper_golem_statue",
            "standing",
            "copper_golem#main",
            "static",
            CUTOUT,
        ),
        (
            "copper_golem_statue",
            "sitting",
            "copper_golem_sitting#main",
            "static",
            CUTOUT,
        ),
        (
            "copper_golem_statue",
            "running",
            "copper_golem_running#main",
            "static",
            CUTOUT,
        ),
        (
            "copper_golem_statue",
            "star",
            "copper_golem_star#main",
            "static",
            CUTOUT,
        ),
        ("bell", "main", "bell#main", "bell", Solid),
        ("enchanting_table", "main", "book#main", "book", Solid),
        ("lectern", "main", "book#main", "book", Solid),
    ]
};

/// A texture: block, path, the model it is for, and a condition.
type Skin = (
    &'static str,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
);

const SKINS: [Skin; 26] = [
    ("head", "entity/skeleton/skeleton", Some("skeleton"), None),
    (
        "head",
        "entity/skeleton/wither_skeleton",
        Some("wither_skeleton"),
        None,
    ),
    ("head", "entity/zombie/zombie", Some("zombie"), None),
    ("head", "entity/creeper/creeper", Some("creeper"), None),
    ("head", "entity/piglin/piglin", Some("piglin"), None),
    ("head", "entity/enderdragon/dragon", Some("dragon"), None),
    ("head", "entity/player/wide/steve", Some("player"), None),
    ("head", "entity/steve", Some("player"), None),
    ("conduit", "entity/conduit/base", Some("shell"), None),
    ("conduit", "entity/conduit/cage", Some("cage"), None),
    (
        "conduit",
        "entity/conduit/open_eye",
        Some("eye"),
        Some("hunting"),
    ),
    ("conduit", "entity/conduit/closed_eye", Some("eye"), None),
    (
        "conduit",
        "entity/conduit/wind_vertical",
        Some("wind"),
        Some("vertical"),
    ),
    ("conduit", "entity/conduit/wind", Some("wind"), None),
    (
        "decorated_pot",
        "entity/decorated_pot/decorated_pot_base",
        Some("base"),
        None,
    ),
    ("bell", "entity/bell/bell_body", None, None),
    (
        "enchanting_table",
        "entity/enchantment/enchanting_table_book",
        None,
        None,
    ),
    (
        "enchanting_table",
        "entity/enchanting_table_book",
        None,
        None,
    ),
    (
        "lectern",
        "entity/enchantment/enchanting_table_book",
        None,
        None,
    ),
    ("lectern", "entity/enchanting_table_book", None, None),
    ("beacon", "entity/beacon/beacon_beam", None, None),
    ("beacon", "entity/beacon_beam", None, None),
    ("end_portal", "entity/end_portal/end_portal", None, None),
    ("end_portal", "entity/end_portal", None, None),
    (
        "end_gateway",
        "entity/end_portal/end_gateway_beam",
        None,
        None,
    ),
    ("end_gateway", "entity/end_gateway_beam", None, None),
];

fn named(name: &str) -> Is {
    Is::Named(name.to_string())
}

/// Sets the looks of the blocks, from the layers and textures the version has.
pub fn blocks(stock: &mut Stock) {
    for (block, name, layer, pose, draw) in MODELS {
        let Some(&tree) = stock.out.layers.get(layer) else {
            continue;
        };
        let pose = pose.to_string();
        let model = ModelUse { tree, pose, draw };
        let look = stock.out.blocks.entry(block).or_default();
        look.models.insert(name.to_string(), model);
    }
    let mut rules: Vec<(&'static str, Rule)> = Vec::new();
    let mut add = |block, conditions: When, tex, model: Option<&str>| {
        let rule = Rule {
            when: conditions,
            tex: Some(tex),
            model: model.map(str::to_string),
        };
        rules.push((block, rule));
    };
    for (block, texture, model, condition) in SKINS {
        if let Some(tex) = stock.texture(texture) {
            let conditions = condition.map(|c| (c.to_string(), Is::True));
            add(block, conditions.into_iter().collect(), tex, model);
        }
    }
    // material and half: `normal`, `trapped_left`, `copper_exposed_right`, `christmas_double`
    for (name, tex) in stock.textures_below("entity/chest/") {
        let half = ["left", "right", "double"]
            .into_iter()
            .find_map(|h| Some((name.strip_suffix(h)?.strip_suffix('_')?, h)));
        let (material, half) = half.unwrap_or((name, "single"));
        let conditions = when([("material", named(material)), ("type", named(half))]);
        add("chest", conditions, tex, Some(half));
    }
    for (name, tex) in stock.textures_below("entity/signs/") {
        let (block, wood) = match name.strip_prefix("hanging/") {
            Some(wood) => ("hanging_sign", wood),
            None => ("sign", name),
        };
        add(block, when([("material", named(wood))]), tex, None);
    }
    if let Some(tex) = stock.texture("entity/sign") {
        add("sign", when([]), tex, None);
    }
    // (up to 1.12 light gray is called silver)
    let of_color = |prefix: &str, name: &str| {
        let color = name.strip_prefix(prefix)?;
        let color = if color == "silver" {
            "light_gray"
        } else {
            color
        };
        COLORS
            .contains(&color)
            .then(|| when([("color", named(color))]))
    };
    for (name, tex) in stock.textures_below("entity/bed/") {
        if let Some(conditions) = of_color("", name) {
            add("bed", conditions, tex, None);
        }
    }
    for (name, tex) in stock.textures_below("entity/shulker/") {
        if let Some(conditions) = of_color("shulker_", name) {
            add("shulker_box", conditions, tex, None);
        }
    }
    let plain = ["entity/shulker/shulker", "entity/shulker/shulker_purple"];
    if let Some(tex) = plain.iter().find_map(|t| stock.texture(t)) {
        add("shulker_box", when([]), tex, None);
    }
    for (name, tex) in stock.textures_below("entity/banner/") {
        if name != "banner_base" {
            add("banner", when([("pattern", named(name))]), tex, None);
        }
    }
    let base = ["entity/banner/banner_base", "entity/banner_base"];
    if let Some(tex) = base.iter().find_map(|t| stock.texture(t)) {
        add("banner", when([]), tex, None);
    }
    for (name, tex) in stock.textures_below("entity/decorated_pot/") {
        if let Some(pattern) = name.strip_suffix("_pottery_pattern") {
            let conditions = when([("pattern", named(pattern))]);
            add("decorated_pot", conditions, tex, Some("sides"));
        }
    }
    if let Some(tex) = stock.texture("entity/decorated_pot/decorated_pot_side") {
        add("decorated_pot", when([]), tex, Some("sides"));
    }
    for (name, tex) in stock.textures_below("entity/copper_golem/") {
        let weathering = name
            .strip_prefix("copper_golem")
            .map(|n| n.trim_start_matches('_'));
        if let Some(w) = weathering.filter(|w| !w.starts_with("eyes")) {
            let conditions = match w {
                "" => when([]),
                w => when([("weathering", named(w))]),
            };
            add("copper_golem_statue", conditions, tex, None);
        }
    }
    // (stable: what asks for more goes before what asks for less)
    rules.sort_by_key(|(_, r)| std::cmp::Reverse(r.when.len()));
    for (block, rule) in rules {
        // (a texture can be older than the block that shows it: the dragon's head)
        let boxes = MODELS.iter().any(|m| m.0 == block);
        let look = stock.out.blocks.get(block);
        let known = |m: &String| look.is_some_and(|l| l.models.contains_key(m));
        if !boxes || look.is_some() && rule.model.iter().all(known) {
            stock.out.blocks.entry(block).or_default().rules.push(rule);
        }
    }
}
