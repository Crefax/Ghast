//! Attack attributes of a held stack: [`Stack::attack`] (the module exists when a version
//! feature that has them is on).

#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
use ghast_protocol::nbt::Tag;

use crate::rules::Version;
use crate::stack::Stack;
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
use crate::stack::last;

pub use ghast_data::ItemAttack;

impl Stack {
    /// The attack attributes this stack gives when held in the main hand, as the server applies
    /// them: [`ItemAttack::attack_damage`] / [`ItemAttack::attack_speed`] are the player's
    /// attribute values (base 1.0 / 4.0 plus the item's modifiers). Every version.
    ///
    /// 1.8.9 – 1.16.5: the item's modifiers; `None` when the stack carries an
    /// `AttributeModifiers` list (the server then uses that list instead; not modelled).
    ///
    /// 26.x: the stack's `attribute_modifiers` component — its patch when it has one (a removed
    /// component or an empty list: the bare-hand values), else the item's default — counting
    /// the entries whose slot group holds the main hand (`any`, `mainhand`, `hand`). `None` when
    /// the patch's list has more than one `attack_damage` or `attack_speed` modifier, a
    /// multiplying one on them, a value the attribute would clamp (damage outside 0 – 2048,
    /// speed outside 0 – 1024), or does not decode. Not read: attribute effects of enchantments
    /// (`EnchantmentHelper.forEachModifier`; no vanilla enchantment has one on these
    /// attributes).
    ///
    /// `None` too when the version's feature is off. The bare hand is
    /// `ghast_data::<version>::item_attack(0)`.
    #[must_use]
    pub fn attack(&self, v: Version) -> Option<ItemAttack> {
        let id = u16::try_from(self.id).ok()?;
        match v {
            #[cfg(feature = "v1_8")]
            Version::V1_8 if !self.has_attribute_modifiers() => {
                Some(ghast_data::v1_8::item_attack(id))
            }
            #[cfg(feature = "v1_12")]
            Version::V1_12 if !self.has_attribute_modifiers() => {
                Some(ghast_data::v1_12::item_attack(id))
            }
            #[cfg(feature = "v1_16_5")]
            Version::V1_16_5 if !self.has_attribute_modifiers() => {
                Some(ghast_data::v1_16_5::item_attack(id))
            }
            _ => {
                #[cfg(modern)]
                if let Some(mv) = crate::tables::Mv::of(v) {
                    return crate::item26::attack(mv, self, id);
                }
                let _ = id;
                None
            }
        }
    }

    /// The NBT has an `AttributeModifiers` list (`contains("AttributeModifiers", 9)`), which
    /// replaces the item's own modifiers.
    #[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
    fn has_attribute_modifiers(&self) -> bool {
        let Some(Ok(Some(n))) = self.nbt().map(|n| n.parse()) else {
            return false;
        };
        match &n.tag {
            Tag::Compound(c) => matches!(last(c, "AttributeModifiers"), Some(Tag::List(_))),
            _ => false,
        }
    }
}
