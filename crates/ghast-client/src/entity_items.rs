//! The items of tracked entities as inventory stacks ([`Stack`]), whose readers then say what they
//! are on every version: what an entity wears and holds, a dropped item, the item in a frame.
//!
//! ```no_run
//! use ghast_client::entity::EquipmentSlot;
//! # fn f(ctx: &ghast_client::TickContext<'_>) {
//! // With `Interests::ENTITIES` and `Interests::ENTITY_EQUIPMENT`.
//! for e in ctx.entities().into_iter().flat_map(|all| all.iter()) {
//!     if let Some(s) = ghast_client::entity_items::equipment(e, EquipmentSlot::MainHand) {
//!         println!("{} holds {:?}", e.id(), s.item_name(ctx.inventory().version()));
//!     }
//! }
//! # }
//! ```

use ghast_entity::{Entity, EquipmentSlot, Item, MetaValue};
use ghast_inventory::Stack;
use ghast_protocol::nbt::RawNbt;

/// What the entity has in a slot (with [`crate::Interests::ENTITY_EQUIPMENT`]). On 26.x its data
/// components come with [`crate::Interests::ENTITY_DETAILS`]; without it the stack looks like a
/// plain one of its item.
#[must_use]
pub fn equipment(e: &Entity, slot: EquipmentSlot) -> Option<Stack> {
    let s = stack(e.equipment_in(slot)?);
    #[cfg(ghast_modern)]
    if let Some(c) = e.equipment_components(slot) {
        return Some(s.with_data(ghast_inventory::ItemData::Components(Box::new(c.clone()))));
    }
    Some(s)
}

/// The stack of an item entity.
#[must_use]
pub fn dropped(e: &Entity) -> Option<Stack> {
    #[cfg(ghast_modern)]
    if let Some(s) = e.item_stack() {
        return Some(Stack::from_v775(s.clone()));
    }
    e.item().map(stack)
}

/// The stack in an entity data value (an item frame's, a thrown potion's, an item display's);
/// `None` for an empty one and for other values.
#[must_use]
pub fn in_data(v: &MetaValue) -> Option<Stack> {
    match v {
        MetaValue::Item(i) => i.as_ref().map(stack),
        #[cfg(ghast_modern)]
        MetaValue::Stack(s) => s.clone().map(Stack::from_v775),
        _ => None,
    }
}

fn stack(i: &Item) -> Stack {
    let nbt = i
        .nbt
        .as_ref()
        .and_then(|b| RawNbt::from_bytes(b.clone()).ok());
    Stack::new(i.id, i.count, i.damage).with_nbt(nbt.filter(|n| !n.is_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stacks_from_data() {
        let nbt = bytes::Bytes::from_static(&[10, 0, 0, 1, 0, 1, b'a', 5, 0]);
        let i = Item::new(276, 1, 3, Some(nbt.clone()));
        let s = in_data(&MetaValue::Item(Some(i))).unwrap();
        assert_eq!((s.id(), s.count(), s.damage()), (276, 1, 3));
        assert_eq!(s.nbt().unwrap().as_bytes(), &nbt);
        assert_eq!(in_data(&MetaValue::Item(None)), None);
        assert_eq!(in_data(&MetaValue::Byte(1)), None);
        // Bytes that are no NBT: an item without data.
        let i = Item::new(276, 1, 0, Some(bytes::Bytes::from_static(&[10, 0])));
        assert!(in_data(&MetaValue::Item(Some(i))).unwrap().nbt().is_none());
        #[cfg(ghast_modern)]
        {
            use ghast_protocol::types::slot::v775::ItemStack;
            let s = ItemStack {
                id: 5,
                count: 200,
                components: Default::default(),
            };
            let s = in_data(&MetaValue::Stack(Some(s))).unwrap();
            assert_eq!((s.id(), s.count()), (5, 200));
            assert_eq!(in_data(&MetaValue::Stack(None)), None);
        }
    }
}
