//! The planner's move costs against the ticks the controller takes in the vanilla-exact
//! physics: per class of move, the planned cost of the move (alone, or after the move before
//! it where the plan over both is those two moves) and the ticks it took on generated terrain
//! (an on-demand measurement for calibrating the costs).

#![cfg(all(
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2"
))]

mod common;

use std::collections::BTreeMap;

use common::courses;
use ghast_pathfinder::{Config, Goal, SimOutcome, Version};

/// Per class: (steps, measured ticks, planned ticks of the move alone).
type Table = BTreeMap<String, (u64, u64, f64)>;

fn version_named(name: &str) -> Version {
    match name {
        "1.12.2" => Version::V1_12,
        "1.16.5" => Version::V1_16_5,
        "26.1" => Version::V26_1,
        "26.2" => Version::V26_2,
        #[cfg(feature = "v26_3")]
        "26.3" => Version::V26_3,
        #[cfg(feature = "v26_4")]
        "26.4" => Version::V26_4,
        _ => Version::V1_8,
    }
}

/// Planned cost and measured ticks per class of move over generated terrains.
/// `GHAST_COST_VERSION` (default 1.8.9), `GHAST_COST_FROM..GHAST_COST_TO` terrain indices
/// (default 0..300), `GHAST_COST_GEN` = `rich` (default) or `rolling`.
#[test]
#[ignore = "measurement; run on demand with --nocapture"]
fn planned_against_measured() {
    let env = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |s| s.parse().unwrap());
    let v = version_named(&std::env::var("GHAST_COST_VERSION").unwrap_or_default());
    let rich = std::env::var("GHAST_COST_GEN").map_or(true, |g| g != "rolling");
    let (from, to) = (env("GHAST_COST_FROM", 0), env("GHAST_COST_TO", 300));
    let cfg = Config::default();
    let mut table = Table::new();
    let (mut planned, mut measured) = (0.0, 0u64);
    for i in from..to {
        let seed = courses::seed_of(i);
        let t = if rich {
            courses::rich(v, seed)
        } else {
            courses::rolling(v, seed)
        };
        let Ok(path) = t.world.try_plan(cfg.clone(), t.from, &Goal::Block(t.to)) else {
            continue;
        };
        if path.partial {
            continue;
        }
        let (rep, at) = t.world.simulate_traced(&path);
        if rep.outcome != SimOutcome::Arrived {
            continue;
        }
        planned += path.cost;
        measured += u64::from(rep.ticks);
        let mut ticks = vec![0u64; path.steps.len()];
        for &r in &at {
            ticks[(r + 1).min(path.steps.len() - 1)] += 1;
        }
        // The move alone: a plan between its two steps that is that one move.
        let alone = |k: usize| {
            let (a, b) = (&path.steps[k - 1], &path.steps[k]);
            t.world
                .try_plan(cfg.clone(), a.pos, &Goal::Block(b.pos))
                .ok()
                .filter(|one| one.steps.len() == 2 && one.steps[1].kind == b.kind)
                .map(|one| one.cost)
        };
        for k in 1..path.steps.len() {
            let Some(mut cost) = alone(k) else {
                continue;
            };
            // After the move before it (a jump-up is priced by it): the plan over both moves,
            // less the first one alone, when that plan is these two moves.
            if k >= 2
                && let Some(first) = alone(k - 1)
                && let Ok(two) = t.world.try_plan(
                    cfg.clone(),
                    path.steps[k - 2].pos,
                    &Goal::Block(path.steps[k].pos),
                )
                && two.steps.len() == 3
                && two.steps[1].pos == path.steps[k - 1].pos
                && two.steps[1].kind == path.steps[k - 1].kind
                && two.steps[2].kind == path.steps[k].kind
            {
                cost = two.cost - first;
            }
            let e = table.entry(courses::step_class(&path, k)).or_default();
            e.0 += 1;
            e.1 += ticks[k];
            e.2 += cost;
        }
    }
    println!(
        "== {v:?} {} {from}..{to}: measured / planned over whole paths {:.3}",
        if rich { "rich" } else { "rolling" },
        measured as f64 / planned
    );
    for (class, (n, t, c)) in &table {
        let (t, c) = (*t as f64 / *n as f64, c / *n as f64);
        println!(
            "  {class:<22} steps {n:>7}  measured {t:>6.2}  planned {c:>6.2}  extra {:>+6.2}",
            t - c
        );
    }
}
