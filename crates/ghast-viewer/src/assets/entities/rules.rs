//! Textures that change with an entity's state, for the versions whose renderers ask the entity itself
//! (before 26.1): their code cannot be asked without one, so this is a list. A line counts when the jar has
//! its texture; the first line without a condition is the usual look when the renderer named none.

use super::data::*;
use super::kinds;
use super::parts::scaled;
use super::stock::Stock;
use super::tables::{COLORS, when};

/// Renderer, or `=` and an entity; texture below `entity/`; conditions; the model it goes with.
type Line = (&'static str, &'static str, &'static str, &'static str);

const LINES: &[Line] = &[
    ("tippable_arrow", "projectiles/tipped_arrow", "tipped", ""),
    ("bee", "bee/bee_angry_nectar", "angry nectar", ""),
    ("bee", "bee/bee_angry", "angry", ""),
    ("bee", "bee/bee_nectar", "nectar", ""),
    ("boat", "boat/spruce", "variant=spruce", ""),
    ("boat", "boat/boat_spruce", "variant=spruce", ""),
    ("boat", "boat/birch", "variant=birch", ""),
    ("boat", "boat/boat_birch", "variant=birch", ""),
    ("boat", "boat/jungle", "variant=jungle", ""),
    ("boat", "boat/boat_jungle", "variant=jungle", ""),
    ("boat", "boat/acacia", "variant=acacia", ""),
    ("boat", "boat/boat_acacia", "variant=acacia", ""),
    ("boat", "boat/dark_oak", "variant=dark_oak", ""),
    ("boat", "boat/boat_darkoak", "variant=dark_oak", ""),
    ("boat", "boat/oak", "", ""),
    ("boat", "boat/boat_oak", "", ""),
    // before 1.14 an ocelot that got tame is a cat, and a little smaller
    ("ocelot_or_cat", "cat/black", "variant=black", "tame"),
    ("ocelot_or_cat", "cat/red", "variant=red", "tame"),
    ("ocelot_or_cat", "cat/siamese", "variant=siamese", "tame"),
    ("cat", "cat/tabby", "variant=tabby", ""),
    ("cat", "cat/red", "variant=red", ""),
    ("cat", "cat/siamese", "variant=siamese", ""),
    (
        "cat",
        "cat/british_shorthair",
        "variant=british_shorthair",
        "",
    ),
    ("cat", "cat/calico", "variant=calico", ""),
    ("cat", "cat/persian", "variant=persian", ""),
    ("cat", "cat/ragdoll", "variant=ragdoll", ""),
    ("cat", "cat/white", "variant=white", ""),
    ("cat", "cat/jellie", "variant=jellie", ""),
    ("cat", "cat/all_black", "variant=all_black", ""),
    ("cat", "cat/black", "", ""),
    ("fox", "fox/snow_fox_sleep", "sleeping variant=snow", ""),
    ("fox", "fox/snow_fox", "variant=snow", ""),
    ("fox", "fox/fox_sleep", "sleeping", ""),
    ("fox", "fox/fox", "", ""),
    ("ghast", "ghast/ghast_shooting", "charging", ""),
    ("=Guardian", "guardian_elder", "variant=elder", "elder"),
    ("=EntityHorse", "horse/donkey", "type=donkey", "donkey"),
    ("=EntityHorse", "horse/mule", "type=mule", "mule"),
    ("=EntityHorse", "horse/horse_zombie", "type=zombie", ""),
    ("=EntityHorse", "horse/horse_skeleton", "type=skeleton", ""),
    ("horse", "horse/horse_creamy", "variant=creamy", ""),
    ("horse", "horse/horse_chestnut", "variant=chestnut", ""),
    ("horse", "horse/horse_brown", "variant=brown", ""),
    ("horse", "horse/horse_black", "variant=black", ""),
    ("horse", "horse/horse_gray", "variant=gray", ""),
    ("horse", "horse/horse_darkbrown", "variant=dark_brown", ""),
    ("horse", "horse/horse_white", "", ""),
    ("=donkey", "horse/donkey", "", ""),
    ("=mule", "horse/mule", "", ""),
    ("=zombie_horse", "horse/horse_zombie", "", ""),
    ("=skeleton_horse", "horse/horse_skeleton", "", ""),
    ("llama", "llama/white", "variant=white", ""),
    ("llama", "llama/llama_white", "variant=white", ""),
    ("llama", "llama/brown", "variant=brown", ""),
    ("llama", "llama/llama_brown", "variant=brown", ""),
    ("llama", "llama/gray", "variant=gray", ""),
    ("llama", "llama/llama_gray", "variant=gray", ""),
    ("llama", "llama/creamy", "", ""),
    ("llama", "llama/llama_creamy", "", ""),
    ("mushroom_cow", "cow/brown_mooshroom", "variant=brown", ""),
    ("mushroom_cow", "cow/red_mooshroom", "", ""),
    ("panda", "panda/lazy_panda", "variant=lazy", ""),
    ("panda", "panda/worried_panda", "variant=worried", ""),
    ("panda", "panda/playful_panda", "variant=playful", ""),
    ("panda", "panda/brown_panda", "variant=brown", ""),
    ("panda", "panda/weak_panda", "variant=weak", ""),
    ("panda", "panda/aggressive_panda", "variant=aggressive", ""),
    ("panda", "panda/panda", "", ""),
    ("parrot", "parrot/parrot_blue", "variant=blue", ""),
    ("parrot", "parrot/parrot_green", "variant=green", ""),
    (
        "parrot",
        "parrot/parrot_yellow_blue",
        "variant=yellow_blue",
        "",
    ),
    ("parrot", "parrot/parrot_grey", "variant=gray", ""),
    ("parrot", "parrot/parrot_red_blue", "", ""),
    ("=piglin", "piglin/piglin", "", ""),
    ("=piglin_brute", "piglin/piglin_brute", "", ""),
    ("=zombified_piglin", "piglin/zombified_piglin", "", ""),
    ("rabbit", "rabbit/toast", "toast", ""),
    ("rabbit", "rabbit/white", "variant=white", ""),
    ("rabbit", "rabbit/black", "variant=black", ""),
    (
        "rabbit",
        "rabbit/white_splotched",
        "variant=white_splotched",
        "",
    ),
    ("rabbit", "rabbit/gold", "variant=gold", ""),
    ("rabbit", "rabbit/salt", "variant=salt", ""),
    ("rabbit", "rabbit/caerbannog", "variant=evil", ""),
    (
        "=Skeleton",
        "skeleton/wither_skeleton",
        "variant=wither",
        "wither",
    ),
    ("strider", "strider/strider_cold", "cold", ""),
    ("vex", "illager/vex_charging", "charging", ""),
    ("villager", "villager/farmer", "variant=farmer", ""),
    ("villager", "villager/librarian", "variant=librarian", ""),
    ("villager", "villager/priest", "variant=priest", ""),
    ("villager", "villager/smith", "variant=smith", ""),
    ("villager", "villager/butcher", "variant=butcher", ""),
    ("villager", "villager/villager", "", ""),
    (
        "zombie_villager",
        "zombie_villager/zombie_farmer",
        "variant=farmer",
        "",
    ),
    (
        "zombie_villager",
        "zombie_villager/zombie_librarian",
        "variant=librarian",
        "",
    ),
    (
        "zombie_villager",
        "zombie_villager/zombie_priest",
        "variant=priest",
        "",
    ),
    (
        "zombie_villager",
        "zombie_villager/zombie_smith",
        "variant=smith",
        "",
    ),
    (
        "zombie_villager",
        "zombie_villager/zombie_butcher",
        "variant=butcher",
        "",
    ),
    ("zombie_villager", "zombie_villager/zombie_villager", "", ""),
    (
        "wither_boss",
        "wither/wither_invulnerable",
        "invulnerable",
        "",
    ),
    (
        "wither_skull",
        "wither/wither_invulnerable",
        "dangerous",
        "",
    ),
    ("wolf", "wolf/wolf_tame", "tame", ""),
    ("wolf", "wolf/wolf_angry", "angry", ""),
    (
        "=Zombie",
        "zombie/zombie_villager",
        "variant=villager",
        "villager",
    ),
    ("pufferfish", "fish/pufferfish", "size=big", "big"),
    ("pufferfish", "fish/pufferfish", "size=medium", "medium"),
    ("pufferfish", "fish/pufferfish", "", "small"),
];

/// Patterns of tropical fish: the first six on small fish.
const PATTERNS: [&str; 12] = [
    "kob",
    "sunstreak",
    "snooper",
    "dasher",
    "brinely",
    "spotty",
    "flopper",
    "stripey",
    "glitter",
    "blockfish",
    "betty",
    "clayfish",
];

/// Models that are another one at a scale: renderer or `=` entity, name, of which model, scale.
const SCALED: [(&str, &str, &str, f32); 8] = [
    ("ocelot_or_cat", "tame", "adult", 0.8),
    ("ocelot_or_cat", "tame_baby", "baby", 0.8),
    ("=Guardian", "elder", "adult", 2.35),
    ("=EntityHorse", "donkey", "adult", 0.87),
    ("=EntityHorse", "mule", "adult", 0.92),
    ("=Skeleton", "wither", "adult", 1.2),
    ("villager", "baby", "adult", 0.5),
    ("strider", "baby", "adult", 0.5),
];

/// Those that fall on their back when they die.
const ON_THEIR_BACK: [&str; 4] = ["spider", "cave_spider", "silverfish", "endermite"];
/// Those that are always lit.
const LIT: [&str; 9] = [
    "blaze",
    "magma_cube",
    "wither_boss",
    "wither_skull",
    "vex",
    "dragon_fireball",
    "fireball",
    "shulker_bullet",
    "explosive",
];

/// `sleeping variant=snow`
fn conditions(text: &str) -> When {
    let words = text.split_ascii_whitespace();
    words
        .map(|w| match w.split_once('=') {
            Some((key, v)) => (key.to_string(), Is::Named(v.to_string())),
            None => (w.to_string(), Is::True),
        })
        .collect()
}

/// Completes the look of an entity of the older versions.
#[must_use]
pub fn apply(stock: &mut Stock, entity: &str, mut look: EntityLook) -> EntityLook {
    let renderer = look.renderer.clone();
    let is_it = |who: &str| match who.strip_prefix('=') {
        Some(name) => name == entity,
        None => who == renderer,
    };
    for (who, name, of, scale) in SCALED {
        if is_it(who)
            && !look.models.contains_key(name)
            && let Some(model) = look.models.get(of).cloned()
        {
            let tree = scaled(&stock.out.trees[model.tree], scale);
            let tree = stock.tree(tree);
            look.models
                .insert(name.to_string(), ModelUse { tree, ..model });
        }
    }
    let mut rules: Vec<Rule> = Vec::new();
    for (_, texture, text, model) in LINES.iter().filter(|l| is_it(l.0)) {
        if let Some(tex) = stock.texture(&format!("entity/{texture}")) {
            let model = Some((*model).to_string()).filter(|m| look.models.contains_key(m));
            rules.push(Rule {
                when: conditions(text),
                tex: Some(tex),
                model,
            });
        }
    }
    if renderer == "tropical_fish" {
        let (body, over) = tropical_fish(stock);
        rules = body;
        for extra in look.extras.iter_mut().filter(|e| e.kind == "pattern") {
            extra.rules.clone_from(&over);
        }
    }
    if renderer == "shulker" {
        for color in COLORS {
            let old = if color == "light_gray" {
                "silver"
            } else {
                color
            };
            let names = [color, old].map(|c| stock.texture(&format!("entity/shulker/shulker_{c}")));
            if let Some(tex) = names.into_iter().flatten().next() {
                rules.push(Rule {
                    when: when([("color", Is::Named(color.to_string()))]),
                    tex: Some(tex),
                    model: None,
                });
            }
        }
        let plain = ["entity/shulker/shulker", "entity/shulker/shulker_purple"];
        look.rules = plain
            .iter()
            .find_map(|t| stock.texture(t))
            .map(|tex| Rule {
                tex: Some(tex),
                ..Rule::default()
            })
            .into_iter()
            .collect();
    }
    if rules.iter().any(|r| r.when.is_empty()) {
        look.rules = rules;
    } else {
        rules.append(&mut look.rules);
        look.rules = rules;
    }
    if renderer == "armor_stand"
        && let Some(small) = look.models.remove("baby")
        && let Some(rule) = look.rules.first().cloned()
    {
        // (a small one is drawn as a baby)
        look.models.insert("small".to_string(), small);
        let small = Rule {
            when: conditions("small"),
            model: Some("small".to_string()),
            ..rule
        };
        look.rules.insert(0, small);
    }
    babies(&mut look);
    if renderer == "ender_dragon" && !has_extra(&look, "eyes") {
        // (from 1.15 on its renderer draws them itself)
        look.extras.push(Extra {
            kind: "eyes".to_string(),
            rules: stock
                .texture("entity/enderdragon/dragon_eyes")
                .map(|tex| Rule {
                    tex: Some(tex),
                    ..Rule::default()
                })
                .into_iter()
                .collect(),
            ..Extra::default()
        });
    }
    for extra in &mut look.extras {
        if extra.kind == "equipment" && extra.slot.is_none() {
            extra.slot = Some(format!("{renderer}_saddle"));
        }
        extra.draw = kinds::draw_of_extra(&extra.kind);
        if let Some(draw) = extra.draw {
            extra.models.values_mut().for_each(|m| m.draw = draw);
        }
    }
    if entity == "EntityHorse" || renderer == "horse" && !has_extra(&look, "markings") {
        look.extras.insert(0, horse_markings(stock));
        // the armour is painted on the horse
        look.extras.insert(
            1,
            Extra {
                kind: "equipment".to_string(),
                slot: Some("horse_body".to_string()),
                ..Extra::default()
            },
        );
    }
    if ON_THEIR_BACK.contains(&&*renderer) {
        look.flip = Some(Real(180.0));
    }
    if LIT.contains(&&*renderer) {
        look.glow = Some(15);
    }
    if entity == "elder_guardian" && look.scale.is_none() {
        // (a constant of the entity's class in 1.16.5)
        look.scale = Some(Real(2.35));
    }
    look
}

fn has_extra(look: &EntityLook, kind: &str) -> bool {
    look.extras.iter().any(|e| e.kind == kind)
}

/// A rule that names a model which has a baby of its own needs a second one for it.
fn babies(look: &mut EntityLook) {
    let mut rules = Vec::new();
    for rule in std::mem::take(&mut look.rules) {
        if let Some(model) = &rule.model {
            let baby = format!("{model}_baby");
            if look.models.contains_key(&baby) {
                let mut when = rule.when.clone();
                when.insert("baby".to_string(), Is::True);
                rules.push(Rule {
                    when,
                    tex: rule.tex,
                    model: Some(baby),
                });
            }
        }
        rules.push(rule);
    }
    look.rules = rules;
}

fn horse_markings(stock: &Stock) -> Extra {
    let kinds = [
        ("white", "white"),
        ("white_field", "whitefield"),
        ("white_dots", "whitedots"),
        ("black_dots", "blackdots"),
    ];
    let rule = |(name, file): (&str, &str)| {
        Some(Rule {
            when: when([("markings", Is::Named(name.to_string()))]),
            tex: Some(stock.texture(&format!("entity/horse/horse_markings_{file}"))?),
            model: None,
        })
    };
    Extra {
        kind: "markings".to_string(),
        rules: kinds.into_iter().filter_map(rule).collect(),
        draw: Some(Draw::Translucent),
        ..Extra::default()
    }
}

/// The body's rules and those of the pattern over it.
fn tropical_fish(stock: &Stock) -> (Vec<Rule>, Vec<Rule>) {
    let (mut body, mut over) = (Vec::new(), Vec::new());
    // (a fish that says nothing has the first one)
    for (i, name) in PATTERNS.into_iter().enumerate().rev() {
        let (letter, model) = if i < 6 {
            ("a", "small")
        } else {
            ("b", "large")
        };
        let texture = |t: String| stock.texture(&format!("entity/fish/tropical_{t}"));
        let conditions = match i {
            0 => When::new(),
            _ => when([("pattern", Is::Named(name.to_string()))]),
        };
        let rule = |tex| Rule {
            when: conditions.clone(),
            tex,
            model: Some(model.to_string()),
        };
        body.push(rule(texture(letter.to_string())));
        over.push(rule(texture(format!("{letter}_pattern_{}", i % 6 + 1))));
    }
    (body, over)
}

/// What the renderers of 26.x know only from the entity's type or never put in their state.
pub fn settle(stock: &mut Stock) {
    for (name, brute) in [("piglin", false), ("piglin_brute", true)] {
        let Some(look) = stock.out.entities.get_mut(name) else {
            continue;
        };
        if brute {
            look.rules.retain(|r| r.when.contains_key("brute"));
            look.rules.iter_mut().for_each(|r| r.when.clear());
        } else {
            look.rules.retain(|r| !r.when.contains_key("brute"));
        }
    }
    let mut colors: Vec<Rule> = Vec::new();
    for (name, tex) in stock.textures_below("entity/cushion/") {
        if let Some(color) = name.strip_suffix("_cushion").filter(|c| *c != "white") {
            colors.push(Rule {
                when: when([("color", Is::Named(color.to_string()))]),
                tex: Some(tex),
                model: None,
            });
        }
    }
    if let Some(look) = stock.out.entities.get_mut("cushion") {
        colors.append(&mut look.rules);
        look.rules = colors;
    }
}
