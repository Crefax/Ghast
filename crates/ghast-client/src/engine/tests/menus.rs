//! The legacy special menus through the connection's packet path: the server's `open_window`
//! reaches the inventory as the version's `inventory_packet` decodes it, the inventory builds that
//! menu's model, and a behaviour's click in the menu is predicted (sent at once, slots changed
//! like the vanilla client) instead of refused. The click rules themselves are proven against
//! the vanilla client by `ghast-inventory`'s oracle replays.

use super::tests::{Script, engine, join};
use super::*;
use crate::version::{ClientVersion, V1_8, V1_12_2, V1_16_5};
use ghast_inventory::{Click, SlotKind, Stack};
use ghast_protocol::RawPacket;

/// A 1.8 `open_window` as the server sends it.
fn open_1_8(id: u8, ty: &str, slots: u8) -> RawPacket {
    use ghast_protocol::v1_8::play::clientbound as cb;
    RawPacket::from_packet(&cb::OpenWindow {
        window_id: id,
        inventory_type: ty.into(),
        window_title: "{\"text\":\"\"}".into(),
        slot_count: slots,
        entity_id: None,
    })
    .unwrap()
}

/// A 1.12.2 `open_window` as the server sends it.
fn open_1_12(id: u8, ty: &str, slots: u8) -> RawPacket {
    use ghast_protocol::v1_12_2::play::clientbound as cb;
    RawPacket::from_packet(&cb::OpenWindow {
        window_id: id,
        inventory_type: ty.into(),
        window_title: "{\"text\":\"\"}".into(),
        slot_count: slots,
        entity_id: None,
    })
    .unwrap()
}

/// A 1.16.5 `open_window` (menu type registry id) as the server sends it.
fn open_1_16(id: i32, menu: i32) -> RawPacket {
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    RawPacket::from_packet(&cb::OpenWindow {
        window_id: id,
        inventory_type: menu,
        window_title: "{\"text\":\"\"}".into(),
    })
    .unwrap()
}

/// A 1.16.5 item registry id.
fn id16(name: &str) -> i32 {
    i32::from(ghast_data::v1_16_5::Item::from_name(name).unwrap().id())
}

/// Opens the window through the connection's path and fills it; returns the engine.
fn opened<V: ClientVersion>(
    v: GameVersion,
    raw: &RawPacket,
    id: i32,
    container: Vec<Option<Stack>>,
    player: &[(usize, Stack)],
) -> Engine<Box<dyn Sim>> {
    let mut e = engine(v);
    join(&mut e);
    assert!(
        V::inventory_packet(e.inventory_mut(), raw)
            .unwrap()
            .is_none()
    );
    e.handle(Inbound::OpenWindow(id));
    let n = container.len();
    let mut items = container;
    items.resize(n + 36, None);
    for (k, s) in player {
        // PlayerInventory index k: main 9..36 at n + k - 9, hotbar 0..9 at n + 27 + k
        let at = if *k < 9 { n + 27 + k } else { n + k - 9 };
        items[at] = Some(s.clone());
    }
    e.inventory_mut().on_window_items(id, items);
    e
}

/// Runs `click` on the first tick and returns what the tick sent.
fn click_once(e: &mut Engine<Box<dyn Sim>>, click: Click) -> Vec<Outbound> {
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut done = false;
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if !done {
            done = true;
            ctx.click(click)
                .unwrap_or_else(|r| panic!("{click:?} refused: {r:?}"));
        }
    });
    e.tick(&mut b, t0);
    let _ = b;
    std::mem::take(e.outbound())
}

fn clicked(out: &[Outbound]) -> bool {
    out.iter()
        .any(|o| matches!(o, Outbound::Inventory(ghast_inventory::Outgoing::Click(_))))
}

/// 1.8.9 brewing stand: shift-clicking nether wart from the hotbar fills the empty ingredient
/// slot; a stack of glass bottles lands whole in the first bottle slot (1.8's `insertItem`).
#[test]
fn brewing_stand_1_8_9() {
    let mut e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_1_8(3, "minecraft:brewing_stand", 4),
        3,
        vec![None, Some(Stack::new(373, 1, 16)), None, None],
        &[(0, Stack::new(372, 5, 0)), (1, Stack::new(374, 10, 0))],
    );
    let inv = &e.core.inv;
    assert_eq!(inv.slot_kind(0), Some(SlotKind::Potion));
    assert_eq!(inv.slot_kind(3), Some(SlotKind::BrewingIngredient));
    // hotbar 0 is screen slot 4 + 27
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 31,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let inv = &e.core.inv;
    assert_eq!(inv.slot(3).map(|s| (s.id(), s.count())), Some((372, 5)));
    assert!(inv.slot(31).is_none());
    // the click's confirm, then the bottles
    let p = 3i8;
    let _ = e.inventory_mut().on_transaction(p, 1, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 32,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let inv = &e.core.inv;
    assert_eq!(inv.slot(0).map(|s| (s.id(), s.count())), Some((374, 10)));
    assert!(inv.slot(32).is_none());
}

/// 1.12.2 brewing stand: blaze powder is an ingredient first (slot 3 takes it even when not
/// empty); a stack of more than one glass bottle skips the bottle slots; a single splash potion
/// goes to the first bottle slot.
#[test]
fn brewing_stand_1_12_2() {
    let mut e = opened::<V1_12_2>(
        GameVersion::V1_12_2,
        &open_1_12(4, "minecraft:brewing_stand", 5),
        4,
        vec![None, None, None, None, None],
        &[
            (0, Stack::new(377, 3, 0)),
            (1, Stack::new(374, 10, 0)),
            (2, Stack::new(438, 1, 0)),
        ],
    );
    assert_eq!(e.core.inv.slot_kind(4), Some(SlotKind::BrewingFuel));
    // hotbar k is screen slot 5 + 27 + k
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 32,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(
        e.core.inv.slot(3).map(|s| (s.id(), s.count())),
        Some((377, 3))
    );
    let _ = e.inventory_mut().on_transaction(4, 1, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 33,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let inv = &e.core.inv;
    assert!(inv.slot(0).is_none());
    // hotbar -> main inventory (first free slot: screen 5)
    assert_eq!(inv.slot(5).map(|s| (s.id(), s.count())), Some((374, 10)));
    let _ = e.inventory_mut().on_transaction(4, 2, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 34,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.slot(0).map(|s| s.id()), Some(438));
}

/// 1.16.5 brewing stand (menu 10): blaze powder goes to the fuel slot first; with the fuel slot
/// full it goes on as an ingredient.
#[test]
fn brewing_stand_1_16_5() {
    let blaze = id16("blaze_powder");
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(2, 10),
        2,
        vec![None, None, None, None, None],
        &[(0, Stack::new(blaze, 64, 0)), (1, Stack::new(blaze, 5, 0))],
    );
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 32,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.slot(4).map(Stack::count), Some(64));
    assert!(e.core.inv.slot(32).is_none());
    let _ = e.inventory_mut().on_transaction(2, 1, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 33,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.slot(3).map(Stack::count), Some(5));
}

/// Shift-clicks hotbar 0 (lapis) and hotbar 1 (a tool) into an open enchanting table; returns the
/// table's two slots afterwards.
fn enchant_two(mut e: Engine<Box<dyn Sim>>, window: i8) -> (Option<Stack>, Option<Stack>) {
    assert_eq!(e.core.inv.slot_kind(0), Some(SlotKind::EnchantItem));
    assert_eq!(e.core.inv.slot_kind(1), Some(SlotKind::Lapis));
    // hotbar k is screen slot 2 + 27 + k
    for (n, slot) in [29i16, 30].into_iter().enumerate() {
        let out = click_once(&mut e, Click::QuickMove { slot, right: false });
        assert!(clicked(&out), "{out:?}");
        let _ = e.inventory_mut().on_transaction(window, n as i16 + 1, true);
    }
    let inv = &e.core.inv;
    (inv.slot(0).cloned(), inv.slot(1).cloned())
}

/// The enchanting table on every legacy version: lapis to the lapis slot, one tool to the item
/// slot.
#[test]
fn enchanting_table_legacy() {
    let lapis_8 = Stack::new(351, 10, 4);
    let e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_1_8(5, "minecraft:enchanting_table", 0),
        5,
        vec![None, None],
        &[(0, lapis_8.clone()), (1, Stack::new(278, 1, 0))],
    );
    let (item, lapis) = enchant_two(e, 5);
    assert_eq!(item.map(|s| s.id()), Some(278));
    assert_eq!(lapis.map(|s| s.count()), Some(10));
    let e = opened::<V1_12_2>(
        GameVersion::V1_12_2,
        &open_1_12(6, "minecraft:enchanting_table", 0),
        6,
        vec![None, None],
        &[(0, lapis_8), (1, Stack::new(278, 1, 0))],
    );
    let (item, lapis) = enchant_two(e, 6);
    assert_eq!(item.map(|s| s.id()), Some(278));
    assert_eq!(lapis.map(|s| s.count()), Some(10));
    let pick = id16("iron_pickaxe");
    let e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(7, 12),
        7,
        vec![None, None],
        &[
            (0, Stack::new(id16("lapis_lazuli"), 10, 0)),
            (1, Stack::new(pick, 1, 0)),
        ],
    );
    let (item, lapis) = enchant_two(e, 7);
    assert_eq!(item.map(|s| s.id()), Some(pick));
    assert_eq!(lapis.map(|s| s.count()), Some(10));
}

/// Runs `click` on the first tick; returns the refusal, if any.
fn try_click(e: &mut Engine<Box<dyn Sim>>, click: Click) -> Result<(), ClickRefused> {
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut r = None;
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if r.is_none() {
            r = Some(ctx.click(click).map(|_| ()));
        }
    });
    e.tick(&mut b, t0);
    let _ = b;
    e.outbound().clear();
    r.unwrap()
}

/// Shift-clicks hotbar 0 (a stack of payment items) and hotbar 1 (a single one) in an open
/// beacon; returns the payment slot and hotbar 0's new screen slot content afterwards.
fn beacon_two(mut e: Engine<Box<dyn Sim>>, window: i8) -> Option<Stack> {
    assert_eq!(e.core.inv.slot_kind(0), Some(SlotKind::BeaconPayment));
    // hotbar k is screen slot 1 + 27 + k; a stack of several stays in the player part (moved
    // to the main inventory), the single item goes into the empty payment slot
    for (n, slot) in [28i16, 29].into_iter().enumerate() {
        let out = click_once(&mut e, Click::QuickMove { slot, right: false });
        assert!(clicked(&out), "{out:?}");
        let _ = e.inventory_mut().on_transaction(window, n as i16 + 1, true);
    }
    e.core.inv.slot(0).cloned()
}

/// The beacon on every legacy version: one payment item into the payment slot by shift-click,
/// a stack of them never; 1.16.5's payment inventory caps a server's stack at one.
#[test]
fn beacon_legacy() {
    let e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_1_8(5, "minecraft:beacon", 1),
        5,
        vec![None],
        &[(0, Stack::new(264, 5, 0)), (1, Stack::new(388, 1, 0))],
    );
    assert_eq!(
        beacon_two(e, 5).map(|s| (s.id(), s.count())),
        Some((388, 1))
    );
    let e = opened::<V1_12_2>(
        GameVersion::V1_12_2,
        &open_1_12(6, "minecraft:beacon", 1),
        6,
        vec![None],
        &[(0, Stack::new(264, 5, 0)), (1, Stack::new(265, 1, 0))],
    );
    assert_eq!(
        beacon_two(e, 6).map(|s| (s.id(), s.count())),
        Some((265, 1))
    );
    let ingot = id16("netherite_ingot");
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(7, 8),
        7,
        vec![None],
        &[
            (0, Stack::new(id16("diamond"), 5, 0)),
            (1, Stack::new(ingot, 1, 0)),
        ],
    );
    // the payment slot reads the server's `beacon_payment_items` tag: refused until it is sent
    let pay = Click::QuickMove {
        slot: 28,
        right: false,
    };
    assert!(matches!(
        try_click(&mut e, pay),
        Err(ClickRefused::Inventory(
            ghast_inventory::ClickError::Unpredictable
        ))
    ));
    {
        use ghast_protocol::v1_16_5::{play::clientbound as cb, types::Tags};
        let tags = RawPacket::from_packet(&cb::Tags {
            block_tags: Vec::new(),
            item_tags: vec![Tags {
                tag_name: "minecraft:beacon_payment_items".into(),
                entries: [
                    "netherite_ingot",
                    "emerald",
                    "diamond",
                    "gold_ingot",
                    "iron_ingot",
                ]
                .map(id16)
                .to_vec(),
            }],
            fluid_tags: Vec::new(),
            entity_tags: Vec::new(),
        })
        .unwrap();
        assert!(
            V1_16_5::inventory_packet(e.inventory_mut(), &tags)
                .unwrap()
                .is_none()
        );
    }
    e.inventory_mut()
        .on_set_slot(7, 0, Some(Stack::new(ingot, 4, 0)));
    assert_eq!(e.core.inv.slot(0).map(Stack::count), Some(1));
    e.inventory_mut().on_set_slot(7, 0, None);
    assert_eq!(
        beacon_two(e, 7).map(|s| (s.id(), s.count())),
        Some((ingot, 1))
    );
}

/// Selects villager offer `index` on the first tick; returns what the tick sent.
fn select_once(e: &mut Engine<Box<dyn Sim>>, index: i32) -> Vec<Outbound> {
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut done = false;
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if !done {
            done = true;
            ctx.select_trade(index).unwrap();
        }
    });
    e.tick(&mut b, t0);
    let _ = b;
    std::mem::take(e.outbound())
}

/// A 1.8 / 1.12 `MC|TrList` custom payload: one offer `first` → `result`.
fn trade_list_legacy(window: i32, first: &Stack, result: &Stack) -> bytes::Bytes {
    use ghast_protocol::codec::Encode;
    let mut b = bytes::BytesMut::new();
    b.extend_from_slice(&window.to_be_bytes());
    b.extend_from_slice(&[1]);
    ghast_inventory::to_legacy_slot(Some(first))
        .encode(&mut b)
        .unwrap();
    ghast_inventory::to_legacy_slot(Some(result))
        .encode(&mut b)
        .unwrap();
    b.extend_from_slice(&[0, 0]); // no second payment, not disabled
    b.extend_from_slice(&0i32.to_be_bytes()); // uses
    b.extend_from_slice(&7i32.to_be_bytes()); // max uses
    b.freeze()
}

/// 1.8.9 villager: the offers arrive as `MC|TrList`, a payment shows the client's own output,
/// taking it uses the payment up and counts a use; selecting an offer writes `MC|TrSel`.
#[test]
fn villager_1_8_9() {
    use ghast_protocol::v1_8::play::clientbound as cb;
    let mut e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_1_8(9, "minecraft:villager", 3),
        9,
        vec![None, None, None],
        &[(0, Stack::new(296, 20, 0))],
    );
    assert_eq!(e.core.inv.slot_kind(2), Some(SlotKind::TradeOutput));
    let offers = RawPacket::from_packet(&cb::CustomPayload {
        channel: "MC|TrList".into(),
        data: trade_list_legacy(9, &Stack::new(296, 18, 0), &Stack::new(388, 1, 0)),
    })
    .unwrap();
    assert!(
        V1_8::inventory_packet(e.inventory_mut(), &offers)
            .unwrap()
            .is_none()
    );
    assert_eq!(e.core.inv.trade_offers().map(<[_]>::len), Some(1));
    // hotbar 0 (screen slot 3 + 27) into the first payment slot (shift-click would move it
    // to the main inventory)
    for (n, slot) in [30i16, 0].into_iter().enumerate() {
        let out = click_once(&mut e, Click::Pickup { slot, right: false });
        assert!(clicked(&out), "{out:?}");
        let _ = e.inventory_mut().on_transaction(9, n as i16 + 1, true);
    }
    assert_eq!(
        e.core.inv.slot(2).map(|s| (s.id(), s.count())),
        Some((388, 1))
    );
    // take the emerald: 18 wheat paid, 2 left (too few for another), the offer used once
    let out = click_once(
        &mut e,
        Click::Pickup {
            slot: 2,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.cursor().map(Stack::id), Some(388));
    assert_eq!(e.core.inv.slot(0).map(Stack::count), Some(2));
    assert_eq!(e.core.inv.slot(2), None);
    assert_eq!(e.core.inv.trade_offers().unwrap()[0].uses, 1);
    let _ = e.inventory_mut().on_transaction(9, 3, true);
    let out = select_once(&mut e, 0);
    assert!(out.iter().any(|o| matches!(
        o,
        Outbound::Inventory(ghast_inventory::Outgoing::SelectTrade(0))
    )));
}

/// 1.16.5 villager: `trade_list`, then picking the offer moves the payment out of the
/// inventory like the screen (`switchTo`), and the output follows.
#[test]
fn villager_1_16_5() {
    use ghast_protocol::v1_16_5::play::clientbound as cb;
    let wheat = id16("wheat");
    let emerald = id16("emerald");
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(4, 18),
        4,
        vec![None, None, None],
        &[(5, Stack::new(wheat, 30, 0))],
    );
    let slot = |s: Stack| ghast_inventory::to_modern_slot(Some(&s));
    let offers = RawPacket::from_packet(&cb::TradeList {
        window_id: 4,
        trades: vec![cb::TradeListTrades {
            input_item1: slot(Stack::new(wheat, 20, 0)),
            output_item: slot(Stack::new(emerald, 1, 0)),
            input_item2: None,
            trade_disabled: false,
            nb_trade_uses: 0,
            maximum_nb_trade_uses: 12,
            xp: 2,
            special_price: 0,
            price_multiplier: 0.05,
            demand: 0,
        }],
        villager_level: 1,
        experience: 0,
        is_regular_villager: true,
        can_restock: true,
    })
    .unwrap();
    assert!(
        V1_16_5::inventory_packet(e.inventory_mut(), &offers)
            .unwrap()
            .is_none()
    );
    let out = select_once(&mut e, 0);
    assert_eq!(
        e.core.inv.slot(0).map(|s| (s.id(), s.count())),
        Some((wheat, 30))
    );
    assert_eq!(e.core.inv.slot(2).map(Stack::id), Some(emerald));
    assert!(out.iter().any(|o| matches!(
        o,
        Outbound::Inventory(ghast_inventory::Outgoing::SelectTrade(0))
    )));
}

/// Runs `f` on the first tick's context.
fn with_ctx(e: &mut Engine<Box<dyn Sim>>, f: impl FnOnce(&mut TickContext<'_>)) {
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut f = Some(f);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        if let Some(f) = f.take() {
            f(ctx);
        }
    });
    e.tick(&mut b, t0);
    let _ = b;
    e.outbound().clear();
}

/// A 1.8 / 1.12 `open_window` of a mount's inventory (`EntityHorse`, the entity id 77).
fn open_mount(v12: bool, id: u8, slots: u8) -> RawPacket {
    let title = "{\"text\":\"\"}";
    if v12 {
        use ghast_protocol::v1_12_2::play::clientbound as cb;
        return RawPacket::from_packet(&cb::OpenWindow {
            window_id: id,
            inventory_type: "EntityHorse".into(),
            window_title: title.into(),
            slot_count: slots,
            entity_id: Some(77),
        })
        .unwrap();
    }
    use ghast_protocol::v1_8::play::clientbound as cb;
    RawPacket::from_packet(&cb::OpenWindow {
        window_id: id,
        inventory_type: "EntityHorse".into(),
        window_title: title.into(),
        slot_count: slots,
        entity_id: Some(77),
    })
    .unwrap()
}

/// Mount screens: a 1.8.9 horse's saddle slot needs no rules; its armor slot (and every
/// 1.12.2 saddle) waits for the mount's rules, which the behaviour gives from the entity.
#[test]
fn mount_screens_legacy() {
    use ghast_inventory::{MountArmor, MountRules};
    // 1.8.9 horse (type 0), no chest: open_window "EntityHorse" with 2 slots
    let mut e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_mount(false, 3, 2),
        3,
        vec![None, None],
        &[(0, Stack::new(329, 1, 0)), (1, Stack::new(417, 1, 0))],
    );
    assert_eq!(e.core.inv.slot_kind(0), Some(SlotKind::MountSaddle));
    // hotbar k is screen slot 2 + 27 + k: the saddle goes in without rules
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 29,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.slot(0).map(Stack::id), Some(329));
    let _ = e.inventory_mut().on_transaction(3, 1, true);
    let armor = Click::QuickMove {
        slot: 30,
        right: false,
    };
    assert!(try_click(&mut e, armor).is_err());
    with_ctx(&mut e, |ctx| {
        ctx.set_mount_rules(Some(MountRules::new(true, MountArmor::HorseArmor)));
    });
    try_click(&mut e, armor).unwrap();
    assert_eq!(e.core.inv.slot(1).map(Stack::id), Some(417));
    // 1.12.2 llama with a chest of 3 columns: carpet into the armor slot
    let mut e = opened::<V1_12_2>(
        GameVersion::V1_12_2,
        &open_mount(true, 4, 11),
        4,
        vec![None; 11],
        &[(0, Stack::new(171, 1, 14))],
    );
    with_ctx(&mut e, |ctx| {
        ctx.set_mount_rules(Some(MountRules::new(false, MountArmor::Carpet)));
    });
    try_click(
        &mut e,
        Click::QuickMove {
            slot: 11 + 27,
            right: false,
        },
    )
    .unwrap();
    assert_eq!(e.core.inv.slot(1).map(Stack::id), Some(171));
}

/// The play filters keep a windowless bot's cost: villager offers pass only while a merchant
/// window is open, 1.16.5 recipes and tags only with `Interests::RECIPES`.
#[test]
fn filters_gate_inventory_extras() {
    use crate::Interests;
    use ghast_inventory::{Inventory, Version, WindowKind};
    fn merchant(v: Version) -> Inventory {
        let mut inv = Inventory::new(v).unwrap();
        inv.on_open_window(3, Some(WindowKind::Merchant), "{}".into());
        inv
    }
    fn chest(v: Version) -> Inventory {
        let mut inv = Inventory::new(v).unwrap();
        inv.on_open_window(3, Some(WindowKind::Chest { rows: 3 }), "{}".into());
        inv
    }
    {
        use ghast_protocol::v1_8::play::clientbound::id;
        let f = V1_8::play_filter(Interests::NONE);
        assert!(!f.contains(id::CUSTOM_PAYLOAD));
        assert!(V1_8::inventory_packet_ids(&Inventory::new(Version::V1_8).unwrap()).is_empty());
        assert!(V1_8::inventory_packet_ids(&chest(Version::V1_8)).is_empty());
        assert_eq!(
            V1_8::inventory_packet_ids(&merchant(Version::V1_8)),
            [id::CUSTOM_PAYLOAD]
        );
    }
    {
        use ghast_protocol::v1_12_2::play::clientbound::id;
        let f = V1_12_2::play_filter(Interests::NONE);
        assert!(!f.contains(id::CUSTOM_PAYLOAD));
        assert!(V1_12_2::inventory_packet_ids(&chest(Version::V1_12)).is_empty());
        assert_eq!(
            V1_12_2::inventory_packet_ids(&merchant(Version::V1_12)),
            [id::CUSTOM_PAYLOAD]
        );
    }
    {
        use ghast_protocol::v1_16_5::play::clientbound::id;
        let f = V1_16_5::play_filter(Interests::NONE);
        for i in [id::TRADE_LIST, id::DECLARE_RECIPES, id::TAGS] {
            assert!(!f.contains(i), "{i:#x}");
        }
        let f = V1_16_5::play_filter(Interests::RECIPES);
        assert!(f.contains(id::DECLARE_RECIPES) && f.contains(id::TAGS));
        assert!(!f.contains(id::TRADE_LIST));
        assert!(V1_16_5::inventory_packet_ids(&chest(Version::V1_16_5)).is_empty());
        assert_eq!(
            V1_16_5::inventory_packet_ids(&merchant(Version::V1_16_5)),
            [id::TRADE_LIST]
        );
    }
}

/// A 1.8 / 1.12 plugin message on another channel is skipped before its body is decoded.
#[test]
fn custom_payload_channel_peek() {
    use crate::version::payload_channel_is;
    assert!(payload_channel_is(b"\x09MC|TrList\x00\x01", b"MC|TrList"));
    assert!(!payload_channel_is(b"\x08MC|Brand\x05hello", b"MC|TrList"));
    assert!(!payload_channel_is(b"\x09MC|TrLis", b"MC|TrList"));
    assert!(!payload_channel_is(b"", b"MC|TrList"));
    assert!(!payload_channel_is(b"\xff\xff\xff\xff\xff", b"MC|TrList"));
    // the inventory never sees another channel
    use ghast_protocol::v1_8::play::clientbound as cb;
    let mut inv = ghast_inventory::Inventory::new(ghast_inventory::Version::V1_8).unwrap();
    let other = RawPacket::from_packet(&cb::CustomPayload {
        channel: "MC|Brand".into(),
        data: bytes::Bytes::from_static(b"\x05vanil"),
    })
    .unwrap();
    assert!(V1_8::inventory_packet(&mut inv, &other).unwrap().is_none());
}

/// 1.16.5 workstations through the engine: the lectern's take-book button and a loom pattern
/// button are written as `enchant_item` (the loom's only when it takes the button).
#[test]
fn menu_buttons_1_16_5() {
    let mut e = opened::<V1_16_5>(GameVersion::V1_16_5, &open_1_16(6, 16), 6, vec![None], &[]);
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| {
        ctx.click_button(3).unwrap();
    });
    e.tick(&mut b, t0);
    let _ = b;
    let out = std::mem::take(e.outbound());
    assert!(out.iter().any(|o| matches!(
        o,
        Outbound::Inventory(ghast_inventory::Outgoing::ButtonClick {
            window_id: 6,
            button: 3
        })
    )));
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(7, 17),
        7,
        vec![None; 4],
        &[],
    );
    assert_eq!(e.core.inv.slot_kind(3), Some(SlotKind::MenuResult));
    assert_eq!(e.inventory_mut().click_button(0), Ok(None));
    assert!(e.inventory_mut().click_button(5).unwrap().is_some());
}

/// 1.16.5 anvil through the engine: the client's own result (a diamond sword repaired with
/// diamonds), taking it costs levels, a name typed into the field is written as `rename_item`,
/// and the screen's own `rename_item` (its first input changed) goes before the click.
#[test]
fn anvil_1_16_5() {
    let sword = id16("diamond_sword");
    let diamond = id16("diamond");
    let dmg = |d: i32| {
        use ghast_protocol::nbt::{Compound, NamedTag, RawNbt, Tag};
        Some(
            RawNbt::from_named(&NamedTag {
                name: String::new(),
                tag: Tag::Compound(Compound(vec![("Damage".into(), Tag::Int(d))])),
            })
            .unwrap(),
        )
    };
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(5, 7),
        5,
        vec![None, None, None],
        &[
            (0, Stack::new(sword, 1, 0).with_nbt(dmg(1000))),
            (1, Stack::new(diamond, 3, 0)),
        ],
    );
    e.inventory_mut().set_experience_level(10);
    assert_eq!(e.core.inv.slot_kind(2), Some(SlotKind::MenuResult));
    // hotbar 0 (screen slot 3 + 27) into the first input: the screen renames ("") first
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 30,
            right: false,
        },
    );
    let order: Vec<bool> = out
        .iter()
        .filter_map(|o| match o {
            Outbound::Inventory(ghast_inventory::Outgoing::RenameItem(_)) => Some(true),
            Outbound::Inventory(ghast_inventory::Outgoing::Click(_)) => Some(false),
            _ => None,
        })
        .collect();
    assert_eq!(order.first(), Some(&true), "{out:?}");
    assert_eq!(order.last(), Some(&false));
    let _ = e.inventory_mut().on_transaction(5, 1, true);
    // the diamonds into the second input: repaired (3 × a quarter of 1561)
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 31,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let _ = e.inventory_mut().on_transaction(5, 2, true);
    let cost = e.core.inv.anvil_cost().unwrap();
    assert!(cost > 0 && cost <= 10, "{cost}");
    assert_eq!(e.core.inv.slot(2).map(Stack::id), Some(sword));
    // the name field
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    let mut b = Script(|ctx: &mut TickContext<'_>| ctx.anvil_rename("Blade").unwrap());
    e.tick(&mut b, t0);
    let _ = b;
    let out = std::mem::take(e.outbound());
    assert!(out.iter().any(|o| matches!(
        o,
        Outbound::Inventory(ghast_inventory::Outgoing::RenameItem(n)) if n == "Blade"
    )));
    let cost = e.core.inv.anvil_cost().unwrap();
    // take it: levels paid, the inputs used up
    let out = click_once(
        &mut e,
        Click::Pickup {
            slot: 2,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.experience_level(), 10 - cost);
    assert_eq!(e.core.inv.slot(0), None);
    assert_eq!(e.core.inv.slot(1), None);
    assert_eq!(e.core.inv.cursor().map(Stack::id), Some(sword));
}

/// 1.16.5 `AnvilScreen.onSlotUpdate`: an item the server puts into the first input makes the
/// screen send its name field by itself, ahead of everything the behaviour does on the next tick.
#[test]
fn the_anvil_names_what_the_server_puts_in() {
    let mut e = opened::<V1_16_5>(
        GameVersion::V1_16_5,
        &open_1_16(5, 7),
        5,
        vec![None, None, None],
        &[],
    );
    with_ctx(&mut e, |_| {});
    let sword = Stack::new(id16("diamond_sword"), 1, 0);
    e.inventory_mut().on_set_slot(5, 0, Some(sword));
    let t0 = std::time::Instant::now();
    e.note_inbound(t0);
    e.tick(&mut Script(|ctx: &mut TickContext<'_>| ctx.swing()), t0);
    let out = std::mem::take(e.outbound());
    assert!(
        matches!(
            &out[..2],
            [
                Outbound::Inventory(ghast_inventory::Outgoing::RenameItem(_)),
                Outbound::Swing
            ]
        ),
        "{out:?}"
    );
}

/// 1.12.2 anvil through the engine: the screen's `MC|ItemName` goes before the click, the
/// client's own result (two damaged diamond swords combined), taking it costs levels.
#[test]
fn anvil_1_12_2() {
    let mut e = opened::<V1_12_2>(
        GameVersion::V1_12_2,
        &open_1_12(5, "minecraft:anvil", 0),
        5,
        vec![None, None, None],
        &[(0, Stack::new(276, 1, 1200)), (1, Stack::new(276, 1, 1300))],
    );
    e.inventory_mut().set_experience_level(5);
    assert_eq!(e.core.inv.slot_kind(2), Some(SlotKind::MenuResult));
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 30,
            right: false,
        },
    );
    assert!(
        matches!(
            out.first(),
            Some(Outbound::Inventory(ghast_inventory::Outgoing::RenameItem(n))) if n.is_empty()
        ),
        "{out:?}"
    );
    let _ = e.inventory_mut().on_transaction(5, 1, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 31,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let _ = e.inventory_mut().on_transaction(5, 2, true);
    assert_eq!(e.core.inv.anvil_cost(), Some(2));
    assert_eq!(
        e.core.inv.slot(2).map(Stack::damage),
        Some(1200 - 261 - 187 - 4 + 4)
    );
    let out = click_once(
        &mut e,
        Click::Pickup {
            slot: 2,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.experience_level(), 3);
}

/// The 1.8.9 anvil: combining two swords (its cost rules), `MC|ItemName` before the click.
#[test]
fn anvil_1_8_9() {
    let mut e = opened::<V1_8>(
        GameVersion::V1_8_9,
        &open_1_8(5, "minecraft:anvil", 0),
        5,
        vec![None, None, None],
        &[(0, Stack::new(276, 1, 1200)), (1, Stack::new(276, 1, 1300))],
    );
    e.inventory_mut().set_experience_level(5);
    assert_eq!(e.core.inv.slot_kind(2), Some(SlotKind::MenuResult));
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 30,
            right: false,
        },
    );
    assert!(
        matches!(
            out.first(),
            Some(Outbound::Inventory(ghast_inventory::Outgoing::RenameItem(n))) if n.is_empty()
        ),
        "{out:?}"
    );
    let _ = e.inventory_mut().on_transaction(5, 1, true);
    let out = click_once(
        &mut e,
        Click::QuickMove {
            slot: 31,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    let _ = e.inventory_mut().on_transaction(5, 2, true);
    assert_eq!(e.core.inv.anvil_cost(), Some(2));
    assert_eq!(
        e.core.inv.slot(2).map(Stack::damage),
        Some(1200 - 261 - 187 - 4 + 4)
    );
    let out = click_once(
        &mut e,
        Click::Pickup {
            slot: 2,
            right: false,
        },
    );
    assert!(clicked(&out), "{out:?}");
    assert_eq!(e.core.inv.experience_level(), 3);
}
