//! Fake worlds of every version for the integration tests.

#![allow(dead_code)]

use ghast_pathfinder::{
    Config, ControllerConfig, Goal, MoveKind, Path, Pathfinder, PlanError, SimOutcome, SimReport,
    Version, simulate,
};

pub mod courses;

/// Blocks the tests build with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum B {
    Air,
    Stone,
    Lava,
    Glass,
    /// A bottom smooth stone slab.
    Slab,
    SoulSand,
    Water,
    Fence,
    /// An upright oak log.
    Log,
    /// Bottom oak stairs going up toward 0 = +X, 1 = -X, 2 = +Z, 3 = -Z.
    Stairs(u8),
    /// A cobweb (the planner never puts the body in one).
    Cobweb,
    /// A cactus (its box is inset by 1/16; touching its cell hurts).
    Cactus,
}

const STAIR_FACING: [&str; 4] = ["east", "west", "south", "north"];

/// The raw state of `b` in one of the 26.x data modules.
macro_rules! modern_raw {
    ($m:ident, $b:expr) => {{
        use ghast_data::$m::{Block, BlockState};
        let s = match $b {
            B::Air => Block::AIR.default_state(),
            B::Stone => Block::STONE.default_state(),
            B::Lava => Block::LAVA.default_state(),
            B::Glass => Block::GLASS.default_state(),
            B::Slab => BlockState::parse("smooth_stone_slab[type=bottom]").unwrap(),
            B::SoulSand => Block::SOUL_SAND.default_state(),
            B::Water => Block::WATER.default_state(),
            B::Fence => Block::OAK_FENCE.default_state(),
            B::Log => Block::OAK_LOG.default_state(),
            B::Cobweb => Block::COBWEB.default_state(),
            B::Cactus => Block::CACTUS.default_state(),
            B::Stairs(d) => BlockState::parse(&format!(
                "oak_stairs[facing={},half=bottom]",
                STAIR_FACING[usize::from(d & 3)]
            ))
            .unwrap(),
        };
        s.id()
    }};
}

pub fn raw(v: Version, b: B) -> u16 {
    match v {
        Version::V1_8 | Version::V1_12 => match b {
            B::Air => 0,
            B::Stone => 1 << 4,
            B::Lava => 11 << 4,
            B::Glass => 20 << 4,
            B::Slab => 44 << 4,
            B::SoulSand => 88 << 4,
            B::Water => 9 << 4,
            B::Fence => 85 << 4,
            B::Log => 17 << 4,
            B::Stairs(d) => 53 << 4 | u16::from(d & 3),
            B::Cobweb => 30 << 4,
            B::Cactus => 81 << 4,
        },
        Version::V26_1 => modern_raw!(v26_1, b),
        Version::V26_2 => modern_raw!(v26_2, b),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => modern_raw!(v26_3, b),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => modern_raw!(v26_4, b),
        _ => {
            use ghast_data::v1_16_5::{Block, Property};
            let s = match b {
                B::Air => Block::AIR.default_state(),
                B::Stone => Block::STONE.default_state(),
                B::Lava => Block::LAVA.default_state(),
                B::Glass => Block::GLASS.default_state(),
                B::Slab => Block::SMOOTH_STONE_SLAB.default_state(),
                B::SoulSand => Block::SOUL_SAND.default_state(),
                B::Water => Block::WATER.default_state(),
                B::Fence => Block::OAK_FENCE.default_state(),
                B::Log => Block::OAK_LOG.default_state(),
                B::Cobweb => Block::COBWEB.default_state(),
                B::Cactus => Block::CACTUS.default_state(),
                B::Stairs(d) => Block::OAK_STAIRS
                    .state_with(&[
                        (Property::Facing, STAIR_FACING[usize::from(d & 3)]),
                        (Property::Half, "bottom"),
                    ])
                    .unwrap(),
            };
            s.id()
        }
    }
}

/// A world of either version.
pub enum World {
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

const N_VERSIONS: usize = 5 + cfg!(feature = "v26_3") as usize + cfg!(feature = "v26_4") as usize;

pub const VERSIONS: [Version; N_VERSIONS] = [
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

impl World {
    /// Chunks -r..=r loaded, a stone floor at y = 63 over all of them.
    pub fn flat(v: Version, r: i32) -> World {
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
            World::V18(m) => m.load_chunks(-r, -r, r, r),
            World::V12(m) => m.load_chunks(-r, -r, r, r),
            World::V16(m) => m.load_chunks(-r, -r, r, r),
            World::V26(m) => m.load_chunks(-r, -r, r, r),
            World::V262(m) => m.load_chunks(-r, -r, r, r),
            #[cfg(feature = "v26_3")]
            World::V263(m) => m.load_chunks(-r, -r, r, r),
            #[cfg(feature = "v26_4")]
            World::V264(m) => m.load_chunks(-r, -r, r, r),
        }
        w.fill(
            [-16 * r, 63, -16 * r],
            [16 * r + 15, 63, 16 * r + 15],
            B::Stone,
        );
        w
    }

    pub fn version(&self) -> Version {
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

    pub fn fill(&mut self, a: [i32; 3], b: [i32; 3], blk: B) {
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

    pub fn set(&mut self, p: [i32; 3], blk: B) {
        self.fill(p, p, blk);
    }

    pub fn try_plan(&self, cfg: Config, from: [i32; 3], goal: &Goal) -> Result<Path, PlanError> {
        let pf = Pathfinder::new(cfg);
        match self {
            World::V18(m) => pf.plan(Version::V1_8, m, from, goal),
            World::V12(m) => pf.plan(Version::V1_12, m, from, goal),
            World::V16(m) => pf.plan(Version::V1_16_5, m, from, goal),
            World::V26(m) => pf.plan(Version::V26_1, m, from, goal),
            World::V262(m) => pf.plan(Version::V26_2, m, from, goal),
            #[cfg(feature = "v26_3")]
            World::V263(m) => pf.plan(Version::V26_3, m, from, goal),
            #[cfg(feature = "v26_4")]
            World::V264(m) => pf.plan(Version::V26_4, m, from, goal),
        }
    }

    pub fn plan(&self, cfg: Config, from: [i32; 3], goal: &Goal) -> Path {
        self.try_plan(cfg, from, goal)
            .unwrap_or_else(|e| panic!("{:?}: no plan {from:?} -> {goal:?}: {e}", self.version()))
    }

    pub fn simulate(&self, path: &Path) -> SimReport {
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

impl World {
    /// The raw block state at `p` (`None`: unloaded).
    pub fn raw_at(&self, p: [i32; 3]) -> Option<u32> {
        use ghast_pathfinder::BlockSource;
        let [x, y, z] = p;
        match self {
            World::V18(m) => m.raw_block(x, y, z),
            World::V12(m) => m.raw_block(x, y, z),
            World::V16(m) => m.raw_block(x, y, z),
            World::V26(m) => m.raw_block(x, y, z),
            World::V262(m) => m.raw_block(x, y, z),
            #[cfg(feature = "v26_3")]
            World::V263(m) => m.raw_block(x, y, z),
            #[cfg(feature = "v26_4")]
            World::V264(m) => m.raw_block(x, y, z),
        }
    }

    /// [`World::simulate`] one tick at a time: the report and, per tick, the index of the
    /// last step reached when the tick ran (the tick moved toward the step after it).
    pub fn simulate_traced(&self, path: &Path) -> (SimReport, Vec<usize>) {
        fn run<S: ghast_pathfinder::BlockSource + ?Sized>(
            path: &Path,
            m: &S,
        ) -> (SimReport, Vec<usize>) {
            let mut sim = ghast_pathfinder::Simulation::new(path, &ControllerConfig::default());
            let mut at = Vec::new();
            loop {
                let done = sim.step(m, 1, None).is_some();
                let r = sim.report();
                while at.len() < r.trace.len() {
                    at.push(r.reached);
                }
                if done {
                    return (sim.into_report(), at);
                }
            }
        }
        match self {
            World::V18(m) => run(path, m),
            World::V12(m) => run(path, m),
            World::V16(m) => run(path, m),
            World::V26(m) => run(path, m),
            World::V262(m) => run(path, m),
            #[cfg(feature = "v26_3")]
            World::V263(m) => run(path, m),
            #[cfg(feature = "v26_4")]
            World::V264(m) => run(path, m),
        }
    }
}

/// The moves of a path, for messages.
pub fn kinds(path: &Path) -> Vec<([i32; 3], MoveKind)> {
    path.steps.iter().map(|s| (s.pos, s.kind)).collect()
}

/// Plans to `goal` and simulates; asserts the run reached a goal block cleanly (no
/// unexpected collision, no fall damage).
pub fn check_goal(w: &World, cfg: Config, from: [i32; 3], goal: &Goal) -> (Path, SimReport) {
    check_goal_touching(w, cfg, from, goal, 0)
}

/// [`check_goal`] allowing up to `touches` ticks of horizontal collision (a box grazing the
/// wall of a narrow corridor's corner while turning at walking speed).
pub fn check_goal_touching(
    w: &World,
    cfg: Config,
    from: [i32; 3],
    goal: &Goal,
    touches: u32,
) -> (Path, SimReport) {
    let path = w.plan(cfg, from, goal);
    assert!(
        !path.partial,
        "{:?}: partial path {:?}",
        w.version(),
        kinds(&path)
    );
    let end = path.steps.last().unwrap().pos;
    assert!(goal.is_reached(end));
    let rep = w.simulate(&path);
    assert_eq!(
        rep.outcome,
        SimOutcome::Arrived,
        "{:?}: {:?} at step {} of {}, end {:?}\npath {:?}",
        w.version(),
        rep.outcome,
        rep.reached,
        path.steps.len() - 1,
        rep.end,
        kinds(&path),
    );
    let fb = [
        rep.end[0].floor() as i32,
        (rep.end[1] + 1e-4).floor() as i32,
        rep.end[2].floor() as i32,
    ];
    assert_eq!(fb, end, "{:?}: ended in {fb:?}", w.version());
    assert!(
        rep.collisions <= touches,
        "{:?}: {} ticks of unexpected collisions\npath {:?}",
        w.version(),
        rep.collisions,
        kinds(&path)
    );
    assert!(rep.max_fall <= 3.0 + 1e-3, "fall damage: {}", rep.max_fall);
    (path, rep)
}

/// [`check_goal`] to one block.
pub fn check(w: &World, cfg: Config, from: [i32; 3], to: [i32; 3]) -> (Path, SimReport) {
    check_goal(w, cfg, from, &Goal::Block(to))
}

/// Number of gap jumps of each width in a path.
pub fn parkour_gaps(path: &Path) -> Vec<u8> {
    path.steps
        .iter()
        .filter_map(|s| match s.kind {
            MoveKind::Parkour { gap } => Some(gap),
            _ => None,
        })
        .collect()
}
