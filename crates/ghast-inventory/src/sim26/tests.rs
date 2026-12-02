//! Unit tests of the 26.1 click simulation's helpers (fractions, data-driven brewing and
//! fuel, fastutil order).

use super::*;

#[test]
fn fractions() {
    let w = Frac::new(1, 64).mul(64);
    assert_eq!(w, Frac::ONE);
    assert_eq!(
        Frac::ONE.sub(Frac::new(3, 16)).div_int(Frac::new(1, 16)),
        13
    );
    assert_eq!(Frac::ONE.sub(Frac::new(1, 3)).div_int(Frac::new(1, 64)), 42);
}

/// 26.3: fuel and brewing fuel are the stack's components (a patch adds or removes them),
/// the ingredient and potion slots read the synced property sets and the potion tag.
#[cfg(feature = "v26_3")]
#[test]
fn data_driven_brewing_and_fuel_26_3() {
    let mv = Mv::V26_3;
    let id = |n: &str| v::item_id(mv, n).unwrap();
    let patched = |item: &str, added: &[(i32, &[u8])], removed: &[i32]| {
        let added: Vec<(i32, &[u8])> = added.iter().map(|&(k, b)| (mv.wire(k), b)).collect();
        let removed: Vec<i32> = removed.iter().map(|&k| mv.wire(k)).collect();
        Stack::new(id(item), 1, 0).with_data(crate::stack::ItemData::Components(Box::new(
            mv.patch_from_parts(&added, &removed),
        )))
    };
    let mut m = Model::default();
    let mut scr = Screen26::default();
    let w = World26 {
        brewing_reagent: vec![id("nether_wart")],
        brewing_input: vec![id("potion")],
        ..World26::default()
    };
    let d = Data26::default();
    let reg = v::HashRegistries::default();
    let mut sim = Sim26 {
        kind: Kind::Furnace(Oven::Furnace),
        m: &mut m,
        s: &mut scr,
        w: &w,
        d: &d,
        reg: &reg,
        mv,
        swings: 0,
        xp_spent: 0,
    };
    // a constant burn time (`ResolvableInt` left: INT) and speed (`ResolvableFloat` left)
    let fuel_value: &[u8] = &[1, 0, 0, 0, 100, 1, 0x3f, 0x80, 0, 0];
    assert!(sim.fuel(&Stack::new(id("coal"), 1, 0)));
    assert!(!sim.fuel(&Stack::new(id("stone"), 1, 0)));
    assert!(sim.fuel(&patched("stone", &[(c::COOKING_FUEL, fuel_value)], &[])));
    assert!(!sim.fuel(&patched("coal", &[], &[c::COOKING_FUEL])));
    assert!(
        sim.may_place(1, &patched("stone", &[(c::COOKING_FUEL, fuel_value)], &[]))
            .unwrap()
    );
    sim.kind = Kind::Brewing;
    assert!(sim.brew_fuel(&Stack::new(id("blaze_powder"), 1, 0)));
    assert!(!sim.brew_fuel(&patched("blaze_powder", &[], &[c::BREWING_FUEL])));
    assert!(sim.brew_fuel(&patched("stone", &[(c::BREWING_FUEL, fuel_value)], &[])));
    // the synced sets, not the vanilla facts
    assert!(sim.brew_ingredient(&Stack::new(id("nether_wart"), 1, 0)));
    assert!(!sim.brew_ingredient(&Stack::new(id("sugar"), 1, 0)));
    assert!(sim.potion_input(&Stack::new(id("potion"), 1, 0)));
    // no tags received: the `brewing_potion_inputs` tag is empty
    assert!(!sim.potion_input(&Stack::new(id("glass_bottle"), 1, 0)));
}

#[test]
fn fastutil_small_maps() {
    // a single key, zero first, then table positions from the top
    assert_eq!(fastutil_order(&[5]), vec![5]);
    assert_eq!(fastutil_order(&[0, 3]), vec![0, 3]);
    let keys: Vec<i32> = (0..40).collect();
    let out = fastutil_order(&keys);
    assert_eq!(out.len(), 40);
    assert_eq!(out[0], 0);
}
