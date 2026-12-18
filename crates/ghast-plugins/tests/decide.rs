//! AutoEat's decisions (which food, when) over tables, on 1.8.9, 1.12.2, 1.16.5 and 26.4,
//! with the versions' own item ids and hunger points.

use ghast_client::GameVersion;
use ghast_client::inventory::Stack;
use ghast_plugins::AutoEat;
use ghast_plugins::auto_eat::Decision;

const VERSIONS: [GameVersion; 4] = [
    GameVersion::V1_8_9,
    GameVersion::V1_12_2,
    GameVersion::V1_16_5,
    GameVersion::V26_4,
];

fn legacy(v: GameVersion) -> bool {
    matches!(v, GameVersion::V1_8_9 | GameVersion::V1_12_2)
}

/// A stack of `name` in `v` (`fish:3` style damage for the legacy fish and apples).
fn stack(v: GameVersion, name: &str) -> Stack {
    let (name, damage) = match (legacy(v), name) {
        (true, "pufferfish") => ("fish", 3),
        (true, "cod") => ("fish", 0),
        (true, "enchanted_golden_apple") => ("golden_apple", 1),
        _ => (name, 0),
    };
    let id = ghast_ext::item_id(v, name).unwrap_or_else(|| panic!("{name} unknown in {v:?}"));
    Stack::new(id, 4, damage)
}

/// The decision for `items` (index, name).
fn decide(
    eat: &AutoEat,
    v: GameVersion,
    food: i32,
    health: f32,
    items: &[(usize, &str)],
) -> Decision {
    let stacks: Vec<(usize, Stack)> = items.iter().map(|&(k, n)| (k, stack(v, n))).collect();
    eat.decide(v, food, health, stacks.iter().map(|(k, s)| (*k, s)))
}

fn eat(index: usize) -> Decision {
    Decision::Eat {
        index,
        urgent: false,
    }
}

fn urgent(index: usize) -> Decision {
    Decision::Eat {
        index,
        urgent: true,
    }
}

#[test]
fn hunger_points_per_version() {
    for v in VERSIONS {
        let p = |n: &str| ghast_client::hands::food_points(v, &stack(v, n));
        assert_eq!(p("bread"), Some(5), "{v:?}");
        assert_eq!(p("cooked_beef"), Some(8), "{v:?}");
        assert_eq!(p("golden_carrot"), Some(6), "{v:?}");
        assert_eq!(p("apple"), Some(4), "{v:?}");
        assert_eq!(p("golden_apple"), Some(4), "{v:?}");
        assert_eq!(p("rotten_flesh"), Some(4), "{v:?}");
        assert_eq!(p("cobblestone"), None, "{v:?}");
    }
}

#[test]
fn when_the_best_food_fits_or_at_14() {
    let ae = AutoEat::new();
    for v in VERSIONS {
        let d = |food, items: &[(usize, &str)]| decide(&ae, v, food, 20.0, items);
        assert_eq!(d(20, &[(0, "bread")]), Decision::NotHungry, "{v:?}");
        assert_eq!(d(16, &[(0, "bread")]), Decision::NotHungry, "{v:?}");
        assert_eq!(d(15, &[(0, "bread")]), eat(0), "bread fits at 15: {v:?}");
        // steak (8) fits at 12; it waits for it at 15 (bread would fit there), but 14 is the
        // latest point: bread fits there, steak not
        assert_eq!(d(12, &[(0, "bread"), (1, "cooked_beef")]), eat(1), "{v:?}");
        assert_eq!(
            d(15, &[(0, "bread"), (1, "cooked_beef")]),
            Decision::NotHungry,
            "{v:?}"
        );
        assert_eq!(d(14, &[(0, "bread"), (1, "cooked_beef")]), eat(0), "{v:?}");
        assert_eq!(d(13, &[(0, "bread"), (1, "cooked_beef")]), eat(0), "{v:?}");
        assert_eq!(
            d(14, &[(0, "cooked_beef"), (5, "golden_carrot")]),
            eat(5),
            "{v:?}"
        );
        // nothing fits: least waste
        assert_eq!(
            d(14, &[(0, "rabbit_stew"), (5, "cooked_beef")]),
            eat(5),
            "{v:?}"
        );
        assert_eq!(
            d(14, &[(0, "cooked_beef"), (5, "cooked_porkchop")]),
            eat(0),
            "tie: first: {v:?}"
        );
        // hungry without food
        assert_eq!(d(14, &[]), Decision::NoFood, "{v:?}");
        assert_eq!(d(15, &[]), Decision::NotHungry, "{v:?}");
        assert_eq!(d(0, &[(30, "cobblestone")]), Decision::NoFood, "{v:?}");
    }
}

#[test]
fn hotbar_first_then_main_inventory() {
    let ae = AutoEat::new();
    for v in VERSIONS {
        let d = |items: &[(usize, &str)]| decide(&ae, v, 10, 20.0, items);
        assert_eq!(d(&[(20, "bread"), (7, "bread")]), eat(7), "{v:?}");
        assert_eq!(
            d(&[(20, "cooked_beef"), (7, "bread")]),
            eat(20),
            "more points win: {v:?}"
        );
        assert_eq!(d(&[(35, "apple")]), eat(35), "{v:?}");
    }
}

#[test]
fn threshold() {
    let ae = AutoEat::new().start_at(18);
    for v in VERSIONS {
        assert_eq!(
            decide(&ae, v, 18, 20.0, &[(2, "cooked_beef")]),
            eat(2),
            "{v:?}"
        );
        assert_eq!(
            decide(&ae, v, 19, 20.0, &[(2, "cooked_beef")]),
            Decision::NotHungry,
            "{v:?}"
        );
    }
    let late = AutoEat::new().start_at(6);
    for v in VERSIONS {
        assert_eq!(
            decide(&late, v, 10, 20.0, &[(2, "bread")]),
            Decision::NotHungry,
            "{v:?}"
        );
        assert_eq!(decide(&late, v, 6, 20.0, &[(2, "bread")]), eat(2), "{v:?}");
    }
}

#[test]
fn never_the_bad_foods() {
    let ae = AutoEat::new();
    for v in VERSIONS {
        let mut bad = vec![
            "rotten_flesh",
            "spider_eye",
            "poisonous_potato",
            "chicken",
            "pufferfish",
        ];
        if !legacy(v) {
            bad.extend(["suspicious_stew", "chorus_fruit"]);
        } else if v == GameVersion::V1_12_2 {
            bad.push("chorus_fruit");
        }
        for name in bad {
            assert_eq!(
                decide(&ae, v, 4, 20.0, &[(0, name)]),
                Decision::NoFood,
                "{name} {v:?}"
            );
            assert_eq!(
                decide(&ae, v, 4, 4.0, &[(0, name)]),
                Decision::NoFood,
                "{name} at low health {v:?}"
            );
        }
        // a cod is fine (on 1.8 / 1.12 the same item as the pufferfish, another damage)
        assert_eq!(
            decide(&ae, v, 4, 20.0, &[(0, "pufferfish"), (1, "cod")]),
            eat(1),
            "{v:?}"
        );
    }
}

#[test]
fn allow_and_deny() {
    for v in VERSIONS {
        let flesh = AutoEat::new().allow("rotten_flesh");
        assert_eq!(
            decide(&flesh, v, 10, 20.0, &[(3, "rotten_flesh")]),
            eat(3),
            "{v:?}"
        );
        let both = AutoEat::new().allow("minecraft:bread").deny("bread");
        assert_eq!(
            decide(&both, v, 10, 20.0, &[(3, "bread")]),
            Decision::NoFood,
            "deny wins: {v:?}"
        );
        let no_bread = AutoEat::new().deny("bread");
        assert_eq!(
            decide(&no_bread, v, 10, 20.0, &[(3, "bread"), (4, "apple")]),
            eat(4),
            "{v:?}"
        );
        // a name the version does not know is ignored
        let unknown = AutoEat::new().deny("no_such_food").allow("glow_berries");
        assert_eq!(
            decide(&unknown, v, 10, 20.0, &[(3, "bread")]),
            eat(3),
            "{v:?}"
        );
        let pufferfish = AutoEat::new().allow("pufferfish");
        assert_eq!(
            decide(&pufferfish, v, 10, 20.0, &[(3, "pufferfish")]),
            eat(3),
            "{v:?}"
        );
    }
}

#[test]
fn golden_apples_for_low_health() {
    let ae = AutoEat::new();
    for v in VERSIONS {
        let items: &[(usize, &str)] = &[(0, "golden_apple"), (1, "bread")];
        assert_eq!(decide(&ae, v, 10, 20.0, items), eat(1), "kept: {v:?}");
        assert_eq!(
            decide(&ae, v, 10, 20.0, &[(0, "golden_apple")]),
            Decision::NoFood,
            "{v:?}"
        );
        assert_eq!(
            decide(&ae, v, 10, 8.0, items),
            urgent(0),
            "first at low health: {v:?}"
        );
        assert_eq!(
            decide(&ae, v, 20, 8.0, items),
            urgent(0),
            "even at a full bar: {v:?}"
        );
        assert_eq!(
            decide(&ae, v, 20, 20.0, items),
            Decision::NotHungry,
            "{v:?}"
        );
        assert_eq!(
            decide(
                &ae,
                v,
                10,
                8.0,
                &[(5, "enchanted_golden_apple"), (6, "bread")]
            ),
            urgent(5),
            "{v:?}"
        );
        let allowed = AutoEat::new().allow("golden_apple");
        assert_eq!(
            decide(&allowed, v, 16, 20.0, &[(0, "golden_apple")]),
            eat(0),
            "fits: {v:?}"
        );
        assert_eq!(
            decide(&allowed, v, 20, 20.0, &[(0, "golden_apple")]),
            Decision::NotHungry,
            "{v:?}"
        );
    }
}

#[test]
fn low_health_eats_below_a_full_bar() {
    let ae = AutoEat::new();
    for v in VERSIONS {
        // regeneration needs food: at 10 health it eats at 19 already, the most points first
        assert_eq!(
            decide(&ae, v, 19, 10.0, &[(0, "bread"), (1, "cooked_beef")]),
            urgent(1),
            "{v:?}"
        );
        assert_eq!(
            decide(&ae, v, 20, 10.0, &[(0, "bread")]),
            Decision::NotHungry,
            "{v:?}"
        );
        assert_eq!(
            decide(&ae, v, 19, 10.5, &[(0, "bread")]),
            Decision::NotHungry,
            "{v:?}"
        );
        assert_eq!(decide(&ae, v, 19, 4.0, &[]), Decision::NoFood, "{v:?}");
        let custom = AutoEat::new().low_health(15.0);
        assert_eq!(
            decide(&custom, v, 19, 14.0, &[(0, "bread")]),
            urgent(0),
            "{v:?}"
        );
        // dead
        assert_eq!(
            decide(&ae, v, 0, 0.0, &[(0, "bread")]),
            Decision::NotHungry,
            "{v:?}"
        );
    }
}
