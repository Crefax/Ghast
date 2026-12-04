//! Projectiles, item entities, experience orbs, primed TNT and falling blocks of 1.8.9, 1.12.2
//! and 1.16.5 against the vanilla oracle (`tests/golden/<v>/projectiles.jsonl.gz`, both sides),
//! and the launch velocities (`projectile_launch.jsonl.gz`), bit for bit.
#![cfg(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5"))]
#![recursion_limit = "256"]

mod common;

use common::projectiles_legacy::ProjSummary;
use common::repo_root;

fn golden(version: &str) -> Option<std::path::PathBuf> {
    let path = repo_root()
        .join("tests/golden")
        .join(version)
        .join("projectiles.jsonl.gz");
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipped: {} not found", path.display());
        None
    }
}

fn report(version: &str, s: &ProjSummary) {
    for f in s.failures.iter().take(20) {
        eprintln!("MISMATCH {f}");
    }
    for (k, (c, t)) in &s.by_kind {
        eprintln!("  {k}: {c} cases, {t} ticks");
    }
    eprintln!(
        "{version} projectiles: {} cases, {} ticks matched, {} cases differ",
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

fn launch_file(version: &str) -> Option<std::path::PathBuf> {
    let path = repo_root()
        .join("tests/golden")
        .join(version)
        .join("projectile_launch.jsonl.gz");
    path.exists().then_some(path)
}

#[cfg(feature = "v1_8")]
#[test]
fn launches_1_8_9() {
    if let Some(p) = launch_file("1.8.9") {
        match common::projectiles_legacy::v1_8::replay_launches(&p) {
            Ok((n, u)) => eprintln!(
                "1.8.9: {n} launch lines matched ({u} drops one unit off in the JVM's sin/cos term)"
            ),
            Err(e) => panic!("1.8.9: {e}"),
        }
    }
}

#[cfg(feature = "v1_8")]
#[test]
fn projectiles_1_8_9() {
    if let Some(p) = golden("1.8.9") {
        report("1.8.9", &common::projectiles_legacy::v1_8::replay_file(&p));
    }
}

#[cfg(feature = "v1_12")]
#[test]
fn launches_1_12_2() {
    if let Some(p) = launch_file("1.12.2") {
        match common::projectiles_legacy::v1_12::replay_launches(&p) {
            Ok((n, u)) => eprintln!(
                "1.12.2: {n} launch lines matched ({u} drops one unit off in the JVM's sin/cos term)"
            ),
            Err(e) => panic!("1.12.2: {e}"),
        }
    }
}

#[cfg(feature = "v1_12")]
#[test]
fn projectiles_1_12_2() {
    if let Some(p) = golden("1.12.2") {
        report(
            "1.12.2",
            &common::projectiles_legacy::v1_12::replay_file(&p),
        );
    }
}

#[cfg(feature = "v1_16_5")]
#[test]
fn launches_1_16_5() {
    if let Some(p) = launch_file("1.16.5") {
        match common::projectiles_legacy::v1_16_5::replay_launches(&p) {
            Ok((n, u)) => eprintln!(
                "1.16.5: {n} launch lines matched ({u} drops one unit off in the JVM's sin/cos term)"
            ),
            Err(e) => panic!("1.16.5: {e}"),
        }
    }
}

#[cfg(feature = "v1_16_5")]
#[test]
fn projectiles_1_16_5() {
    if let Some(p) = golden("1.16.5") {
        report(
            "1.16.5",
            &common::projectiles_legacy::v1_16_5::replay_file(&p),
        );
    }
}

/// `fishing.jsonl.gz` of a version: client bobbers with a hooked entity (and on 1.16.5 the
/// bite's jerk).
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
fn fishing_golden(version: &str) -> Option<std::path::PathBuf> {
    let path = repo_root()
        .join("tests/golden")
        .join(version)
        .join("fishing.jsonl.gz");
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipped: {} not found", path.display());
        None
    }
}

#[cfg(feature = "v1_12")]
#[test]
fn fishing_1_12_2() {
    if let Some(p) = fishing_golden("1.12.2") {
        report(
            "1.12.2 fishing",
            &common::projectiles_legacy::v1_12::replay_file(&p),
        );
    }
}

#[cfg(feature = "v1_16_5")]
#[test]
fn fishing_1_16_5() {
    if let Some(p) = fishing_golden("1.16.5") {
        report(
            "1.16.5 fishing",
            &common::projectiles_legacy::v1_16_5::replay_file(&p),
        );
    }
}
