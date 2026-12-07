//! Replays the committed 1.8.9 golden vectors (`tests/golden/1.8.9/*.jsonl.gz`, made by the
//! vanilla oracle) and requires every recorded field of every tick to match bit for bit.
#![cfg(feature = "v1_8")]
#![recursion_limit = "256"]

mod common;

use common::{replay_file, repo_root};

fn check(file: &str) {
    let path = repo_root().join("tests/golden/1.8.9").join(file);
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
fn scenarios_1_8_9() {
    check("scenarios.jsonl.gz");
}

#[test]
fn fuzz_seed1_1_8_9() {
    check("fuzz_seed1.jsonl.gz");
}

#[test]
fn fuzz_edges_seed1_1_8_9() {
    if repo_root()
        .join("tests/golden/1.8.9/fuzz_edges_seed1.jsonl.gz")
        .exists()
    {
        check("fuzz_edges_seed1.jsonl.gz");
    }
}

/// Regression (live Grim test): landing on soul sand while walking into a grass edge 0.125 higher
/// steps up in the landing tick. Vanilla output of `oracle/run.sh replay` on our own cases.
#[test]
fn soulsand_edge_landing_step_up() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/soulsand_edge_1_8_9.jsonl.gz");
    let s = replay_file(&path);
    for f in &s.failures {
        eprintln!("MISMATCH {f}");
    }
    assert_eq!(s.cases, 4);
    assert!(s.failures.is_empty());
}

/// Regression (live lab run, our own throwaway account): a recorded run restarted from ghast's
/// state with its exact box; vanilla agrees through the ledge clip, the landing step-up and the
/// look-only packet. Guards the "box is the position" rule (a box rebuilt from pos differs in
/// the last bit after a clip).
#[test]
fn lab_soulsand_restart_with_box() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/lab_soulsand_restart_1_8_9.jsonl.gz");
    let s = replay_file(&path);
    for f in &s.failures {
        eprintln!("MISMATCH {f}");
    }
    assert_eq!(s.cases, 1);
    assert!(s.failures.is_empty());
}

/// Riding a boat the 1.8 client simulates: paddling on water and land, falls, walls, flowing
/// water, lily pads and snow layers removed, cobwebs, lava, the server's teleports, relative
/// moves and motion, the server's dismount (hand cases + the golden boat fuzz). The JVM's
/// `Math.sin` / `Math.cos` come from the records.
#[test]
fn boats_1_8_9() {
    check("boats.jsonl.gz");
}

/// Sitting in a minecart the server moves: its interpolation, the rider's own tick, the seat,
/// the server's dismount (hand cases + the golden minecart fuzz).
#[test]
fn minecarts_1_8_9() {
    check("minecarts.jsonl.gz");
}

/// Walking next to a boat the player does not ride: its box is solid for the move, the step-up,
/// the sneak edge guard and the water jump-out test; a minecart is walked through.
#[test]
fn boat_solids_1_8_9() {
    check("boat_solids.jsonl.gz");
}

/// Riding a horse (every kind) or a pig the server moves: the living interpolation, a saddled
/// horse turning with its rider, body yaw, rearing and the seat it moves, the jump bar and its
/// riding-jump action, the server's moves, looks, head yaw, entity data and dismounts (hand
/// cases + the golden mount fuzz).
#[test]
fn mounts_1_8_9() {
    check("mounts.jsonl.gz");
}

/// Boarding a horse or pig the server walked while the client watched it: the interpolation the
/// client has pending, the body clock and head turn, the rearing animation, then the ride
/// (golden board fuzz).
#[test]
fn mounts_board_1_8_9() {
    check("mounts_board.jsonl.gz");
}

/// The server's placement after taking the player off a horse or pig (on its back, beside it,
/// higher), in either order with the attach packet, then the free ticks falling through or next
/// to the mount.
#[test]
fn dismounts_1_8_9() {
    check("dismounts.jsonl.gz");
}

/// Pistons moving blocks and the player: extend / retract in all six directions, the player on
/// top, in front, beside and squeezed against a wall, walking / jumping / sneaking, slime
/// launches, sticky pulls, fast retracts, the server's block updates over moving blocks, push
/// limits, plus the driven golden piston fuzz. Block-entity state and every block change of the
/// watched region are compared too.
#[test]
fn pistons_1_8_9() {
    check("pistons.jsonl.gz");
}
