//! Projectiles, item entities, experience orbs, primed TNT and falling blocks of the modern
//! versions against the vanilla oracle (`tests/golden/<v>/projectiles.jsonl.gz`, both sides), and
//! the launch velocities (`projectile_launch.jsonl.gz`), bit for bit.
#![cfg(feature = "v26_1")]
#![recursion_limit = "256"]

mod common;

use common::projectiles26::{replay_file, replay_launches};
use common::repo_root;
use common::v261::Row;

fn check<R: Row>(version: &str) {
    check_file::<R>(version, "projectiles.jsonl.gz");
}

fn check_file<R: Row>(version: &str, file: &str) {
    let path = repo_root().join("tests/golden").join(version).join(file);
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let s = replay_file::<R>(&path);
    for f in s.failures.iter().take(20) {
        eprintln!("MISMATCH {f}");
    }
    for (k, (c, t)) in &s.by_kind {
        eprintln!("  {k}: {c} cases, {t} ticks");
    }
    eprintln!(
        "{version} {file}: {} cases, {} ticks matched, {} cases differ",
        s.cases,
        s.ticks,
        s.failures.len()
    );
    assert!(
        s.failures.is_empty(),
        "{} of {} cases differ",
        s.failures.len(),
        s.cases
    );
}

fn launches<R: Row>(version: &str) {
    let path = repo_root()
        .join("tests/golden")
        .join(version)
        .join("projectile_launch.jsonl.gz");
    if !path.exists() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    match replay_launches::<R>(&path) {
        Ok(n) => eprintln!("{version}: {n} launches and drops matched"),
        Err(e) => panic!("{version}: {e}"),
    }
}

#[test]
fn projectiles_26_1() {
    check::<ghast_physics::modern::V26_1>("26.1");
}

#[test]
fn launches_26_1() {
    launches::<ghast_physics::modern::V26_1>("26.1");
}

/// Client bobbers with the bite's jerk and a hooked entity (`fishing.jsonl.gz`).
#[test]
fn fishing_26_1() {
    check_file::<ghast_physics::modern::V26_1>("26.1", "fishing.jsonl.gz");
}

#[cfg(feature = "v26_2")]
#[test]
fn fishing_26_2() {
    check_file::<ghast_physics::modern::V26_2>("26.2", "fishing.jsonl.gz");
}

#[cfg(feature = "v26_3")]
#[test]
fn fishing_26_3() {
    check_file::<ghast_physics::modern::V26_3>("26.3", "fishing.jsonl.gz");
}

#[cfg(feature = "v26_2")]
#[test]
fn projectiles_26_2() {
    check::<ghast_physics::modern::V26_2>("26.2");
}

#[cfg(feature = "v26_2")]
#[test]
fn launches_26_2() {
    launches::<ghast_physics::modern::V26_2>("26.2");
}

#[cfg(feature = "v26_3")]
#[test]
fn projectiles_26_3() {
    check::<ghast_physics::modern::V26_3>("26.3");
}

#[cfg(feature = "v26_3")]
#[test]
fn launches_26_3() {
    launches::<ghast_physics::modern::V26_3>("26.3");
}

#[cfg(feature = "v26_4")]
#[test]
fn fishing_26_4() {
    check_file::<ghast_physics::modern::V26_4>("26.4", "fishing.jsonl.gz");
}

#[cfg(feature = "v26_4")]
#[test]
fn projectiles_26_4() {
    check::<ghast_physics::modern::V26_4>("26.4");
}

#[cfg(feature = "v26_4")]
#[test]
fn launches_26_4() {
    launches::<ghast_physics::modern::V26_4>("26.4");
}

/// A dimension with another build height (a data pack's, -128 and 512 rows; the nether, 0 and
/// 256): its blocks above 319 stop a drop and a projectile, and an entity is removed 64 blocks
/// below its lowest row, not below the overworld's.
#[test]
fn the_build_height_is_the_dimensions() {
    use ghast_physics::modern::drop::{Drop, DropKind, run_drop, tick_drop};
    use ghast_physics::modern::projectile::{Projectile, ProjectileKind, run_projectile};
    use ghast_physics::modern::{ModernMemoryWorld, Side, V26_1};
    let world = |min_y, height| {
        let decode = |raw| ghast_data::v26_1::BlockState::from_id(raw).unwrap();
        let mut w = ModernMemoryWorld::new(decode, min_y, height);
        w.load_chunks(-1, -1, 0, 0);
        w
    };
    let mut w = world(-128, 512);
    w.fill_raw([-16, 350, -16], [15, 350, 15], 1);
    for side in [Side::Server, Side::Client] {
        let mut d = Drop::new(DropKind::Item, [0.5, 352.0, 0.5], [0.0; 3]);
        run_drop::<V26_1, _>(&mut d, side, &w, 100);
        assert!(d.on_ground() && d.pos()[1] == 351.0, "{side:?}: {d:?}");
    }
    let mut p = Projectile::new(ProjectileKind::Snowball, [0.5, 353.0, 0.5], [0.0; 3]);
    let hit = run_projectile::<V26_1, _>(&mut p, Side::Server, &w, 100).unwrap();
    assert_eq!(hit.hit.pos, [0, 350, 0]);
    for (w, lowest) in [(world(-128, 512), -192.0), (world(0, 256), -64.0)] {
        for (y, gone) in [(lowest + 1.0, false), (lowest - 1.0, true)] {
            let mut d = Drop::new(DropKind::Item, [0.5, y, 0.5], [0.0; 3]);
            tick_drop::<V26_1, _>(&mut d, Side::Client, &w);
            assert_eq!(d.removed(), gone, "{y}");
        }
    }
}
