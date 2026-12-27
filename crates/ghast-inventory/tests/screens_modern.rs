//! 26.x special screens through the version-neutral API: menu buttons (enchanting table,
//! stonecutter, lectern), villager offers, the anvil's cost and the creative item menu and
//! slot setter. Each test runs on every enabled 26.x version. Also the enchanting table's
//! button on the legacy versions.

use ghast_inventory::{Inventory, Outgoing, Stack, Version};

#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
mod modern_screens {
    use super::*;
    use bytes::{BufMut, BytesMut};
    use bytestring::ByteString;
    use ghast_inventory::modern;
    use ghast_inventory::{Click, ClickError, CreativePacket};

    /// The modern versions this build has.
    fn versions() -> Vec<Version> {
        [
            Version::V26_1,
            Version::V26_2,
            Version::V26_3,
            Version::V26_4,
        ]
        .into_iter()
        .filter(|v| v.is_enabled())
        .collect()
    }

    fn id(v: Version, name: &str) -> i32 {
        modern::item_id(v, name).expect(name)
    }

    fn item(v: Version, name: &str, count: i32) -> Stack {
        Stack::new(id(v, name), count, 0)
    }

    fn menu(v: Version, name: &str) -> i32 {
        (0..256)
            .find(|&m| modern::menu_name(v, m) == Some(name))
            .unwrap_or_else(|| panic!("menu {name}"))
    }

    /// Every version has its own table of default components.
    #[test]
    fn item_defaults() {
        for v in versions() {
            let d = modern::defaults(v, id(v, "diamond_sword")).expect("defaults");
            assert_eq!(
                (d.name, d.max_stack_size, d.max_damage),
                ("diamond_sword", 1, 1561),
                "{v:?}"
            );
            assert!(modern::defaults(v, -1).is_none(), "{v:?}");
            assert!(modern::defaults(v, modern::item_count(v) as i32).is_none());
        }
    }

    /// An inventory with window 1 of menu `name` open and its own slots set to `slots`.
    fn open(v: Version, name: &str, slots: &[Option<Stack>]) -> Inventory {
        let mut inv = Inventory::new(v).unwrap();
        inv.on_window_items_modern(0, 1, vec![None; 46], None);
        inv.on_open_screen_modern(1, menu(v, name), ByteString::from_static("{}"));
        let mut items = slots.to_vec();
        items.extend(std::iter::repeat_n(None, 36));
        inv.on_window_items_modern(1, 1, items, None);
        inv.tick();
        inv.drain_events();
        inv
    }

    /// The title keeps its look; its text is the plain one, as before.
    #[test]
    fn title_component() {
        use ghast_protocol::nbt::{AnonNbt, Compound, Tag};
        let s = |v: &str| Tag::String(v.into());
        let title = AnonNbt::from_tag(&Tag::Compound(Compound(vec![
            ("translate".into(), s("container.chest")),
            ("color".into(), s("dark_red")),
        ])))
        .unwrap();
        for v in versions() {
            let mut inv = Inventory::new(v).unwrap();
            let chest = menu(v, "generic_9x3");
            inv.on_open_screen_titled_modern(2, chest, &title);
            let w = inv.window().expect("open");
            assert_eq!((w.id(), &**w.title()), (2, "container.chest"));
            assert_eq!(w.menu_modern(), Some(chest));
            assert_eq!(
                w.title_component().to_json(),
                r#"{"translate":"container.chest","color":"dark_red"}"#
            );
            // Without the component: the text.
            inv.on_open_screen_modern(3, chest, ByteString::from_static("Loot \"x\""));
            let w = inv.window().expect("open");
            assert_eq!(w.title_component().to_json(), r#""Loot \"x\"""#);
        }
    }

    fn button(window_id: i32, button: i32) -> Option<Outgoing> {
        Some(Outgoing::ButtonClick { window_id, button })
    }

    fn varint(b: &mut BytesMut, mut v: i32) {
        loop {
            let byte = (v & 0x7f) as u8;
            v = ((v as u32) >> 7) as i32;
            if v == 0 {
                b.put_u8(byte);
                return;
            }
            b.put_u8(byte | 0x80);
        }
    }

    /// The enchanting table sends an option only when the client's own check passes.
    #[test]
    fn enchanting_buttons() {
        for v in versions() {
            let mut inv = open(
                v,
                "enchantment",
                &[
                    Some(item(v, "diamond_sword", 1)),
                    Some(item(v, "lapis_lazuli", 2)),
                ],
            );
            inv.set_creative(false);
            inv.set_experience_level(10);
            for (k, cost) in [(0, 5), (1, 0), (2, 30)] {
                inv.on_window_property(1, k, cost);
            }
            assert_eq!(inv.click_button(0), Ok(button(1, 0)), "{v:?}");
            // no cost offered
            assert_eq!(inv.click_button(1), Ok(None), "{v:?}");
            // two lapis, level 10: not enough for option 3 (cost 30)
            assert_eq!(inv.click_button(2), Ok(None), "{v:?}");
            assert_eq!(inv.click_button(3), Ok(None), "{v:?}");
            assert_eq!(inv.click_button(-1), Ok(None), "{v:?}");
            inv.on_set_slot_modern(1, 2, 1, Some(item(v, "lapis_lazuli", 3)));
            assert_eq!(inv.click_button(2), Ok(None), "{v:?} level");
            inv.set_experience_level(30);
            assert_eq!(inv.click_button(2), Ok(button(1, 2)), "{v:?}");
            // creative mode: no lapis or level needed
            inv.on_set_slot_modern(1, 3, 1, None);
            inv.set_experience_level(0);
            assert_eq!(inv.click_button(0), Ok(None), "{v:?} no lapis");
            inv.set_creative(true);
            assert_eq!(inv.click_button(0), Ok(button(1, 0)), "{v:?} creative");
            // no item: nothing to enchant
            inv.on_set_slot_modern(1, 4, 0, None);
            assert_eq!(inv.click_button(0), Ok(None), "{v:?} no item");
            // the client changes nothing itself
            let o = inv.click_button(0);
            assert_eq!(o, Ok(None));
            let raw = inv.encode_modern(&Outgoing::ButtonClick {
                window_id: 1,
                button: 0,
            });
            assert!(raw.is_some(), "{v:?} encodes");
        }
    }

    /// `update_recipes` with no property sets and these stonecutter recipe inputs (an empty
    /// slot display each).
    fn recipes_raw(v: Version, inputs: &[&[i32]]) -> ghast_protocol::RawPacket {
        let mut b = BytesMut::new();
        varint(&mut b, 0);
        varint(&mut b, inputs.len() as i32);
        for ids in inputs {
            varint(&mut b, ids.len() as i32 + 1);
            for &i in *ids {
                varint(&mut b, i);
            }
            varint(&mut b, 0);
        }
        let id = declare_recipes_id(v);
        ghast_protocol::RawPacket::new(id, b.freeze())
    }

    fn declare_recipes_id(v: Version) -> i32 {
        match v {
            #[cfg(feature = "v26_1")]
            Version::V26_1 => ghast_protocol::v26_1::play::clientbound::id::DECLARE_RECIPES,
            #[cfg(feature = "v26_2")]
            Version::V26_2 => ghast_protocol::v26_2::play::clientbound::id::DECLARE_RECIPES,
            #[cfg(feature = "v26_3")]
            Version::V26_3 => ghast_protocol::v26_3::play::clientbound::id::DECLARE_RECIPES,
            #[cfg(feature = "v26_4")]
            Version::V26_4 => ghast_protocol::v26_4::play::clientbound::id::DECLARE_RECIPES,
            _ => unreachable!(),
        }
    }

    /// The stonecutter's recipe buttons: only those of the input's list, never the selected
    /// one again; the client's result empties until the server sends it.
    #[test]
    fn stonecutter_buttons() {
        for v in versions() {
            let (stone, cobble) = (id(v, "stone"), id(v, "cobblestone"));
            let mut inv = Inventory::new(v).unwrap();
            inv.apply_raw_modern(&recipes_raw(v, &[&[stone], &[cobble], &[stone, cobble]]))
                .unwrap();
            inv.on_window_items_modern(0, 1, vec![None; 46], None);
            inv.on_open_screen_modern(1, menu(v, "stonecutter"), ByteString::from_static("{}"));
            // no input: the screen shows no buttons
            assert_eq!(inv.click_button(0), Ok(None), "{v:?}");
            let mut items = vec![Some(item(v, "stone", 4)), None];
            items.extend(std::iter::repeat_n(None, 36));
            inv.on_window_items_modern(1, 1, items, None);
            assert_eq!(inv.click_button(0), Ok(button(1, 0)), "{v:?}");
            // already selected
            assert_eq!(inv.click_button(0), Ok(None), "{v:?}");
            // stone has two recipes
            assert_eq!(inv.click_button(2), Ok(None), "{v:?}");
            assert_eq!(inv.click_button(-1), Ok(None), "{v:?}");
            // the server's result, then another recipe: the client's result empties
            inv.on_set_slot_modern(1, 2, 1, Some(item(v, "stone_slab", 2)));
            assert_eq!(inv.slot(1), Some(&item(v, "stone_slab", 2)), "{v:?}");
            assert_eq!(inv.click_button(1), Ok(button(1, 1)), "{v:?}");
            assert_eq!(inv.slot(1), None, "{v:?}");
            // the server's selection (data slot 0)
            inv.on_window_property(1, 0, 0);
            assert_eq!(inv.click_button(0), Ok(None), "{v:?}");
            // a new input resets the selection
            inv.on_window_property(1, 0, 1);
            inv.on_set_slot_modern(1, 3, 0, Some(item(v, "cobblestone", 1)));
            assert_eq!(inv.click_button(1), Ok(button(1, 1)), "{v:?}");
            assert_eq!(inv.click_button(2), Ok(None), "{v:?}");
        }
    }

    /// The lectern's buttons go out as they are.
    #[test]
    fn lectern_buttons() {
        for v in versions() {
            let mut inv = open(v, "lectern", &[Some(item(v, "written_book", 1))]);
            assert_eq!(inv.click_button(1), Ok(button(1, 1)), "{v:?}");
            assert_eq!(inv.click_button(3), Ok(button(1, 3)), "{v:?}");
            assert_eq!(inv.click_button(103), Ok(button(1, 103)), "{v:?}");
            assert_eq!(inv.click_button(0), Ok(None), "{v:?}");
            let mut chest = open(v, "generic_9x3", &vec![None; 27]);
            assert_eq!(chest.click_button(0), Err(ClickError::NoScreen), "{v:?}");
        }
    }

    fn cost(b: &mut BytesMut, item: i32, count: i32) {
        varint(b, item);
        varint(b, count);
        varint(b, 0);
    }

    /// `merchant_offers` for window 1: bread for 5 emeralds (used twice), and an emerald for
    /// 20 wheat and a stick (out of stock).
    fn offers_body(v: Version) -> bytes::Bytes {
        let mut b = BytesMut::new();
        varint(&mut b, 1);
        varint(&mut b, 2);
        cost(&mut b, id(v, "emerald"), 5);
        // result: count, id, no added / removed components
        for x in [1, id(v, "bread"), 0, 0] {
            varint(&mut b, x);
        }
        b.put_u8(0); // no second cost
        b.put_u8(0); // in stock
        for x in [2, 12, 3, -1] {
            b.put_i32(x);
        }
        b.put_f32(0.05);
        b.put_i32(4);
        cost(&mut b, id(v, "wheat"), 20);
        for x in [1, id(v, "emerald"), 0, 0] {
            varint(&mut b, x);
        }
        b.put_u8(1);
        cost(&mut b, id(v, "stick"), 1);
        b.put_u8(1); // out of stock
        for x in [0, 16, 2, 0] {
            b.put_i32(x);
        }
        b.put_f32(0.05);
        b.put_i32(0);
        b.freeze()
    }

    #[test]
    fn trade_offers() {
        for v in versions() {
            let mut inv = open(v, "merchant", &[None, None, None]);
            assert!(inv.trade_offers().is_none(), "{v:?}");
            inv.on_merchant_offers_modern(&offers_body(v));
            let o = inv.trade_offers().expect("offers");
            assert_eq!(o.len(), 2, "{v:?}");
            assert_eq!(o[0].first, Some(item(v, "emerald", 5)), "{v:?}");
            assert_eq!(o[0].second, None, "{v:?}");
            assert_eq!(o[0].result, Some(item(v, "bread", 1)), "{v:?}");
            assert_eq!((o[0].uses, o[0].max_uses, o[0].xp), (2, 12, 3), "{v:?}");
            assert_eq!((o[0].special_price, o[0].demand), (-1, 4), "{v:?}");
            assert_eq!(o[0].price_multiplier, 0.05, "{v:?}");
            assert!(!o[0].disabled(), "{v:?}");
            assert_eq!(o[1].second, Some(item(v, "stick", 1)), "{v:?}");
            // out of stock: uses = max uses
            assert_eq!(o[1].uses, 16, "{v:?}");
            assert!(o[1].disabled(), "{v:?}");
            // another screen: none
            let chest = open(v, "generic_9x3", &vec![None; 27]);
            assert!(chest.trade_offers().is_none(), "{v:?}");
        }
    }

    /// Taking the trade output counts a use on the client, in the public offers too.
    #[test]
    fn trade_use_counted() {
        for v in versions() {
            let mut inv = open(v, "merchant", &[None, None, None]);
            inv.on_merchant_offers_modern(&offers_body(v));
            let mut items = vec![Some(item(v, "emerald", 5)), None, None];
            items.extend(std::iter::repeat_n(None, 36));
            inv.on_window_items_modern(1, 2, items, None);
            assert_eq!(inv.slot(2), Some(&item(v, "bread", 1)), "{v:?} output");
            inv.click(Click::QuickMove {
                slot: 2,
                right: false,
            })
            .unwrap();
            assert_eq!(inv.trade_offers().unwrap()[0].uses, 3, "{v:?}");
        }
    }

    /// `merchant_offers` for window 1: 1 emerald for each `(cost item, count)`.
    fn emerald_offers(v: Version, costs: &[(&str, i32)]) -> bytes::Bytes {
        let mut b = BytesMut::new();
        varint(&mut b, 1);
        varint(&mut b, costs.len() as i32);
        for &(name, count) in costs {
            cost(&mut b, id(v, name), count);
            for x in [1, id(v, "emerald"), 0, 0] {
                varint(&mut b, x);
            }
            b.put_u8(0); // no second cost
            b.put_u8(0); // in stock
            for x in [0, 12, 2, 0] {
                b.put_i32(x);
            }
            b.put_f32(0.05);
            b.put_i32(0);
        }
        b.freeze()
    }

    /// A new offer list while a trade is laid out: `MerchantContainer.activeOffer` is still the
    /// old offer, so the output can be taken (26.3 asks that offer whether it is paid for).
    /// Emptying the output slot looks the payment up in the new list before `onTake` charges,
    /// so the new price is paid, or nothing when no new offer matches.
    #[test]
    fn trade_survives_a_new_offer_list() {
        type Costs = &'static [(&'static str, i32)];
        // the new list, the wheat left of 30, the uses counted in the new list
        let cases: [(Costs, i32, &[i32]); 3] = [
            (&[], 30, &[]),
            (&[("dirt", 3)], 30, &[0]),
            (&[("dirt", 3), ("wheat", 1)], 29, &[0, 1]),
        ];
        for v in versions() {
            for (new, left, uses) in cases {
                let mut inv = open(v, "merchant", &[None, None, None]);
                inv.on_merchant_offers_modern(&emerald_offers(v, &[("bread", 1), ("wheat", 20)]));
                let mut items = vec![Some(item(v, "wheat", 30)), None, None];
                items.extend(std::iter::repeat_n(None, 36));
                inv.on_window_items_modern(1, 2, items, None);
                assert_eq!(inv.slot(2), Some(&item(v, "emerald", 1)), "{v:?} output");
                inv.on_merchant_offers_modern(&emerald_offers(v, new));
                inv.tick();
                inv.click(Click::Pickup {
                    slot: 2,
                    right: false,
                })
                .unwrap();
                assert_eq!(inv.cursor(), Some(&item(v, "emerald", 1)), "{v:?} {new:?}");
                assert_eq!(inv.slot(0), Some(&item(v, "wheat", left)), "{v:?} {new:?}");
                let counted: Vec<i32> = inv
                    .trade_offers()
                    .unwrap_or_default()
                    .iter()
                    .map(|o| o.uses)
                    .collect();
                assert_eq!(counted, uses, "{v:?} {new:?}");
            }
        }
    }

    /// The recipe book: only the screens that have one take a placed recipe.
    #[test]
    fn place_recipe() {
        for v in versions() {
            let mut inv = Inventory::new(v).unwrap();
            inv.on_window_items_modern(0, 1, vec![None; 46], None);
            assert_eq!(
                inv.place_recipe_modern(5, false),
                Err(ClickError::NoScreen),
                "{v:?}"
            );
            inv.open_inventory().unwrap();
            inv.tick();
            let o = inv.place_recipe_modern(5, true).unwrap();
            assert_eq!(
                o,
                Outgoing::PlaceRecipe {
                    window_id: 0,
                    display_id: 5,
                    make_all: true
                },
                "{v:?}"
            );
            assert_eq!(
                inv.place_recipe_modern(5, true),
                Err(ClickError::SameTick),
                "{v:?}"
            );
            // window id, display id (VarInts), make all
            let raw = inv.encode_modern(&o).unwrap();
            assert_eq!(&raw.body[..], &[0, 5, 1], "{v:?}");
            for (name, n) in [("crafting", 10), ("furnace", 3), ("smoker", 3)] {
                let mut c = open(v, name, &vec![None; n]);
                assert_eq!(
                    c.place_recipe_modern(300, false),
                    Ok(Outgoing::PlaceRecipe {
                        window_id: 1,
                        display_id: 300,
                        make_all: false
                    }),
                    "{v:?} {name}"
                );
            }
            let mut chest = open(v, "generic_9x3", &vec![None; 27]);
            assert_eq!(
                chest.place_recipe_modern(5, false),
                Err(ClickError::NoScreen),
                "{v:?}"
            );
            // the creative screen has no recipe book
            let mut cr = creative(v);
            assert_eq!(
                cr.place_recipe_modern(5, false),
                Err(ClickError::NoScreen),
                "{v:?}"
            );
        }
    }

    #[test]
    fn anvil_cost() {
        for v in versions() {
            let mut inv = open(v, "anvil", &[None, None, None]);
            assert_eq!(inv.anvil_cost(), Some(0), "{v:?}");
            inv.on_window_property(1, 0, 7);
            assert_eq!(inv.anvil_cost(), Some(7), "{v:?}");
            let chest = open(v, "generic_9x3", &vec![None; 27]);
            assert_eq!(chest.anvil_cost(), None, "{v:?}");
        }
    }

    /// The player's id in the entity type registry.
    const PLAYER: [(Version, i32); 4] = [
        (Version::V26_1, 155),
        (Version::V26_2, 156),
        (Version::V26_3, 159),
        (Version::V26_4, 161),
    ];

    /// `equippable` for the head: `allowed_entities` as given, then `swappable` and the flags.
    fn hat(v: Version, allowed: &[u8], swappable: bool) -> Vec<u8> {
        let mut b = vec![4]; // slot: head
        let sound = |b: &mut Vec<u8>| {
            if v == Version::V26_4 {
                b.push(1);
            }
            b.push(1); // registry id 0
        };
        sound(&mut b);
        b.extend([0, 0]); // no asset, no camera overlay
        b.extend(allowed);
        b.extend([1, u8::from(swappable), 1, 0, 0]);
        sound(&mut b);
        b
    }

    fn patched(v: Version, name: &str, parts: &[(&str, &[u8])], removed: &[&str]) -> Stack {
        let kind = |n: &str| modern::component_id(v, n).expect(n);
        let mut b = BytesMut::new();
        varint(&mut b, 1);
        varint(&mut b, id(v, name));
        varint(&mut b, parts.len() as i32);
        varint(&mut b, removed.len() as i32);
        for (n, value) in parts {
            varint(&mut b, kind(n));
            b.extend_from_slice(value);
        }
        for n in removed {
            varint(&mut b, kind(n));
        }
        let b = b.freeze();
        let mut r = ghast_protocol::Reader::new(&b);
        use ghast_protocol::types::slot::v775::ItemStack;
        let s = match v {
            #[cfg(feature = "v26_1")]
            Version::V26_1 => ItemStack::read(&mut r),
            #[cfg(feature = "v26_2")]
            Version::V26_2 => ItemStack::read_776(&mut r),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => ItemStack::read_777(&mut r),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => ItemStack::read_778(&mut r),
            _ => unreachable!("not in this build"),
        };
        assert_eq!(r.position(), b.len(), "{v:?}: the whole stack is read");
        Stack::from_v775(s.expect("a stack").expect("not empty"))
    }

    /// `Item.use` equips a patched `equippable` only when it is swappable, a player may wear it
    /// and the item is not consumed instead.
    #[test]
    fn right_click_equips_patched_items() {
        for v in versions() {
            let equips = |s: Stack| {
                let mut inv = Inventory::new(v).unwrap();
                let mut slots = vec![None; 46];
                slots[36] = Some(s.clone());
                inv.on_window_items_modern(0, 1, slots, None);
                let equips = inv.use_equips(false, false);
                assert_eq!(inv.equip_from_hand(false, false), equips, "{v:?}");
                assert_eq!(inv.held().is_none(), equips, "{v:?}");
                assert_eq!(inv.armor(0).is_some(), equips, "{v:?}");
                equips
            };
            let with = |item: &str, value: &[u8]| patched(v, item, &[("equippable", value)], &[]);
            let anyone: &[u8] = &[0];
            assert!(equips(with("paper", &hat(v, anyone, true))), "{v:?}");
            assert!(!equips(with("paper", &hat(v, anyone, false))), "{v:?}");
            assert!(!equips(with("diamond_helmet", &hat(v, anyone, false))));
            // the patch decides, not the item: a carved pumpkin is not swappable by default
            assert!(!equips(item(v, "carved_pumpkin", 1)), "{v:?}");
            assert!(equips(with("carved_pumpkin", &hat(v, anyone, true))));
            assert!(!equips(patched(v, "diamond_helmet", &[], &["equippable"])));
            // allowed_entities: the player's id, another one, a tag
            let list = |id: i32| {
                let mut b = BytesMut::new();
                b.extend_from_slice(&[1, 2]);
                varint(&mut b, id);
                b.to_vec()
            };
            let player = PLAYER.iter().find(|p| p.0 == v).unwrap().1;
            assert!(equips(with("paper", &hat(v, &list(player), true))), "{v:?}");
            assert!(!equips(with("paper", &hat(v, &list(player), false))));
            assert!(!equips(with("paper", &hat(v, &list(0), true))), "{v:?}");
            let tag = b"\x01\x00\x10minecraft:undead";
            assert!(!equips(with("paper", &hat(v, tag, true))), "{v:?}");
            // food is eaten first
            assert!(!equips(with("apple", &hat(v, anyone, true))), "{v:?}");
        }
    }

    /// `StringUtil.isBlank`: every kind of space, but not U+0085.
    #[test]
    fn anvil_names_of_spaces() {
        for v in versions() {
            let named = |name: &str| {
                let sword = item(v, "diamond_sword", 1);
                let mut inv = open(v, "anvil", &[Some(sword), None, None]);
                inv.anvil_rename_modern(name).unwrap();
                inv.anvil_cost() == Some(1)
            };
            for name in ["x", "\u{85}", "\u{a0}x"] {
                assert!(named(name), "{v:?} {name:?}");
            }
            for name in [" ", "\u{a0}", "\u{2007}", "\u{202f}", "\u{3000}"] {
                assert!(!named(name), "{v:?} {name:?}");
            }
        }
    }

    /// The creative inventory screen open with an empty inventory.
    fn creative(v: Version) -> Inventory {
        let mut inv = Inventory::new(v).unwrap();
        inv.set_creative(true);
        inv.on_window_items_modern(0, 1, vec![None; 46], None);
        inv.tick();
        inv.open_inventory().unwrap();
        inv.tick();
        inv.drain_events();
        inv
    }

    fn sets(o: Outgoing) -> Vec<(i16, Option<Stack>)> {
        let Outgoing::Creative(p) = o else {
            panic!("{o:?}")
        };
        p.into_iter()
            .filter_map(|p| match p {
                CreativePacket::SetSlot { slot, item } => Some((slot, item)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn creative_menu() {
        for v in versions() {
            let carrot = item(v, "golden_carrot", 1);
            let mut inv = Inventory::new(v).unwrap();
            assert_eq!(
                inv.creative_menu_click(
                    Some(carrot.clone()),
                    Click::Pickup {
                        slot: 0,
                        right: false
                    }
                ),
                Err(ClickError::NoScreen),
                "{v:?}"
            );
            let mut inv = creative(v);
            // a number key: a full stack into the hotbar, sent by window 0's listener
            let o = inv
                .creative_menu_click(Some(carrot.clone()), Click::Swap { slot: 0, hotbar: 2 })
                .unwrap();
            assert_eq!(sets(o), vec![(38, Some(carrot.with_count(64)))], "{v:?}");
            assert_eq!(inv.window0_slot(38), Some(&carrot.with_count(64)), "{v:?}");
            inv.tick();
            // pick up one, one more, shift: a full stack, right: one less
            let pick = |inv: &mut Inventory, quick: bool, right: bool| {
                let c = if quick {
                    Click::QuickMove { slot: 0, right }
                } else {
                    Click::Pickup { slot: 0, right }
                };
                let o = inv.creative_menu_click(Some(carrot.clone()), c).unwrap();
                assert_eq!(sets(o), vec![]);
                inv.tick();
                inv.cursor().map_or(0, |c| c.count())
            };
            assert_eq!(pick(&mut inv, false, false), 1, "{v:?}");
            assert_eq!(pick(&mut inv, false, false), 2, "{v:?}");
            assert_eq!(pick(&mut inv, true, false), 64, "{v:?}");
            assert_eq!(pick(&mut inv, false, true), 63, "{v:?}");
            // into the inventory with an ordinary click: window 0 sends the slot
            let o = inv
                .click(Click::Pickup {
                    slot: 9,
                    right: false,
                })
                .unwrap();
            assert_eq!(sets(o), vec![(9, Some(carrot.with_count(63)))], "{v:?}");
            assert_eq!(inv.cursor(), None, "{v:?}");
            inv.tick();
            // middle click: a full stack onto the empty cursor
            let o = inv
                .creative_menu_click(Some(carrot.clone()), Click::Clone { slot: 0 })
                .unwrap();
            assert_eq!(sets(o), vec![], "{v:?}");
            assert_eq!(inv.cursor(), Some(&carrot.with_count(64)), "{v:?}");
            inv.tick();
            // another item with the left button: the cursor empties
            let o = inv
                .creative_menu_click(
                    Some(item(v, "stone", 1)),
                    Click::Pickup {
                        slot: 0,
                        right: false,
                    },
                )
                .unwrap();
            assert_eq!(sets(o), vec![], "{v:?}");
            assert_eq!(inv.cursor(), None, "{v:?}");
            inv.tick();
            // the drop key drops a copy of one
            let o = inv
                .creative_menu_click(
                    Some(carrot.clone()),
                    Click::Drop {
                        slot: 0,
                        all: false,
                    },
                )
                .unwrap();
            assert_eq!(sets(o), vec![(-1, Some(carrot.clone()))], "{v:?}");
            inv.tick();
            // the off hand key; other keys are not hotbar keys
            let o = inv
                .creative_menu_click(
                    Some(carrot.clone()),
                    Click::Swap {
                        slot: 0,
                        hotbar: 40,
                    },
                )
                .unwrap();
            assert_eq!(sets(o), vec![(45, Some(carrot.with_count(64)))], "{v:?}");
            inv.tick();
            assert_eq!(
                inv.creative_menu_click(
                    Some(carrot.clone()),
                    Click::Swap {
                        slot: 0,
                        hotbar: 12
                    }
                ),
                Err(ClickError::InvalidButton),
                "{v:?}"
            );
        }
    }

    #[test]
    fn creative_set_slot() {
        for v in versions() {
            let diamonds = item(v, "diamond", 64);
            let mut inv = Inventory::new(v).unwrap();
            inv.on_window_items_modern(0, 1, vec![None; 46], None);
            assert_eq!(
                inv.creative_set_slot_modern(36, Some(diamonds.clone())),
                Err(ClickError::NotCreative),
                "{v:?}"
            );
            inv.set_creative(true);
            // no screen needed; the mirror follows
            let o = inv
                .creative_set_slot_modern(36, Some(diamonds.clone()))
                .unwrap();
            assert_eq!(sets(o), vec![(36, Some(diamonds.clone()))], "{v:?}");
            assert_eq!(inv.window0_slot(36), Some(&diamonds), "{v:?}");
            assert!(inv.drain_events().player_changed, "{v:?}");
            let o = inv.creative_set_slot_modern(36, None).unwrap();
            assert_eq!(sets(o), vec![(36, None)], "{v:?}");
            assert_eq!(inv.window0_slot(36), None, "{v:?}");
            for bad in [0, 46, -1] {
                assert_eq!(
                    inv.creative_set_slot_modern(bad, Some(diamonds.clone())),
                    Err(ClickError::InvalidSlot),
                    "{v:?} {bad}"
                );
            }
            assert_eq!(
                inv.creative_set_slot_modern(36, Some(item(v, "diamond", 65))),
                Err(ClickError::InvalidSlot),
                "{v:?}"
            );
            // with a container open too
            let mut c = open(v, "generic_9x3", &vec![None; 27]);
            c.set_creative(true);
            c.creative_set_slot_modern(45, Some(diamonds.clone()))
                .unwrap();
            assert_eq!(c.window0_slot(45), Some(&diamonds), "{v:?}");
        }
    }
}

/// The enchanting table's buttons on the legacy versions: the same client-side check.
#[test]
fn legacy_enchanting_buttons() {
    use ghast_inventory::WindowKind;
    for v in [Version::V1_8, Version::V1_12, Version::V1_16_5] {
        if !v.is_enabled() {
            continue;
        }
        let mut inv = Inventory::new(v).unwrap();
        inv.on_open_window(1, Some(WindowKind::Enchanting), "{}".into());
        let mut items = vec![Some(Stack::new(276, 1, 0)), Some(Stack::new(351, 1, 4))];
        items.extend(std::iter::repeat_n(None, 36));
        inv.on_window_items(1, items);
        inv.set_experience_level(3);
        for (k, cost) in [(0, 2), (1, 3), (2, 0)] {
            inv.on_window_property(1, k, cost);
        }
        assert_eq!(
            inv.click_button(0),
            Ok(Some(Outgoing::ButtonClick {
                window_id: 1,
                button: 0
            })),
            "{v:?}"
        );
        // one lapis only
        assert_eq!(inv.click_button(1), Ok(None), "{v:?}");
        assert_eq!(inv.click_button(2), Ok(None), "{v:?}");
        inv.set_creative(true);
        assert!(inv.click_button(1).unwrap().is_some(), "{v:?} creative");
        // no cost: refused even in creative mode
        assert_eq!(inv.click_button(2), Ok(None), "{v:?}");
    }
}
