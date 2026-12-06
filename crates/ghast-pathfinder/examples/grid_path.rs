//! What `ghast-pathfinder` gives on its own: plan a path through an in-memory grid and check it
//! in the vanilla-exact physics, without a client or a server.
//!
//! The world is a small ASCII maze implementing [`BlockSource`] directly (any world type can: a
//! chunk store, a test fixture, a cached snapshot). The planner finds a route on 1.8.9 and on
//! 26.1, `simulate` walks it with the same controller a live bot uses (`ghast-physics` underneath)
//! and the route is drawn back onto the map.
//!
//! ```sh
//! cargo run -p ghast-pathfinder --example grid_path
//! ```

use ghast_pathfinder::{
    BlockSource, Config, ControllerConfig, Goal, Pathfinder, SimOutcome, Version, simulate,
};

/// Top view, one character per column: `#` a wall two blocks high, `^` one block to jump onto,
/// `.` open floor, `S` the start, `G` the goal. The floor is at y = 63, so feet stand at y = 64.
const MAP: &[&str] = &[
    "############",
    "#S..#......#",
    "#...#.###..#",
    "#...^...#..#",
    "####.##.#.##",
    "#......#...#",
    "#.####.###.#",
    "#....#....G#",
    "############",
];

const FLOOR_Y: i32 = 63;

/// The maze as a block source. Raw states are the version's own (`id << 4 | meta` on 1.8.9, the
/// global palette id on 26.1), so the grid stores which block it means and the version's stone.
struct Grid {
    rows: Vec<Vec<u8>>,
    stone: u32,
}

impl Grid {
    fn cell(&self, x: i32, z: i32) -> Option<u8> {
        let row = self.rows.get(usize::try_from(z).ok()?)?;
        row.get(usize::try_from(x).ok()?).copied()
    }

    fn find(&self, c: u8) -> [i32; 3] {
        for (z, row) in self.rows.iter().enumerate() {
            if let Some(x) = row.iter().position(|&b| b == c) {
                return [x as i32, FLOOR_Y + 1, z as i32];
            }
        }
        panic!("no {} on the map", c as char);
    }
}

impl BlockSource for Grid {
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32> {
        // Outside the map is unknown: the planner never enters it (it is not air).
        let cell = self.cell(x, z)?;
        let solid = match y {
            _ if y <= FLOOR_Y => true,
            _ if y == FLOOR_Y + 1 => matches!(cell, b'#' | b'^'),
            _ if y == FLOOR_Y + 2 => cell == b'#',
            _ => false,
        };
        Some(if solid { self.stone } else { 0 })
    }

    fn is_column_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        chunk_x == 0 && chunk_z == 0 // the map fits in one chunk column
    }

    fn build_height(&self) -> Option<(i32, i32)> {
        Some((0, 256))
    }
}

fn main() {
    let stone_26_1 = ghast_data::v26_1::BlockState::parse("stone")
        .expect("known state")
        .id();
    run("1.8.9", Version::V1_8, 1 << 4);
    run("26.1", Version::V26_1, u32::from(stone_26_1));
}

fn run(label: &str, version: Version, stone: u32) {
    let grid = Grid {
        rows: MAP.iter().map(|r| r.as_bytes().to_vec()).collect(),
        stone,
    };
    let (start, goal) = (grid.find(b'S'), grid.find(b'G'));
    println!("== {label}: {start:?} -> {goal:?}");

    let pf = Pathfinder::new(Config::default());
    let path = match pf.plan(version, &grid, start, &Goal::Block(goal)) {
        Ok(path) => path,
        Err(e) => {
            println!("  no path: {e:?}");
            return;
        }
    };
    println!(
        "  {} steps, cost {:.1} ticks, {} nodes expanded, partial: {}",
        path.steps.len(),
        path.cost,
        path.expanded,
        path.partial
    );
    for step in &path.steps {
        println!(
            "    {:?} feet y {:.3} via {:?}",
            step.pos, step.feet_y, step.kind
        );
    }

    // Walk it in the physics: the controller turns in whole mouse counts, sprints, jumps at
    // the step, exactly as a live bot would.
    let run = simulate(&path, &grid, &ControllerConfig::default());
    println!(
        "  simulated: {:?} after {} ticks, end {:.3?}",
        run.outcome, run.ticks, run.end
    );
    assert_eq!(run.outcome, SimOutcome::Arrived);

    let mut map = grid.rows.clone();
    for step in &path.steps {
        let (x, z) = (step.pos[0] as usize, step.pos[2] as usize);
        if !matches!(map[z][x], b'S' | b'G') {
            map[z][x] = b'*';
        }
    }
    for row in map {
        println!("  {}", String::from_utf8_lossy(&row));
    }
}
