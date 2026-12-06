//! What `ghast-physics` gives on its own: the vanilla player tick as a pure function.
//!
//! Builds a tiny in-memory world (a stone floor, a row of bottom slabs, then a platform one block
//! higher), then steps a player through it on 1.8.9 (`v1_8`) and on 26.1 (`modern` with the
//! `V26_1` rule set): sprint forward, walk over the slabs (step-up, no jump), jump onto the
//! platform when the move hits its edge. Every tick prints the
//! feet position, the ground flag and the packets the client would send for that tick (entity
//! actions first, then at most one movement packet). No network, no client, no async.
//!
//! ```sh
//! cargo run -p ghast-physics --example walk_and_jump
//! ```

use ghast_physics::modern::{self, V26_1};
use ghast_physics::{Keys, Packets, TickInput, v1_8};

/// Ticks to run per version (2.5 s of game time).
const TICKS: usize = 50;

fn main() {
    println!("== 1.8.9");
    walk_1_8();
    println!();
    println!("== 26.1");
    walk_26_1();
}

/// Keys of one tick: sprint forward (yaw 0 faces +Z), jump while the last move hit a wall.
fn input(yaw: f32, blocked: bool) -> TickInput {
    let keys = Keys {
        forward: true,
        sprint: true,
        jump: blocked,
        ..Keys::NONE
    };
    TickInput {
        keys,
        yaw,
        pitch: 0.0,
        using_item: false,
    }
}

fn walk_1_8() {
    // 1.8 block states are `id << 4 | meta`: stone 1, stone slab 44 (meta 0 = bottom half).
    let stone = 1 << 4;
    let slab = 44 << 4;
    let mut world = v1_8::memory_world();
    world.load_chunks(-1, -1, 1, 1);
    world.fill_raw([-8, 63, -8], [8, 63, 24], stone); // floor
    world.fill_raw([-8, 64, 4], [8, 64, 5], slab); // half a block up: stepped, not jumped
    world.fill_raw([-8, 64, 10], [8, 64, 24], stone); // a full block up: needs a jump

    let mut player = v1_8::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
    let mut out = Packets::new();
    for tick in 0..TICKS {
        out.clear();
        let inp = input(player.yaw, player.horizontal_collision);
        v1_8::tick(&mut player, &inp, &world, &mut out);
        report(tick, player.pos, player.on_ground, &out);
    }
}

fn walk_26_1() {
    // 26.x block states are global palette ids; `parse` takes the vanilla state string.
    let id = |s: &str| {
        ghast_data::v26_1::BlockState::parse(s)
            .expect("known state")
            .id()
    };
    let stone = id("stone");
    let slab = id("smooth_stone_slab[type=bottom]");
    let mut world = modern::memory_world_26_1();
    world.load_chunks(-1, -1, 1, 1);
    world.fill_raw([-8, 63, -8], [8, 63, 24], stone);
    world.fill_raw([-8, 64, 4], [8, 64, 5], slab);
    world.fill_raw([-8, 64, 10], [8, 64, 24], stone);

    let mut player = modern::PlayerState::new([0.5, 64.0, 0.5], 0.0, 0.0);
    let mut out = Packets::new();
    for tick in 0..TICKS {
        out.clear();
        let inp = input(player.yaw, player.horizontal_collision);
        modern::tick::<V26_1, _>(&mut player, &inp, &world, &mut out);
        report(tick, player.pos, player.on_ground, &out);
    }
}

fn report(tick: usize, pos: [f64; 3], on_ground: bool, out: &Packets) {
    let ground = if on_ground { "ground" } else { "air   " };
    print!(
        "tick {tick:2}  x {:.4}  y {:.4}  z {:.4}  {ground}",
        pos[0], pos[1], pos[2]
    );
    for p in out.as_slice() {
        print!("  {p:?}");
    }
    println!();
}
