//! 26.x click outcomes: what rejects a settling click and what does not.
//!
//! 26.x has no confirm packet: the server applies the click and sends `container_set_slot` /
//! `set_cursor_item` (or the whole `container_set_content` when the click's state id was stale)
//! only where its result differs from the client's prediction. The menu's own work arrives the
//! same way: a new crafting result, a furnace burning its fuel. Only an update that contradicts
//! the prediction (another cursor stack, a changed or clicked slot holding another item or more
//! of it) makes the click [`ClickOutcome::Rejected`]; everything else settles as accepted.

#![cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]

use bytestring::ByteString;
use ghast_inventory::{Click, ClickOutcome, Inventory, Outgoing, Stack, Version, modern};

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

fn item(v: Version, name: &str, count: i32) -> Stack {
    Stack::new(modern::item_id(v, name).expect(name), count, 0)
}

/// An inventory with the player inventory open and `slots` (screen index, stack) set by the
/// server.
fn player(v: Version, slots: &[(usize, Stack)]) -> Inventory {
    let mut inv = Inventory::new(v).unwrap();
    let mut items = vec![None; 46];
    for (i, s) in slots {
        items[*i] = Some(s.clone());
    }
    inv.on_window_items_modern(0, 1, items, None);
    inv.tick();
    assert_eq!(inv.open_inventory(), Ok(None));
    inv.tick();
    inv.drain_events();
    inv
}

/// Sends `click` (it must be predicted) and returns its action number.
fn click(inv: &mut Inventory, click: Click) -> i16 {
    match inv.click(click).expect("click refused") {
        Outgoing::ContainerClick(c) => {
            assert!(c.predicted, "{click:?} not predicted");
            c.action
        }
        other => panic!("{other:?}"),
    }
}

/// Ticks until the pending click resolved; its outcome.
fn outcome(inv: &mut Inventory) -> ClickOutcome {
    let mut out = inv.drain_events().clicks;
    for _ in 0..10 {
        if !out.is_empty() {
            break;
        }
        inv.tick();
        out = inv.drain_events().clicks;
    }
    assert_eq!(out.len(), 1, "{out:?}");
    out[0].outcome
}

/// Right-clicking a log into the 2x2 grid: the server's new crafting result is not a rejection.
#[test]
fn crafting_result_is_not_a_rejection() {
    for v in versions() {
        let mut inv = player(v, &[(9, item(v, "oak_log", 2))]);
        click(
            &mut inv,
            Click::Pickup {
                slot: 9,
                right: false,
            },
        );
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        inv.tick();
        click(
            &mut inv,
            Click::Pickup {
                slot: 1,
                right: true,
            },
        );
        // the server computes the result (the client does not) and sends it
        inv.on_set_slot_modern(0, 2, 0, Some(item(v, "oak_planks", 4)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        assert_eq!(inv.slot(0), Some(&item(v, "oak_planks", 4)), "{v:?}");
        assert_eq!(inv.slot(1), Some(&item(v, "oak_log", 1)), "{v:?}");
    }
}

/// Fewer of a predicted stack (the menu used it up) is not a rejection.
#[test]
fn consumed_stack_is_not_a_rejection() {
    for v in versions() {
        let mut inv = player(v, &[(36, item(v, "coal", 8))]);
        click(
            &mut inv,
            Click::Swap {
                slot: 36,
                hotbar: 1,
            },
        );
        inv.on_set_slot_modern(0, 2, 37, Some(item(v, "coal", 7)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        assert_eq!(inv.slot(37), Some(&item(v, "coal", 7)), "{v:?}");
    }
}

/// The server gave the cursor back: the pickup did not happen as predicted.
#[test]
fn cursor_contradiction_rejects() {
    for v in versions() {
        let log = item(v, "oak_log", 16);
        let mut inv = player(v, &[(9, log.clone())]);
        click(
            &mut inv,
            Click::Pickup {
                slot: 9,
                right: false,
            },
        );
        assert_eq!(inv.cursor(), Some(&log));
        inv.on_set_slot_modern(0, 2, 9, Some(log.clone()));
        inv.on_set_cursor(None);
        assert_eq!(outcome(&mut inv), ClickOutcome::Rejected, "{v:?}");
        assert_eq!(inv.cursor(), None);
        assert_eq!(inv.slot(9), Some(&log));
    }
}

/// A slot the click emptied comes back: the swap did not happen.
#[test]
fn slot_contradiction_rejects() {
    for v in versions() {
        let log = item(v, "oak_log", 16);
        let mut inv = player(v, &[(9, log.clone())]);
        click(&mut inv, Click::Swap { slot: 9, hotbar: 0 });
        assert_eq!(inv.slot(9), None);
        inv.on_set_slot_modern(0, 2, 9, Some(log.clone()));
        assert_eq!(outcome(&mut inv), ClickOutcome::Rejected, "{v:?}");
    }
}

/// Another item where the prediction put one rejects; an update of an untouched slot does
/// not (an item picked up from the ground, a kit).
#[test]
fn other_item_rejects_untouched_slot_does_not() {
    for v in versions() {
        let mut inv = player(v, &[(9, item(v, "oak_log", 16))]);
        click(&mut inv, Click::Swap { slot: 9, hotbar: 0 });
        inv.on_set_slot_modern(0, 2, 20, Some(item(v, "dirt", 5)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        inv.tick();
        click(&mut inv, Click::Swap { slot: 9, hotbar: 0 });
        inv.on_set_slot_modern(0, 3, 9, Some(item(v, "stone", 16)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Rejected, "{v:?}");
    }
}

/// A full resend (the click's state id was stale): judged slot by slot like single updates.
#[test]
fn full_resend_is_judged_by_its_slots() {
    for v in versions() {
        let log = item(v, "oak_log", 16);
        let dirt = item(v, "dirt", 3);
        for agree in [true, false] {
            let mut inv = player(v, &[(9, log.clone())]);
            click(&mut inv, Click::Swap { slot: 9, hotbar: 0 });
            let mut items = vec![None; 46];
            // a stack the server gave meanwhile, and the click applied (or not)
            items[20] = Some(dirt.clone());
            items[if agree { 36 } else { 9 }] = Some(log.clone());
            inv.on_window_items_modern(0, 5, items, None);
            let want = if agree {
                ClickOutcome::Accepted
            } else {
                ClickOutcome::Rejected
            };
            assert_eq!(outcome(&mut inv), want, "{v:?} agree {agree}");
            assert_eq!(inv.slot(20), Some(&dirt));
        }
    }
}

/// Each menu carries its own stack: one on the cursor of the inventory screen is not in the
/// windows the server opens over it, and is there again once the last of them closed, by the
/// server or by the player.
#[test]
fn windows_keep_the_cursor_of_the_inventory_screen() {
    for v in versions() {
        for (by_server, escape) in [(true, false), (false, false), (false, true)] {
            let stone = item(v, "stone", 5);
            let mut inv = player(v, &[(9, stone.clone())]);
            let pick = Click::Pickup {
                slot: 9,
                right: false,
            };
            click(&mut inv, pick);
            assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
            if escape {
                // the client's own menu keeps it too, until the server says otherwise
                inv.tick();
                inv.close().unwrap();
            }
            for id in [1, 2] {
                open(&mut inv, id, "generic_9x3");
                assert_eq!(inv.cursor(), None, "{v:?}");
                inv.on_window_items_modern(id, 1, vec![None; 63], None);
                // a stack of the window's own goes with it
                inv.on_set_cursor(Some(item(v, "dirt", 1)));
                assert_eq!(inv.cursor(), Some(&item(v, "dirt", 1)), "{v:?}");
            }
            inv.tick();
            inv.drain_events();
            if by_server {
                inv.on_close_window();
            } else {
                inv.close().unwrap();
            }
            assert_eq!(inv.cursor(), Some(&stone), "{v:?}");
            assert!(inv.drain_events().cursor_changed, "{v:?}");
            // the next click of the inventory screen is predicted with it
            inv.on_window_items_modern(0, 2, vec![None; 46], Some(stone.clone()));
            inv.tick();
            inv.open_inventory().unwrap();
            inv.tick();
            click(&mut inv, pick);
            assert_eq!(inv.cursor(), None, "{v:?}");
            assert_eq!(inv.slot(9), Some(&stone), "{v:?}");
        }
    }
}

/// The server's word on window 0's carried stack counts while a container is open, and a click
/// that settles is not rejected by the container's empty cursor.
#[test]
fn the_server_corrects_the_kept_cursor() {
    for v in versions() {
        let mut inv = player(v, &[(9, item(v, "stone", 5))]);
        let pick = Click::Pickup {
            slot: 9,
            right: false,
        };
        click(&mut inv, pick);
        open(&mut inv, 1, "generic_9x3");
        inv.on_window_items_modern(1, 1, vec![None; 63], None);
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        inv.on_window_items_modern(0, 3, vec![None; 46], Some(item(v, "stone", 2)));
        assert_eq!(inv.cursor(), None, "{v:?}");
        inv.on_close_window();
        assert_eq!(inv.cursor(), Some(&item(v, "stone", 2)), "{v:?}");
        // nothing left behind: nothing comes back
        inv.on_set_cursor(None);
        open(&mut inv, 2, "generic_9x3");
        inv.on_set_cursor(Some(item(v, "dirt", 1)));
        inv.on_close_window();
        assert_eq!(inv.cursor(), None, "{v:?}");
    }
}

/// Whole contents of window 1 as Paper sends them: the off hand's slot follows.
fn contents(inv: &mut Inventory, state: i32, slots: &[(usize, &Stack)]) {
    let mut items = vec![None; 39];
    for (i, s) in slots {
        items[*i] = Some((*s).clone());
    }
    inv.on_window_items_modern(1, state, items, None);
    inv.on_set_slot_modern(0, state, 45, None);
}

/// Paper sends the anvil's and the grindstone's whole contents in answer to the `rename_item`
/// before the click and from the middle of the click (the order of a 26.1 and a 26.3 server): the
/// click was done, whatever the first contents show, also when they are read in two ticks.
#[test]
fn paper_contents_from_the_middle_of_a_click() {
    for v in versions() {
        let sword = &item(v, "diamond_sword", 1);
        let shift = |slot| Click::QuickMove { slot, right: false };
        for split in [false, true] {
            // into the anvil: the slots before the click, then four times those after it
            let mut inv = window(v, "anvil", &[], 39);
            contents(&mut inv, 1, &[(30, sword), (31, sword)]);
            inv.drain_events();
            click(&mut inv, shift(30));
            inv.tick();
            contents(&mut inv, 2, &[(30, sword), (31, sword)]);
            if split {
                inv.tick();
            }
            for state in 3..7 {
                contents(&mut inv, state, &[(0, sword), (31, sword)]);
            }
            assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?} {split}");

            // the grindstone's result: one input is still there in the first contents
            let mut inv = window(v, "grindstone", &[], 39);
            contents(&mut inv, 1, &[(0, sword), (1, sword), (2, sword)]);
            inv.drain_events();
            click(&mut inv, shift(2));
            let to = (3..39).find(|&i| inv.slot(i).is_some()).expect("moved");
            let made = &inv.slot(to).unwrap().clone();
            inv.tick();
            contents(&mut inv, 2, &[(1, sword), (to, made)]);
            if split {
                inv.tick();
            }
            contents(&mut inv, 3, &[(to, made)]);
            assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?} {split}");
        }
    }
}

/// A cancelled `InventoryClickEvent` is answered with the contents as they were: rejected, in the
/// menus above two ticks later; at once in every other, and by a single slot's correction.
#[test]
fn cancelled_clicks_are_rejected() {
    for v in versions() {
        let sword = &item(v, "diamond_sword", 1);
        let now = |inv: &mut Inventory| inv.drain_events().clicks.first().map(|c| c.outcome);
        for (menu, ticks) in [("anvil", 2), ("grindstone", 2), ("generic_3x3", 0)] {
            let len = if ticks == 0 { 45 } else { 39 };
            let from = len - 9;
            let mut inv = window(v, menu, &[], len);
            let old = |inv: &mut Inventory, state| {
                let mut items = vec![None; len];
                items[from] = Some(sword.clone());
                inv.on_window_items_modern(1, state, items, None);
            };
            old(&mut inv, 1);
            inv.drain_events();
            let shift = Click::QuickMove {
                slot: from as i16,
                right: false,
            };
            click(&mut inv, shift);
            inv.tick();
            old(&mut inv, 2);
            inv.on_set_slot_modern(0, 2, 45, None);
            for _ in 0..ticks {
                assert_eq!(now(&mut inv), None, "{v:?} {menu}");
                inv.tick();
            }
            assert_eq!(now(&mut inv), Some(ClickOutcome::Rejected), "{v:?} {menu}");
            assert_eq!(inv.slot(from), Some(sword), "{v:?} {menu}");

            inv.tick();
            click(&mut inv, shift);
            inv.on_set_slot_modern(1, 3, from as i16, Some(sword.clone()));
            assert_eq!(now(&mut inv), Some(ClickOutcome::Rejected), "{v:?} {menu}");
        }
    }
}

/// The server opens window `id` of menu `name`.
fn open(inv: &mut Inventory, id: i32, name: &str) {
    let menu = (0..256)
        .find(|&m| modern::menu_name(inv.version(), m) == Some(name))
        .expect(name);
    inv.on_open_screen_modern(id, menu, ByteString::from_static("{}"));
}

/// Window 1 of menu `name` with these stacks in its first slots.
fn window(v: Version, name: &str, slots: &[Option<Stack>], len: usize) -> Inventory {
    let mut inv = Inventory::new(v).unwrap();
    open(&mut inv, 1, name);
    let mut items = slots.to_vec();
    items.resize(len, None);
    inv.on_window_items_modern(1, 1, items, None);
    inv.tick();
    inv.drain_events();
    inv
}

/// Shift-clicking a crafting result: the client takes one batch (it knows no next result), the
/// server goes on until the grid is empty. All of it, or a part, is what was asked for.
#[test]
fn several_batches_of_a_result_are_not_a_rejection() {
    for v in versions() {
        let stacks = [Some(item(v, "oak_planks", 4)), Some(item(v, "oak_log", 16))];
        let mut inv = window(v, "crafting", &stacks, 46);
        let take = Click::QuickMove {
            slot: 0,
            right: false,
        };
        click(&mut inv, take);
        assert_eq!(inv.slot(45), Some(&item(v, "oak_planks", 4)), "{v:?}");
        assert_eq!(inv.slot(1), Some(&item(v, "oak_log", 15)), "{v:?}");
        inv.on_set_slot_modern(1, 2, 1, None);
        inv.on_set_slot_modern(1, 2, 45, Some(item(v, "oak_planks", 64)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        assert_eq!(inv.slot(45), Some(&item(v, "oak_planks", 64)));

        // honey bottles: the last batch leaves its glass bottle in the grid
        let honey = |n| Some(item(v, "honey_bottle", n));
        let stacks = [
            Some(item(v, "honey_block", 1)),
            honey(3),
            honey(3),
            None,
            honey(3),
            honey(3),
        ];
        let mut inv = window(v, "crafting", &stacks, 46);
        click(&mut inv, take);
        for k in [1, 2, 4, 5] {
            inv.on_set_slot_modern(1, 2, k, Some(item(v, "glass_bottle", 1)));
        }
        let bottles = (10..46)
            .find(|&k| {
                inv.slot(k)
                    .is_some_and(|s| s.id() == item(v, "glass_bottle", 1).id())
            })
            .expect("bottles in the inventory");
        inv.on_set_slot_modern(1, 2, bottles as i16, Some(item(v, "glass_bottle", 8)));
        inv.on_set_slot_modern(1, 2, 45, Some(item(v, "honey_block", 3)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");

        // the player's own 2x2 grid, and the drop key with ctrl
        let stacks = [(0, item(v, "oak_planks", 4)), (1, item(v, "oak_log", 3))];
        let mut inv = player(v, &stacks);
        click(&mut inv, Click::Drop { slot: 0, all: true });
        inv.on_set_slot_modern(0, 2, 1, None);
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
    }
}

/// The stonecutter and the cartography table go on alike.
#[test]
fn several_batches_of_a_cutter_and_a_map() {
    for v in versions() {
        let stacks = [
            Some(item(v, "stone_bricks", 4)),
            Some(item(v, "stone_brick_stairs", 1)),
        ];
        let mut inv = window(v, "stonecutter", &stacks, 38);
        let take = |slot| Click::QuickMove { slot, right: false };
        click(&mut inv, take(1));
        inv.on_set_slot_modern(1, 2, 0, None);
        inv.on_set_slot_modern(1, 2, 37, Some(item(v, "stone_brick_stairs", 4)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");

        let map = |n| Some(item(v, "filled_map", n));
        let stacks = [map(2), Some(item(v, "map", 2)), map(2)];
        let mut inv = window(v, "cartography_table", &stacks, 39);
        click(&mut inv, take(2));
        inv.on_set_slot_modern(1, 2, 0, None);
        inv.on_set_slot_modern(1, 2, 1, None);
        inv.on_set_slot_modern(1, 2, 38, map(4));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
    }
}

/// A craft the server did not do (a plugin cancelled it) gives the ingredients back, and
/// another item where the result went is no batch of it.
#[test]
fn a_refused_craft_is_a_rejection() {
    for v in versions() {
        let planks = item(v, "oak_planks", 4);
        for logs in [1, 16] {
            let stacks = [Some(planks.clone()), Some(item(v, "oak_log", logs))];
            let craft = |update: &dyn Fn(&mut Inventory)| {
                let mut inv = window(v, "crafting", &stacks, 46);
                click(
                    &mut inv,
                    Click::QuickMove {
                        slot: 0,
                        right: false,
                    },
                );
                update(&mut inv);
                outcome(&mut inv)
            };
            let cancelled = craft(&|inv| {
                inv.on_set_slot_modern(1, 2, 1, Some(item(v, "oak_log", logs)));
                inv.on_set_slot_modern(1, 2, 45, None);
            });
            assert_eq!(cancelled, ClickOutcome::Rejected, "{v:?} {logs}");
            let other = craft(&|inv| {
                inv.on_set_slot_modern(1, 2, 45, Some(item(v, "dirt", 4)));
            });
            assert_eq!(other, ClickOutcome::Rejected, "{v:?} {logs}");
        }
        // an ordinary shift-click: more than was moved is no answer to it
        let mut inv = player(v, &[(9, item(v, "oak_log", 4))]);
        click(
            &mut inv,
            Click::QuickMove {
                slot: 9,
                right: false,
            },
        );
        inv.on_set_slot_modern(0, 2, 36, Some(item(v, "oak_log", 9)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Rejected, "{v:?}");
    }
}

/// A furnace burning the fuel just put in, and its new output, do not reject the click.
#[test]
fn furnace_fuel_burning_is_not_a_rejection() {
    for v in versions() {
        let furnace = (0..64)
            .find(|&m| {
                modern::menu_name(v, m)
                    .is_some_and(|n| n.ends_with("furnace") && !n.contains("blast"))
            })
            .expect("furnace menu");
        let mut inv = Inventory::new(v).unwrap();
        inv.on_open_screen_modern(1, furnace, ByteString::from_static("\"Furnace\""));
        let mut items = vec![None; 39];
        items[30] = Some(item(v, "lava_bucket", 1));
        items[0] = Some(item(v, "raw_iron", 4));
        inv.on_window_items_modern(1, 1, items, None);
        inv.tick();
        inv.drain_events();
        click(
            &mut inv,
            Click::Pickup {
                slot: 30,
                right: false,
            },
        );
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
        inv.tick();
        click(
            &mut inv,
            Click::Pickup {
                slot: 1,
                right: false,
            },
        );
        assert_eq!(inv.slot(1), Some(&item(v, "lava_bucket", 1)), "{v:?}");
        // the furnace lights: the lava is burnt, the bucket stays
        inv.on_set_slot_modern(1, 2, 1, Some(item(v, "bucket", 1)));
        assert_eq!(outcome(&mut inv), ClickOutcome::Accepted, "{v:?}");
    }
}
