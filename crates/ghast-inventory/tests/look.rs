//! `ItemLook`: what makes a stack look and read as it does, on every version, from item data as it
//! is on the wire; hostile data gives nothing and stays bounded.

#![cfg(all(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use bytes::{BufMut, Bytes, BytesMut};
use ghast_inventory::look::{Banner, Rarity};
use ghast_inventory::modern::HashRegistries as Registries;
use ghast_inventory::{Inventory, ItemData, Stack, Version};
use ghast_protocol::codec::{McWrite, Reader};
use ghast_protocol::nbt::{AnonNbt, Compound, List, NamedTag, RawNbt, Tag};
use ghast_protocol::types::slot::v775::{ComponentPatch, ItemStack};

const LEGACY: [Version; 3] = [Version::V1_8, Version::V1_12, Version::V1_16_5];
const MODERN: [Version; 4] = [
    Version::V26_1,
    Version::V26_2,
    Version::V26_3,
    Version::V26_4,
];

fn id(v: Version, name: &str) -> i32 {
    (0..3000i32)
        .find(|&i| Stack::new(i, 1, 0).item_name(v) == Some(name))
        .unwrap_or_else(|| panic!("{name} on {v:?}"))
}

// ---------------------------------------------------------------------- NBT

fn s(v: &str) -> Tag {
    Tag::String(v.into())
}

fn compound<const N: usize>(entries: [(&str, Tag); N]) -> Tag {
    Tag::Compound(Compound(
        entries.into_iter().map(|(k, v)| (k.into(), v)).collect(),
    ))
}

fn list(items: Vec<Tag>) -> Tag {
    let elem_type = match items.first() {
        Some(Tag::Compound(_)) => 10,
        Some(Tag::String(_)) => 8,
        _ => 0,
    };
    Tag::List(List { elem_type, items })
}

fn legacy<const N: usize>(v: Version, name: &str, entries: [(&str, Tag); N]) -> Stack {
    let nbt = RawNbt::from_named(&NamedTag {
        name: String::new(),
        tag: compound(entries),
    })
    .unwrap();
    Stack::new(id(v, name), 1, 0).with_nbt(Some(nbt))
}

// ---------------------------------------------------------------------- components

fn wire(v: Version, name: &str) -> i32 {
    ghast_inventory::modern::component_id(v, name).unwrap_or_else(|| panic!("{name} on {v:?}"))
}

fn patch(v: Version, added: &[(i32, &[u8])], removed: &[i32]) -> ComponentPatch {
    match v {
        Version::V26_1 => ComponentPatch::from_parts(added, removed),
        Version::V26_2 => ComponentPatch::from_parts_776(added, removed),
        Version::V26_3 => ComponentPatch::from_parts_777(added, removed),
        _ => ComponentPatch::from_parts_778(added, removed),
    }
}

/// A stack with these components, read from the bytes a server would send.
fn modern(v: Version, item: &str, added: &[(&str, Bytes)], removed: &[&str]) -> Stack {
    let mut w = BytesMut::new();
    w.put_varint(1);
    w.put_varint(id(v, item));
    w.put_varint(added.len() as i32);
    w.put_varint(removed.len() as i32);
    for (name, value) in added {
        w.put_varint(wire(v, name));
        w.put_slice(value);
    }
    for name in removed {
        w.put_varint(wire(v, name));
    }
    let b = w.freeze();
    let r = &mut Reader::new(&b);
    let read = match v {
        Version::V26_1 => ItemStack::read(r),
        Version::V26_2 => ItemStack::read_776(r),
        Version::V26_3 => ItemStack::read_777(r),
        _ => ItemStack::read_778(r),
    };
    let stack = read.unwrap_or_else(|e| panic!("{added:?} on {v:?}: {e}"));
    assert_eq!(r.remaining(), 0, "{added:?} on {v:?}");
    Stack::from_v775(stack.unwrap())
}

fn bytes(f: impl FnOnce(&mut BytesMut)) -> Bytes {
    let mut w = BytesMut::new();
    f(&mut w);
    w.freeze()
}

fn put(w: &mut BytesMut, s: &str) {
    w.put_string(s).unwrap();
}

fn varint(n: i32) -> Bytes {
    bytes(|w| w.put_varint(n))
}

fn nbt_text(text: &str) -> Vec<u8> {
    let mut b = vec![8];
    b.extend_from_slice(&(text.len() as u16).to_be_bytes());
    b.extend_from_slice(text.as_bytes());
    b
}

fn inventory(v: Version) -> Inventory {
    let mut inv = Inventory::new(v).unwrap();
    if MODERN.contains(&v) {
        let mut r = Registries::default();
        r.add(
            "minecraft:enchantment",
            ["minecraft:sharpness", "minecraft:mending", "ours:zap"],
        );
        r.add(
            "minecraft:trim_material",
            ["minecraft:amethyst", "minecraft:gold"],
        );
        r.add("minecraft:trim_pattern", ["minecraft:sentry"]);
        r.add(
            "minecraft:banner_pattern",
            ["minecraft:base", "minecraft:stripe_bottom", "ours:star"],
        );
        inv.set_registries_modern(r);
    }
    inv
}

// ---------------------------------------------------------------------- tests

#[test]
fn a_plain_stack_says_nothing() {
    for v in LEGACY.into_iter().chain(MODERN) {
        let inv = inventory(v);
        let stone = Stack::new(id(v, "stone"), 1, 0);
        let l = inv.look(&stone);
        assert_eq!(l.dye(), None);
        assert_eq!(l.trim(), None);
        assert_eq!(l.model(), None);
        assert_eq!(l.custom_model_data(), None);
        assert_eq!(l.glint(), None);
        assert!(l.enchantments().is_empty());
        assert_eq!(l.profile(), None);
        assert_eq!(l.potion(), None);
        assert_eq!(l.banner(), None);
        assert_eq!(l.bundle(), None);
        assert!(l.charged_projectiles().is_empty());
        assert_eq!(l.map_id(), None);
        assert!(l.custom_name().is_none() && l.item_name().is_none());
        assert_eq!(l.book_title(), None);
        assert!(l.lore().is_empty());
        assert_eq!(l.rarity(), Rarity::Common, "{v:?}");
        assert!(!l.unbreakable());
        assert_eq!(l.wear(), None);
    }
}

#[test]
fn dye_and_names() {
    for v in LEGACY {
        let json = v == Version::V1_16_5;
        let (name, line) = if json {
            (r#"{"text":"Hat","color":"red"}"#, r#"{"text":"of old"}"#)
        } else {
            ("§cHat", "of old")
        };
        let hat = legacy(
            v,
            "leather_helmet",
            [(
                "display",
                compound([
                    ("color", Tag::Int(0x12_3456)),
                    ("Name", s(name)),
                    ("Lore", list(vec![s(line)])),
                ]),
            )],
        );
        let inv = inventory(v);
        let l = inv.look(&hat);
        assert_eq!(l.dye(), Some(0x12_3456));
        let name = l.custom_name().unwrap();
        assert_eq!(
            name.to_plain_text(),
            if json { "Hat" } else { "§cHat" },
            "{v:?}"
        );
        if json {
            assert_eq!(name.to_json(), r#"{"text":"Hat","color":"red"}"#);
        }
        assert_eq!(l.lore()[0].to_plain_text(), "of old");
        assert_eq!(l.lore().len(), 1);
        let wear = l.wear().unwrap();
        assert_eq!((wear.damage, wear.max), (0, 55));
    }
    for v in MODERN {
        let hat = modern(
            v,
            "leather_helmet",
            &[
                // (what is above the colour is not the colour's)
                ("dyed_color", bytes(|w| w.put_i32(0xff12_3456_u32 as i32))),
                ("custom_name", nbt_text("Hat").into()),
                ("item_name", nbt_text("Cap").into()),
                (
                    "lore",
                    bytes(|w| {
                        w.put_varint(2);
                        w.put_slice(&nbt_text("one"));
                        w.put_slice(&nbt_text("two"));
                    }),
                ),
                ("damage", varint(7)),
                ("item_model", bytes(|w| put(w, "ours:hat"))),
            ],
            &[],
        );
        let inv = inventory(v);
        let l = inv.look(&hat);
        assert_eq!(l.dye(), Some(0x12_3456));
        assert_eq!(l.custom_name().unwrap().to_plain_text(), "Hat");
        assert_eq!(l.item_name().unwrap().to_plain_text(), "Cap");
        let lore: Vec<String> = l.lore().iter().map(|c| c.to_plain_text()).collect();
        assert_eq!(lore, ["one", "two"]);
        assert_eq!(l.model().as_deref(), Some("ours:hat"));
        assert_eq!(l.wear().unwrap().damage, 7);
    }
}

#[test]
fn trims() {
    for v in MODERN {
        let inv = inventory(v);
        let known = modern(
            v,
            "iron_helmet",
            &[("trim", Bytes::from_static(&[2, 1]))],
            &[],
        );
        let t = inv.look(&known).trim().unwrap();
        assert_eq!(t.material, "minecraft:gold");
        assert_eq!(t.pattern, "minecraft:sentry");
        // Not in the registry, or no registry at all.
        let unknown = modern(
            v,
            "iron_helmet",
            &[("trim", Bytes::from_static(&[9, 1]))],
            &[],
        );
        assert_eq!(inv.look(&unknown).trim(), None);
        assert_eq!(Inventory::new(v).unwrap().look(&known).trim(), None);
        // Written out in the item.
        let own = modern(
            v,
            "iron_helmet",
            &[(
                "trim",
                bytes(|w| {
                    w.put_varint(0);
                    put(w, "ruby");
                    if matches!(v, Version::V26_1 | Version::V26_2) {
                        w.put_varint(1);
                        put(w, "minecraft:iron");
                        put(w, "ruby_darker");
                    }
                    w.put_slice(&nbt_text("Ruby"));
                    w.put_varint(0);
                    put(w, "ours:waves");
                    w.put_slice(&nbt_text("Waves"));
                    w.put_u8(0);
                }),
            )],
            &[],
        );
        let t = inv.look(&own).trim().unwrap();
        assert_eq!((&*t.material, &*t.pattern), ("ruby", "ours:waves"), "{v:?}");
    }
}

#[test]
fn custom_model_data() {
    let v = Version::V1_16_5;
    let stick = legacy(v, "stick", [("CustomModelData", Tag::Int(1234))]);
    let c = inventory(v).look(&stick).custom_model_data().unwrap();
    assert_eq!(c.floats, [1234.0]);
    // 1.12.2 has no such thing.
    let old = legacy(
        Version::V1_12,
        "stick",
        [("CustomModelData", Tag::Int(1234))],
    );
    assert_eq!(
        inventory(Version::V1_12).look(&old).custom_model_data(),
        None
    );
    for v in MODERN {
        let stick = modern(
            v,
            "stick",
            &[(
                "custom_model_data",
                bytes(|w| {
                    w.put_varint(2);
                    w.put_f32(1.5);
                    w.put_f32(2.0);
                    w.put_varint(1);
                    w.put_u8(1);
                    w.put_varint(1);
                    put(w, "a");
                    w.put_varint(1);
                    w.put_i32(0xff_0000);
                }),
            )],
            &[],
        );
        let c = inventory(v).look(&stick).custom_model_data().unwrap();
        assert_eq!(c.floats, [1.5, 2.0]);
        assert_eq!(c.flags, [true]);
        assert_eq!(c.strings, ["a"]);
        assert_eq!(c.colors, [0xff_0000]);
    }
}

fn enchanted(v: Version, item: &str, key: &str, n: i16) -> Stack {
    let one = |id: Tag| compound([("id", id), ("lvl", Tag::Short(n))]);
    let id = if v == Version::V1_16_5 {
        s("minecraft:sharpness")
    } else {
        Tag::Short(16)
    };
    let all = if n == 0 { vec![] } else { vec![one(id)] };
    legacy(v, item, [(key, list(all))])
}

#[test]
fn enchantments_glint_and_rarity() {
    for v in LEGACY {
        let key = if v == Version::V1_16_5 {
            "Enchantments"
        } else {
            "ench"
        };
        let inv = inventory(v);
        let sword = enchanted(v, "diamond_sword", key, 5);
        let l = inv.look(&sword);
        assert_eq!(l.glint(), Some(true));
        assert_eq!(l.rarity(), Rarity::Rare);
        let e = l.enchantments();
        assert_eq!(e.len(), 1);
        assert_eq!((&*e[0].name, e[0].level), ("minecraft:sharpness", 5));
        assert!(!e[0].stored);
        // An empty list is a server's way to make a 1.8.9 item glitter.
        let empty = enchanted(v, "diamond_sword", key, 0);
        let l = inv.look(&empty);
        assert_eq!(l.glint(), (v == Version::V1_8).then_some(true), "{v:?}");
        assert_eq!(l.rarity() == Rarity::Rare, v == Version::V1_8);
        assert!(l.enchantments().is_empty());
        // A book keeps its enchantments: they give no glint, and its rarity is its own.
        let book = enchanted(v, "enchanted_book", "StoredEnchantments", 3);
        let l = inv.look(&book);
        assert_eq!(l.glint(), None);
        assert_eq!(l.rarity(), Rarity::Uncommon, "{v:?}");
        assert!(l.enchantments()[0].stored);
    }
    for v in MODERN {
        let inv = inventory(v);
        let ench = Bytes::from_static(&[3, 0, 5, 2, 1, 9, 1]);
        let sword = modern(v, "diamond_sword", &[("enchantments", ench.clone())], &[]);
        let l = inv.look(&sword);
        assert_eq!(l.glint(), Some(true));
        assert_eq!(l.rarity(), Rarity::Rare);
        // (the third is not in the registry)
        let names: Vec<_> = (l.enchantments().iter())
            .map(|e| (e.name.clone(), e.level))
            .collect();
        assert_eq!(
            names,
            [("minecraft:sharpness".into(), 5), ("ours:zap".into(), 1)]
        );
        let off = [
            ("enchantments", ench),
            ("enchantment_glint_override", varint(0)),
        ];
        assert_eq!(
            inv.look(&modern(v, "diamond_sword", &off, &[])).glint(),
            Some(false)
        );
        // The star glitters by itself; without its own override it does not.
        let star = modern(v, "nether_star", &[], &[]);
        assert_eq!(inv.look(&star).glint(), None);
        let dull = modern(v, "nether_star", &[], &["enchantment_glint_override"]);
        assert_eq!(inv.look(&dull).glint(), Some(false));
        // A lodestone shows on a compass alone.
        let lodestone = [("lodestone_tracker", Bytes::from_static(&[0, 1]))];
        assert_eq!(
            inv.look(&modern(v, "compass", &lodestone, &[])).glint(),
            Some(true)
        );
        assert_eq!(inv.look(&modern(v, "stick", &lodestone, &[])).glint(), None);
        let book = modern(
            v,
            "enchanted_book",
            &[("stored_enchantments", Bytes::from_static(&[1, 1, 1]))],
            &[],
        );
        let l = inv.look(&book);
        assert_eq!(l.glint(), None);
        let e = l.enchantments();
        assert_eq!((&*e[0].name, e[0].stored), ("minecraft:mending", true));
    }
}

#[test]
fn rarity_of_the_item() {
    use Rarity::{Common, Epic, Rare, Uncommon};
    let of = |v, name: &str, damage| {
        inventory(v)
            .look(&Stack::new(id(v, name), 1, damage))
            .rarity()
    };
    for v in [Version::V1_8, Version::V1_12] {
        assert_eq!(of(v, "golden_apple", 0), Rare);
        assert_eq!(of(v, "golden_apple", 1), Epic);
        assert_eq!(of(v, "record_13", 0), Rare);
        assert_eq!(of(v, "nether_star", 0), Common);
    }
    let v = Version::V1_16_5;
    assert_eq!(of(v, "enchanted_golden_apple", 0), Epic);
    assert_eq!(of(v, "music_disc_pigstep", 0), Rare);
    assert_eq!(of(v, "nether_star", 0), Uncommon);
    assert_eq!(of(v, "diamond", 0), Common);
    // Every name of the table is an item of that version.
    let rare = |r| {
        (0..2000)
            .filter(|&i| {
                let s = Stack::new(i, 1, 0);
                s.item_name(v).is_some() && inventory(v).look(&s).rarity() == r
            })
            .count()
    };
    assert_eq!((rare(Epic), rare(Rare), rare(Uncommon)), (8, 17, 15));
    for v in MODERN {
        assert_eq!(of(v, "nether_star", 0), Rare, "{v:?}");
        let epic = modern(v, "stick", &[("rarity", varint(3))], &[]);
        assert_eq!(inventory(v).look(&epic).rarity(), Epic);
        let plain = modern(v, "nether_star", &[], &["rarity"]);
        assert_eq!(inventory(v).look(&plain).rarity(), Common);
    }
}

const UUID: u128 = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210;

#[test]
fn heads() {
    for v in LEGACY {
        let inv = inventory(v);
        let item = if v == Version::V1_16_5 {
            "player_head"
        } else {
            "skull"
        };
        let named = legacy(v, item, [("SkullOwner", s("Someone"))]);
        let p = inv.look(&named).profile().unwrap();
        assert_eq!(p.name.as_deref(), Some("Someone"));
        assert_eq!((p.id, p.textures), (None, None));
        let id = if v == Version::V1_16_5 {
            Tag::IntArray(vec![
                0x0123_4567,
                0x89ab_cdef_u32 as i32,
                0xfedc_ba98_u32 as i32,
                0x7654_3210,
            ])
        } else {
            s("01234567-89ab-cdef-fedc-ba9876543210")
        };
        let full = legacy(
            v,
            item,
            [(
                "SkullOwner",
                compound([
                    ("Id", id),
                    (
                        "Properties",
                        compound([("textures", list(vec![compound([("Value", s("e30="))])]))]),
                    ),
                ]),
            )],
        );
        let p = inv.look(&full).profile().unwrap();
        assert_eq!(p.name, None);
        assert_eq!(p.id.unwrap().as_u128(), UUID, "{v:?}");
        assert_eq!(p.textures.as_deref(), Some("e30="));
        // A blank name is none.
        let blank = legacy(v, item, [("SkullOwner", s(" "))]);
        assert_eq!(inv.look(&blank).profile(), None);
    }
    for v in MODERN {
        let inv = inventory(v);
        let properties = |w: &mut BytesMut| {
            w.put_varint(2);
            put(w, "other");
            put(w, "x");
            w.put_u8(0);
            put(w, "textures");
            put(w, "e30=");
            w.put_u8(1);
            put(w, "signed");
        };
        let full = bytes(|w| {
            w.put_u8(1);
            w.put_u128(UUID);
            put(w, "Someone");
            properties(w);
            w.put_slice(&[0, 0, 0, 0]);
        });
        let p = inv
            .look(&modern(v, "player_head", &[("profile", full)], &[]))
            .profile()
            .unwrap();
        assert_eq!(p.name.as_deref(), Some("Someone"));
        assert_eq!(p.id.unwrap().as_u128(), UUID);
        assert_eq!(p.textures.as_deref(), Some("e30="));
        assert_eq!(p.skin, None);
        let partial = bytes(|w| {
            w.put_slice(&[0, 0, 0, 0]);
            w.put_u8(1);
            put(w, "ours:entity/skin");
            w.put_slice(&[0, 0, 1, 1]);
        });
        let p = inv
            .look(&modern(v, "player_head", &[("profile", partial)], &[]))
            .profile()
            .unwrap();
        assert_eq!((p.name, p.id, p.textures), (None, None, None));
        assert_eq!(p.skin.as_deref(), Some("ours:entity/skin"));
    }
}

#[test]
fn potions() {
    let v = Version::V1_8;
    let inv = inventory(v);
    let glint = |damage| {
        inv.look(&Stack::new(id(v, "potion"), 1, damage))
            .glint()
            .is_some()
    };
    // Water, awkward, two without an effect; swiftness, and a splash potion of poison.
    assert_eq!([0, 16, 7, 8207].map(glint), [false; 4]);
    assert_eq!([8194, 16388].map(glint), [true; 2]);
    let effect = |v: Version| {
        let id = if v == Version::V1_16_5 { 300 } else { 1 };
        list(vec![compound([
            ("Id", Tag::Byte(id as i8)),
            ("Amplifier", Tag::Byte(1)),
            ("Duration", Tag::Int(600)),
        ])])
    };
    for v in LEGACY {
        let inv = inventory(v);
        let own = legacy(
            v,
            "potion",
            [
                ("CustomPotionEffects", effect(v)),
                ("CustomPotionColor", Tag::Int(0xff)),
            ],
        );
        let l = inv.look(&own);
        assert_eq!(l.glint(), Some(true));
        let p = l.potion().unwrap();
        assert_eq!(p.effects.len(), 1);
        assert_eq!((p.effects[0].amplifier, p.effects[0].duration), (1, 600));
        assert_eq!(p.color, Some(0xff));
        if v != Version::V1_8 {
            let swift = legacy(v, "potion", [("Potion", s("minecraft:swiftness"))]);
            let l = inv.look(&swift);
            assert_eq!(l.glint(), Some(true));
            assert_eq!(
                l.potion().unwrap().potion.as_deref(),
                Some("minecraft:swiftness")
            );
            let water = legacy(v, "potion", [("Potion", s("minecraft:water"))]);
            assert_eq!(inv.look(&water).glint(), None);
        }
    }
    for v in MODERN {
        let swift = (0..50).find(|&i| {
            let s = modern(
                v,
                "potion",
                &[("potion_contents", potion(Some(i), None))],
                &[],
            );
            s.potion(v).as_deref() == Some("swiftness")
        });
        let own = modern(
            v,
            "potion",
            &[("potion_contents", potion(swift, Some(0x00ff_00ff)))],
            &[],
        );
        let inv = inventory(v);
        let l = inv.look(&own);
        // Potions have not glittered since 1.19.4.
        assert_eq!(l.glint(), None);
        let p = l.potion().unwrap();
        assert_eq!(p.potion.as_deref(), Some("minecraft:swiftness"));
        assert_eq!(p.color, Some(0xff_00ff));
        // Registry id 0 is speed, number 1; the effect hidden below it is read over.
        assert_eq!(p.effects.len(), 2);
        assert_eq!(
            (
                p.effects[0].id,
                p.effects[0].amplifier,
                p.effects[0].duration
            ),
            (1, 1, 600)
        );
        assert_eq!((p.effects[1].id, p.effects[1].duration), (3, 20));
    }
}

fn potion(id: Option<i32>, color: Option<i32>) -> Bytes {
    bytes(|w| {
        w.put_u8(id.is_some().into());
        if let Some(id) = id {
            w.put_varint(id);
        }
        w.put_u8(color.is_some().into());
        if let Some(c) = color {
            w.put_i32(c);
        }
        w.put_varint(2);
        w.put_varint(0);
        w.put_varint(1);
        w.put_varint(600);
        w.put_slice(&[0, 1, 1, 1]);
        w.put_varint(0);
        w.put_varint(900);
        w.put_slice(&[0, 1, 1, 0]);
        w.put_varint(2);
        w.put_varint(0);
        w.put_varint(20);
        w.put_slice(&[0, 1, 1, 0]);
        w.put_u8(0);
    })
}

/// The layers of a banner as pattern and dye.
fn layers(b: &Banner) -> Vec<(&str, &str)> {
    b.layers.iter().map(|l| (&*l.pattern, l.dye)).collect()
}

#[test]
fn banners() {
    let layer = |code: &str, color| compound([("Pattern", s(code)), ("Color", Tag::Int(color))]);
    for v in LEGACY {
        let inv = inventory(v);
        let old = v != Version::V1_16_5;
        let banner = legacy(
            v,
            if old { "banner" } else { "red_banner" },
            [(
                "BlockEntityTag",
                compound([(
                    "Patterns",
                    list(vec![layer("bs", 0), layer("zz", 15), layer("cre", 1)]),
                )]),
            )],
        );
        let b = inv.look(&banner).banner().unwrap();
        // Before 1.13 the numbers count from black: 0 is black, 1 red.
        let (zero, one, last) = if old {
            ("black", "red", "white")
        } else {
            ("white", "orange", "black")
        };
        assert_eq!(b.base, old.then_some("black"));
        assert_eq!(
            layers(&b),
            [("stripe_bottom", zero), ("zz", last), ("creeper", one)],
            "{v:?}"
        );
        if v == Version::V1_8 {
            continue; // no shield
        }
        let shield = legacy(
            v,
            "shield",
            [("BlockEntityTag", compound([("Base", Tag::Int(4))]))],
        );
        let b = inv.look(&shield).banner().unwrap();
        assert_eq!(b.base, Some(if old { "blue" } else { "yellow" }));
        assert!(b.layers.is_empty());
    }
    for v in MODERN {
        let inv = inventory(v);
        let shield = modern(
            v,
            "shield",
            &[
                ("base_color", varint(14)),
                (
                    "banner_patterns",
                    bytes(|w| {
                        w.put_varint(4);
                        w.put_slice(&[2, 1, 3, 15, 9, 0]);
                        w.put_varint(0);
                        put(w, "ours:moon");
                        put(w, "block.ours.moon");
                        w.put_varint(4);
                    }),
                ),
            ],
            &[],
        );
        let b = inv.look(&shield).banner().unwrap();
        assert_eq!(b.base, Some("red"));
        assert_eq!(
            layers(&b),
            [
                ("stripe_bottom", "orange"),
                ("ours:star", "black"),
                ("ours:moon", "yellow")
            ]
        );
    }
}

#[test]
fn wear_on_the_old_versions() {
    for v in LEGACY {
        let inv = inventory(v);
        let sword = |unbreakable| {
            let tags = [
                ("Damage", Tag::Int(10)),
                ("Unbreakable", Tag::Byte(unbreakable)),
            ];
            let nbt = legacy(v, "iron_sword", tags).nbt().cloned();
            let damage = if v == Version::V1_16_5 { 0 } else { 10 };
            Stack::new(id(v, "iron_sword"), 1, damage).with_nbt(nbt)
        };
        let (worn, hard) = (sword(0), sword(1));
        let wear = inv.look(&worn).wear().unwrap();
        assert_eq!((wear.damage, wear.max), (10, 250), "{v:?}");
        assert!(!inv.look(&worn).unbreakable());
        assert!(inv.look(&hard).unbreakable());
        assert_eq!(inv.look(&hard).wear(), None);
        // The same without data, and for an item that does not wear.
        let new = Stack::new(id(v, "iron_sword"), 1, 0);
        assert_eq!(inv.look(&new).wear().unwrap().max, 250);
        let stick = legacy(v, "stick", [("Damage", Tag::Int(10))]);
        assert_eq!(inv.look(&stick).wear(), None);
    }
}

#[test]
fn items_in_items() {
    let v = Version::V1_16_5;
    let bow = |charged| {
        legacy(
            v,
            "crossbow",
            [
                ("Charged", Tag::Byte(charged)),
                (
                    "ChargedProjectiles",
                    list(vec![
                        compound([
                            ("id", s("minecraft:tipped_arrow")),
                            ("Count", Tag::Byte(1)),
                            ("tag", compound([("Potion", s("minecraft:poison"))])),
                        ]),
                        compound([("id", s("ours:nothing")), ("Count", Tag::Byte(1))]),
                    ]),
                ),
            ],
        )
    };
    let inv = inventory(v);
    let loaded = inv.look(&bow(1)).charged_projectiles();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].item_name(v), Some("tipped_arrow"));
    assert_eq!(loaded[0].potion(v).as_deref(), Some("minecraft:poison"));
    assert!(inv.look(&bow(0)).charged_projectiles().is_empty());
    for v in MODERN {
        let inv = inventory(v);
        let two = bytes(|w| {
            w.put_varint(2);
            w.put_varint(id(v, "firework_rocket"));
            w.put_varint(1);
            w.put_slice(&[0, 0]);
            w.put_varint(id(v, "arrow"));
            w.put_varint(3);
            w.put_slice(&[1, 0]);
            w.put_varint(wire(v, "rarity"));
            w.put_varint(3);
        });
        let bow = modern(v, "crossbow", &[("charged_projectiles", two.clone())], &[]);
        let loaded = inv.look(&bow).charged_projectiles();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].item_name(v), Some("firework_rocket"));
        assert_eq!(inv.look(&loaded[1]).rarity(), Rarity::Epic);
        let bundle = modern(v, "bundle", &[("bundle_contents", two)], &[]);
        let inside = inv.look(&bundle).bundle().unwrap();
        assert_eq!((inside.len(), inside[1].count()), (2, 3));
    }
}

#[test]
fn books_and_maps() {
    for v in LEGACY {
        let inv = inventory(v);
        let book = legacy(v, "written_book", [("title", s("Mine"))]);
        assert_eq!(inv.look(&book).book_title().as_deref(), Some("Mine"));
        let stick = legacy(v, "stick", [("title", s("Mine"))]);
        assert_eq!(inv.look(&stick).book_title(), None);
    }
    for v in MODERN {
        let inv = inventory(v);
        let book = modern(
            v,
            "written_book",
            &[(
                "written_book_content",
                bytes(|w| {
                    put(w, "Mine");
                    w.put_u8(0);
                    put(w, "Me");
                    w.put_slice(&[0, 0, 0]);
                }),
            )],
            &[],
        );
        assert_eq!(inv.look(&book).book_title().as_deref(), Some("Mine"));
        let map = modern(v, "filled_map", &[("map_id", varint(9))], &[]);
        assert_eq!(inv.look(&map).map_id(), Some(9));
        let hard = modern(v, "iron_sword", &[("unbreakable", Bytes::new())], &[]);
        assert!(inv.look(&hard).unbreakable());
        assert_eq!(inv.look(&hard).wear(), None);
    }
}

/// Everything asked of a stack, whatever its data is.
fn ask_all(inv: &Inventory, stack: &Stack) {
    let l = inv.look(stack);
    let _ = (l.dye(), l.trim(), l.model(), l.custom_model_data());
    let _ = (l.glint(), l.enchantments(), l.profile(), l.potion());
    let _ = (l.banner(), l.bundle(), l.charged_projectiles());
    let _ = (l.map_id(), l.book_title(), l.rarity());
    // What a stack answers by itself is the same.
    let v = inv.version();
    assert_eq!(l.unbreakable(), stack.unbreakable(v));
    let wear = l.wear().map(|w| (w.damage, w.max));
    let max = stack.max_damage(v).filter(|_| stack.is_damageable(v));
    assert_eq!(wear, max.map(|m| (stack.damage_value(v), m)));
    let texts: Vec<_> = (stack.lore(v).iter()).map(|t| t.to_component()).collect();
    assert_eq!(l.lore(), texts);
    for c in (l.custom_name().iter())
        .chain(&l.item_name())
        .chain(&l.lore())
    {
        // (one level of JSON for one of the data, and the cut after 256 KiB)
        assert!(c.to_json().len() < 2 << 20);
        let _ = c.to_plain_text();
    }
}

#[test]
fn hostile_nbt_is_bounded() {
    let mut deep = compound([("Name", s("x"))]);
    for _ in 0..400 {
        deep = compound([("extra", list(vec![deep]))]);
    }
    let long = "\u{e9}".repeat(30_000);
    let keys = [
        "display",
        "SkullOwner",
        "BlockEntityTag",
        "ench",
        "Enchantments",
        "StoredEnchantments",
        "CustomPotionEffects",
        "ChargedProjectiles",
        "CustomModelData",
        "Potion",
        "title",
    ];
    for v in LEGACY {
        let inv = inventory(v);
        let names = ["stick", "potion", "written_book", "filled_map"];
        for key in keys {
            for value in [
                deep.clone(),
                s(&long),
                list(vec![s(&long); 20]),
                list(vec![
                    compound([
                        ("Id", Tag::Long(i64::MIN)),
                        ("id", s(&long))
                    ]);
                    50
                ]),
                Tag::Double(f64::NAN),
                Tag::Long(i64::MAX),
                Tag::IntArray(vec![i32::MIN; 3]),
                compound([
                    ("Name", s(&format!(r#"{{"text":{}"#, "[".repeat(9000)))),
                    ("Lore", list(vec![s(&"[".repeat(20_000)); 20])),
                    ("color", s("red")),
                    ("Id", Tag::IntArray(vec![1])),
                    ("Properties", list(vec![])),
                    ("Patterns", list(vec![s("x")])),
                    ("Base", Tag::Int(-77)),
                ]),
            ] {
                for name in names {
                    let nbt = RawNbt::from_named(&NamedTag {
                        name: String::new(),
                        tag: compound([(key, value.clone()), ("Charged", Tag::Byte(1))]),
                    });
                    // (NBT nested past the protocol's limit never becomes a stack)
                    let Ok(nbt) = nbt else { continue };
                    let stack = Stack::new(id(v, name), 1, -5).with_nbt(Some(nbt));
                    ask_all(&inv, &stack);
                }
            }
        }
    }
}

/// A stack that has one long registry name very often: the server chooses both.
#[test]
fn long_names_are_not_copied_without_end() {
    for v in MODERN {
        let mut inv = Inventory::new(v).unwrap();
        let mut r = Registries::default();
        let long = format!("x:{}", "y".repeat(30_000));
        r.add("minecraft:enchantment", ["minecraft:mending", &long]);
        r.add("minecraft:banner_pattern", ["minecraft:cross", &long]);
        inv.set_registries_modern(r);
        // The short name, then the long one 2000 times.
        let many = |first: [u8; 2], then: [u8; 2]| {
            bytes(|w| {
                w.put_varint(2001);
                w.put_slice(&first);
                w.put_slice(&then.repeat(2000));
            })
        };
        let enchanted = [
            ("enchantments", many([0, 1], [1, 1])),
            ("stored_enchantments", many([0, 1], [1, 1])),
        ];
        let stack = modern(v, "stick", &enchanted, &[]);
        let got = inv.look(&stack).enchantments();
        assert_eq!((&*got[0].name, &got[1].name), ("minecraft:mending", &long));
        let size: usize = got.iter().map(|e| e.name.len()).sum();
        assert!(size < 1 << 16, "{v:?}: {size}");
        let stack = modern(
            v,
            "stick",
            &[("banner_patterns", many([1, 0], [2, 0]))],
            &[],
        );
        let got = inv.look(&stack).banner().unwrap().layers;
        assert_eq!((&*got[0].pattern, &got[1].pattern), ("cross", &long));
        let size: usize = got.iter().map(|l| l.pattern.len()).sum();
        assert!(size < 1 << 16, "{v:?}: {size}");
    }
}

#[test]
fn hostile_components_are_bounded() {
    let deep = |levels: usize| {
        let mut b = vec![10];
        for _ in 0..levels {
            // "extra": [ {
            b.extend_from_slice(&[9, 0, 5]);
            b.extend_from_slice(b"extra");
            b.extend_from_slice(&[10, 0, 0, 0, 1]);
        }
        b.extend(std::iter::repeat_n(0, levels + 1));
        b
    };
    let values: Vec<Vec<u8>> = vec![
        vec![],
        vec![0],
        vec![1],
        vec![0xff; 5],
        vec![0xff, 0xff, 0xff, 0xff, 0x07],
        vec![0xff, 0xff, 0xff, 0xff, 0x07, 0, 0, 0, 0, 0],
        vec![1; 300],
        vec![0; 300],
        vec![0x7f; 300],
        nbt_text(&"x".repeat(60_000)),
        deep(80),
        deep(400),
    ];
    let names = [
        "dyed_color",
        "trim",
        "item_model",
        "custom_model_data",
        "enchantments",
        "stored_enchantments",
        "enchantment_glint_override",
        "profile",
        "potion_contents",
        "banner_patterns",
        "base_color",
        "bundle_contents",
        "charged_projectiles",
        "map_id",
        "custom_name",
        "item_name",
        "lore",
        "rarity",
        "written_book_content",
        "damage",
        "max_damage",
    ];
    for v in MODERN {
        let inv = inventory(v);
        for name in names {
            for value in &values {
                // A patch the wire reader would refuse: as an app may put one together.
                let p = patch(v, &[(wire(v, name), value)], &[]);
                let stack = Stack::new(id(v, "filled_map"), 1, 0);
                ask_all(&inv, &stack.with_data(ItemData::Components(Box::new(p))));
            }
        }
    }
    // The texts of the last one do read.
    let b = Bytes::from(deep(80));
    assert!(AnonNbt::read(&mut Reader::new(&b)).is_ok());
}
