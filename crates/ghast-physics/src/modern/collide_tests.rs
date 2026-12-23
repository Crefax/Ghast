//! The collision cursor with the tick's margin memo against the whole cursor (every margin cell
//! visited, as it was before the memo), over random small worlds.

use super::super::moving::union;
use super::*;
use crate::margins::CURSORS;
use crate::modern::ModernMemoryWorld;
use crate::world::TickCache;

impl<R: Rules, W: BlockView<State = R::State>, E: Extra> World<'_, R, W, E> {
    /// The cursor without a memo: the reference.
    fn whole_cursor<'q>(
        &'q self,
        query: &Aabb,
        ctx: Option<&ShapeCtx>,
        only_suffocating: bool,
        mut f: impl FnMut(i32, i32, i32, Placed<E::M<'q>>) -> bool,
    ) {
        let x0 = floor(query.min_x - EPSILON) - 1;
        let x1 = floor(query.max_x + EPSILON) + 1;
        let y0 = floor(query.min_y - EPSILON) - 1;
        let y1 = floor(query.max_y + EPSILON) + 1;
        let z0 = floor(query.min_z - EPSILON) - 1;
        let z1 = floor(query.max_z + EPSILON) + 1;
        // Rows of the cursor outside the build height hold only air.
        let (ya, yb) = (y0.max(self.min_y), y1.min(self.max_y));
        for z in z0..=z1 {
            let ez = u8::from(z == z0 || z == z1);
            let mut chunk = (i32::MIN, false);
            for y in ya..=yb {
                let ey = u8::from(y == y0 || y == y1);
                for x in x0..=x1 {
                    let edges = u8::from(x == x0 || x == x1) + ey + ez;
                    if edges == 3 {
                        continue;
                    }
                    let cx = x >> 4;
                    if chunk.0 != cx {
                        chunk = (cx, self.w.is_chunk_loaded(cx, z >> 4));
                    }
                    if !chunk.1 {
                        continue;
                    }
                    let s = self.w.block(x, y, z);
                    let p = R::phys(s);
                    let fl = p.flags();
                    if (only_suffocating && fl & sf::SUFFOCATING == 0)
                        || (edges == 1 && fl & sf::LARGE == 0)
                        || (edges == 2 && fl & sf::MOVING_PISTON == 0)
                    {
                        continue;
                    }
                    if E::MOVING && fl & sf::MOVING_PISTON != 0 {
                        // `MovingPistonBlock.getCollisionShape`: the block entity's shape (none
                        // without one).
                        let o = [f64::from(x), f64::from(y), f64::from(z)];
                        let go = self.ext.moving([x, y, z], o, &mut |shape| {
                            !placed_intersects(&shape, query) || f(x, y, z, shape)
                        });
                        if !go {
                            return;
                        }
                        continue;
                    }
                    if E::MOVING
                        && fl & sf::LARGE != 0
                        && let Some((shape, suffocates)) = self
                            .ext
                            .lid([x, y, z], [f64::from(x), f64::from(y), f64::from(z)])
                    {
                        // `ShulkerBoxBlock.getShape`: the block entity's box (only a closed lid
                        // suffocates).
                        if only_suffocating && !suffocates {
                            continue;
                        }
                        if placed_intersects(&shape, query) && !f(x, y, z, shape) {
                            return;
                        }
                        continue;
                    }
                    // Empty context-free shapes never collide (context / offset shapes are
                    // resolved below).
                    if fl & (sf::EMPTY | sf::CONTEXT) == sf::EMPTY {
                        if E::MOUNT
                            && self.ext.mount().lava_walker
                            && let Some(c) = ctx
                            && super::super::mount::stands_on_lava(
                                self,
                                p.fluid(),
                                x,
                                y,
                                z,
                                c.feet_y,
                            )
                        {
                            let shape = Placed::Shape(
                                &super::super::mount::LIQUID_STABLE,
                                None,
                                [f64::from(x), f64::from(y), f64::from(z)],
                            );
                            if placed_intersects(&shape, query) && !f(x, y, z, shape.widen()) {
                                return;
                            }
                        }
                        continue;
                    }
                    let Some(shape) = self.shape_of_state(s, x, y, z, ctx) else {
                        continue;
                    };
                    let hit = match shape {
                        Placed::Cube(o) => {
                            intersects(query, o[0], o[1], o[2], o[0] + 1.0, o[1] + 1.0, o[2] + 1.0)
                        }
                        Placed::Shape(r, sh, o) => shape_intersects(r, sh, o, query),
                        Placed::Border => false,
                        Placed::Moving(n, _) => match n {},
                    };
                    if hit && !f(x, y, z, shape.widen()) {
                        return;
                    }
                }
            }
        }
    }
}

/// What identifies a collision shape: its kind, table entry and exact numbers.
type Key = (u8, usize, [u64; 3], [u64; 3]);

fn key<M: GridRef>(p: &Placed<M>) -> Key {
    let bits = |v: [f64; 3]| v.map(f64::to_bits);
    match p {
        Placed::Cube(o) => (0, 0, [0; 3], bits(*o)),
        Placed::Shape(r, s, o) => (
            1 + u8::from(s.is_some()),
            std::ptr::from_ref(*r) as usize,
            bits(s.unwrap_or_default()),
            bits(*o),
        ),
        Placed::Border => (3, 0, [0; 3], [0; 3]),
        Placed::Moving(g, o) => {
            // The grid by its Y points.
            let (mut n, mut sum) = (0, 0u64);
            g.for_ys(0.0, |y| {
                n += 1;
                sum = sum.rotate_left(7) ^ y.to_bits();
                true
            });
            (4, n, [sum, 0, 0], bits(*o))
        }
    }
}

/// A small generator (xorshift).
struct Rnd(u64);

impl Rnd {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) % n
    }
    /// A coordinate inside a block: round values, values within the epsilons, any.
    fn frac(&mut self) -> f64 {
        match self.below(4) {
            0 => [0.0, 0.3, 0.5, 0.7][self.below(4) as usize],
            1 => 1.0e-7 * self.below(4) as f64,
            _ => self.below(1 << 30) as f64 / f64::from(1 << 30),
        }
    }
    fn within(&mut self, r: f64) -> f64 {
        (self.below(1 << 30) as f64 / f64::from(1 << 29) - 1.0) * r
    }
}

#[derive(Default, Debug)]
struct Seen {
    hits: u32,
    /// Hits of a margin cell.
    margin: u32,
    unloaded: u32,
    outside_height: u32,
}

/// Every hit of both cursors over `q`, in order, stopping after `stop` hits.
fn compare<R: Rules, E: Extra>(
    world: &World<'_, R, ModernMemoryWorld<R::State>, E>,
    cached: &World<'_, R, TickCache<'_, ModernMemoryWorld<R::State>>, E>,
    q: &Aabb,
    ctx: Option<&ShapeCtx>,
    suffocating: bool,
    stop: usize,
    seen: &mut Seen,
) {
    let mut want = Vec::new();
    world.whole_cursor(q, ctx, suffocating, |x, y, z, s| {
        want.push(([x, y, z], key(&s)));
        want.len() < stop
    });
    let mut got = Vec::new();
    cached.each_collision(q, ctx, suffocating, |x, y, z, s| {
        got.push(([x, y, z], key(&s)));
        got.len() < stop
    });
    assert_eq!(got, want, "{q:?} {ctx:?} stop {stop}");
    // A world without a memo runs the same loop over every cell.
    got.clear();
    world.each_collision(q, ctx, suffocating, |x, y, z, s| {
        got.push(([x, y, z], key(&s)));
        got.len() < stop
    });
    assert_eq!(got, want, "no memo: {q:?} {ctx:?} stop {stop}");
    seen.hits += want.len() as u32;
    for (p, _) in &want {
        let edge = |v: i32, a: f64, b: f64| v < floor(a - EPSILON) || v > floor(b + EPSILON);
        seen.margin += u32::from(
            edge(p[0], q.min_x, q.max_x)
                || edge(p[1], q.min_y, q.max_y)
                || edge(p[2], q.min_z, q.max_z),
        );
    }
}

fn check<R: Rules>(decode: fn(u16) -> R::State, states: usize, rounds: u32) {
    let mut rnd = Rnd(0x9e37_79b9_7f4a_7c15);
    let ids: Vec<u16> = (0..states as u16).collect();
    let pick = |f: &dyn Fn(StatePhys) -> bool| -> Vec<u16> {
        let v: Vec<u16> = ids
            .iter()
            .copied()
            .filter(|&i| f(R::phys(decode(i))))
            .collect();
        assert!(!v.is_empty());
        v
    };
    let has = |p: StatePhys, f: u16| p.flags() & f != 0;
    let pools = [
        pick(&|p| has(p, sf::FULL_CUBE)),
        pick(&|p| !has(p, sf::LARGE | sf::MOVING_PISTON | sf::EMPTY)),
        pick(&|p| has(p, sf::CONTEXT | sf::OFFSET)),
        // Fences, walls, fence gates, shulker boxes, moving pistons.
        pick(&|p| has(p, sf::LARGE)),
        pick(&|p| has(p, sf::MOVING_PISTON)),
        ids.clone(),
    ];
    // A shulker box: large by its lid only (its own shape is the cube).
    let lidded = |p: StatePhys| has(p, sf::LARGE) && has(p, sf::SUFFOCATING);
    let corners = [
        [-4, 62, -4],
        [12, 100, 28],
        [-19, -68, 100],
        [40, 312, -20],
        [29_999_960, 70, 5],
    ];
    let mut seen = Seen::default();
    CURSORS.with(|c| c.set([0; 3]));
    for _ in 0..rounds {
        let c = corners[rnd.below(5) as usize];
        let mut w = ModernMemoryWorld::new(decode, -64, 384);
        for cx in 0..2 {
            for cz in 0..2 {
                let (x, z) = ((c[0] >> 4) + cx, (c[2] >> 4) + cz);
                if rnd.below(5) != 0 {
                    w.load_chunks(x, z, x, z);
                }
            }
        }
        // Half of the worlds hold no block that leaves its cube, some only a few.
        let kind = rnd.below(4);
        let density = 1 + rnd.below(4);
        let mut shapes = MovingShapes::new();
        for i in 0..9 * 9 * 9 {
            if rnd.below(8) >= density {
                continue;
            }
            let p = [c[0] + i % 9, c[1] + i / 81, c[2] + i / 9 % 9];
            let pool = match kind {
                0 | 1 => rnd.below(3),
                2 if rnd.below(40) != 0 => rnd.below(3),
                2 => 3 + rnd.below(2),
                _ => rnd.below(6),
            };
            let pool = &pools[pool as usize];
            let id = pool[rnd.below(pool.len() as u64) as usize];
            w.set_raw(p[0], p[1], p[2], id);
            let ph = R::phys(decode(id));
            let part = |rnd: &mut Rnd| {
                let d = [0.0, 0.5, 1.0, -0.5][rnd.below(4) as usize];
                let (dx, dy) = if rnd.below(2) == 0 {
                    (d, 0.0)
                } else {
                    (0.0, d)
                };
                union([Aabb::new(dx, dy, 0.0, dx + 1.0, dy + 1.0, 1.0)].into_iter()).unwrap()
            };
            if has(ph, sf::MOVING_PISTON) {
                for _ in 0..1 + rnd.below(2) {
                    shapes.push(p, part(&mut rnd));
                }
            } else if lidded(ph) && rnd.below(3) != 0 {
                let closed = rnd.below(4) == 0;
                shapes.push_lid(p, part(&mut rnd), closed);
            }
        }
        let pos = [0, 1, 2].map(|a| f64::from(c[a] + 3 + rnd.below(3) as i32) + rnd.frac());
        let border = Border::new(&WorldBorder::default());
        let (min_y, max_y) = (-64, 319);
        let at = pos.map(floor);
        let (cache, moving_cache) = (
            TickCache::new(&w, at[0], at[1], at[2]),
            TickCache::new(&w, at[0], at[1], at[2]),
        );
        let ext = Moving {
            ents: &[],
            shapes: &shapes,
            others: &[],
        };
        let _r = core::marker::PhantomData;
        let border = &border;
        let plain = World::<R, _> {
            w: &w,
            border,
            min_y,
            max_y,
            ext: Plain,
            _r,
        };
        let plain_cached = World::<R, _> {
            w: &cache,
            border,
            min_y,
            max_y,
            ext: Plain,
            _r,
        };
        let moving = World::<R, _, _> {
            w: &w,
            border,
            min_y,
            max_y,
            ext,
            _r,
        };
        let moving_cached = World::<R, _, _> {
            w: &moving_cache,
            border,
            min_y,
            max_y,
            ext,
            _r,
        };
        // The queries of one tick share the memo: poses, moves, the thin box below the feet,
        // steps up, now and then a box that leaves the cube.
        for _ in 0..6 {
            let height = [1.8, 1.5, 0.6][rnd.below(3) as usize];
            let drift = [0, 1, 2].map(|_| {
                if rnd.below(2) == 0 {
                    0.0
                } else {
                    rnd.within(0.6)
                }
            });
            let b = make_box(
                0.6,
                height,
                pos[0] + drift[0],
                pos[1] + drift[1],
                pos[2] + drift[2],
            );
            let q = match rnd.below(8) {
                0 | 1 => super::super::math::deflate(&b, 1.0e-7),
                2 | 3 => expand_towards(
                    &b,
                    V3::new(rnd.within(0.4), rnd.within(1.2), rnd.within(0.4)),
                ),
                4 | 5 => bx(
                    b.min_x,
                    b.min_y - 1.0e-6,
                    b.min_z,
                    b.max_x,
                    b.min_y,
                    b.max_z,
                ),
                6 => expand_towards(&b, V3::new(rnd.within(0.3), 0.6, rnd.within(0.3))),
                _ => expand_towards(
                    &b,
                    V3::new(rnd.within(70.0), rnd.within(6.0), rnd.within(6.0)),
                ),
            };
            let ctx = ShapeCtx {
                feet_y: pos[1],
                descending: rnd.below(2) == 0,
                fall_distance: [0.0, 3.0][rnd.below(2) as usize],
                leather_boots: rnd.below(2) == 0,
            };
            let ctx = (rnd.below(8) != 0).then_some(&ctx);
            let suffocating = rnd.below(8) == 0;
            let stop = [1, 2, 5, usize::MAX][rnd.below(4) as usize];
            compare(&plain, &plain_cached, &q, ctx, suffocating, stop, &mut seen);
            compare(
                &moving,
                &moving_cached,
                &q,
                ctx,
                suffocating,
                stop,
                &mut seen,
            );
        }
        seen.unloaded += u32::from(!w.is_chunk_loaded(at[0] >> 4, at[2] >> 4));
        seen.outside_height += u32::from(at[1] < min_y + 1 || at[1] > max_y - 3);
    }
    let [without, among, inner] = CURSORS.with(std::cell::Cell::get);
    eprintln!("{seen:?}, cursors: {without} without, {among} among wide blocks, {inner} inner");
    assert!(without > rounds / 4 && among > rounds && inner > rounds);
    assert!(seen.hits > rounds && seen.margin > rounds / 10);
    assert!(seen.unloaded > rounds / 20 && seen.outside_height > rounds / 20);
}

#[cfg(feature = "v26_1")]
#[test]
fn margin_memo_equals_the_whole_cursor_26_1() {
    use ghast_data::v26_1::{BlockState, STATE_COUNT};
    check::<super::super::V26_1>(
        |i| BlockState::from_id(i).unwrap_or(BlockState::AIR),
        STATE_COUNT,
        4_000,
    );
}

#[cfg(feature = "v26_4")]
#[test]
fn margin_memo_equals_the_whole_cursor_26_4() {
    use ghast_data::v26_4::{BlockState, STATE_COUNT};
    check::<super::super::V26_4>(
        |i| BlockState::from_id(i).unwrap_or(BlockState::AIR),
        STATE_COUNT,
        4_000,
    );
}

/// The player tick runs its cursors on the memo: over flat ground only inside the margin, next
/// to a fence among wide blocks.
#[cfg(feature = "v26_4")]
#[test]
fn ticks_use_the_margin_memo_26_4() {
    use crate::modern::{self, PlayerState, V26_4};
    use crate::{Keys, Packets, TickInput};
    let run = |fence: bool| {
        let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
        let mut w = modern::memory_world_26_4();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-20, 63, -20], [20, 63, 20], id("stone"));
        if fence {
            w.fill_raw([-20, 64, 1], [20, 64, 1], id("oak_fence"));
        }
        let mut p = PlayerState::new([0.5, 64.0, 0.5], -90.0, 0.0);
        let mut out = Packets::new();
        let input = TickInput {
            keys: Keys {
                forward: true,
                ..Keys::NONE
            },
            yaw: -90.0,
            pitch: 0.0,
            using_item: false,
        };
        CURSORS.with(|c| c.set([0; 3]));
        for _ in 0..40 {
            out.clear();
            modern::tick::<V26_4, _>(&mut p, &input, &w, &mut out);
        }
        assert!(p.pos[0] > 4.0);
        CURSORS.with(std::cell::Cell::get)
    };
    let [without, among, inner] = run(false);
    assert_eq!((without, among), (0, 0));
    assert!(inner >= 120, "{inner}");
    let [without, among, _] = run(true);
    assert_eq!(without, 0);
    assert!(among >= 120, "{among}");
}

/// A player that has not moved answers its second standing-pose test of the tick from the first
/// (the tick asserts in debug builds that the test itself agrees): random small worlds, standing
/// still, sneaking on and off, falling, on uneven ground and under low ceilings.
#[cfg(feature = "v26_4")]
#[test]
fn second_pose_test_of_a_still_player_26_4() {
    use super::super::player::STILL;
    use crate::modern::{self, PlayerState, V26_4};
    use crate::{Keys, Packets, TickInput};
    let mut rnd = Rnd(0x1234_5678_9abc_def1);
    let id = |s: &str| ghast_data::v26_4::BlockState::parse(s).unwrap().id();
    let pool = [
        id("stone"),
        id("oak_fence"),
        id("smooth_stone_slab"),
        id("scaffolding"),
        id("powder_snow"),
        id("water"),
        id("soul_sand"),
        id("cobblestone_wall"),
    ];
    let mut out = Packets::new();
    STILL.with(|c| c.set(0));
    let (mut ticks, mut stood) = (0u32, 0u32);
    for _ in 0..400 {
        let mut w = modern::memory_world_26_4();
        w.load_chunks(-1, -1, 0, 0);
        w.fill_raw([-4, 62, -4], [4, 62, 4], pool[0]);
        for i in 0..9 * 9 * 4 {
            if rnd.below(4) == 0 {
                let b = pool[rnd.below(pool.len() as u64) as usize];
                w.set_raw(i % 9 - 4, 63 + i / 81, i / 9 % 9 - 4, b);
            }
        }
        let at = [rnd.within(2.0), 63.0 + rnd.below(3) as f64, rnd.within(2.0)];
        let mut p = PlayerState::new(at, 0.0, 0.0);
        for t in 0..30 {
            let input = TickInput {
                keys: Keys {
                    forward: t > 25,
                    sneak: rnd.below(4) == 0,
                    ..Keys::NONE
                },
                yaw: 0.0,
                pitch: 0.0,
                using_item: false,
            };
            out.clear();
            modern::tick::<V26_4, _>(&mut p, &input, &w, &mut out);
            ticks += 1;
            stood += u32::from(p.pose == modern::Pose::Standing);
        }
    }
    let still = STILL.with(std::cell::Cell::get);
    eprintln!("{still} of {ticks} ticks, {stood} standing");
    assert!(still > ticks / 4 && still < ticks);
}
