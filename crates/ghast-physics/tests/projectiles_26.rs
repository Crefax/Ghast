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
