//! What a stack may dig in adventure mode: the `CanDestroy` tag of 1.8.9 – 1.16.5 (vanilla
//! `ItemStack.canDestroy`). The `can_break` component of 26.x is in `modern/adventure.rs`.
//!
//! What the client cannot decide (a block tag, the data of a block entity) is allowed: the dig
//! goes out and the server answers it.

use ghast_protocol::nbt::Tag;

/// The strings of the stack's `CanDestroy` list: `None` without such a list (an element that is
/// no string reads as nothing, vanilla `getList(…, 8)`).
fn can_destroy(stack: &ghast_inventory::Stack) -> Option<Vec<String>> {
    let Tag::Compound(root) = stack.nbt()?.parse().ok()??.tag else {
        return None;
    };
    // (vanilla's compound keeps the last entry of a name)
    let list = root.0.into_iter().rev().find(|(k, _)| k == "CanDestroy")?.1;
    let Tag::List(list) = list else { return None };
    Some(
        list.items
            .into_iter()
            .filter_map(|t| match t {
                Tag::String(s) => Some(s),
                _ => None,
            })
            .collect(),
    )
}

/// The path of a `minecraft:` identifier (the namespace is optional).
fn path(name: &str) -> Option<&str> {
    match name.split_once(':') {
        Some(("minecraft" | "", path)) => Some(path),
        Some(_) => None,
        None => Some(name),
    }
}

/// 1.8.9 / 1.12.2: the block's name, or its number in decimal (`Block.get(String)`); every data
/// value of the block matches. `id_of` finds a vanilla block name.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
pub(super) fn legacy(
    stack: &ghast_inventory::Stack,
    block: i32,
    id_of: impl Fn(&str) -> Option<i32>,
) -> bool {
    can_destroy(stack).is_some_and(|names| {
        names.iter().any(|n| {
            path(n)
                .and_then(&id_of)
                .or_else(|| n.parse().ok())
                .is_some_and(|id| id == block)
        })
    })
}

/// A 1.12.2 block id by vanilla's name: the data set has the later names of two blocks.
#[cfg(feature = "v1_12_2")]
pub(super) fn block_id_1_12(name: &str) -> Option<i32> {
    match name {
        "silver_shulker_box" => Some(227),
        "silver_glazed_terracotta" => Some(243),
        "light_gray_shulker_box" | "light_gray_glazed_terracotta" => None,
        _ => ghast_data::v1_12::Block::from_name(name).map(|b| i32::from(b.id())),
    }
}

/// 1.16.5: block predicates as commands write them, `minecraft:stone`,
/// `oak_log[axis=y]`, `#minecraft:logs`, each with optional `{…}` data. One that vanilla cannot
/// parse is skipped.
#[cfg(feature = "v1_16_5")]
pub(super) fn v1_16_5(
    stack: &ghast_inventory::Stack,
    state: ghast_data::v1_16_5::BlockState,
) -> bool {
    can_destroy(stack).is_some_and(|list| list.iter().any(|p| predicate(p, state)))
}

#[cfg(feature = "v1_16_5")]
fn predicate(text: &str, state: ghast_data::v1_16_5::BlockState) -> bool {
    use ghast_data::v1_16_5::{Block, Property};
    // A block tag: the client keeps none.
    if text.starts_with('#') {
        return true;
    }
    let end = text
        .find(|c: char| !matches!(c, 'a'..='z' | '0'..='9' | '_' | ':' | '/' | '.' | '-'))
        .unwrap_or(text.len());
    let (name, rest) = text.split_at(end);
    let Some(block) = path(name).and_then(Block::from_name) else {
        return false;
    };
    if block != state.block() {
        return false;
    }
    let Some(props) = rest.strip_prefix('[') else {
        return true;
    };
    let Some((props, _)) = props.split_once(']') else {
        return false;
    };
    let unquoted = |s: &str| s.trim().trim_matches(['"', '\'']).to_owned();
    props.split(',').filter(|p| !p.trim().is_empty()).all(|p| {
        p.split_once('=').is_some_and(|(k, v)| {
            Property::from_name(&unquoted(k))
                .and_then(|k| state.get(k))
                .is_some_and(|is| is == unquoted(v))
        })
    })
}

#[cfg(all(test, any(feature = "v1_12_2", feature = "v1_16_5")))]
mod tests {
    use super::*;
    use ghast_protocol::nbt::{Compound, List, NamedTag, RawNbt};

    fn stack(tag: Tag) -> ghast_inventory::Stack {
        let nbt = RawNbt::from_named(&NamedTag {
            name: String::new(),
            tag: Tag::Compound(Compound(vec![("CanDestroy".into(), tag)])),
        })
        .unwrap();
        ghast_inventory::Stack::new(1, 1, 0).with_nbt(Some(nbt))
    }

    fn names(list: &[&str]) -> ghast_inventory::Stack {
        stack(Tag::List(List {
            elem_type: 8,
            items: list.iter().map(|s| Tag::String((*s).into())).collect(),
        }))
    }

    /// `Block.get(String)`: names with or without the namespace, numbers; nothing else.
    #[cfg(feature = "v1_12_2")]
    #[test]
    fn legacy_names_and_numbers() {
        let may = |s: &ghast_inventory::Stack, b: i32| legacy(s, b, block_id_1_12);
        assert!(may(&names(&["minecraft:stone"]), 1));
        assert!(may(&names(&["dirt", "stone"]), 1));
        assert!(may(&names(&["1"]), 1));
        assert!(!may(&names(&["minecraft:dirt", "2", "other:stone", ""]), 1));
        assert!(!may(&names(&[]), 1));
        assert!(!may(&stack(Tag::String("stone".into())), 1));
        let numbers = List {
            elem_type: 3,
            items: vec![Tag::Int(1)],
        };
        assert!(!may(&stack(Tag::List(numbers)), 1));
        assert!(!may(&ghast_inventory::Stack::new(1, 1, 0), 1));
        // Vanilla 1.12.2 calls the light gray blocks silver.
        assert!(may(&names(&["silver_shulker_box"]), 227));
        assert!(may(&names(&["silver_glazed_terracotta"]), 243));
    }

    /// `BlockPredicateArgumentType`: the block, the given properties, a tag as undecided.
    #[cfg(feature = "v1_16_5")]
    #[test]
    fn predicates_1_16_5() {
        use ghast_data::v1_16_5::{Block, Property};
        let axis = Property::from_name("axis").unwrap();
        let log = Block::from_name("oak_log").unwrap();
        let log = log.state_with(&[(axis, "x")]).unwrap();
        let may = |p: &str| v1_16_5(&names(&[p]), log);
        for yes in [
            "minecraft:oak_log",
            "oak_log",
            "oak_log[axis=x]",
            "oak_log[ axis = \"x\" ]",
            "oak_log[]",
            "#minecraft:logs",
        ] {
            assert!(may(yes), "{yes}");
        }
        for no in [
            "minecraft:stone",
            "oak_log[axis=y]",
            "oak_log[facing=up]",
            "oak_log[axis=x",
            "17",
            "",
        ] {
            assert!(!may(no), "{no}");
        }
    }
}
