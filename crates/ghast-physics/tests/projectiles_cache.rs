//! Large replay of the modern projectile oracle: every `*.jsonl.gz` in
//! `oracle/cache/<v>/fuzz-projectiles/` for 26.1, 26.2 and 26.3 (made by `MC=<v> oracle/run.sh
//! projectiles-fuzz`), compared bit for bit, one case in memory at a time. Skips a version whose
//! directory is absent.
//!
//! Needs the git-ignored oracle cache, so it is behind the `oracle-cache` feature:
//!
//! ```sh
//! MC=26.1 oracle/run.sh projectiles-fuzz --seed 2 --count 2000 --ticks 100
//! cargo test --release -p ghast-physics --features oracle-cache --test projectiles_cache -- --nocapture
//! ```
#![cfg(all(feature = "oracle-cache", feature = "v26_1"))]
#![recursion_limit = "256"]

mod common;

use std::path::PathBuf;

use common::projectiles26::{ProjSummary, replay_file};
use common::repo_root;
use common::v261::Row;

fn files(version: &str) -> Vec<PathBuf> {
    let dir = repo_root()
        .join("oracle/cache")
        .join(version)
        .join("fuzz-projectiles");
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".jsonl.gz"))
        .collect();
    v.sort();
    v
}

fn check<R: Row>(version: &str) {
    let files = files(version);
    if files.is_empty() {
        eprintln!("skipped: no oracle/cache/{version}/fuzz-projectiles");
        return;
    }
    let mut total = ProjSummary::default();
    for f in &files {
        let s = replay_file::<R>(f);
        eprintln!(
            "{}: {} cases, {} ticks, {} differ",
            f.display(),
            s.cases,
            s.ticks,
            s.failures.len()
        );
        total.cases += s.cases;
        total.ticks += s.ticks;
        for (k, (c, t)) in s.by_kind {
            let e = total.by_kind.entry(k).or_default();
            e.0 += c;
            e.1 += t;
        }
        total.failures.extend(s.failures);
    }
    for (k, (c, t)) in &total.by_kind {
        eprintln!("  {k}: {c} cases, {t} ticks");
    }
    for f in total.failures.iter().take(20) {
        eprintln!("MISMATCH {f}");
    }
    eprintln!(
        "{version} total: {} cases, {} entity ticks matched, {} cases differ",
        total.cases,
        total.ticks,
        total.failures.len()
    );
    assert!(
        total.failures.is_empty(),
        "{} cases differ",
        total.failures.len()
    );
}

#[test]
fn projectiles_cache_26_1() {
    check::<ghast_physics::modern::V26_1>("26.1");
}

#[cfg(feature = "v26_2")]
#[test]
fn projectiles_cache_26_2() {
    check::<ghast_physics::modern::V26_2>("26.2");
}

#[cfg(feature = "v26_3")]
#[test]
fn projectiles_cache_26_3() {
    check::<ghast_physics::modern::V26_3>("26.3");
}
