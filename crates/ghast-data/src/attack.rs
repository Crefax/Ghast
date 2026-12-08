//! Attack attributes of a held item (1.8.9, 1.12.2, 1.16.5, 26.x), from the jar.
//!
//! The tables are generated from the oracle's `item_attacks.jsonl.gz` dumps
//! (`tests/golden/<version>/`): the real item classes' main-hand attribute modifiers
//! (`ItemStack.getAttributes` / `getAttributeModifiers(MAINHAND)` of a stack without NBT; 26.x:
//! `ItemStack.forEachModifier(MAINHAND)` of the item's default stack) and the real player's
//! base values. minecraft-data has no per-item attack numbers; its attribute
//! defaults (2.0 / 4.0, which a player overrides with base damage 1.0) agree with the jar.

/// What an item held in the main hand gives the player's attack attributes, as a server applies
/// it (stack without an `AttributeModifiers` tag; see `ghast_inventory` for stacks).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemAttack {
    /// Sum of the item's additive (operation 0) `attack_damage` modifiers; 0 for items without.
    pub damage_modifier: f64,
    /// Sum of the item's additive `attack_speed` modifiers (`None` on 1.8: no attack speed
    /// attribute).
    pub speed_modifier: Option<f64>,
    /// The player's base attack damage (1.0).
    pub base_damage: f64,
    /// The player's base attack speed (4.0; `None` on 1.8).
    pub base_speed: Option<f64>,
}

impl ItemAttack {
    /// The player's `attack_damage` attribute value with the item held (base + modifier,
    /// computed as `EntityAttributeInstance` does; vanilla items never reach the clamp).
    #[must_use]
    pub fn attack_damage(&self) -> f64 {
        self.base_damage + self.damage_modifier
    }

    /// The player's `attack_speed` attribute value with the item held (`None` on 1.8).
    #[must_use]
    pub fn attack_speed(&self) -> Option<f64> {
        Some(self.base_speed? + self.speed_modifier?)
    }
}

/// Binary search of a `(id, damage, speed)` table.
#[allow(dead_code)]
pub(crate) fn find3(table: &[(u16, f64, f64)], item: u16) -> (f64, f64) {
    table
        .binary_search_by_key(&item, |r| r.0)
        .map_or((0.0, 0.0), |i| (table[i].1, table[i].2))
}
