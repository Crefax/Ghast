//! The 26.x anvil screen's own `rename_item`: the name field follows the item in the first slot
//! (`AnvilScreen.slotChanged`, `onNameChanged`), so a named item keeps its name and no item gets
//! the one typed for the item before it.

#![cfg(all(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use bytes::{BufMut, Bytes, BytesMut};
use ghast_inventory::{Click, Inventory, Outgoing, Stack, Version, modern};
use ghast_protocol::codec::{McWrite, Reader};
use ghast_protocol::nbt::{AnonNbt, Compound, Tag};
use ghast_protocol::types::slot::v775::ItemStack;

const VERSIONS: [Version; 4] = [
    Version::V26_1,
    Version::V26_2,
    Version::V26_3,
    Version::V26_4,
];

fn text(s: &str) -> Tag {
    Tag::String(s.into())
}

fn compound<const N: usize>(entries: [(&str, Tag); N]) -> Tag {
    Tag::Compound(Compound(
        entries.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    ))
}

/// A diamond sword with this damage and custom name, as the server sends it.
fn sword(v: Version, damage: i32, name: Option<&Tag>) -> Stack {
    let mut w = BytesMut::new();
    w.put_varint(1);
    w.put_varint(modern::item_id(v, "diamond_sword").unwrap());
    w.put_varint(1 + i32::from(name.is_some()));
    w.put_varint(0);
    w.put_varint(modern::component_id(v, "damage").unwrap());
    w.put_varint(damage);
    if let Some(name) = name {
        w.put_varint(modern::component_id(v, "custom_name").unwrap());
        w.put_slice(AnonNbt::from_tag(name).unwrap().as_bytes());
    }
    let b: Bytes = w.freeze();
    let r = &mut Reader::new(&b);
    let read = match v {
        Version::V26_1 => ItemStack::read(r),
        Version::V26_2 => ItemStack::read_776(r),
        Version::V26_3 => ItemStack::read_777(r),
        _ => ItemStack::read_778(r),
    };
    Stack::from_v775(read.unwrap().unwrap())
}

fn open(inv: &mut Inventory, id: i32, items: &[Option<Stack>]) {
    let v = inv.version();
    let menu = (0..256)
        .find(|&m| modern::menu_name(v, m) == Some("anvil"))
        .unwrap();
    inv.on_open_screen_modern(id, menu, "{}".into());
    let mut items = items.to_vec();
    items.resize(39, None);
    inv.on_window_items_modern(id, 1, items, None);
    inv.tick();
}

/// An open anvil with these stacks in the player's first slots (window slots 3, 4, ...).
fn anvil(v: Version, stacks: &[Stack]) -> Inventory {
    let mut inv = Inventory::new(v).unwrap();
    inv.set_click_settle_ticks(1);
    inv.set_experience_level(30);
    // what repairs a diamond sword
    let mut tags = BytesMut::new();
    tags.put_varint(1);
    tags.put_string("minecraft:item").unwrap();
    tags.put_varint(1);
    tags.put_string("minecraft:diamond_tool_materials").unwrap();
    tags.put_varint(1);
    tags.put_varint(modern::item_id(v, "diamond").unwrap());
    inv.on_update_tags_modern(tags.freeze());
    let mut items = vec![None; 3];
    items.extend(stacks.iter().cloned().map(Some));
    open(&mut inv, 1, &items);
    assert!(inv.take_screen_packets().is_empty());
    inv
}

/// The names the screen sent by itself.
fn renames(inv: &mut Inventory) -> Vec<String> {
    let sent = inv.take_screen_packets().into_iter();
    sent.map(|o| match o {
        Outgoing::RenameItem(n) => n,
        o => panic!("{o:?}"),
    })
    .collect()
}

/// Shift-clicks `slot` and returns what the screen sent for it.
fn shift(inv: &mut Inventory, slot: i16) -> Vec<String> {
    inv.tick();
    inv.tick();
    match inv.click(Click::QuickMove { slot, right: false }).unwrap() {
        Outgoing::ContainerClick(c) => assert!(c.predicted && !c.changed.is_empty(), "{c:?}"),
        o => panic!("{o:?}"),
    }
    renames(inv)
}

fn result_name(inv: &Inventory) -> Option<String> {
    let r = inv.slot(2).expect("a result");
    inv.look(r).custom_name().map(|c| c.to_plain_text())
}

/// A named item combined with another keeps its name, at no extra cost.
#[test]
fn a_named_item_keeps_its_name() {
    for v in VERSIONS {
        let name = text("Excalibur");
        let mut inv = anvil(v, &[sword(v, 500, Some(&name)), sword(v, 500, None)]);
        assert_eq!(shift(&mut inv, 3), ["Excalibur"], "{v:?}");
        assert_eq!(shift(&mut inv, 4), [""; 0], "{v:?}");
        assert_eq!(result_name(&inv).as_deref(), Some("Excalibur"), "{v:?}");
        assert_eq!(inv.anvil_cost(), Some(2), "{v:?}");
    }
}

/// The name typed for an item is not given to the next one.
#[test]
fn a_typed_name_ends_with_its_item() {
    for v in VERSIONS {
        let swords = [500, 600, 700].map(|d| sword(v, d, None));
        let mut inv = anvil(v, &swords);
        // no item, no name
        assert_eq!(inv.anvil_rename("Blade"), Ok(None), "{v:?}");
        assert_eq!(shift(&mut inv, 3), [""], "{v:?}");
        assert_eq!(
            inv.anvil_rename("Blade"),
            Ok(Some(Outgoing::RenameItem("Blade".into()))),
            "{v:?}"
        );
        assert!(renames(&mut inv).is_empty(), "{v:?}: sent twice");
        assert_eq!(inv.anvil_rename("Blade"), Ok(None), "{v:?}");
        assert_eq!(result_name(&inv).as_deref(), Some("Blade"), "{v:?}");
        // the result taken: the first slot is empty, nothing is sent
        assert_eq!(shift(&mut inv, 2), [""; 0], "{v:?}");
        assert_eq!(inv.slot(0), None, "{v:?}");
        assert_eq!(shift(&mut inv, 4), [""], "{v:?}");
        assert_eq!(shift(&mut inv, 5), [""; 0], "{v:?}");
        assert_eq!(result_name(&inv), None, "{v:?}");
        assert_eq!(inv.anvil_cost(), Some(2), "{v:?}");
        // a name typed with both there stays when the second slot changes
        inv.anvil_rename("Two").unwrap().expect("a rename");
        assert_eq!(shift(&mut inv, 1), [""; 0], "{v:?}");
        assert_eq!(result_name(&inv).as_deref(), Some("Two"), "{v:?}");
    }
}

/// The level of an `experience` packet is the one the caller reads, and a result taken lowers it.
#[test]
fn the_experience_level_is_read() {
    for v in VERSIONS {
        let mut inv = anvil(v, &[sword(v, 500, None)]);
        let id = match v {
            Version::V26_1 => ghast_protocol::v26_1::play::clientbound::id::EXPERIENCE,
            Version::V26_2 => ghast_protocol::v26_2::play::clientbound::id::EXPERIENCE,
            Version::V26_3 => ghast_protocol::v26_3::play::clientbound::id::EXPERIENCE,
            _ => ghast_protocol::v26_4::play::clientbound::id::EXPERIENCE,
        };
        let mut body = BytesMut::new();
        body.put_f32(0.25);
        body.put_varint(17);
        body.put_varint(400);
        inv.apply_raw_modern(&ghast_protocol::RawPacket::new(id, body.freeze()))
            .unwrap();
        assert_eq!(inv.experience_level(), 17, "{v:?}");
        shift(&mut inv, 3);
        inv.anvil_rename("Blade").unwrap().expect("a rename");
        shift(&mut inv, 2);
        assert_eq!(inv.experience_level(), 16, "{v:?}");
        assert_eq!(Inventory::new(v).unwrap().experience_level(), 0, "{v:?}");
    }
}

/// The same item taken out and put back: the field shows its own name again.
#[test]
fn the_same_item_put_back_lost_its_typed_name() {
    for v in VERSIONS {
        let mut inv = anvil(v, &[sword(v, 500, None)]);
        assert_eq!(shift(&mut inv, 3), [""], "{v:?}");
        inv.anvil_rename("Blade").unwrap().expect("a rename");
        assert_eq!(shift(&mut inv, 0), [""; 0], "{v:?}");
        let back = (3..39).find(|&i| inv.slot(i).is_some()).unwrap() as i16;
        assert_eq!(shift(&mut inv, back), [""], "{v:?}");
        assert_eq!(inv.slot(2), None, "{v:?}");
    }
}

/// The server fills, changes and empties the first slot, also beside an addition that gives no
/// result; another anvil starts anew.
#[test]
fn the_server_changes_the_first_slot() {
    for v in VERSIONS {
        let named = |n: &str| Some(sword(v, 500, Some(&text(n))));
        let mut inv = anvil(v, &[]);
        inv.on_set_slot_modern(1, 2, 0, named("Bob"));
        assert_eq!(renames(&mut inv), ["Bob"], "{v:?}");
        inv.on_set_slot_modern(1, 3, 0, named("Bob"));
        assert_eq!(renames(&mut inv), [""; 0], "{v:?}");
        inv.anvil_rename("Typed").unwrap().expect("a rename");
        inv.on_set_slot_modern(1, 4, 0, named("Ann"));
        assert_eq!(renames(&mut inv), ["Ann"], "{v:?}");
        inv.on_set_slot_modern(1, 5, 0, None);
        assert_eq!(renames(&mut inv), [""; 0], "{v:?}");

        let stone = Stack::new(modern::item_id(v, "stone").unwrap(), 1, 0);
        inv.on_set_slot_modern(1, 6, 1, Some(stone));
        inv.on_set_slot_modern(1, 7, 0, named("Eve"));
        assert_eq!(renames(&mut inv), ["Eve"], "{v:?}");
        inv.on_set_slot_modern(1, 8, 1, None);
        assert_eq!(renames(&mut inv), [""; 0], "{v:?}");

        inv.on_close_window();
        open(&mut inv, 2, &[named("Eve")]);
        assert_eq!(renames(&mut inv), ["Eve"], "{v:?}");
    }
}

/// What the field makes of a name: a styled one keeps its look, a translated one reads as its
/// fallback, one over 50 characters is not taken (the anvil then removes it), and a section sign
/// is filtered from the name, not from the packet.
#[test]
fn names_of_every_kind() {
    for v in VERSIONS {
        let styled = compound([
            ("text", text("Ex")),
            ("color", text("red")),
            ("extra", text("calibur")),
        ]);
        let translated = compound([
            ("translate", text("pack.sword")),
            ("fallback", text("Pack Sword")),
        ]);
        let long = "x".repeat(51);
        for (name, sent, result) in [
            (&styled, Some("Excalibur"), Some("Excalibur")),
            (&translated, Some("Pack Sword"), None),
            (&text(&long), None, None),
            (&text(&long[1..]), Some(&long[1..]), Some(&long[1..])),
            (&text("\u{a7}cHi"), Some("\u{a7}cHi"), Some("cHi")),
        ] {
            let item = sword(v, 500, Some(name));
            let mut inv = anvil(v, &[item.clone(), sword(v, 500, None)]);
            let got = shift(&mut inv, 3);
            assert_eq!(got.first().map(String::as_str), sent, "{v:?} {name:?}");
            shift(&mut inv, 4);
            let r = inv.slot(2).expect("a result");
            let look = |s: &Stack| inv.look(s).custom_name().map(|c| c.to_json());
            if name == &styled || name == &translated {
                assert_eq!(look(r), look(&item), "{v:?}");
                assert_eq!(inv.anvil_cost(), Some(2), "{v:?}");
            } else {
                assert_eq!(result_name(&inv).as_deref(), result, "{v:?}");
            }
        }
    }
}
