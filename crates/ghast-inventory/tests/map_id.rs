//! `Stack::map_id`: which map a filled map item shows on every version (1.8 / 1.12 the damage
//! value, 1.16.5 the `map` tag, 26.x the `minecraft:map_id` component read from real wire bytes).
#![allow(dead_code, unused_imports)] // helpers unused with some version features off

use ghast_inventory::{Stack, Version};

fn id(v: Version, name: &str) -> i32 {
    (0..2000i32)
        .find(|&i| Stack::new(i, 1, 0).item_name(v) == Some(name))
        .unwrap_or_else(|| panic!("{name} on {v:?}"))
}

/// A legacy filled map with damage `d`, and a non-map item.
fn legacy(v: Version) {
    let map = id(v, "filled_map");
    assert_eq!(Stack::new(map, 1, 12).map_id(v), Some(12), "{v:?}");
    assert_eq!(Stack::new(map, 1, 0).map_id(v), Some(0), "{v:?}");
    // The empty map and other items have no map id (their damage is not a map id).
    assert_eq!(Stack::new(id(v, "map"), 1, 12).map_id(v), None, "{v:?}");
    assert_eq!(Stack::new(id(v, "paper"), 1, 0).map_id(v), None, "{v:?}");
}

#[cfg(feature = "v1_8")]
#[test]
fn v1_8_damage_is_the_map_id() {
    legacy(Version::V1_8);
}

#[cfg(feature = "v1_12")]
#[test]
fn v1_12_damage_is_the_map_id() {
    legacy(Version::V1_12);
}

#[cfg(feature = "v1_16_5")]
#[test]
fn v1_16_5_map_tag() {
    use ghast_protocol::nbt::{Compound, NamedTag, RawNbt, Tag};
    let v = Version::V1_16_5;
    let map = id(v, "filled_map");
    let tag = |t: Tag| {
        RawNbt::from_named(&NamedTag {
            name: String::new(),
            tag: Tag::Compound(Compound(vec![("map".into(), t)])),
        })
        .unwrap()
    };
    assert_eq!(
        Stack::new(map, 1, 0)
            .with_nbt(Some(tag(Tag::Int(41))))
            .map_id(v),
        Some(41)
    );
    // `contains("map", 99)`: any number type.
    assert_eq!(
        Stack::new(map, 1, 0)
            .with_nbt(Some(tag(Tag::Short(7))))
            .map_id(v),
        Some(7)
    );
    // `FilledMapItem.getMapId`: 0 without the tag (the damage is durability now, not an id).
    assert_eq!(Stack::new(map, 1, 9).map_id(v), Some(0));
    assert_eq!(Stack::new(id(v, "map"), 1, 0).map_id(v), None);
}

/// A 26.x filled map carrying `map_id` = `value` on the wire: count, item, one added component
/// (`wire_type`), none removed.
#[cfg(any(feature = "v26_1", feature = "v26_4"))]
fn modern(v: Version, wire_type: u8, value: u8, read: fn(&bytes::Bytes) -> Stack) {
    let map = id(v, "filled_map");
    let mut wire = vec![1u8];
    let mut item = map as u32;
    loop {
        let b = (item & 0x7F) as u8;
        item >>= 7;
        if item == 0 {
            wire.push(b);
            break;
        }
        wire.push(b | 0x80);
    }
    wire.extend_from_slice(&[1, 0, wire_type, value]);
    let s = read(&bytes::Bytes::from(wire));
    assert_eq!(s.id(), map);
    assert_eq!(s.map_id(v), Some(i32::from(value)), "{v:?}");
    // No component: no map data (`MapItem.getSavedData` returns null).
    assert_eq!(Stack::new(map, 1, 0).map_id(v), None, "{v:?}");
    assert_eq!(Stack::new(id(v, "paper"), 1, 0).map_id(v), None, "{v:?}");
}

#[cfg(feature = "v26_1")]
#[test]
fn v26_1_map_id_component() {
    use ghast_protocol::codec::Reader;
    use ghast_protocol::types::slot::v775::ItemStack;
    // `minecraft:map_id` is component type 46 on 26.1.
    modern(Version::V26_1, 46, 33, |b| {
        Stack::from_v775(ItemStack::read(&mut Reader::new(b)).unwrap().unwrap())
    });
}

#[cfg(feature = "v26_4")]
#[test]
fn v26_4_map_id_component() {
    use ghast_protocol::codec::Reader;
    use ghast_protocol::types::slot::v775::ItemStack;
    // `minecraft:map_id` is component type 49 on 26.4.
    modern(Version::V26_4, 49, 100, |b| {
        Stack::from_v775(ItemStack::read_778(&mut Reader::new(b)).unwrap().unwrap())
    });
}
