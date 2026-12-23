//! Searches that end early ([`settled`]) against the same ones run to the end.

use std::collections::HashSet;

use super::*;
use crate::class::{state_count, table};
use crate::control::open_tests::Rng;
use crate::{MemorySource, Path, PlanError};

/// Looks early and thoroughly: the test worlds are small.
const EAGER: Looks = Looks {
    first: 16,
    cells: 512,
};
const NEVER: Looks = Looks {
    first: usize::MAX,
    cells: 0,
};

/// Raw states of a version by what they do.
struct Palette {
    stone: u32,
    /// Ordinary floors, lower floors (slabs, ...), liquids to swim in, ladders and vines, what a
    /// click opens, and everything.
    kinds: [Vec<u32>; 5],
    all: u32,
}

impl Palette {
    fn of(v: Version) -> Palette {
        let tbl = table(v);
        let pick = |f: &dyn Fn(&Class) -> bool| {
            let mut seen = HashSet::new();
            let raws: Vec<u32> = (0..state_count(v) as u32)
                .filter(|&r| f(&tbl.classes[tbl.index(r) as usize]) && seen.insert(tbl.index(r)))
                .collect();
            assert!(!raws.is_empty(), "{v:?}");
            raws
        };
        Palette {
            stone: crate::sim::stone_raw(v),
            kinds: [
                pick(&|c| c.has(flag::FIRM)),
                pick(&|c| c.has(flag::SUPPORT) && c.top < 0.9),
                pick(&|c| c.has(flag::WATER)),
                pick(&|c| c.has(flag::CLIMB)),
                pick(&|c| c.has(flag::OPENABLE)),
            ],
            all: state_count(v) as u32,
        }
    }

    fn any(&self, r: &mut Rng, kind: usize) -> u32 {
        let k = &self.kinds[kind];
        k[r.below(k.len() as u64) as usize]
    }
}

/// Half the width of the test worlds.
const HALF: i32 = 11;

/// A small island of random ground: hills, holes, pools, pillars, closed rooms, ladders, doors
/// and odd blocks. The places a goal may be put at: on or over the ground, inside stone, on top
/// of a pillar, inside a room.
fn world(p: &Palette, r: &mut Rng) -> (MemorySource, Vec<[i32; 3]>) {
    let mut w = MemorySource::new();
    let mut goals = Vec::new();
    let (hilly, holes, odd) = (r.one_in(2), r.below(3), [8, 30, 200][r.below(3) as usize]);
    for x in -HALF..=HALF {
        for z in -HALF..=HALF {
            if holes > 0 && r.below(10) < holes * 2 {
                continue;
            }
            let top = 63 + if hilly { r.below(3) as i32 - 1 } else { 0 };
            let floor = match r.below(odd) {
                0 => p.any(r, 1),
                1 => r.below(u64::from(p.all)) as u32,
                _ => p.stone,
            };
            w.fill([x, 58, z], [x, top - 1, z], p.stone);
            w.set([x, top, z], floor);
            if r.one_in(odd) {
                let k = r.below(5) as usize;
                w.set([x, top + 1, z], p.any(r, k));
            }
            if r.one_in(40) {
                goals.push([x, top + 1, z]);
            }
        }
    }
    let spot = |r: &mut Rng| {
        let c = |r: &mut Rng| r.below(2 * HALF as u64 - 5) as i32 - HALF + 3;
        [c(r), 64, c(r)]
    };
    for _ in 0..1 + r.below(6) {
        let [x, y, z] = spot(r);
        let tall = 1 + r.below(8) as i32;
        match r.below(6) {
            // A pillar, with a ladder up some of it.
            0 => {
                w.fill([x, y, z], [x, y + tall, z], p.stone);
                goals.push([x, y + tall + 1, z]);
                if r.one_in(3) {
                    let ladder = p.any(r, 3);
                    let up = r.below(tall as u64 + 1) as i32;
                    w.fill([x + 1, y, z], [x + 1, y + up, z], ladder);
                }
            }
            // A closed room, a door in some.
            1 => {
                let n = r.below(2) as i32;
                w.fill([x - n - 1, y - 1, z - 1], [x + 1, y + 2, z + 1], p.stone);
                w.fill([x - n, y, z], [x, y + 1, z], 0);
                goals.push([x, y, z]);
                if r.one_in(4) {
                    let door = p.any(r, 4);
                    w.fill([x + 1, y, z], [x + 1, y + 1, z], door);
                }
            }
            // Stone.
            2 => {
                w.fill([x - 1, y - 1, z - 1], [x + 1, y + 2, z + 1], p.stone);
                goals.push([x, y, z]);
            }
            // A pool, or a column of water in the air.
            3 => {
                let water = p.any(r, 2);
                let top = if r.one_in(3) { y + tall } else { y - 1 };
                w.fill([x - 1, y - 2, z - 1], [x + 1, top, z + 1], water);
                goals.push([x, y - 1, z]);
            }
            // In the air.
            4 => goals.push([x, y + tall, z]),
            // A platform in the air.
            _ => {
                w.fill([x, y + tall, z], [x + 2, y + tall, z + 1], p.stone);
                goals.push([x + 1, y + tall + 1, z]);
            }
        }
    }
    (w, goals)
}

fn goal(r: &mut Rng, at: [i32; 3]) -> Goal {
    match r.below(6) {
        0 | 1 => Goal::Block(at),
        2 => Goal::Near {
            pos: at,
            radius: r.range(0.5, 4.0),
        },
        3 => Goal::GetToBlock(at),
        4 => Goal::Reach {
            pos: at,
            range: r.range(1.5, 4.5),
        },
        _ => Goal::AnyOf(vec![
            Goal::Block(at),
            Goal::Block([at[0] + 2, at[1] + 1, at[2]]),
        ]),
    }
}

/// The result of a search, whether every place was expanded, and how many were.
fn run(
    pf: &Pathfinder,
    v: Version,
    w: &MemorySource,
    from: [i32; 3],
    goal: &Goal,
    looks: Looks,
) -> (Result<Path, PlanError>, bool, usize) {
    let mut s = pf.search(v, from, goal.clone(), HashSet::new());
    s.looks = looks;
    let out = loop {
        if let Some(out) = s.step(w, Budget::nodes(200)) {
            break out;
        }
    };
    let out = out.map(|p| Path { expanded: 0, ..p });
    (out, s.exhausted(), s.expanded())
}

/// Every search that ends early gives the path the full one gives, which finds no way to the
/// goal in all there is to search.
fn early_ends(v: Version, rounds: u64) {
    let p = Palette::of(v);
    let (mut all, mut unreachable, mut early, mut saved) = (0u32, 0u32, 0u32, 0usize);
    for round in 0..rounds {
        let mut r = Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let (w, goals) = world(&p, &mut r);
        let mut cfg = Config {
            diagonal_jumps: r.one_in(2),
            parkour: !r.one_in(4),
            swim: !r.one_in(6),
            climb: !r.one_in(6),
            doors: !r.one_in(3),
            air: !r.one_in(4),
            heuristic_weight: [1.0, 1.0, 1.5][r.below(3) as usize],
            ..Config::default()
        };
        if r.one_in(3) {
            cfg.max_fall = r.range(0.0, 8.0);
        }
        let pf = Pathfinder::new(cfg);
        for at in goals {
            let goal = goal(&mut r, at);
            let from = [r.below(9) as i32 - 4, 64, r.below(9) as i32 - 4];
            let (full, exhausted, n) = run(&pf, v, &w, from, &goal, NEVER);
            let (fast, ended, m) = run(&pf, v, &w, from, &goal, EAGER);
            all += 1;
            let missed = exhausted && full.as_ref().map_or(true, |p| p.partial) && n > 0;
            unreachable += u32::from(missed);
            assert!(m <= n, "{v:?} {round}: {goal:?}");
            if m < n {
                early += 1;
                saved += n - m;
                assert!(
                    missed,
                    "{v:?} {round}: {goal:?} from {from:?} can be reached"
                );
            }
            assert_eq!(
                (fast, ended),
                (full, exhausted),
                "{v:?} {round}: {goal:?} from {from:?}, {m} of {n} nodes"
            );
        }
    }
    println!(
        "{v:?}: {all} searches, {unreachable} cannot reach the goal, {early} of them end early \
         ({} nodes less on average)",
        saved / early.max(1) as usize
    );
    assert!(
        u64::from(early) > rounds && early * 4 > unreachable && unreachable < all,
        "{v:?}: {early} of {unreachable} of {all}"
    );
}

/// [`early_ends`] for every version at once.
fn every_version(rounds: u64) {
    std::thread::scope(|s| {
        for &v in Version::ALL {
            s.spawn(move || early_ends(v, rounds));
        }
    });
}

#[test]
fn early_ends_are_final() {
    every_version(30);
}

#[test]
#[ignore = "the long run"]
fn early_ends_are_final_long() {
    every_version(1000);
}

/// On a large plain the search for a goal in the air, in stone, on a pillar or in a closed room
/// ends after a few thousand nodes, at the place the full search ends at.
#[test]
fn large_worlds_are_not_searched_to_the_end() {
    for &v in [Version::ALL[0], *Version::ALL.last().unwrap()].iter() {
        let stone = crate::sim::stone_raw(v);
        let mut w = MemorySource::new();
        w.fill([-50, 63, -50], [50, 63, 50], stone);
        w.fill([20, 64, 20], [20, 68, 20], stone);
        w.fill([-22, 64, 18], [-18, 66, 22], stone);
        w.fill([-20, 64, 20], [-20, 65, 20], 0);
        w.fill([28, 64, -22], [32, 67, -18], stone);
        let pf = Pathfinder::new(Config::default());
        let mut most = 0;
        for goal in [
            Goal::Block([24, 74, 3]),
            Goal::Block([30, 65, -20]),
            Goal::Block([20, 69, 20]),
            Goal::Block([-20, 64, 20]),
            Goal::Near {
                pos: [-20, 72, 2],
                radius: 3.0,
            },
            Goal::GetToBlock([15, 70, -9]),
            Goal::Reach {
                pos: [15, 76, 9],
                range: 4.5,
            },
        ] {
            let (full, exhausted, n) = run(&pf, v, &w, [0, 64, 0], &goal, NEVER);
            let (fast, ended, m) = run(&pf, v, &w, [0, 64, 0], &goal, Looks::default());
            println!("{v:?} {goal:?}: {m} of {n} nodes");
            assert!(exhausted && n > 10_000, "{goal:?}: {n}");
            assert_eq!((fast, ended), (full, exhausted), "{v:?} {goal:?}");
            most = most.max(m);
        }
        assert!(most <= 4096, "{v:?}: {most} nodes");
    }
}

/// No jump of any version's table leads beyond [`jump::REACH`], and none higher or lower than
/// [`within_moves`] has it.
#[test]
fn jumps_stay_within_the_bounds() {
    for &v in Version::ALL {
        let jumps = jump::Jumps::of(v);
        let mut longest = 0;
        for run in 0..=jumps.longest_run() {
            for gap in 1..=jumps.widest() {
                for dy in jump::DYS {
                    let k = jump::Key {
                        gap,
                        dy,
                        run,
                        side: 0,
                    };
                    if !jumps.lookup(k).is_empty() {
                        longest = longest.max(k.reach());
                    }
                }
            }
        }
        for k in jumps.diagonals().filter_map(|m| m.key()) {
            longest = longest.max(k.reach()).max(i32::from(k.side));
        }
        assert!((3..=jump::REACH).contains(&longest), "{v:?}: {longest}");
        assert!(jump::DYS.iter().all(|dy| (-2..=1).contains(dy)));
    }
}
