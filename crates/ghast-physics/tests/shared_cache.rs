//! Ticks that share one block cache ([`ghast_physics::SharedCache`]) against ticks that each have
//! their own: the same states and packets, bit for bit, over random worlds and all versions.
#![cfg(all(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_4"
))]

use std::cell::Cell;

use ghast_physics::{BlockView, Keys, Packets, SharedCache, TickInput, WorldBorder};

/// A small generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        (self.next() >> 16) % n
    }
    fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }
    fn range(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * ((self.next() >> 11) as f64 / (1u64 << 53) as f64)
    }
    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

/// Side of the box of blocks a [`Ground`] holds; it is air all round.
const SIDE: i32 = 32;

/// Blocks round a corner, some of them in columns that are not loaded, inside a border.
struct Ground<B> {
    corner: [i32; 3],
    blocks: Vec<B>,
    air: B,
    /// One bit for each chunk (by its lowest coordinate bits): not loaded.
    missing: u16,
    border: WorldBorder,
    reads: Cell<u64>,
}

impl<B: Copy> Ground<B> {
    fn at(&self, p: [i32; 3]) -> Option<usize> {
        let [x, y, z] = [0, 1, 2].map(|a| p[a] - self.corner[a]);
        [x, y, z]
            .iter()
            .all(|v| (0..SIDE).contains(v))
            .then_some(((y * SIDE + z) * SIDE + x) as usize)
    }
}

impl<B: Copy> BlockView for Ground<B> {
    type State = B;

    fn block(&self, x: i32, y: i32, z: i32) -> B {
        self.reads.set(self.reads.get() + 1);
        match self.at([x, y, z]) {
            Some(i) if self.is_chunk_loaded(x >> 4, z >> 4) => self.blocks[i],
            _ => self.air,
        }
    }

    fn is_chunk_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.missing >> ((chunk_x & 3) * 4 + (chunk_z & 3)) & 1 == 0
    }

    fn world_border(&self) -> WorldBorder {
        self.border
    }
}

/// The same world, its ticks sharing a cache.
struct Shared<'w, B> {
    ground: &'w Ground<B>,
    cache: SharedCache<B>,
}

impl<B: Copy> BlockView for Shared<'_, B> {
    type State = B;

    fn block(&self, x: i32, y: i32, z: i32) -> B {
        self.ground.block(x, y, z)
    }

    fn is_chunk_loaded(&self, chunk_x: i32, chunk_z: i32) -> bool {
        self.ground.is_chunk_loaded(chunk_x, chunk_z)
    }

    fn world_border(&self) -> WorldBorder {
        self.ground.world_border()
    }

    fn shared_cache(&self) -> Option<&SharedCache<B>> {
        Some(&self.cache)
    }
}

/// Names (old and new) of blocks that reach out of their cell, hold, slow, carry or flow.
const ODD: &[&str] = &[
    "fence",
    "oak_fence",
    "cobblestone_wall",
    "oak_fence_gate",
    "fence_gate",
    "stone_slab",
    "oak_stairs",
    "water",
    "flowing_water",
    "lava",
    "web",
    "cobweb",
    "ladder",
    "vine",
    "soul_sand",
    "slime",
    "slime_block",
    "honey_block",
    "ice",
    "carpet",
    "white_carpet",
    "trapdoor",
    "oak_trapdoor",
    "purple_shulker_box",
    "piston_extension",
    "moving_piston",
    "snow_layer",
    "snow",
    "scaffolding",
    "powder_snow",
    "sweet_berry_bush",
    "bubble_column",
    "cactus",
    "bed",
];

/// One version's side of the test.
struct Version<B> {
    air: B,
    stone: B,
    odd: Vec<B>,
    all: Vec<B>,
    /// Lowest block and number of rows of the build height.
    height: (i32, i32),
}

fn ground<B: Copy>(v: &Version<B>, r: &mut Rng) -> Ground<B> {
    let (min_y, rows) = v.height;
    let corner = [
        r.pick(&[-16, 0, 1000, 29_999_960, -30_000_010]),
        r.pick(&[min_y - 6, 40, 60, min_y + rows - 20]),
        r.pick(&[-16, 7, -4000]),
    ];
    let odd = r.pick(&[4, 12, 60, 1 << 40]);
    let clutter = r.pick(&[6, 20, 100]);
    let mut blocks = Vec::new();
    for y in 0..SIDE {
        for _ in 0..SIDE * SIDE {
            // A floor with holes and steps, and things standing about on it.
            let solid = match y {
                0..=8 => !r.one_in(30),
                9 | 10 => r.one_in(4),
                _ => r.one_in(clutter),
            };
            blocks.push(if !solid {
                v.air
            } else if !r.one_in(odd) {
                v.stone
            } else if r.one_in(4) {
                r.pick(&v.all)
            } else {
                r.pick(&v.odd)
            });
        }
    }
    let middle = [0, 2].map(|a| f64::from(corner[a] + SIDE / 2));
    let border = if r.one_in(4) {
        WorldBorder {
            center_x: middle[0] + r.range(-2.0, 2.0),
            center_z: middle[1],
            size: r.range(4.0, 20.0),
        }
    } else {
        WorldBorder::default()
    };
    let missing = if r.one_in(3) { r.next() as u16 } else { 0 };
    let reads = Cell::new(0);
    Ground {
        corner,
        blocks,
        air: v.air,
        missing,
        border,
        reads,
    }
}

/// Player states of a version: how to make, change and tick one.
trait Player: Copy + PartialEq + std::fmt::Debug {
    type Block: Copy + PartialEq;
    fn new(pos: [f64; 3], r: &mut Rng) -> Self;
    fn tick<W: BlockView<State = Self::Block>>(&mut self, i: &TickInput, w: &W, out: &mut Packets);
    /// Position and velocity, to the bit.
    fn bits(&self) -> [[u64; 3]; 2];
}

macro_rules! player {
    ($state:ty, $block:ty, $tick:path, |$s:ident, $r:ident| $change:expr) => {
        impl Player for $state {
            type Block = $block;
            fn new(pos: [f64; 3], $r: &mut Rng) -> Self {
                let mut $s = <$state>::new(pos, 0.0, 0.0);
                $s.vel = [
                    $r.range(-0.4, 0.4),
                    $r.range(-0.8, 0.45),
                    $r.range(-0.4, 0.4),
                ];
                $s.on_ground = $r.one_in(2);
                $change;
                $s
            }
            fn tick<W: BlockView<State = $block>>(
                &mut self,
                i: &TickInput,
                w: &W,
                out: &mut Packets,
            ) {
                $tick(self, i, w, out);
            }
            fn bits(&self) -> [[u64; 3]; 2] {
                [self.pos, self.vel].map(|v| v.map(f64::to_bits))
            }
        }
    };
}

player!(
    ghast_physics::v1_8::PlayerState,
    ghast_data::v1_8::BlockState,
    ghast_physics::v1_8::tick,
    |s, r| s.spectator = r.one_in(40)
);
player!(
    ghast_physics::v1_12::PlayerState,
    ghast_data::v1_12::BlockState,
    ghast_physics::v1_12::tick,
    |s, r| s.spectator = r.one_in(40)
);
player!(
    ghast_physics::v1_16_5::PlayerState,
    ghast_data::v1_16_5::BlockState,
    ghast_physics::v1_16_5::tick,
    |s, r| s.spectator = r.one_in(40)
);

/// A modern player of one rule set (the state type is the same for all of them).
macro_rules! modern {
    ($name:ident, $m:ident, $rules:ty) => {
        #[derive(Clone, Copy, Debug, PartialEq)]
        struct $name(ghast_physics::modern::PlayerState);
        impl Player for $name {
            type Block = ghast_data::$m::BlockState;
            fn new(pos: [f64; 3], r: &mut Rng) -> Self {
                let mut s = ghast_physics::modern::PlayerState::new(pos, 0.0, 0.0);
                s.vel = [r.range(-0.4, 0.4), r.range(-0.8, 0.45), r.range(-0.4, 0.4)];
                s.on_ground = r.one_in(2);
                s.spectator = r.one_in(40);
                if r.one_in(3) {
                    // A player that knows another build height, in the same view: no blocks
                    // below about its feet.
                    s.level.min_y = pos[1] as i32 + r.below(3) as i32 - 1;
                }
                $name(s)
            }
            fn tick<W: BlockView<State = Self::Block>>(
                &mut self,
                i: &TickInput,
                w: &W,
                out: &mut Packets,
            ) {
                ghast_physics::modern::tick::<$rules, W>(&mut self.0, i, w, out);
            }
            fn bits(&self) -> [[u64; 3]; 2] {
                [self.0.pos, self.0.vel].map(|v| v.map(f64::to_bits))
            }
        }
    };
}

#[cfg(feature = "v26_1")]
modern!(Modern1, v26_1, ghast_physics::modern::V26_1);
#[cfg(feature = "v26_2")]
modern!(Modern2, v26_2, ghast_physics::modern::V26_2);
#[cfg(feature = "v26_3")]
modern!(Modern3, v26_3, ghast_physics::modern::V26_3);
modern!(Modern4, v26_4, ghast_physics::modern::V26_4);

/// `rounds` worlds. In each, many short runs from places near and far through one shared cache,
/// now and then with a block changed in between (and the cache told).
fn shared_equals_fresh<P: Player>(v: &Version<P::Block>, rounds: u64) {
    let (mut ticks, mut fresh_reads, mut shared_reads) = (0u64, 0u64, 0u64);
    for round in 0..rounds {
        let r = &mut Rng((round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut g = ground(v, r);
        let mut cache = SharedCache::new();
        let mut home = [0.0; 3];
        for run in 0..24 {
            if run % 8 == 0 {
                // Another place in the same view, the cube left behind.
                let c = g.corner.map(f64::from);
                home = [
                    c[0] + r.range(6.0, 26.0),
                    c[1] + r.pick(&[9.0, 10.0, 11.0, 12.5]),
                    c[2] + r.range(6.0, 26.0),
                ];
            }
            if r.one_in(6) {
                let p = [0, 1, 2].map(|a| home[a].floor() as i32 + r.below(5) as i32 - 2);
                let b = r.pick(&v.odd);
                if let Some(i) = g.at(p) {
                    g.blocks[i] = b;
                    cache.clear();
                }
            }
            let shared = Shared { ground: &g, cache };
            let pos = [0, 1, 2].map(|a| home[a] + if a == 1 { 0.0 } else { r.range(-0.8, 0.8) });
            let mut a = P::new(pos, r);
            let mut b = a;
            for tick in 0..12 {
                let k = r.next() >> 20;
                let input = TickInput {
                    keys: Keys {
                        forward: k & 3 != 0,
                        back: k & 0xc == 0,
                        left: k & 0x30 == 0,
                        right: k & 0xc0 == 0,
                        sprint: k & 0x100 != 0,
                        jump: k & 0x600 == 0,
                        sneak: k & 0x3800 == 0,
                    },
                    yaw: r.range(-180.0, 180.0) as f32,
                    pitch: 0.0,
                    using_item: false,
                };
                let (mut sent, mut sent_shared) = (Packets::new(), Packets::new());
                let from = a;
                g.reads.set(0);
                a.tick(&input, &g, &mut sent);
                fresh_reads += g.reads.replace(0);
                b.tick(&input, &shared, &mut sent_shared);
                shared_reads += g.reads.get();
                ticks += 1;
                assert!(
                    a.bits() == b.bits() && a == b && sent == sent_shared,
                    "round {round} run {run} tick {tick}, {input:?}\nfrom   {from:?}\nfresh  {a:?}\nshared {b:?}"
                );
            }
            cache = shared.cache;
        }
    }
    println!("{ticks} ticks, reads {fresh_reads} fresh, {shared_reads} shared");
    // (The worlds do reach the cache, and it is one.)
    assert!(shared_reads * 2 < fresh_reads);
}

macro_rules! per_version {
    ($($(#[$c:meta])? $name:ident $long:ident: $player:ty, $m:ident, $height:expr, $raw:expr;)*) => {$(
        $(#[$c])?
        fn $m() -> Version<<$player as Player>::Block> {
            use ghast_data::$m::{Block, BlockState};
            let raw: fn(u16) -> Option<BlockState> = $raw;
            let all: Vec<BlockState> = (0..=u16::MAX).map_while(raw).collect();
            // Every state of the odd blocks.
            let odd: Vec<BlockState> = ODD
                .iter()
                .filter_map(|n| Block::from_name(n))
                .flat_map(|b| all.iter().copied().filter(move |s| s.block() == b))
                .collect();
            let stone = Block::from_name("stone").expect("stone").default_state();
            assert!(all.len() > 2000 && odd.len() > 100);
            Version { air: BlockState::AIR, stone, odd, all, height: $height }
        }
        $(#[$c])?
        #[test]
        fn $name() {
            shared_equals_fresh::<$player>(&$m(), 400);
        }
        $(#[$c])?
        #[test]
        #[ignore = "the long run"]
        fn $long() {
            shared_equals_fresh::<$player>(&$m(), 25_000);
        }
    )*};
}

per_version! {
    shared_1_8 shared_long_1_8: ghast_physics::v1_8::PlayerState, v1_8, (0, 256),
        |i| (i < 200 << 4).then(|| BlockState::from_raw_vanilla(i));
    shared_1_12 shared_long_1_12: ghast_physics::v1_12::PlayerState, v1_12, (0, 256),
        |i| (i < 256 << 4).then(|| BlockState::from_raw_vanilla(i));
    shared_1_16 shared_long_1_16: ghast_physics::v1_16_5::PlayerState, v1_16_5, (0, 256),
        BlockState::from_id;
    #[cfg(feature = "v26_1")]
    shared_26_1 shared_long_26_1: Modern1, v26_1, (-64, 384), BlockState::from_id;
    #[cfg(feature = "v26_2")]
    shared_26_2 shared_long_26_2: Modern2, v26_2, (-64, 384), BlockState::from_id;
    #[cfg(feature = "v26_3")]
    shared_26_3 shared_long_26_3: Modern3, v26_3, (-64, 384), BlockState::from_id;
    shared_26_4 shared_long_26_4: Modern4, v26_4, (-64, 384), BlockState::from_id;
}
