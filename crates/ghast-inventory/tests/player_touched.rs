//! `Inventory::take_player_touched`: every path that can change what the hands hold sets the
//! flag (a reader that skips its re-read while the flag is clear must never miss a change).

#![cfg(any(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1"
))]

use ghast_inventory::{Click, Inventory, Stack, Version};

/// Takes the flag, asserting it was set by `what`, and that a second take finds it clear.
/// The second reader's flag (`hands_touched` peeks, `take_hands_touched` clears) likewise.
fn touched(inv: &mut Inventory, what: &str) {
    assert!(inv.take_player_touched(), "{what}: flag not set");
    assert!(!inv.take_player_touched(), "{what}: flag not cleared");
    assert!(inv.hands_touched(), "{what}: hands flag not set");
    assert!(
        inv.hands_touched(),
        "{what}: peeking cleared the hands flag"
    );
    assert!(inv.take_hands_touched(), "{what}: hands flag not taken");
    assert!(!inv.hands_touched(), "{what}: hands flag not cleared");
}

fn fresh(v: Version) -> Inventory {
    let mut inv = Inventory::new(v).unwrap();
    // a fresh inventory has never been read
    touched(&mut inv, "new");
    inv.tick();
    assert!(!inv.take_player_touched(), "a quiet tick sets the flag");
    assert!(!inv.hands_touched(), "a quiet tick sets the hands flag");
    inv
}

/// The paths every version shares (legacy packets).
#[cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
/// `swap40`: the number key 40 (the off hand) exists (1.16.5).
fn legacy_paths(v: Version, offhand: bool, swap40: bool) {
    use ghast_inventory::Outgoing;
    let mut inv = fresh(v);
    let stone = || Some(Stack::new(1, 5, 0));
    // server set_slot: a hotbar slot, then the off hand
    inv.on_set_slot(0, 36, stone());
    touched(&mut inv, "set_slot hotbar");
    if offhand {
        inv.on_set_slot(0, 45, stone());
        touched(&mut inv, "set_slot off hand");
    }
    // server window_items of window 0
    inv.on_window_items(0, (0..if offhand { 46 } else { 45 }).map(|_| stone()));
    touched(&mut inv, "window_items");
    // held slot by the server and by the client
    inv.on_held_slot(3);
    touched(&mut inv, "held slot (server)");
    inv.select(4);
    touched(&mut inv, "held slot (client)");
    // client-side uses of the held stack
    assert!(inv.consume_held(1));
    touched(&mut inv, "consume_held");
    inv.set_hand(false, stone());
    touched(&mut inv, "set_hand");
    assert!(inv.drop_held(false));
    touched(&mut inv, "drop_held");
    // a click on a hotbar slot (picks the stack up) in the player's inventory screen
    inv.set_hand(false, stone());
    inv.tick();
    inv.open_inventory().unwrap();
    inv.tick();
    inv.take_player_touched();
    let sent = inv
        .click(Click::Pickup {
            slot: 36,
            right: false,
        })
        .unwrap();
    touched(&mut inv, "click");
    let Outgoing::Click(sent) = sent else {
        panic!("{sent:?}")
    };
    // the server rejects it: whatever the client does then with the slots sets the flag
    let before = inv.held().cloned();
    inv.on_transaction(0, sent.action, false);
    for _ in 0..40 {
        inv.tick();
    }
    let changed = inv.held().cloned() != before;
    assert!(inv.take_player_touched() || !changed, "rejected click");
    if swap40 {
        // the number key 40 / swap-hands key over a slot (the off hand)
        // the server resends the window after the rejection
        inv.on_window_items(0, (0..46).map(|_| stone()));
        inv.tick();
        inv.take_player_touched();
        inv.click(Click::Swap {
            slot: 37,
            hotbar: 40,
        })
        .unwrap();
        touched(&mut inv, "swap with the off hand");
    }
    // a new player entity
    inv.reset();
    touched(&mut inv, "reset");
}

#[test]
#[cfg(feature = "v1_8")]
fn every_hand_path_sets_the_flag_1_8() {
    legacy_paths(Version::V1_8, false, false);
}

#[test]
#[cfg(feature = "v1_12")]
fn every_hand_path_sets_the_flag_1_12() {
    legacy_paths(Version::V1_12, true, false);
}

#[test]
#[cfg(feature = "v1_16_5")]
fn every_hand_path_sets_the_flag_1_16_5() {
    legacy_paths(Version::V1_16_5, true, true);
}

#[test]
#[cfg(feature = "v26_1")]
fn every_hand_path_sets_the_flag_26_1() {
    let mut inv = fresh(Version::V26_1);
    let stone = || Some(Stack::new(1, 5, 0));
    inv.on_set_slot_modern(0, 1, 36, stone());
    touched(&mut inv, "set_slot hotbar");
    inv.on_set_slot_modern(0, 2, 45, stone());
    touched(&mut inv, "set_slot off hand");
    inv.on_window_items_modern(0, 3, (0..46).map(|_| stone()), None);
    touched(&mut inv, "window_items");
    inv.on_held_slot(2);
    touched(&mut inv, "held slot (server)");
    inv.select(5);
    touched(&mut inv, "held slot (client)");
    inv.set_hand(true, None);
    touched(&mut inv, "set_hand");
    inv.tick();
    inv.open_inventory().unwrap();
    inv.tick();
    inv.take_player_touched();
    inv.click(Click::Swap {
        slot: 9,
        hotbar: 40,
    })
    .unwrap();
    touched(&mut inv, "swap with the off hand");
    inv.reset();
    touched(&mut inv, "reset");
}

#[test]
#[cfg(feature = "v1_16_5")]
fn a_clone_is_touched() {
    let mut inv = fresh(Version::V1_16_5);
    let mut c = inv.clone();
    touched(&mut c, "clone");
    assert!(!inv.take_player_touched());
}
