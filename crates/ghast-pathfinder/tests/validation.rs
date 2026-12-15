//! Plans on small fake worlds, then runs each path through the vanilla-exact physics with the
//! controller (`simulate`): the player must reach the goal block without unexpected
//! collisions, hazards or fall damage. Every version.

use ghast_pathfinder::{
    Config, ControllerConfig, DigCost, Goal, MoveKind, Path, Pathfinder, SimOutcome, SimReport,
    Version, simulate,
};
use proptest::prelude::*;

/// Blocks the tests build with.
#[derive(Clone, Copy, Debug)]
enum B {
    Air,
    Stone,
    Dirt,
    Slab,
    SoulSand,
    Water,
    Lava,
    Glass,
    Fence,
    /// A ladder whose wall is on the +Z side.
    LadderSouthWall,
}

fn raw(v: Version, b: B) -> u16 {
    match v {
        Version::V1_8 | Version::V1_12 => match b {
            B::Air => 0,
            B::Stone => 1 << 4,
            B::Dirt => 3 << 4,
            B::Slab => 44 << 4,
            B::SoulSand => 88 << 4,
            B::Water => 9 << 4,
            B::Lava => 11 << 4,
            B::Glass => 20 << 4,
            B::Fence => 85 << 4,
            B::LadderSouthWall => 65 << 4 | 2,
        },
        Version::V26_1 => {
            use ghast_data::v26_1::{Block, BlockState};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Dirt => Block::DIRT.default_state(),
                B::Slab => BlockState::parse("smooth_stone_slab[type=bottom]").unwrap(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::LadderSouthWall => BlockState::parse("ladder[facing=north]").unwrap(),
            };
            s.id()
        }
        Version::V26_2 => {
            use ghast_data::v26_2::{Block, BlockState};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Dirt => Block::DIRT.default_state(),
                B::Slab => BlockState::parse("smooth_stone_slab[type=bottom]").unwrap(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::LadderSouthWall => BlockState::parse("ladder[facing=north]").unwrap(),
            };
            s.id()
        }
        #[cfg(feature = "v26_4")]
        Version::V26_4 => {
            use ghast_data::v26_4::{Block, BlockState};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Dirt => Block::DIRT.default_state(),
                B::Slab => BlockState::parse("smooth_stone_slab[type=bottom]").unwrap(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::LadderSouthWall => BlockState::parse("ladder[facing=north]").unwrap(),
            };
            s.id()
        }
        #[cfg(feature = "v26_3")]
        Version::V26_3 => {
            use ghast_data::v26_3::{Block, BlockState};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Dirt => Block::DIRT.default_state(),
                B::Slab => BlockState::parse("smooth_stone_slab[type=bottom]").unwrap(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::LadderSouthWall => BlockState::parse("ladder[facing=north]").unwrap(),
            };
            s.id()
        }
        _ => {
            use ghast_data::v1_16_5::{Block, Property};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Dirt => Block::DIRT.default_state(),
                B::Slab => Block::SMOOTH_STONE_SLAB.default_state(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::LadderSouthWall => Block::LADDER
                    .state_with(&[(Property::Facing, "north")])
                    .unwrap(),
            };
            s.id()
        }
    }
}

/// A world of either version.
enum World {
    V18(ghast_physics::v1_8::MemoryWorld),
    V12(ghast_physics::v1_12::MemoryWorld),
    V16(ghast_physics::v1_16_5::MemoryWorld),
    V26(ghast_physics::modern::MemoryWorld26),
    V262(ghast_physics::modern::MemoryWorld262),
    #[cfg(feature = "v26_3")]
    V263(ghast_physics::modern::MemoryWorld263),
    #[cfg(feature = "v26_4")]
    V264(ghast_physics::modern::MemoryWorld264),
}

impl World {
    /// Chunks -4..=4 loaded (x, z in -64..=79), a stone floor at y = 63 over all of it.
    fn flat(v: Version) -> World {
        let mut w = match v {
            Version::V1_8 => World::V18(ghast_physics::v1_8::memory_world()),
            Version::V1_12 => World::V12(ghast_physics::v1_12::memory_world()),
            Version::V26_1 => World::V26(ghast_physics::modern::memory_world_26_1()),
            Version::V26_2 => World::V262(ghast_physics::modern::memory_world_26_2()),
            #[cfg(feature = "v26_3")]
            Version::V26_3 => World::V263(ghast_physics::modern::memory_world_26_3()),
            #[cfg(feature = "v26_4")]
            Version::V26_4 => World::V264(ghast_physics::modern::memory_world_26_4()),
            _ => World::V16(ghast_physics::v1_16_5::memory_world()),
        };
        match &mut w {
            World::V18(m) => m.load_chunks(-4, -4, 4, 4),
            World::V12(m) => m.load_chunks(-4, -4, 4, 4),
            World::V16(m) => m.load_chunks(-4, -4, 4, 4),
            World::V26(m) => m.load_chunks(-4, -4, 4, 4),
            World::V262(m) => m.load_chunks(-4, -4, 4, 4),
            #[cfg(feature = "v26_3")]
            World::V263(m) => m.load_chunks(-4, -4, 4, 4),
            #[cfg(feature = "v26_4")]
            World::V264(m) => m.load_chunks(-4, -4, 4, 4),
        }
        w.fill([-64, 63, -64], [79, 63, 79], B::Stone);
        w
    }

    fn version(&self) -> Version {
        match self {
            World::V18(_) => Version::V1_8,
            World::V12(_) => Version::V1_12,
            World::V16(_) => Version::V1_16_5,
            World::V26(_) => Version::V26_1,
            World::V262(_) => Version::V26_2,
            #[cfg(feature = "v26_3")]
            World::V263(_) => Version::V26_3,
            #[cfg(feature = "v26_4")]
            World::V264(_) => Version::V26_4,
        }
    }

    fn fill(&mut self, a: [i32; 3], b: [i32; 3], blk: B) {
        let r = raw(self.version(), blk);
        match self {
            World::V18(m) => m.fill_raw(a, b, r),
            World::V12(m) => m.fill_raw(a, b, r),
            World::V16(m) => m.fill_raw(a, b, r),
            World::V26(m) => m.fill_raw(a, b, r),
            World::V262(m) => m.fill_raw(a, b, r),
            #[cfg(feature = "v26_3")]
            World::V263(m) => m.fill_raw(a, b, r),
            #[cfg(feature = "v26_4")]
            World::V264(m) => m.fill_raw(a, b, r),
        }
    }

    fn set(&mut self, p: [i32; 3], blk: B) {
        self.fill(p, p, blk);
    }

    fn plan(&self, cfg: Config, from: [i32; 3], goal: &Goal) -> Path {
        let pf = Pathfinder::new(cfg);
        let r = match self {
            World::V18(m) => pf.plan(Version::V1_8, m, from, goal),
            World::V12(m) => pf.plan(Version::V1_12, m, from, goal),
            World::V16(m) => pf.plan(Version::V1_16_5, m, from, goal),
            World::V26(m) => pf.plan(Version::V26_1, m, from, goal),
            World::V262(m) => pf.plan(Version::V26_2, m, from, goal),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan(Version::V26_3, m, from, goal),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan(Version::V26_4, m, from, goal),
        };
        r.unwrap_or_else(|e| panic!("{:?}: no plan {from:?} -> {goal:?}: {e}", self.version()))
    }

    fn simulate(&self, path: &Path) -> SimReport {
        let cfg = ControllerConfig::default();
        match self {
            World::V18(m) => simulate(path, m, &cfg),
            World::V12(m) => simulate(path, m, &cfg),
            World::V16(m) => simulate(path, m, &cfg),
            World::V26(m) => simulate(path, m, &cfg),
            World::V262(m) => simulate(path, m, &cfg),
            #[cfg(feature = "v26_3")]
            World::V263(m) => simulate(path, m, &cfg),
            #[cfg(feature = "v26_4")]
            World::V264(m) => simulate(path, m, &cfg),
        }
    }
}

const N_VERSIONS: usize = 5 + cfg!(feature = "v26_3") as usize + cfg!(feature = "v26_4") as usize;

const VERSIONS: [Version; N_VERSIONS] = [
    Version::V1_8,
    Version::V1_12,
    Version::V1_16_5,
    Version::V26_1,
    Version::V26_2,
    #[cfg(feature = "v26_3")]
    Version::V26_3,
    #[cfg(feature = "v26_4")]
    Version::V26_4,
];

/// Plans and simulates; asserts the run reached the goal block cleanly.
fn check(w: &World, cfg: Config, from: [i32; 3], to: [i32; 3]) -> (Path, SimReport) {
    let path = w.plan(cfg, from, &Goal::Block(to));
    assert!(!path.partial, "{:?}: partial path {path:#?}", w.version());
    assert_eq!(path.steps.last().unwrap().pos, to);
    let rep = w.simulate(&path);
    let kinds: Vec<_> = path.steps.iter().map(|s| (s.pos, s.kind)).collect();
    assert_eq!(
        rep.outcome,
        SimOutcome::Arrived,
        "{:?}: {:?} at step {} of {}, end {:?}\npath {kinds:?}",
        w.version(),
        rep.outcome,
        rep.reached,
        path.steps.len() - 1,
        rep.end,
    );
    let end = [
        rep.end[0].floor() as i32,
        (rep.end[1] + 1e-4).floor() as i32,
        rep.end[2].floor() as i32,
    ];
    assert_eq!(end, to, "{:?}: ended in {end:?}", w.version());
    assert_eq!(
        rep.collisions,
        0,
        "{:?}: unexpected collisions\npath {kinds:?}",
        w.version()
    );
    assert!(rep.max_fall <= 3.0 + 1e-3, "fall damage: {}", rep.max_fall);
    (path, rep)
}

fn has(path: &Path, f: impl Fn(MoveKind) -> bool) -> bool {
    path.steps.iter().any(|s| f(s.kind))
}

#[test]
fn flat_straight_and_diagonal() {
    for v in VERSIONS {
        let w = World::flat(v);
        let (p, r) = check(&w, Config::default(), [0, 64, 0], [30, 64, 0]);
        // Sprinting a straight line: about 30 / 0.28 ticks plus acceleration.
        assert!(r.ticks < 130, "{v:?}: {} ticks", r.ticks);
        assert!(p.steps.len() == 31);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [17, 64, -23]);
        assert!(has(&p, |k| k == MoveKind::Diagonal));
        check(
            &w,
            Config::default().with_sprint(false),
            [-5, 64, 3],
            [12, 64, 9],
        );
    }
}

#[test]
fn walls_and_a_maze() {
    for v in VERSIONS {
        let mut w = World::flat(v);
        // A wall with one opening at z = 6.
        w.fill([5, 64, -20], [5, 66, 20], B::Stone);
        w.fill([5, 64, 6], [5, 65, 6], B::Air);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [10, 64, 0]);
        assert!(p.steps.iter().any(|s| s.pos == [5, 64, 6]));
        // Corridors: glass walls one block apart.
        let mut w = World::flat(v);
        for z in [-1, 1] {
            w.fill([0, 64, z], [12, 65, z], B::Glass);
        }
        w.fill([12, 64, -1], [12, 65, 1], B::Glass);
        w.fill([11, 64, 1], [11, 65, 1], B::Air);
        w.fill([10, 64, 2], [12, 65, 2], B::Glass);
        w.fill([10, 64, 3], [10, 65, 6], B::Glass);
        w.fill([12, 64, 3], [12, 65, 6], B::Glass);
        check(&w, Config::default(), [1, 64, 0], [11, 64, 5]);
    }
}

#[test]
fn steps_up_and_down() {
    for v in VERSIONS {
        let mut w = World::flat(v);
        // A staircase up: one block per two steps forward, then a plateau, then a drop.
        for i in 0..5 {
            w.fill([2 + 2 * i, 64, -2], [40, 64 + i, 2], B::Stone);
        }
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [14, 69, 0]);
        assert!(has(&p, |k| k == MoveKind::Ascend));
        // Back down by drops of up to 3.
        let mut w = World::flat(v);
        w.fill([-3, 64, -3], [3, 66, 3], B::Stone);
        w.fill([4, 64, -3], [4, 65, 3], B::Stone);
        let (p, _) = check(&w, Config::default(), [0, 67, 0], [9, 64, 0]);
        assert!(has(&p, |k| k == MoveKind::Descend));
        // A 3-block drop straight down an edge.
        let mut w = World::flat(v);
        w.fill([-3, 64, -3], [0, 66, 3], B::Stone);
        let (p, _) = check(&w, Config::default(), [-1, 67, 0], [2, 64, 0]);
        assert!(has(&p, |k| k == MoveKind::Descend));
    }
}

#[test]
fn slabs_soul_sand_and_fences() {
    for v in VERSIONS {
        let mut w = World::flat(v);
        // Slab steps up and down, soul sand in between. The rows run across the whole way:
        // a half step down costs about as much as a detour round a short row (the follower
        // takes about 9 ticks for it), so with short rows the path goes round them.
        w.fill([3, 64, -40], [3, 64, 40], B::Slab);
        w.fill([4, 64, -40], [4, 64, 40], B::Stone);
        w.fill([5, 64, -40], [5, 64, 40], B::Slab);
        w.fill([6, 63, -40], [9, 63, 40], B::SoulSand);
        w.fill([10, 64, -40], [10, 64, 40], B::Slab);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [13, 64, 0]);
        assert!(p.steps.iter().any(|s| (s.feet_y - 64.5).abs() < 1e-9));
        assert!(p.steps.iter().any(|s| (s.feet_y - 63.875).abs() < 1e-9));
        // A fence row is not jumped (1.5 high): the path goes around it.
        let mut w = World::flat(v);
        w.fill([4, 64, -6], [4, 64, 6], B::Fence);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [8, 64, 0]);
        assert!(p.steps.iter().all(|s| s.pos[0] != 4 || s.pos[2].abs() > 6));
    }
}

#[test]
fn gap_jumps() {
    for v in VERSIONS {
        // A 1-block and a 2-block gap in a bridge over lava (no way around).
        let mut w = World::flat(v);
        w.fill([-64, 63, -64], [79, 63, 79], B::Air);
        w.fill([-40, 60, -40], [40, 60, 40], B::Lava);
        w.fill([0, 63, 0], [20, 63, 0], B::Stone);
        w.set([5, 63, 0], B::Air);
        w.fill([11, 63, 0], [12, 63, 0], B::Air);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [20, 64, 0]);
        assert!(has(&p, |k| k == MoveKind::Parkour { gap: 1 }));
        assert!(has(&p, |k| k == MoveKind::Parkour { gap: 2 }));
        // Without parkour there is no path.
        let pf = Pathfinder::new(Config::default().with_parkour(false));
        let r = match &w {
            World::V18(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            World::V12(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            World::V16(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            World::V26(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            World::V262(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([20, 64, 0])),
        };
        assert!(r.is_err() || r.unwrap().partial);
        // A gap jump down one block.
        let mut w = World::flat(v);
        w.fill([-64, 63, -64], [79, 63, 79], B::Air);
        w.fill([-40, 60, -40], [40, 60, 40], B::Lava);
        w.fill([0, 63, 0], [4, 63, 0], B::Stone);
        w.fill([6, 62, 0], [10, 62, 0], B::Stone);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [10, 63, 0]);
        assert!(has(&p, |k| matches!(k, MoveKind::Parkour { .. })));
    }
}

#[test]
fn water() {
    for v in VERSIONS {
        // A pool 3 deep across the way, walls on the sides.
        let mut w = World::flat(v);
        w.fill([3, 60, -64], [8, 63, 79], B::Water);
        w.fill([3, 59, -64], [8, 59, 79], B::Stone);
        let (p, _) = check(&w, Config::default(), [0, 64, 0], [12, 64, 0]);
        assert!(has(&p, |k| k == MoveKind::Swim), "{v:?}");
        // Without swimming the pool cannot be crossed (a 6-wide gap).
        let pf = Pathfinder::new(Config::default().with_swim(false));
        let r = match &w {
            World::V18(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            World::V12(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            World::V16(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            World::V26(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            World::V262(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan(v, m, [0, 64, 0], &Goal::Block([12, 64, 0])),
        };
        assert!(r.is_err() || r.unwrap().partial);
    }
}

#[test]
fn ladders() {
    for v in VERSIONS {
        // A 6-high cliff with a ladder on its face.
        let mut w = World::flat(v);
        w.fill([-10, 64, 3], [10, 69, 10], B::Stone);
        w.fill([0, 64, 2], [0, 69, 2], B::LadderSouthWall);
        let (p, _) = check(&w, Config::default(), [0, 64, -3], [0, 70, 6]);
        assert!(has(&p, |k| k == MoveKind::ClimbUp), "{v:?}");
        // And down again.
        let (p, _) = check(&w, Config::default(), [0, 70, 6], [0, 64, -3]);
        assert!(has(&p, |k| k == MoveKind::ClimbDown), "{v:?}");
    }
}

#[test]
fn digging_and_placing() {
    for v in VERSIONS {
        // A closed dirt wall: only a tunnel gets through.
        let mut w = World::flat(v);
        w.fill([5, 64, -64], [5, 70, 79], B::Dirt);
        let dig = Config::default().with_dig(Some(DigCost::default()));
        let (p, _) = check(&w, dig, [0, 64, 0], [9, 64, 0]);
        assert!(p.steps.iter().any(|s| !s.dig.is_empty()), "{v:?}");
        // A trench one deep and three wide: cheaper to fill than to climb through.
        let mut w = World::flat(v);
        w.fill([5, 63, -64], [7, 63, 79], B::Air);
        w.fill([5, 62, -64], [7, 62, 79], B::Stone);
        let place = Config::default().with_place(Some(1.0)).with_parkour(false);
        let path = w.plan(place, [0, 64, 0], &Goal::Block([10, 64, 0]));
        assert!(!path.partial);
        assert!(path.steps.iter().any(|s| s.place.is_some()), "{v:?}");
        assert_eq!(w.simulate(&path).outcome, SimOutcome::Arrived, "{v:?}");
    }
}

#[test]
fn unloaded_terrain_is_not_air() {
    for v in VERSIONS {
        let w = World::flat(v);
        // x = 80 is beyond the loaded chunks: the path stops at the loaded edge.
        let path = w.plan(Config::default(), [0, 64, 0], &Goal::Block([80, 64, 0]));
        assert!(path.partial);
        let end = path.steps.last().unwrap().pos;
        assert!(end[0] <= 79 && end[0] >= 70, "{end:?}");
        assert_eq!(w.simulate(&path).outcome, SimOutcome::Arrived);
    }
}

#[test]
fn goals() {
    for v in VERSIONS {
        let w = World::flat(v);
        let pf = Pathfinder::new(Config::default());
        let plan = |g: &Goal| match &w {
            World::V18(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            World::V12(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            World::V16(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            World::V26(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            World::V262(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan(v, m, [0, 64, 0], g).unwrap(),
        };
        let p = plan(&Goal::Near {
            pos: [10, 64, 10],
            radius: 3.0,
        });
        let e = p.steps.last().unwrap().pos;
        assert!(
            Goal::Near {
                pos: [10, 64, 10],
                radius: 3.0
            }
            .is_reached(e)
        );
        let p = plan(&Goal::Xz { x: -7, z: 4 });
        assert_eq!(p.steps.last().unwrap().pos, [-7, 64, 4]);
        let p = plan(&Goal::AnyOf(vec![
            Goal::Block([20, 64, 0]),
            Goal::Block([-3, 64, 0]),
        ]));
        assert_eq!(p.steps.last().unwrap().pos, [-3, 64, 0]);
        let p = plan(&Goal::Block([0, 64, 0]));
        assert_eq!(p.steps.len(), 1);
        assert_eq!(w.simulate(&p).outcome, SimOutcome::Arrived);
    }
}

#[test]
fn verified_plans_repair_failed_moves() {
    for v in VERSIONS {
        let mut w = World::flat(v);
        w.fill([5, 64, -20], [5, 64, 20], B::Stone);
        w.fill([7, 63, -20], [7, 63, 20], B::Air);
        let pf = Pathfinder::new(Config::default());
        let (path, sim) = match &w {
            World::V18(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            World::V12(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            World::V16(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            World::V26(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            World::V262(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan_verified(v, m, [0, 64, 0], &Goal::Block([10, 64, 0]), 3),
        }
        .unwrap();
        assert_eq!(sim.outcome, SimOutcome::Arrived);
        assert!(!path.partial);
    }
}

/// Random rolling terrain (heights 0..=3 over the floor, some slabs, soul sand and holes):
/// every plan the planner finds must run in the physics.
fn terrain(v: Version, seed: u64) -> World {
    let mut w = World::flat(v);
    let mut s = seed | 1;
    let mut rnd = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for x in -12..=12 {
        for z in -12..=12 {
            let r = rnd();
            let h = (r % 4) as i32;
            if h > 0 {
                w.fill([x, 64, z], [x, 63 + h, z], B::Stone);
            }
            match (r >> 8) % 16 {
                0 => w.set([x, 64 + h, z], B::Slab),
                1 => w.set([x, 63 + h, z], B::SoulSand),
                2 if h == 0 => w.set([x, 63, z], B::Air),
                _ => {}
            }
        }
    }
    // Keep the start and the goal clear.
    for p in [[-10, 64, -10], [10, 64, 10]] {
        w.fill([p[0], 63, p[2]], [p[0], 63, p[2]], B::Stone);
        w.fill(p, [p[0], 70, p[2]], B::Air);
    }
    w
}

/// Plans across the terrain and runs the path: it must arrive without fall damage, and the
/// pre-jump check must accept every gap jump the table offered.
fn run_terrain(seed: u64, v: Version) -> Result<(), String> {
    let w = terrain(v, seed);
    let pf = Pathfinder::new(Config::default());
    let r = match &w {
        World::V18(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        World::V12(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        World::V16(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        World::V26(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        World::V262(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        #[cfg(feature = "v26_3")]
        World::V263(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
        #[cfg(feature = "v26_4")]
        World::V264(m) => pf.plan(v, m, [-10, 64, -10], &Goal::Block([10, 64, 10])),
    };
    let Ok(path) = r else { return Ok(()) };
    let rep = w.simulate(&path);
    let kinds: Vec<_> = path
        .steps
        .iter()
        .map(|s| (s.pos, s.feet_y, s.kind))
        .collect();
    if rep.outcome != SimOutcome::Arrived || rep.max_fall > 3.0 + 1e-3 || rep.jump_refusals > 0 {
        return Err(format!(
            "{v:?} seed {seed}: {:?} at step {} end {:?} max fall {} jumps refused {}\n{kinds:?}",
            rep.outcome, rep.reached, rep.end, rep.max_fall, rep.jump_refusals
        ));
    }
    Ok(())
}

/// A fixed set of random terrains (deterministic, for CI).
#[test]
fn random_terrain_paths_run_in_the_physics() {
    let mut fails = Vec::new();
    for i in 0..48u64 {
        let seed = i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed;
        for v in VERSIONS {
            if let Err(e) = run_terrain(seed, v) {
                fails.push(e);
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} of {} failed:\n{}",
        fails.len(),
        48 * VERSIONS.len(),
        fails.join("\n")
    );
}

/// Terrains the fuzz found where the follower, lined up for a planned 3-block drop, drifted
/// sideways onto a neighbouring slab and then fell 3.35 blocks (fall damage). The first one
/// failed on 1.8.9 and 26.1+, the others on 1.8.9, 1.12.2 or 26.1+ (the last one in a random
/// fuzz run on 26.1).
#[test]
fn fall_limit_regression_terrain() {
    let seeds = [
        16_276_163_290_566_166_045,
        11_436_121_106_025_061_183,
        2_988_117_994_499_890_878,
        4_289_038_694_981_753_084,
        17_870_792_968_731_033_516,
    ];
    let fails: Vec<_> = seeds
        .iter()
        .flat_map(|&s| VERSIONS.iter().map(move |&v| (s, v)))
        .filter_map(|(s, v)| run_terrain(s, v).err())
        .collect();
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// The big deterministic sweep (terrain indices `GHAST_SWEEP_FROM..GHAST_SWEEP_TO`, default
/// `0..30000`, on the version named by `GHAST_SWEEP_VERSION` (`1.8.9`, `1.12.2`, `1.16.5`,
/// `26.1`, ...; default all enabled ones)). Run one version per command:
/// `GHAST_SWEEP_VERSION=26.1 cargo test --release -p ghast-pathfinder --test validation --
/// --ignored sweep_random_terrain`.
#[test]
#[ignore = "long sweep; run on demand, one version per command"]
fn sweep_random_terrain() {
    let env = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |s| s.parse().unwrap());
    let (from, to) = (env("GHAST_SWEEP_FROM", 0), env("GHAST_SWEEP_TO", 30_000));
    let only = std::env::var("GHAST_SWEEP_VERSION").ok();
    let versions: Vec<Version> = VERSIONS
        .iter()
        .copied()
        .filter(|v| only.as_deref().is_none_or(|o| version_name(*v) == o))
        .collect();
    assert!(!versions.is_empty(), "no enabled version {only:?}");
    let mut fails = Vec::new();
    for i in from..to {
        let seed = i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed;
        for &v in &versions {
            if let Err(e) = run_terrain(seed, v) {
                eprintln!("FAIL index {i} {e}");
                fails.push(e);
            }
        }
    }
    assert!(
        fails.is_empty(),
        "{} of {} failed",
        fails.len(),
        (to - from) as usize * versions.len()
    );
}

/// Terrains of the big sweep where the follower ended `Stuck` / `OffPath` before 0.6.1, one or
/// two per cause: a straight-run aim across two half drops (block, slab, block), dropping back
/// off a step reached at its edge, overshooting a half drop onto a slab, walking on while
/// turning or off the axis onto a higher neighbour, a walking jump run that a double tap of
/// forward turned into a sprint, a jump the pre-jump check refused from one start, sliding
/// back onto the previous step, circling while lining up for a drop, and lining up from a
/// neighbour's corner above the step's slab; and (0.6.2, on 1.16.5 and 26.x) a half step
/// counted as reached with only a sliver of the box over it.
#[test]
fn follower_regression_terrain() {
    let seeds = [
        11_820_424_569_060_457_629,
        4_951_426_755_323_139_323,
        10_277_579_223_226_612_159,
        14_199_031_039_776_068_090,
        10_986_924_444_020_408_392,
        11_512_853_058_147_093_690,
        5_543_755_904_502_880_262,
        879_525_703_841_211_714,
        7_330_786_892_652_719_690,
        5_620_953_646_780_556_248,
        11_163_955_884_669_523_163,
        8_122_961_355_128_464_007,
        // A step onto a half block counted as reached with a sliver of the box on it: the
        // turn to the next step carried the box back off, down beside a one-block wall.
        12_387_966_720_781_690_370,
        5_886_555_786_992_713_516,
        7_126_063_746_566_513_552,
    ];
    let fails: Vec<_> = seeds
        .iter()
        .flat_map(|&s| VERSIONS.iter().map(move |&v| (s, v)))
        .filter_map(|(s, v)| run_terrain(s, v).err())
        .collect();
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

fn version_name(v: Version) -> &'static str {
    match v {
        Version::V1_8 => "1.8.9",
        Version::V1_12 => "1.12.2",
        Version::V1_16_5 => "1.16.5",
        Version::V26_1 => "26.1",
        Version::V26_2 => "26.2",
        #[cfg(feature = "v26_3")]
        Version::V26_3 => "26.3",
        #[cfg(feature = "v26_4")]
        Version::V26_4 => "26.4",
        _ => "?",
    }
}

proptest! {
    // 64 cases per enabled version on average (the version is drawn per case).
    #![proptest_config(ProptestConfig { cases: 64 * N_VERSIONS as u32, ..ProptestConfig::default() })]

    /// Fuzzing over every enabled version: `cargo test --release -p ghast-pathfinder --
    /// --ignored fuzz_random_terrain`. The big deterministic sample is `sweep_random_terrain`
    /// (see the crate README).
    #[test]
    #[ignore = "fuzzing; run on demand"]
    fn fuzz_random_terrain(seed in any::<u64>(), vi in 0usize..N_VERSIONS) {
        let v = VERSIONS[vi];
        if let Err(e) = run_terrain(seed, v) {
            prop_assert!(false, "{}", e);
        }
    }
}

/// 26.1: negative heights, 26.x blocks classified for standing, passing and danger.
#[test]
fn modern_blocks_and_negative_heights_26_1() {
    use ghast_data::v26_1::BlockState;
    let id = |s: &str| BlockState::parse(s).unwrap().id();
    let mut m = ghast_physics::modern::memory_world_26_1();
    m.load_chunks(-2, -2, 2, 2);
    // Deepslate floor at y = -61 (feet at -60).
    m.fill_raw([-32, -61, -32], [31, -61, 31], id("deepslate"));
    // Powder snow across the way (a player sinks in it) with one gap at z = 5.
    m.fill_raw([3, -60, -32], [3, -59, 31], id("powder_snow"));
    m.fill_raw([3, -60, 5], [3, -59, 5], 0);
    // Mud makes the floor of the next strip (14/16 high), copper grates the one after.
    m.fill_raw([6, -61, -32], [6, -61, 31], id("mud"));
    m.fill_raw([7, -61, -32], [7, -61, 31], id("copper_grate"));
    // A row of pointed dripstone and magma on the floor except at z = 0.
    m.fill_raw([9, -60, -32], [9, -60, 31], id("pointed_dripstone"));
    m.fill_raw([9, -61, -32], [9, -61, 31], id("magma_block"));
    m.set_raw(9, -60, 0, 0);
    m.set_raw(9, -61, 0, id("tuff"));
    let pf = Pathfinder::new(Config::default());
    let path = pf
        .plan(Version::V26_1, &m, [0, -60, 0], &Goal::Block([12, -60, 0]))
        .unwrap();
    assert!(!path.partial);
    for s in &path.steps {
        if s.pos[0] == 3 {
            assert_eq!(s.pos[2], 5, "through powder snow: {:?}", s.pos);
        }
        if s.pos[0] == 9 {
            assert_eq!(s.pos[2], 0, "over dripstone / magma: {:?}", s.pos);
        }
        if s.pos[0] == 6 {
            assert!(
                (s.feet_y - (-61.0 + 0.875)).abs() < 1e-9,
                "mud floor {}",
                s.feet_y
            );
        }
    }
    let rep = simulate(&path, &m, &ControllerConfig::default());
    assert_eq!(rep.outcome, SimOutcome::Arrived, "{rep:?}");
    // Below the build height is unknown, never walked into: a shaft down to the bottom row.
    m.fill_raw([-5, -64, -5], [-5, -61, -5], 0);
    let r = pf.plan(Version::V26_1, &m, [0, -60, 0], &Goal::Block([-5, -64, -5]));
    assert!(r.is_err() || r.unwrap().partial);
}

mod common;

use common::courses::{self, Tally};

/// The versions named by `GHAST_SWEEP_VERSION` (default: every enabled one).
fn sweep_versions() -> Vec<Version> {
    let only = std::env::var("GHAST_SWEEP_VERSION").ok();
    let v: Vec<Version> = VERSIONS
        .iter()
        .copied()
        .filter(|v| only.as_deref().is_none_or(|o| version_name(*v) == o))
        .collect();
    assert!(!v.is_empty(), "no enabled version {only:?}");
    v
}

/// Raw plans (planner + controller, no follower) over generated terrains: outcome counts, the
/// failing moves by class, and the ticks each kind of move took.
/// `GHAST_RICH_GEN` = `rich` (default) or `rolling`, terrain indices
/// `GHAST_SWEEP_FROM..GHAST_SWEEP_TO` (default `0..200`), `GHAST_SWEEP_VERSION` as for
/// `sweep_random_terrain`:
/// `GHAST_SWEEP_VERSION=1.8.9 cargo test --profile replay -p ghast-pathfinder --test validation
/// -- --ignored --nocapture rich_terrain_report`.
#[test]
#[ignore = "measurement; run on demand with --nocapture"]
fn rich_terrain_report() {
    let env = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |s| s.parse().unwrap());
    let (from, to) = (env("GHAST_SWEEP_FROM", 0), env("GHAST_SWEEP_TO", 200));
    let gen_rich = std::env::var("GHAST_RICH_GEN").map_or(true, |g| g != "rolling");
    for v in sweep_versions() {
        let mut tally = Tally::default();
        let mut outcomes = std::collections::BTreeMap::<String, u32>::new();
        let mut classes = std::collections::BTreeMap::<String, Vec<u64>>::new();
        let (mut refusals, mut falls, mut ratios) = (0, 0, Vec::new());
        for i in from..to {
            let seed = courses::seed_of(i);
            let t = if gen_rich {
                courses::rich(v, seed)
            } else {
                courses::rolling(v, seed)
            };
            let r = courses::run(&t, Config::default(), Some(&mut tally));
            let (Some(path), Some(rep)) = (r.path, r.report) else {
                *outcomes.entry("no plan".into()).or_default() += 1;
                continue;
            };
            if path.partial {
                *outcomes.entry("partial".into()).or_default() += 1;
                continue;
            }
            *outcomes.entry(format!("{:?}", rep.outcome)).or_default() += 1;
            refusals += u32::from(rep.jump_refusals > 0);
            falls += u32::from(rep.max_fall > 3.0 + 1e-3);
            if rep.outcome == SimOutcome::Arrived {
                let hd =
                    f64::from((t.to[0] - t.from[0]).pow(2) + (t.to[2] - t.from[2]).pow(2)).sqrt();
                ratios.push(f64::from(rep.ticks) / (hd / courses::SPRINT));
            } else {
                classes
                    .entry(courses::failure_class(&t.world, &path, &rep))
                    .or_default()
                    .push(i);
            }
        }
        ratios.sort_by(f64::total_cmp);
        let med = ratios.get(ratios.len() / 2).copied().unwrap_or(f64::NAN);
        println!(
            "== {} {} {from}..{to}: {outcomes:?} refusals {refusals} falls>3 {falls} ticks/LB median {med:.3}",
            version_name(v),
            if gen_rich { "rich" } else { "rolling" },
        );
        let (plan_s, sim_s) = courses::TIMES.with(|c| c.replace((0.0, 0.0)));
        println!("  time: planning {plan_s:.2} s, simulating {sim_s:.2} s (GHAST_TIME_SIM)");
        let mut cl: Vec<_> = classes.into_iter().collect();
        cl.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
        for (c, ix) in cl {
            println!(
                "  FAIL {:>5} {c}  e.g. {:?}",
                ix.len(),
                &ix[..ix.len().min(6)]
            );
        }
        for l in tally.lines() {
            println!("{l}");
        }
    }
}

/// Offline replicas of the live comparison's courses (rough lanes, mazes, a parkour corridor,
/// a low-ceiling climb): the raw plan's outcome, ticks and speed on each.
/// `cargo test --profile replay -p ghast-pathfinder --test validation -- --ignored --nocapture
/// course_replicas` (`GHAST_SWEEP_VERSION` to pick one version).
#[test]
#[ignore = "measurement; run on demand with --nocapture"]
fn course_replicas() {
    for v in sweep_versions() {
        let mut tally = Tally::default();
        type Make = fn(Version) -> courses::Terrain;
        let list: [(&str, Make); 7] = [
            ("flat_mixed", courses::flat_mixed),
            ("low_ceiling", courses::low_ceiling),
            ("rough_60", |v| courses::rough(v, 60, 6060)),
            ("rough_150", |v| courses::rough(v, 150, 150_150)),
            ("maze_15", |v| courses::maze(v, 15, 15)),
            ("maze_31", |v| courses::maze(v, 31, 31)),
            ("parkour", courses::parkour),
        ];
        // `GHAST_COURSE`: only the course of that name (its own move table).
        let only = std::env::var("GHAST_COURSE").ok();
        for (name, make) in list {
            if only.as_deref().is_some_and(|o| o != name) {
                continue;
            }
            let t = make(v);
            let r = courses::run(&t, Config::default(), Some(&mut tally));
            let line = match (r.path, r.report) {
                (Some(p), Some(rep)) => {
                    let len = courses::path_length(&p);
                    format!(
                        "{:?} partial {} steps {} length {len:.1} cost {:.0} ticks {} -> {:.2} blocks/s, collisions {} refusals {} max fall {:.2}",
                        rep.outcome,
                        p.partial,
                        p.steps.len(),
                        p.cost,
                        rep.ticks,
                        len / (f64::from(rep.ticks) / 20.0),
                        rep.collisions,
                        rep.jump_refusals,
                        rep.max_fall,
                    )
                }
                _ => "no plan".to_string(),
            };
            println!("== {} {name:<12} {line}", version_name(v));
        }
        for l in tally.lines() {
            println!("{l}");
        }
    }
}

/// One terrain, verbosely: `GHAST_DEBUG` = `rich:<index>`, `rolling:<index>` or a course
/// name of `course_replicas`; prints the path and the outcome.
#[test]
#[ignore = "debugging aid"]
fn debug_terrain() {
    let what = std::env::var("GHAST_DEBUG").unwrap_or_else(|_| "low_ceiling".into());
    for v in sweep_versions() {
        let t = match what.split_once(':') {
            Some(("rich", i)) => courses::rich(v, courses::seed_of(i.parse().unwrap())),
            Some(("rolling", i)) => courses::rolling(v, courses::seed_of(i.parse().unwrap())),
            Some(("cactus", i)) => cactus_terrain(v, i.parse().unwrap()),
            _ => match what.as_str() {
                "rough_60" => courses::rough(v, 60, 6060),
                "rough_150" => courses::rough(v, 150, 150_150),
                "maze_15" => courses::maze(v, 15, 15),
                "maze_31" => courses::maze(v, 31, 31),
                "parkour" => courses::parkour(v),
                "flat_mixed" => courses::flat_mixed(v),
                _ => courses::low_ceiling(v),
            },
        };
        // `GHAST_DUMP=x,z,y0,y1`: the raw block states of one column.
        if let Ok(d) = std::env::var("GHAST_DUMP") {
            let n: Vec<i32> = d.split(',').map(|s| s.parse().unwrap()).collect();
            for y in n[2]..=n[3] {
                println!(
                    "  block {} {y} {}: {:?}",
                    n[0],
                    n[1],
                    t.world.raw_at([n[0], y, n[1]])
                );
            }
        }
        let r = courses::run(&t, Config::default(), None);
        let (Some(path), Some(rep)) = (r.path, r.report) else {
            println!("{} no plan", version_name(v));
            continue;
        };
        for (k, s) in path.steps.iter().enumerate() {
            println!("  {k:>4} {:?} {:.3} {:?}", s.pos, s.feet_y, s.kind);
        }
        // `GHAST_TRACE=k0,k1`: the position each tick while the step reached is in k0..=k1.
        if let Ok(d) = std::env::var("GHAST_TRACE") {
            let n: Vec<usize> = d.split(',').map(|s| s.parse().unwrap()).collect();
            let (tr, at) = t.world.simulate_traced(&path);
            for (i, (p, &r)) in tr.trace.iter().zip(&at).enumerate() {
                if (n[0]..=n[1]).contains(&r) {
                    println!(
                        "  T{i:<5} reached {r:>4} pos {:.3} {:.3} {:.3}",
                        p[0], p[1], p[2]
                    );
                }
            }
        }
        println!(
            "{} {:?} reached {} ticks {} end {:?} fall {:.2} collisions {} (first at tick {:?})",
            version_name(v),
            rep.outcome,
            rep.reached,
            rep.ticks,
            rep.end,
            rep.max_fall,
            rep.collisions,
            rep.first_collision
        );
    }
}

/// Steps up under a low ceiling: from a 3-high space into a 2-high one (the head bumps the
/// destination's ceiling), and with a block 3 over the take-off floor (the head bumps on the
/// way up). The jump peaks only 0.2 over the step, before the centre is over it: the landing
/// on the step's edge must count. A replica of a live course and rich terrains whose raw plans
/// stalled at such a step.
#[test]
fn ascends_under_low_ceilings() {
    let mut fails = Vec::new();
    for v in VERSIONS {
        let mut terrains = vec![("low_ceiling".to_string(), courses::low_ceiling(v))];
        // dceil2 (walk / diagonal), oceil3 (walk / diagonal), both, Ascend > Ascend.
        for i in [66, 41, 43, 258, 278, 63] {
            terrains.push((format!("rich {i}"), courses::rich(v, courses::seed_of(i))));
        }
        for (name, t) in terrains {
            let r = courses::run(&t, Config::default(), None);
            let rep = r.report.expect("a plan");
            if rep.outcome != SimOutcome::Arrived || rep.max_fall > 3.0 + 1e-3 {
                fails.push(format!(
                    "{v:?} {name}: {:?} at step {}",
                    rep.outcome, rep.reached
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// Into a 1×1 pool, 2 deep, from a run: the walk into the water must not jump (a running
/// jump clears the pool and lands beyond it, off the path). Rich terrains whose raw plans
/// left the path that way.
#[test]
fn walks_into_small_pools() {
    let mut fails = Vec::new();
    for v in VERSIONS {
        for i in [279, 2394, 2678] {
            let t = courses::rich(v, courses::seed_of(i));
            let rep = courses::run(&t, Config::default(), None)
                .report
                .expect("a plan");
            if rep.outcome != SimOutcome::Arrived || rep.max_fall > 3.0 + 1e-3 {
                fails.push(format!(
                    "{v:?} rich {i}: {:?} at step {}",
                    rep.outcome, rep.reached
                ));
            }
        }
        // Since the swim-out price, rich 2678 goes round its pool: a built one that the path
        // must enter, the goal in it after a straight run (and one a turn away).
        use common::{B as CB, World as CWorld};
        let mut w = CWorld::flat(v, 2);
        // Its surface level with the feet (a walk, not a drop, into it).
        w.fill([8, 62, 0], [8, 64, 0], CB::Water);
        w.fill([8, 61, 0], [8, 61, 0], CB::Stone);
        for (from, to) in [([0, 64, 0], [8, 64, 0]), ([4, 64, -4], [8, 64, 0])] {
            let t = courses::Terrain { world: w, from, to };
            let r = courses::run(&t, Config::default(), None);
            let path = r.path.expect("a plan");
            let rep = r.report.expect("a plan");
            if rep.outcome != SimOutcome::Arrived
                || !path.steps.iter().any(|s| s.kind == MoveKind::Swim)
            {
                fails.push(format!(
                    "{v:?} pool from {from:?}: {:?} at step {}",
                    rep.outcome, rep.reached
                ));
            }
            w = t.world;
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// Cobwebs beside the path: in the inner corner cell of an L-turn, and in a row beside a
/// straight run entered from a diagonal. No part of the body may enter one (the simulation
/// checks every cell the box overlaps, the walk does not cut a corner into one).
#[test]
fn hazards_beside_the_path_are_not_touched() {
    use common::{B as CB, World as CWorld};
    let mut fails = Vec::new();
    for v in VERSIONS {
        // L-turn: along z = 0 to x = 6, then up x = 6; cobwebs fill x <= 5, z >= 1.
        let mut w = CWorld::flat(v, 2);
        w.fill([-10, 64, 1], [5, 65, 12], CB::Cobweb);
        // Straight run along z = -20 with a cobweb row at z = -19, entered diagonally.
        w.fill([-6, 64, -19], [20, 65, -19], CB::Cobweb);
        for (from, to) in [
            ([-25, 64, 0], [6, 64, 9]),
            ([0, 64, 0], [6, 64, 9]),
            ([5, 64, -1], [6, 64, 9]),
            ([4, 64, 0], [6, 64, 9]),
            ([5, 64, 0], [6, 64, 9]),
            ([-10, 64, -26], [20, 64, -20]),
            ([-12, 64, -22], [20, 64, -20]),
        ] {
            let t = courses::Terrain { world: w, from, to };
            let rep = courses::run(&t, Config::default(), None)
                .report
                .expect("a plan");
            if rep.outcome != SimOutcome::Arrived || rep.collisions > 0 {
                fails.push(format!(
                    "{v:?} {from:?} -> {to:?}: {:?} at step {}, collisions {}",
                    rep.outcome, rep.reached, rep.collisions
                ));
            }
            w = t.world;
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// A flight of bottom stairs in each of the four directions, 3 wide, four steps up to a
/// plateau: walked up by half step-ups (no jump), cleanly, faster than jumping up blocks.
#[test]
fn stairs_are_walked_up() {
    use common::{B as CB, World as CWorld};
    // (direction, stair code going up toward it)
    let dirs = [((1, 0), 0u8), ((-1, 0), 1), ((0, 1), 2), ((0, -1), 3)];
    for v in VERSIONS {
        for ((dx, dz), code) in dirs {
            let mut w = CWorld::flat(v, 2);
            // Along the direction: stair k at distance 2 + k, height 64 + k; solid below it
            // and the plateau from distance 6 on, four high.
            let at = |d: i32, side: i32, y: i32| [dx * d + dz * side, y, dz * d + dx * side];
            for k in 0..4 {
                for side in -1..=1 {
                    if k > 0 {
                        w.fill(at(2 + k, side, 64), at(2 + k, side, 63 + k), CB::Stone);
                    }
                    w.set(at(2 + k, side, 64 + k), CB::Stairs(code));
                }
            }
            for d in 6..=9 {
                for side in -1..=1 {
                    w.fill(at(d, side, 64), at(d, side, 67), CB::Stone);
                }
            }
            let (p, rep) = common::check(&w, Config::default(), at(0, 0, 64), at(8, 0, 68));
            let kinds = common::kinds(&p);
            assert!(
                p.steps.iter().all(|s| s.kind != MoveKind::Ascend),
                "{v:?} {:?}: {kinds:?}",
                (dx, dz)
            );
            // Eight blocks and four stairs: a sprint over flat ground takes about 30 ticks.
            assert!(rep.ticks <= 45, "{v:?} {:?}: {} ticks", (dx, dz), rep.ticks);

            // One stair in a walled lane with a crosswise stair behind its high side (an
            // outer corner where the shape follows the neighbours): still walked up.
            for cross in [code ^ 2, code ^ 3] {
                let mut w = CWorld::flat(v, 2);
                for d in 0..=4 {
                    for side in [-1, 1] {
                        w.fill(at(d, side, 64), at(d, side, 67), CB::Glass);
                    }
                }
                w.set(at(2, 0, 64), CB::Stairs(code));
                w.set(at(3, 0, 64), CB::Stairs(cross));
                w.fill(at(4, 0, 64), at(4, 0, 64), CB::Stone);
                let (p, _) = common::check(&w, Config::default(), at(0, 0, 64), at(4, 0, 65));
                assert!(
                    p.steps.iter().all(|s| s.kind != MoveKind::Ascend),
                    "{v:?} {:?} cross {cross}: {:?}",
                    (dx, dz),
                    common::kinds(&p)
                );
            }
        }
    }
}

/// Rich terrain `i` with 60 cacti sprinkled on the ground (never on the start or the goal).
fn cactus_terrain(v: Version, i: u64) -> courses::Terrain {
    let seed = courses::seed_of(i);
    let mut t = courses::rich(v, seed);
    let mut s = seed ^ 0xc4c7_u64 | 1;
    for _ in 0..60 {
        let x = (courses::rng(&mut s) % 41) as i32 - 20;
        let z = (courses::rng(&mut s) % 41) as i32 - 20;
        if (x, z) == (t.from[0], t.from[2]) || (x, z) == (t.to[0], t.to[2]) {
            continue;
        }
        let top = (56..80)
            .rev()
            .find(|&y| t.world.raw_at([x, y, z]).is_some_and(|r| r != 0));
        if let Some(y) = top
            && t.world.raw_at([x, y + 1, z]) == Some(0)
            && t.world.raw_at([x, y + 2, z]) == Some(0)
        {
            t.world.set([x, y + 1, z], common::B::Cactus);
        }
    }
    t
}

/// Rich terrains with cacti sprinkled on the ground (60 per terrain, never on the start or the
/// goal): outcome counts and the terrains whose run touched a hazard cell. Indices and
/// versions as for `rich_terrain_report`:
/// `GHAST_SWEEP_VERSION=1.8.9 cargo test --profile replay -p ghast-pathfinder --test validation
/// -- --ignored --nocapture cactus_sprinkle_report`.
#[test]
#[ignore = "measurement; run on demand with --nocapture"]
fn cactus_sprinkle_report() {
    let env = |k: &str, d: u64| std::env::var(k).ok().map_or(d, |s| s.parse().unwrap());
    let (from, to) = (env("GHAST_SWEEP_FROM", 0), env("GHAST_SWEEP_TO", 500));
    for v in sweep_versions() {
        let mut outcomes = std::collections::BTreeMap::<String, Vec<u64>>::new();
        for i in from..to {
            let t = cactus_terrain(v, i);
            let r = courses::run(&t, Config::default(), None);
            let key = match (r.path, r.report) {
                (Some(p), Some(rep)) if !p.partial => format!("{:?}", rep.outcome),
                (Some(_), _) => "partial".into(),
                _ => "no plan".into(),
            };
            outcomes.entry(key).or_default().push(i);
        }
        let counts: Vec<_> = outcomes.iter().map(|(k, v)| (k, v.len())).collect();
        println!("== {} cactus {from}..{to}: {counts:?}", version_name(v));
        for (k, ix) in &outcomes {
            if k != "Arrived" && k != "no plan" && k != "partial" {
                println!("  {k}: {:?}", &ix[..ix.len().min(12)]);
            }
        }
    }
}

/// Cacti beside the path (an inset box: walking past one is fine, touching its cell hurts):
/// at the outer corner of an L-turn, beside a drop's landing, beside a half step down, beside
/// a jump-up after a turn, and lining a one-wide channel entered after a turn; and rich
/// terrains with cacti sprinkled on them where the runs touched one before. No part of the
/// body may enter a cactus cell.
#[test]
fn cacti_beside_the_path_are_not_touched() {
    use common::{B as CB, World as CWorld};
    let mut fails = Vec::new();
    for v in VERSIONS {
        let mut cases: Vec<(&str, CWorld, [i32; 3], [i32; 3])> = Vec::new();
        // L-turn corridor: along z = 0, then up x = 6; cacti ahead of the turn.
        let mut w = CWorld::flat(v, 2);
        w.fill([-6, 64, -1], [7, 65, -1], CB::Glass);
        w.fill([-6, 64, 1], [5, 65, 1], CB::Glass);
        w.fill([5, 64, 2], [5, 65, 10], CB::Glass);
        w.fill([7, 64, 2], [7, 65, 10], CB::Glass);
        w.set([7, 64, 0], CB::Cactus);
        w.set([7, 64, 1], CB::Cactus);
        cases.push(("outer corner", w, [-5, 64, 0], [6, 64, 9]));
        // A two-block drop into a lane lined with cacti.
        let mut w = CWorld::flat(v, 2);
        w.fill([-4, 64, -4], [2, 65, 4], CB::Stone);
        for x in 3..=6 {
            w.set([x, 64, 1], CB::Cactus);
            w.set([x, 64, -1], CB::Cactus);
        }
        cases.push(("drop", w, [-2, 66, 0], [9, 64, 0]));
        // A run along a ledge two high, then a drop sideways off it into a lane lined with
        // cacti (the only way into it): the run's momentum carries the falling box on.
        for (h, name) in [(2, "drop after a run"), (1, "step down after a run")] {
            let mut w = CWorld::flat(v, 2);
            w.fill([-8, 64, -4], [2, 63 + h, 0], CB::Stone);
            for z in 1..=6 {
                w.set([1, 64, z], CB::Cactus);
                w.set([3, 64, z], CB::Cactus);
            }
            w.fill([0, 64, 7], [4, 65, 7], CB::Glass);
            cases.push((name, w, [-7, 64 + h, 0], [2, 64, 5]));
        }
        // A half step down (block, slab, floor) between cacti.
        let mut w = CWorld::flat(v, 2);
        w.fill([-4, 64, -4], [2, 64, 4], CB::Stone);
        w.fill([3, 64, -4], [3, 64, 4], CB::Slab);
        for x in 3..=5 {
            w.set([x, 65, 1], CB::Cactus);
            w.set([x, 65, -1], CB::Cactus);
            w.set([x + 1, 64, 1], CB::Cactus);
            w.set([x + 1, 64, -1], CB::Cactus);
        }
        cases.push(("half drop", w, [-2, 65, 0], [9, 64, 0]));
        // Up onto a ledge after a turn, between two cacti on the ledge; the only way up.
        let mut w = CWorld::flat(v, 2);
        w.fill([-10, 64, 1], [10, 64, 10], CB::Stone);
        w.fill([-10, 65, 1], [10, 66, 1], CB::Glass);
        w.fill([3, 65, 1], [3, 66, 1], CB::Air);
        w.set([2, 65, 2], CB::Cactus);
        w.set([4, 65, 2], CB::Cactus);
        cases.push(("jump-up", w, [-4, 64, 0], [3, 65, 6]));
        // A one-wide channel between two rows of cacti, entered after a run across.
        let mut w = CWorld::flat(v, 2);
        for z in 0..=8 {
            w.set([1, 64, z], CB::Cactus);
            w.set([-1, 64, z], CB::Cactus);
        }
        cases.push(("channel", w, [-6, 64, -2], [0, 64, 9]));
        for (name, world, from, to) in cases {
            let t = courses::Terrain { world, from, to };
            let r = courses::run(&t, Config::default(), None);
            let (Some(path), Some(rep)) = (r.path, r.report) else {
                fails.push(format!("{v:?} {name}: no plan"));
                continue;
            };
            if rep.outcome != SimOutcome::Arrived || rep.collisions > 0 {
                fails.push(format!(
                    "{v:?} {name}: {:?} at step {} of {}, collisions {}, end {:?}\n  {:?}",
                    rep.outcome,
                    rep.reached,
                    path.steps.len() - 1,
                    rep.collisions,
                    rep.end,
                    common::kinds(&path)
                ));
            }
        }
        // Rich terrains with cacti sprinkled on them whose runs touched one: a jump-up's head
        // into a cactus over the step, a sprint jump's boost along a look still turning, and
        // drops lined up or landing beside one.
        for i in [19, 103, 139, 199, 288, 324] {
            let t = cactus_terrain(v, i);
            let rep = courses::run(&t, Config::default(), None)
                .report
                .expect("a plan");
            if rep.outcome == SimOutcome::Hazard {
                fails.push(format!(
                    "{v:?} cactus {i}: {:?} at step {}, end {:?}",
                    rep.outcome, rep.reached, rep.end
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}

/// Jump-ups and half steps that went wrong from a run (replicas of spots on rich terrains,
/// and the terrains themselves):
/// - up onto a fence post from a run over a half step, a deep hole right behind the post and
///   the path turning on it: jumped only the way the physics lands it on the post (a jump at
///   running speed flies over a post, which has no face to stop at);
/// - through a two-high column of water standing on the floor and up a half step at its far
///   edge: not sprinted (from 1.13 a sprinting player whose head is under water swims, and a
///   swimmer does not step up);
/// - jump-ups after a turn, onto a block whose way on is a narrow fence top, before a gap
///   jump, and a diagonal step up beside a block as high as the step after it.
#[test]
fn jump_ups_and_half_steps_from_a_run() {
    use common::{B as CB, World as CWorld};
    let mut fails = Vec::new();
    for v in VERSIONS {
        let mut cases = Vec::new();
        // The post: along x = 0 over a slab onto the post at z = 3, then east along a ledge
        // walled off on its other sides.
        let mut w = CWorld::flat(v, 2);
        w.set([0, 64, 2], CB::Slab);
        w.set([0, 64, 3], CB::Fence);
        w.fill([0, 57, 4], [0, 63, 4], CB::Air);
        w.fill([1, 64, 3], [3, 64, 3], CB::Stone);
        w.fill([1, 64, 2], [4, 66, 2], CB::Stone);
        w.fill([1, 64, 4], [4, 66, 4], CB::Stone);
        w.fill([4, 64, 3], [4, 66, 3], CB::Stone);
        cases.push(("post", w, [0, 64, -5], [3, 65, 3]));
        // The water: a walled lane along z = 0.
        let mut w = CWorld::flat(v, 2);
        w.fill([-8, 64, -1], [12, 66, -1], CB::Stone);
        w.fill([-8, 64, 1], [12, 66, 1], CB::Stone);
        w.fill([3, 64, 0], [3, 65, 0], CB::Water);
        w.fill([4, 64, 0], [5, 64, 0], CB::Slab);
        cases.push(("water", w, [-5, 64, 0], [9, 64, 0]));
        for (name, i) in [
            ("rich", 61),
            ("rich", 320),
            ("rich", 331),
            ("rich", 612),
            ("rich", 1012),
            ("rich", 1147),
            ("rich", 1293),
            ("rolling", 154),
            ("rolling", 572),
        ] {
            let seed = courses::seed_of(i);
            let t = if name == "rich" {
                courses::rich(v, seed)
            } else {
                courses::rolling(v, seed)
            };
            cases.push((name, t.world, t.from, t.to));
        }
        for (k, (name, world, from, to)) in cases.into_iter().enumerate() {
            let t = courses::Terrain { world, from, to };
            let r = courses::run(&t, Config::default(), None);
            let (Some(path), Some(rep)) = (r.path, r.report) else {
                fails.push(format!("{v:?} {name} (case {k}): no plan"));
                continue;
            };
            if rep.outcome != SimOutcome::Arrived || rep.max_fall > 3.0 + 1e-3 {
                fails.push(format!(
                    "{v:?} {name} (case {k}): {:?} at step {} of {}, fall {:.2}, end {:?}\n  {:?}",
                    rep.outcome,
                    rep.reached,
                    path.steps.len() - 1,
                    rep.max_fall,
                    rep.end,
                    common::kinds(&path)
                ));
            }
        }
    }
    assert!(fails.is_empty(), "{}", fails.join("\n"));
}
