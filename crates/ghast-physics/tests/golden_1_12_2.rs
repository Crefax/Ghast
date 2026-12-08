//! Replays the committed 1.12.2 golden vectors (`tests/golden/1.12.2/`) bit for bit.
#![cfg(feature = "v1_12")]
#![recursion_limit = "256"]

mod common;

use common::repo_root;
use common::v112::replay_file;

fn check(file: &str) {
    let path = repo_root().join("tests/golden/1.12.2").join(file);
    let s = replay_file(&path);
    for f in s.failures.iter().take(10) {
        eprintln!("MISMATCH {f}");
    }
    eprintln!(
        "{file}: {} cases, {} ticks matched, {} cases differ",
        s.cases,
        s.ticks,
        s.failures.len()
    );
    assert!(s.cases > 0, "no cases in {file}");
    assert!(
        s.failures.is_empty(),
        "{} of {} cases in {file} differ from vanilla (first: {})",
        s.failures.len(),
        s.cases,
        s.failures[0]
    );
}

#[test]
fn scenarios_1_12_2() {
    check("scenarios.jsonl.gz");
}

#[test]
fn fuzz_seed1_1_12_2() {
    check("fuzz_seed1.jsonl.gz");
}

#[test]
fn fuzz_edges_seed1_1_12_2() {
    check("fuzz_edges_seed1.jsonl.gz");
}

#[test]
fn entities_1_12_2() {
    check("entities.jsonl.gz");
}

/// Elytra: the glide request, the server's flag 7, the glide, creative flight, the 0.6 box and
/// attached firework rockets (hand cases + the golden elytra fuzz).
#[test]
fn elytra_1_12_2() {
    check("elytra.jsonl.gz");
}

/// Riding a boat the client controls: paddling on water, land and ice, falls into water and onto
/// land, walls, other boats and mobs, flowing water, lily pads, cobwebs, server corrections and
/// the server's dismount (hand cases + the golden boat fuzz).
#[test]
fn boats_1_12_2() {
    check("boats.jsonl.gz");
}

/// Boat seats: a second passenger in front of or behind the player, a boat the player does not
/// control (the server's moves interpolated over 10 steps, frozen while the player drives),
/// hand-overs of the front seat (hand cases + golden fuzz).
#[test]
fn boats_seat_1_12_2() {
    check("boats_seat.jsonl.gz");
}

/// The server's placement after taking the player off a minecart on a rail or a boat, in either
/// order with set-passengers, then the free ticks.
#[test]
fn dismounts_1_12_2() {
    check("dismounts.jsonl.gz");
}

/// Sitting in a minecart the server moves: its interpolation, the passenger's own tick, the
/// seat, the server's dismount (hand cases + the golden minecart fuzz).
#[test]
fn minecarts_1_12_2() {
    check("minecarts.jsonl.gz");
}

/// Pistons moving blocks and the player on 1.12.2 (the 1.11+ block entity: overlap pushes with
/// the 0.51 per-tick limit, the pushed entity's collision leaves its pusher out, retracting heads
/// pull back): hand cases + the driven golden fuzz, block-entity state and block changes too.
#[test]
fn pistons_1_12_2() {
    check("pistons.jsonl.gz");
}

/// Shulker box lids on 1.12.2: block actions open and close the lid, the moving lid pushes the
/// player. Not modelled yet: the vanilla vectors show the player's own move ignoring an opening
/// lid's box (it sinks into a lid opening under it and is lifted again by each push) while an
/// open lid stops a player walking into it, and a close event that does not reach a box whose
/// lid pushed the player out of its own cell; the rule behind both is not found yet.
#[test]
#[ignore = "1.12.2 shulker box lids are not modelled (see the doc comment)"]
fn shulker_boxes_1_12_2() {
    check("shulker_boxes.jsonl.gz");
}

/// Shulkers on an attached block that open and close (every attached face): the player
/// collides with the open shell and is moved by the opening one.
#[test]
fn shulker_mobs_1_12_2() {
    check("shulker_mobs.jsonl.gz");
}
