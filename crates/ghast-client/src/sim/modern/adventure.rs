//! What a stack may dig in adventure mode on 26.x: its `can_break` component
//! (`AdventureModePredicate.test`). What the client cannot decide (a block tag its data does not
//! have, a block entity's data, a range of property values) is allowed: the server answers.

use super::data::{BlockSet, BlockState, Property};
use super::proto::types::{ItemBlockPredicate, ItemBlockPropertyValue, SlotComponentType};
use ghast_protocol::types::HolderSet;
use ghast_protocol::{Decode, Reader};

/// Whether one of the stack's `can_break` predicates matches `state` (`false` without any).
pub(super) fn can_break(stack: &ghast_inventory::Stack, state: BlockState) -> bool {
    let value = stack
        .components()
        .and_then(|c| c.get(SlotComponentType::CAN_BREAK.0));
    let Some(value) = value else { return false };
    let mut r = Reader::new(&value);
    let Ok(n) = r.read_varint() else { return true };
    for _ in 0..n {
        // (a component that does not decode is not decided)
        let Ok(p) = ItemBlockPredicate::decode(&mut r) else {
            return true;
        };
        let blocks = match &p.block_set {
            None => true,
            Some(HolderSet::Ids(ids)) => ids.contains(&i32::from(state.block().id())),
            Some(HolderSet::Tag(tag)) => {
                BlockSet::from_tag(tag).is_none_or(|s| s.contains(state.block()))
            }
        };
        let mut matches = blocks;
        for q in p.properties.iter().flatten() {
            let ItemBlockPropertyValue::True(exact) = &q.value else {
                return true;
            };
            matches &= Property::from_name(&q.name)
                .and_then(|k| state.get(k))
                .is_some_and(|is| *is == *exact.exact_value);
        }
        if matches {
            return true;
        }
    }
    false
}
