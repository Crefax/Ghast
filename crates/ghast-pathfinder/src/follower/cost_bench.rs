//! What a tick of the follower costs (ignored test): a walk over the rolling terrain of
//! `benches/plan.rs` in a real `ghast-world` world, for comparing two revisions by instruction
//! count. The world, the plan and the walk itself are made once; then the walk's ticks are asked
//! of a copy of the follower `GHAST_BENCH_N` times, without the player's physics. Counted with `N`
//! and with 0, the difference is the follower's alone.
//!
//! ```text
//! GHAST_BENCH_FOLLOW=1.8.9 GHAST_BENCH_N=100 \
//!   cargo test --release -p ghast-pathfinder --lib follower_cost -- --ignored --nocapture
//! ```

use std::hint::black_box;

use ghast_client::world::{self, WorldConfig};

use super::sim_io::SimIo;
use super::{FollowConfig, FollowStatus, Follower};
use crate::physics::{P16, P18, P264, Physics};
use crate::plan::{Config, Pathfinder};
use crate::world::BlockSource;
use crate::{Budget, Goal};

const GOAL: [i32; 3] = [80, 64, 60];

/// Stone, a bottom slab, soul sand.
type Ids<B> = [B; 3];

/// The rolling terrain of `benches/plan.rs` (`rolling_detour`): heights 0..=3, slabs, soul sand
/// and holes, and a wall that forces a detour.
fn rolling<B: Copy>([stone, slab, soul]: Ids<B>, air: B, mut set: impl FnMut([i32; 3], B)) {
    let mut fill = |a: [i32; 3], b: [i32; 3], s: B| {
        for x in a[0]..=b[0] {
            for y in a[1]..=b[1] {
                for z in a[2]..=b[2] {
                    set([x, y, z], s);
                }
            }
        }
    };
    fill([-128, 63, -128], [143, 63, 143], stone);
    let mut s = 0x2545_f491_4f6c_dd1du64;
    for x in -40..=110 {
        for z in -40..=110 {
            let r = super::sim_io::rng(&mut s);
            let h = (r % 3) as i32;
            if h > 0 {
                fill([x, 64, z], [x, 63 + h, z], stone);
            }
            match (r >> 8) % 20 {
                0 => fill([x, 64 + h, z], [x, 64 + h, z], slab),
                1 => fill([x, 63 + h, z], [x, 63 + h, z], soul),
                2 if h == 0 => fill([x, 63, z], [x, 63, z], air),
                _ => {}
            }
        }
    }
    fill([40, 64, -40], [40, 70, 110], stone);
    fill([40, 64, 90], [40, 70, 91], air);
    for [x, _, z] in [[0, 64, 0], GOAL] {
        fill([x, 63, z], [x, 63, z], stone);
        fill([x, 64, z], [x, 72, z], air);
    }
}

fn columns(mut load: impl FnMut(i32, i32)) {
    for x in -8..=8 {
        for z in -8..=8 {
            load(x, z);
        }
    }
}

fn world_1_8() -> world::v1_8::World {
    let mut w = world::v1_8::World::new(WorldConfig::default());
    // Only the biome bytes: an empty column.
    columns(|x, z| {
        w.apply_chunk_data(x, z, true, 1, &[1; 256]).unwrap();
    });
    let id = |id: u16| ghast_data::v1_8::BlockState::from_raw(id << 4).unwrap();
    rolling([id(1), id(44), id(88)], id(0), |[x, y, z], s| {
        assert!(w.set_block_state(x, y, z, s));
    });
    w
}

fn world_1_16_5() -> world::v1_16_5::World {
    use ghast_data::v1_16_5::Block;
    let mut w = world::v1_16_5::World::new(WorldConfig::default());
    columns(|x, z| {
        w.apply_chunk_data(x, z, true, 0, None, &[]).unwrap();
    });
    let ids = [Block::STONE, Block::SMOOTH_STONE_SLAB, Block::SOUL_SAND];
    rolling(
        ids.map(|b| b.default_state()),
        Block::AIR.default_state(),
        |[x, y, z], s| assert!(w.set_block_state(x, y, z, s)),
    );
    w
}

fn world_26_4() -> world::v26_4::World {
    use ghast_client::bytes::{BufMut, BytesMut};
    let mut w = world::v26_4::World::new(WorldConfig::default());
    w.apply_registry(
        "minecraft:dimension_type",
        [("minecraft:overworld", None)].into_iter(),
    );
    w.enter_dimension("minecraft:overworld", 0, 8);
    columns(|x, z| {
        let mut b = BytesMut::new();
        b.put_i32(x);
        b.put_i32(z);
        b.put_u8(0); // no height maps
        // 24 sections of 8 bytes: no block, no fluid, one state (air), one biome.
        b.put_slice(&[0xC0, 0x01]);
        b.put_bytes(0, 24 * 8);
        w.apply_map_chunk_body(&b.freeze()).unwrap();
    });
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap();
    let ids = [
        id("stone"),
        id("smooth_stone_slab[type=bottom]"),
        id("soul_sand"),
    ];
    rolling(ids, id("air"), |[x, y, z], s| {
        assert!(w.set_block_state(x, y, z, s));
    });
    w
}

fn mix(h: u64, x: u64) -> u64 {
    (h ^ x).wrapping_mul(0x100_0000_01b3).rotate_left(23)
}

fn measure<P: Physics, W: BlockSource>(version: &str, w: &W, n: u32) {
    // Planned within the first tick, so the ticks after it only walk.
    let cfg = FollowConfig::default()
        .with_budget(Budget::nodes(1_000_000))
        .with_verify_ticks(100_000);
    let mut f = Follower::new(Pathfinder::new(Config::default()), cfg);
    f.goto(Goal::Block(GOAL));
    let mut io = SimIo::<P, W>::new(w, [0.5, 64.0, 0.5]);
    assert_eq!(f.step(&mut io), FollowStatus::Moving);
    assert!(f.path().is_some() && !f.is_planning(), "one tick to plan");
    io.advance();
    let start = f.clone();

    // The walk: what the follower finds on each tick, and a hash of what it asked for.
    let mut ticks = Vec::new();
    let mut hash = 0;
    loop {
        ticks.push((io.state, io.turner, io.aim));
        let status = f.step(&mut io);
        for x in P::observe(&io.state).pos {
            hash = mix(hash, x.to_bits());
        }
        let look = u64::from(io.aim.0.to_bits()) << 32 | u64::from(io.aim.1.to_bits());
        hash = mix(mix(hash, look), io.keys.forward.into());
        if status != FollowStatus::Moving {
            assert_eq!(status, FollowStatus::Arrived);
            break;
        }
        io.advance();
        assert!(ticks.len() < 5000);
    }
    let stats = f.stats();
    assert_eq!((stats.plans, stats.replans), (1, 0), "{stats:?}");

    for _ in 0..n {
        let mut f = start.clone();
        for &(state, turner, aim) in &ticks {
            (io.state, io.turner, io.aim) = (state, turner, aim);
            black_box(f.step(&mut io));
        }
        assert_eq!(f.status(), FollowStatus::Arrived);
    }
    println!(
        "{version}: ticks {} trace {hash:016x} rounds {n} size_of::<Follower>() {}",
        ticks.len(),
        size_of::<Follower>()
    );
}

#[test]
#[ignore = "a measurement, see the module's documentation"]
fn follower_cost() {
    let version = std::env::var("GHAST_BENCH_FOLLOW").unwrap_or_else(|_| "1.8.9".into());
    let n = std::env::var("GHAST_BENCH_N").map_or(1, |n| n.parse().expect("GHAST_BENCH_N"));
    match version.as_str() {
        "1.8.9" => measure::<P18, _>(&version, &world_1_8(), n),
        "1.16.5" => measure::<P16, _>(&version, &world_1_16_5(), n),
        "26.4" => measure::<P264, _>(&version, &world_26_4(), n),
        v => panic!("no version {v}"),
    }
}
