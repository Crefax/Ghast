//! Replays the committed 26.1 golden vectors (`tests/golden/26.1/`) bit for bit.
#![cfg(feature = "v26_1")]
#![recursion_limit = "256"]

mod common;

use common::repo_root;
use common::v261::replay_file;

fn check(file: &str) {
    let path = repo_root().join("tests/golden/26.1").join(file);
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let s = replay_file(&path);
    for f in s.failures.iter().take(40) {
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
fn scenarios_26_1() {
    check("scenarios.jsonl.gz");
}

/// Joins through the level-load gate: no ticking until `player_loaded`, then the normal tick.
#[test]
fn joins_26_1() {
    check("joins.jsonl.gz");
}

#[test]
fn fuzz_seed1_26_1() {
    check("fuzz_seed1.jsonl.gz");
}

#[test]
fn fuzz_edges_seed1_26_1() {
    check("fuzz_edges_seed1.jsonl.gz");
}

#[test]
fn fuzz_extras_seed1_26_1() {
    check("fuzz_extras_seed1.jsonl.gz");
}

/// Position packets with delta movement under all relative-bit combinations, with entity motion
/// around them (hand-written cases + the `withTeleports` fuzz stream).
#[test]
fn teleports_26_1() {
    check("teleports.jsonl.gz");
}

/// Gliding with an elytra: start, glide physics, rockets, climbables, the server's shared flags.
#[test]
fn elytra_26_1() {
    check("elytra.jsonl.gz");
}

/// Riptide: the trident launch on release, the spin counter, the server's spin flag and pose.
#[test]
fn riptide_26_1() {
    check("riptide.jsonl.gz");
}

/// Other entities: collision with boats and shulkers, pushes by mobs and boats.
#[test]
fn entities_26_1() {
    check("entities.jsonl.gz");
}

/// The nether: fast lava flow (the dimension's fast_lava attribute), build height 0-255.
#[test]
fn nether_26_1() {
    check("nether.jsonl.gz");
}

/// The world border: set, moved and lerping (the collision size lags the lerp by a tick).
#[test]
fn border_26_1() {
    check("border.jsonl.gz");
}

/// Boats the player rides and controls: water, land, ice, falls, walls, flowing water, under
/// water, other boats, server corrections, dismounts.
#[test]
fn boats_26_1() {
    check("boats.jsonl.gz");
}

/// Riding a minecart the server moves: the passenger's tick and seat.
#[test]
fn minecarts_26_1() {
    check("minecarts.jsonl.gz");
}

/// Riding living mounts (horses, donkeys, mules, skeleton and zombie horses): the rider's input,
/// the jump bar, rearing, fluids, steps, server corrections, dismounts.
#[test]
fn mounts_26_1() {
    check("mounts.jsonl.gz");
}

/// Riding a happy ghast: harness, flying input (pitch, jump), turning, fluids, walls, the
/// `STAYS_STILL` flag, seats, server corrections, dismounts.
#[test]
fn mounts_ghast_26_1() {
    check("mounts_ghast.jsonl.gz");
}

/// Riding a nautilus or zombie nautilus: tame and saddle, swimming by pitch, the dash bar and its
/// cooldown, the server's dash flag, land, lava, bubble columns, corrections, dismounts.
#[test]
fn mounts_nautilus_26_1() {
    check("mounts_nautilus.jsonl.gz");
}

/// Riding pigs and striders: the stick in either hand, boosts, lava walking and floating, the
/// strider's cold speed and walk-animation seat, fluids, steps, server corrections, dismounts.
#[test]
fn mounts_steer_26_1() {
    check("mounts_steer.jsonl.gz");
}

/// Riding camels and camel husks: dashes and their cooldown, sprinting, sitting and standing up
/// against the game time, the seat's height, fluids, steps, server corrections, dismounts.
#[test]
fn mounts_camel_26_1() {
    check("mounts_camel.jsonl.gz");
}

/// The player's pose dimensions (`Avatar.POSES`) against the oracle's entity size dump.
#[test]
fn player_pose_dimensions_26_1() {
    use ghast_physics::modern::Pose;
    let path = repo_root().join("tests/golden/26.1/entity_sizes.jsonl.gz");
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let line = common::open_lines(&path)
        .find(|l| l.contains("\"minecraft:player (client player)\""))
        .expect("client player line");
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    let f = |x: &serde_json::Value| common::f32_of(x);
    for (name, pose) in [
        ("standing", Pose::Standing),
        ("crouching", Pose::Crouching),
        ("swimming", Pose::Swimming),
        ("fall_flying", Pose::FallFlying),
        ("spin_attack", Pose::SpinAttack),
        ("sleeping", Pose::Sleeping),
        ("dying", Pose::Dying),
    ] {
        let d = &v["poses"][name];
        assert!(!d.is_null(), "pose {name} missing from the dump");
        let (w, h, e) = pose.dimensions();
        assert_eq!((f(&d[0]), f(&d[1]), f(&d[2])), (w, h, e), "pose {name}");
    }
}

/// Pistons around the player (hand cases + driven fuzz): the player, the moving blocks and the
/// watched blocks every tick.
#[test]
fn pistons_26_1() {
    let path = repo_root().join("tests/golden/26.1/pistons.jsonl.gz");
    let s = common::pistons26::replay_file_26_1(&path);
    for f in s.failures.iter().take(40) {
        eprintln!("MISMATCH {f}");
    }
    eprintln!(
        "pistons: {} cases, {} ticks matched, {} cut at another entity, {} with a push, {} differ",
        s.cases,
        s.ticks,
        s.cut,
        s.pushed,
        s.failures.len()
    );
    assert!(
        s.failures.is_empty(),
        "{} of {} piston cases differ",
        s.failures.len(),
        s.cases
    );
}

/// Shulker box lids: the block event opens / closes the lid, the block collides as the block
/// entity's stretched box, the opening lid pushes the player (each facing, the player in and
/// beside the lid's way, on top of it, walking, jumping and sneaking into it; repeated and
/// spurious events, replaced and removed blocks).
#[test]
fn shulker_boxes_26_1() {
    common::pistons26::check_file(
        "26.1",
        "shulker_boxes.jsonl.gz",
        common::pistons26::replay_file_26_1,
    );
}

/// Shulker mobs attached to every face open (peek entity data) with the player in the way, on
/// top and walking into them, also scaled (the scale attribute, at most 3): the open shell
/// collides, the opening one moves the player.
#[test]
fn shulker_mobs_26_1() {
    check("shulker_mobs.jsonl.gz");
}

/// Two passengers on a camel (the player behind or in front of an armor stand), the server moving
/// the camel the player does not steer, hand-overs both ways.
#[test]
fn mounts_seat_26_1() {
    check("mounts_seat.jsonl.gz");
}

/// Two passengers in a boat or raft: the player behind (the server moves it) or in front.
#[test]
fn boats_seat_26_1() {
    check("boats_seat.jsonl.gz");
}

/// A mount's state at the boarding: dash cooldowns, boosts, server moves before.
#[test]
fn mounts_board_26_1() {
    check("mounts_board.jsonl.gz");
}

/// Lab findings: the server's dismount teleport above the ground next to the mount (its push),
/// the strider's lava-to-grass square, boarding with the rider's yaw over 180 degrees away.
#[test]
fn mounts_lab_26_1() {
    check("mounts_lab.jsonl.gz");
}
