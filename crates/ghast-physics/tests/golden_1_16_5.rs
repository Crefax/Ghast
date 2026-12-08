//! Replays the committed 1.16.5 golden vectors (`tests/golden/1.16.5/`) bit for bit.
#![cfg(feature = "v1_16_5")]
#![recursion_limit = "256"]

mod common;

use common::repo_root;
use common::v116::replay_file;

fn check(file: &str) {
    let path = repo_root().join("tests/golden/1.16.5").join(file);
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let s = replay_file(&path);
    for f in &s.failures {
        eprintln!("MISMATCH {f}");
    }
    eprintln!(
        "{file}: {} cases, {} ticks matched, {} cases differ",
        s.cases,
        s.ticks,
        s.failures.len()
    );
    assert!(
        s.failures.is_empty(),
        "{} of {} cases in {file} differ",
        s.failures.len(),
        s.cases
    );
}

#[test]
fn scenarios_1_16_5() {
    check("scenarios.jsonl.gz");
}

#[test]
fn fuzz_seed1_1_16_5() {
    check("fuzz_seed1.jsonl.gz");
}

#[test]
fn fuzz_edges_seed1_1_16_5() {
    check("fuzz_edges_seed1.jsonl.gz");
}

/// Other entities: collision with boats and shulkers, pushes by mobs, other players and boats,
/// team collision rules (hand cases + the golden entities fuzz).
#[test]
fn entities_1_16_5() {
    check("entities.jsonl.gz");
}

/// The nether dimension type: lava pushes with 0.007 (hand cases + the golden nether fuzz).
#[test]
fn nether_1_16_5() {
    check("nether.jsonl.gz");
}

/// Riptide: the trident's use in water and rain, the launch, the spin counter, the spin pose and
/// the spin's contacts (hand cases + the golden riptide fuzz).
#[test]
fn riptide_1_16_5() {
    check("riptide.jsonl.gz");
}

/// Elytra: the glide start, the glide, the server's flag 7, creative flight, attached firework
/// rockets in the client world's tick order (hand cases + the golden elytra fuzz).
#[test]
fn elytra_1_16_5() {
    check("elytra.jsonl.gz");
}

/// Boats the player rides and controls: paddling on water, land, ice, walls, flowing water,
/// under water, other boats, server corrections, dismounting (hand cases + golden fuzz).
#[test]
fn boats_1_16_5() {
    check("boats.jsonl.gz");
}

/// Boat seats: a second passenger in front of or behind the player, a boat the player does not
/// control (the server's moves interpolated over 10 steps), hand-overs of the front seat, the
/// client's own dismount from the back seat (hand cases + golden fuzz).
#[test]
fn boats_seat_1_16_5() {
    check("boats_seat.jsonl.gz");
}

/// The server's placement after getting off a boat (own sneak or set-passengers, either order
/// with the teleport), then free ticks on and around the boat.
#[test]
fn dismounts_1_16_5() {
    check("dismounts.jsonl.gz");
}

/// Sitting in a minecart the server moves: its interpolation, the passenger's own tick, the
/// seat, the client's own dismount on sneak, the server's dismount (hand cases + the golden
/// minecart fuzz).
#[test]
fn minecarts_1_16_5() {
    check("minecarts.jsonl.gz");
}

/// Riding living mounts: horses (jump bar, rearing, steps, water), the rest of the horse family,
/// llamas the server moves, pigs and striders steered with their sticks (boosts, lava walking),
/// server corrections and dismounts (hand cases + golden mount fuzz).
#[test]
fn mounts_1_16_5() {
    check("mounts.jsonl.gz");
}

/// Boarding a mount the server moved while the client watched it: the mob's client tick without
/// a rider (interpolation, velocity packets and their decay, head yaw, its pushes on the player,
/// rearing) up to the set-passengers packet, then the ride (golden board fuzz).
#[test]
fn mounts_board_1_16_5() {
    check("mounts_board.jsonl.gz");
}

/// The server takes the player off a horse (the client moves it) or a pig (the server moves it)
/// and places it above the ground on, beside or off the mount, the teleport before or after the
/// set-passengers packet; then the free ticks.
#[test]
fn mounts_dismounts_1_16_5() {
    check("mounts_dismounts.jsonl.gz");
}

/// Pistons moving blocks and the player on 1.16.5 (the 1.16 block entity: overlap pushes with
/// the 0.51 per-tick limit, honey drag, the client's 5-tick hold, moving shapes): hand cases +
/// the driven golden fuzz, block-entity state and block changes too.
#[test]
fn pistons_1_16_5() {
    check("pistons.jsonl.gz");
}

/// Shulker box lids on 1.16.5: the block event opens / closes the lid, the block collides as
/// the block entity's stretched box, the moving lid pushes the player (each facing, the player
/// in and beside the lid's way, on top of it, walking, jumping and sneaking into it; repeated
/// and spurious events, replaced and removed blocks).
#[test]
fn shulker_boxes_1_16_5() {
    check("shulker_boxes.jsonl.gz");
}

/// Shulker mobs that open and close (peek 30 / 100 / 0, attached to each face): the player
/// collides with the open shell and is moved by the opening one.
#[test]
fn shulker_mobs_1_16_5() {
    check("shulker_mobs.jsonl.gz");
}
