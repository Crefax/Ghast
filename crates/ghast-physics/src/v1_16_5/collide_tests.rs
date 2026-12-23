//! The collision cursors with the tick's margin memo against the whole cursors (every margin cell
//! visited, as they were before the memo), over random small worlds.

use super::super::blocks::is_shulker_box;
use super::super::piston::{MovingShapes, test_shapes};
use super::*;
use crate::margins::CURSORS;
use crate::world::{MemoryWorld, TickCache};
use ghast_data::v1_16_5::Block;

impl<'w, W: BlockView<State = BlockState>, E: EntityBoxes> Collider<'w, W, E> {
    /// The cursor without a memo: the reference.
    fn whole_cursor<'s, const SUFFOCATION: bool>(
        &'s self,
        entity_box: &Aabb,
        query: &Aabb,
        pred: impl Fn(BlockState) -> bool,
        mut f: impl FnMut(Placed<'s>) -> bool,
    ) {
        if self.border_collides(entity_box) && !f(Placed::Border(self.border)) {
            return;
        }
        let x0 = floor(query.min_x - EPSILON) - 1;
        let x1 = floor(query.max_x + EPSILON) + 1;
        let y0 = floor(query.min_y - EPSILON) - 1;
        let y1 = floor(query.max_y + EPSILON) + 1;
        let z0 = floor(query.min_z - EPSILON) - 1;
        let z1 = floor(query.max_z + EPSILON) + 1;
        // Vanilla's cuboid iteration order: x fastest, then y, then z.
        const ROW: usize = 64;
        let row = (x1 - x0 + 1) as usize;
        let mut loaded = [false; ROW];
        for z in z0..=z1 {
            if row <= ROW {
                for (i, l) in loaded[..row].iter_mut().enumerate() {
                    *l = self.w.is_chunk_loaded((x0 + i as i32) >> 4, z >> 4);
                }
            }
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let column_loaded = if row <= ROW {
                        loaded[(x - x0) as usize]
                    } else {
                        self.w.is_chunk_loaded(x >> 4, z >> 4)
                    };
                    if !column_loaded {
                        continue;
                    }
                    let edges = u8::from(x == x0 || x == x1)
                        + u8::from(y == y0 || y == y1)
                        + u8::from(z == z0 || z == z1);
                    if edges == 3 {
                        continue;
                    }
                    let s = state_at(self.w, x, y, z);
                    let c = collision_class(s);
                    if E::MOVING
                        && c & class::MOVING_PISTON != 0
                        && let Some(m) = self.entities.moving()
                    {
                        // `PistonBlockEntity.getCollisionShape` (moving pistons pass the edge
                        // filters: their shape is dynamic, so it "exceeds" the cube).
                        if pred(s) {
                            let o = [f64::from(x), f64::from(y), f64::from(z)];
                            for (shape, full) in m.at([x, y, z]) {
                                let hit = if full {
                                    intersects(
                                        query,
                                        o[0],
                                        o[1],
                                        o[2],
                                        o[0] + 1.0,
                                        o[1] + 1.0,
                                        o[2] + 1.0,
                                    )
                                } else {
                                    shape.intersects(query, Some(o))
                                };
                                if hit && !f(Placed::Block(shape, o)) {
                                    return;
                                }
                            }
                        }
                        continue;
                    }
                    if E::MOVING
                        && c & class::SHULKER_BOX != 0
                        && let Some(lid) = self.entities.moving().and_then(|m| m.lid_at([x, y, z]))
                        && lid.block == s.block()
                    {
                        // `ShulkerBoxBlock.getOutlineShape`: the block entity's stretched box.
                        if edges == 2 || !pred(s) || (SUFFOCATION && !lid.suffocates) {
                            continue;
                        }
                        if let Some(shape) = facing_of(s).and_then(|k| lid.shape(k)) {
                            let o = [f64::from(x), f64::from(y), f64::from(z)];
                            if shape.intersects(query, Some(o)) && !f(Placed::Block(shape, o)) {
                                return;
                            }
                            continue;
                        }
                    }
                    // An empty shape never collides whatever the other filters say.
                    if c & class::NONEMPTY == 0
                        || (edges == 1 && c & class::EXCEEDS == 0)
                        || (edges == 2 && c & class::MOVING_PISTON == 0)
                        || !pred(s)
                    {
                        continue;
                    }
                    let (shape, full_cube) = if c & class::FULL_CUBE != 0 {
                        (VoxelShape::FULL_CUBE, true)
                    } else {
                        match collision_shape(s, x, y, z, Some(&self.ctx)) {
                            Shape::Grid { shape, full_cube } => (shape, full_cube),
                            Shape::Empty => continue,
                        }
                    };
                    let o = [f64::from(x), f64::from(y), f64::from(z)];
                    let hit = if full_cube {
                        intersects(query, o[0], o[1], o[2], o[0] + 1.0, o[1] + 1.0, o[2] + 1.0)
                    } else {
                        shape.intersects(query, Some(o))
                    };
                    if hit && !f(Placed::Block(shape, o)) {
                        return;
                    }
                }
            }
        }
    }

    /// The single-axis sweep without a memo: the reference.
    fn whole_push_axis<H: EntityBoxes>(
        &self,
        axis: usize,
        b: &Aabb,
        initial: f64,
        border_extra: bool,
        ents: H,
    ) -> f64 {
        let lo = [b.min_x, b.min_y, b.min_z];
        let hi = [b.max_x, b.max_y, b.max_z];
        if (0..3).any(|a| hi[a] - lo[a] < 1.0e-6) {
            return initial;
        }
        if initial.abs() < EPSILON {
            return 0.0;
        }
        // The two other axes in vanilla's cycle order, then the moving axis.
        let (a1, a2) = ((axis + 1) % 3, (axis + 2) % 3);
        let i = floor(lo[a1] - EPSILON) - 1;
        let j = floor(hi[a1] + EPSILON) + 1;
        let k = floor(lo[a2] - EPSILON) - 1;
        let l = floor(hi[a2] + EPSILON) + 1;
        let d = lo[axis] - EPSILON;
        let e = hi[axis] + EPSILON;
        let positive = initial > 0.0;
        let m = if positive {
            floor(hi[axis] - EPSILON) - 1
        } else {
            floor(lo[axis] + EPSILON) + 1
        };
        let clamp = |v: f64| {
            if v > 0.0 {
                floor(e + v) + 1
            } else {
                floor(d + v) - 1
            }
        };
        let mut n = clamp(initial);
        let step = if positive { 1 } else { -1 };
        let mut initial = initial;
        let mut p = m;
        while if positive { p <= n } else { p >= n } {
            for q in i..=j {
                for r in k..=l {
                    let edges = u8::from(q == i || q == j)
                        + u8::from(r == k || r == l)
                        + u8::from(p == m || p == n);
                    if edges >= 3 {
                        continue;
                    }
                    let mut c = [0i32; 3];
                    c[axis] = p;
                    c[a1] = q;
                    c[a2] = r;
                    let s = state_at(self.w, c[0], c[1], c[2]);
                    if (edges == 1 && !exceeds_cube(s))
                        || (edges == 2 && s.block() != ghast_data::v1_16_5::Block::MOVING_PISTON)
                    {
                        continue;
                    }
                    if E::MOVING
                        && s.block() == ghast_data::v1_16_5::Block::MOVING_PISTON
                        && let Some(mv) = self.entities.moving()
                    {
                        let local = offset(b, -f64::from(c[0]), -f64::from(c[1]), -f64::from(c[2]));
                        for (shape, _) in mv.at(c) {
                            initial = shape.max_distance(axis, &local, initial, None);
                            if initial.abs() < EPSILON {
                                return 0.0;
                            }
                            n = clamp(initial);
                        }
                        continue;
                    }
                    if E::MOVING
                        && collision_class(s) & class::SHULKER_BOX != 0
                        && let Some(lid) = self.entities.moving().and_then(|m| m.lid_at(c))
                        && lid.block == s.block()
                        && let Some(shape) = facing_of(s).and_then(|k| lid.shape(k))
                    {
                        let local = offset(b, -f64::from(c[0]), -f64::from(c[1]), -f64::from(c[2]));
                        initial = shape.max_distance(axis, &local, initial, None);
                        if initial.abs() < EPSILON {
                            return 0.0;
                        }
                        n = clamp(initial);
                        continue;
                    }
                    let shape = match collision_shape(s, c[0], c[1], c[2], Some(&self.ctx)) {
                        Shape::Grid { shape, .. } => shape,
                        Shape::Empty => continue,
                    };
                    let local = offset(b, -f64::from(c[0]), -f64::from(c[1]), -f64::from(c[2]));
                    initial = shape.max_distance(axis, &local, initial, None);
                    if initial.abs() < EPSILON {
                        return 0.0;
                    }
                    n = clamp(initial);
                }
            }
            p += step;
        }
        // The extra shapes after the blocks: the entity boxes, then the border.
        for e in ents.boxes() {
            initial = cuboid_max_distance(e, axis, b, initial);
        }
        if border_extra {
            initial = Placed::Border(self.border).max_distance(axis, b, initial);
        }
        initial
    }
}

/// What identifies a collision shape: its position, cells and exact boundaries.
type Key = ([i32; 3], usize, Vec<u64>);

fn key(p: &Placed<'_>) -> Key {
    match p {
        Placed::Border(_) => ([0; 3], 0, Vec::new()),
        Placed::Block(s, o) => {
            let mut v: Vec<u64> = s.cells.to_vec();
            for a in &s.axes {
                v.extend((0..=a.cells()).map(|i| a.get(i).to_bits()));
            }
            (o.map(|c| c as i32), 1, v)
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
    /// Single-axis moves a block shortened.
    pushed: u32,
    unloaded: u32,
    outside_height: u32,
}

/// Both cursors over `q` (every hit in order, stopping after `stop`) and the single-axis sweeps
/// of `b` by `d`.
fn compare<E: EntityBoxes>(
    world: &Collider<'_, MemoryWorld<BlockState>, E>,
    cached: &Collider<'_, TickCache<'_, MemoryWorld<BlockState>>, E>,
    b: &Aabb,
    q: &Aabb,
    d: f64,
    stop: usize,
    seen: &mut Seen,
) {
    let mut want = Vec::new();
    world.whole_cursor::<false>(
        b,
        q,
        |_| true,
        |p| {
            want.push(key(&p));
            want.len() < stop
        },
    );
    let mut got = Vec::new();
    cached.each_collision::<false>(
        b,
        q,
        |_| true,
        |p| {
            got.push(key(&p));
            got.len() < stop
        },
    );
    assert_eq!(got, want, "{q:?} stop {stop}");
    got.clear();
    // A world without a memo runs the same loop over every cell.
    world.each_collision::<false>(
        b,
        q,
        |_| true,
        |p| {
            got.push(key(&p));
            got.len() < stop
        },
    );
    assert_eq!(got, want, "no memo: {q:?} stop {stop}");
    seen.hits += want.len() as u32;
    for (p, _, _) in &want {
        let edge = |v: i32, a: f64, b: f64| v < floor(a - EPSILON) || v > floor(b + EPSILON);
        seen.margin += u32::from(
            edge(p[0], q.min_x, q.max_x)
                || edge(p[1], q.min_y, q.max_y)
                || edge(p[2], q.min_z, q.max_z),
        );
    }
    want.clear();
    world.whole_cursor::<true>(b, q, should_suffocate, |p| {
        want.push(key(&p));
        want.len() < stop
    });
    got.clear();
    cached.each_collision::<true>(b, q, should_suffocate, |p| {
        got.push(key(&p));
        got.len() < stop
    });
    assert_eq!(got, want, "suffocating: {q:?} stop {stop}");
    for axis in 0..3 {
        let want = world.whole_push_axis(axis, b, d, false, NoEntities);
        let got = cached.push_axis(axis, b, d, false, NoEntities);
        assert_eq!(got.to_bits(), want.to_bits(), "axis {axis} by {d}: {b:?}");
        let got = world.push_axis(axis, b, d, false, NoEntities);
        assert_eq!(
            got.to_bits(),
            want.to_bits(),
            "no memo: axis {axis} by {d}: {b:?}"
        );
        seen.pushed += u32::from(want != d);
    }
}

#[test]
fn margin_memo_equals_the_whole_cursor() {
    const ROUNDS: u32 = 3_000;
    let mut rnd = Rnd(0x9e37_79b9_7f4a_7c15);
    let states: Vec<BlockState> = (0..ghast_data::v1_16_5::STATE_COUNT as u16)
        .map(|i| BlockState::from_id(i).unwrap())
        .collect();
    let pick = |f: &dyn Fn(BlockState) -> bool| -> Vec<BlockState> {
        let v: Vec<_> = states.iter().copied().filter(|&s| f(s)).collect();
        assert!(!v.is_empty());
        v
    };
    let cl = |s: BlockState, f: u8| collision_class(s) & f != 0;
    let pools = [
        pick(&|s| cl(s, class::FULL_CUBE)),
        pick(&|s| cl(s, class::NONEMPTY) && !reaches_out(collision_class(s))),
        pick(&|s| s.block() == Block::SCAFFOLDING || s.block() == Block::BAMBOO),
        pick(&|s| cl(s, class::EXCEEDS)),
        pick(&|s| cl(s, class::MOVING_PISTON)),
        pick(&is_shulker_box),
        states.clone(),
    ];
    let corners = [
        [-4, 62, -4],
        [12, 100, 28],
        [-19, -4, 100],
        [40, 249, -20],
        [29_999_994, 70, 5],
    ];
    let mut seen = Seen::default();
    CURSORS.with(|c| c.set([0; 3]));
    for _ in 0..ROUNDS {
        let c = corners[rnd.below(5) as usize];
        let mut w = MemoryWorld::new(|r| BlockState::from_id(r).unwrap());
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
        let mut shapes = MovingShapes::default();
        for i in 0..9 * 9 * 9 {
            if rnd.below(8) >= density {
                continue;
            }
            let p = [c[0] + i % 9, c[1] + i / 81, c[2] + i / 9 % 9];
            let pool = match kind {
                0 | 1 => rnd.below(3),
                2 if rnd.below(40) != 0 => rnd.below(3),
                2 => 3 + rnd.below(3),
                _ => rnd.below(7),
            };
            let pool = &pools[pool as usize];
            let s = pool[rnd.below(pool.len() as u64) as usize];
            w.set_raw(p[0], p[1], p[2], s.id());
            test_shapes(&mut shapes, p, s, &mut |n| rnd.below(n));
        }
        let pos = [0, 1, 2].map(|a| f64::from(c[a] + 3 + rnd.below(3) as i32) + rnd.frac());
        let at = pos.map(floor);
        let border = BorderShape::new(&WorldBorder::default());
        let ctx = ShapeCtx {
            min_y: pos[1],
            descending: rnd.below(2) == 0,
        };
        let (cache, moving_cache) = (
            TickCache::new(&w, at[0], at[1], at[2]),
            TickCache::new(&w, at[0], at[1], at[2]),
        );
        let entities = WithMoving {
            ents: &[],
            shapes: &shapes,
        };
        let border = &border;
        let plain = Collider {
            w: &w,
            border,
            ctx,
            entities: NoEntities,
        };
        let plain_cached = Collider {
            w: &cache,
            border,
            ctx,
            entities: NoEntities,
        };
        let moving = Collider {
            w: &w,
            border,
            ctx,
            entities,
        };
        let moving_cached = Collider {
            w: &moving_cache,
            border,
            ctx,
            entities,
        };
        // The queries of one tick share the memo: poses, moves, steps up, now and then a box
        // that leaves the cube.
        for _ in 0..5 {
            let h = [f64::from(1.8f32), 1.5, f64::from(0.6f32)][rnd.below(3) as usize];
            let half = f64::from(0.6f32) / 2.0;
            let drift = [0, 1, 2].map(|_| {
                if rnd.below(2) == 0 {
                    0.0
                } else {
                    rnd.within(0.6)
                }
            });
            let (x, y, z) = (pos[0] + drift[0], pos[1] + drift[1], pos[2] + drift[2]);
            let b = bx(x - half, y, z - half, x + half, y + h, z + half);
            let q = match rnd.below(7) {
                0 | 1 => contract(&b, 1.0e-7),
                2 | 3 => stretch(
                    &b,
                    V3::new(rnd.within(0.4), rnd.within(1.2), rnd.within(0.4)),
                ),
                4 => stretch(&b, V3::new(rnd.within(0.3), 0.6, rnd.within(0.3))),
                5 => offset(&b, rnd.within(0.3), -0.6, rnd.within(0.3)),
                _ => stretch(
                    &b,
                    V3::new(rnd.within(70.0), rnd.within(6.0), rnd.within(6.0)),
                ),
            };
            let d = match rnd.below(4) {
                0 => -0.078_400_001_525_878_9,
                1 => rnd.within(0.5),
                2 => rnd.within(2.0),
                _ => rnd.within(6.0),
            };
            let stop = [1, 2, 5, usize::MAX][rnd.below(4) as usize];
            compare(&plain, &plain_cached, &b, &q, d, stop, &mut seen);
            compare(&moving, &moving_cached, &b, &q, d, stop, &mut seen);
        }
        seen.unloaded += u32::from(!w.is_chunk_loaded(at[0] >> 4, at[2] >> 4));
        seen.outside_height += u32::from(at[1] < 1 || at[1] > 252);
    }
    let [without, among, inner] = CURSORS.with(std::cell::Cell::get);
    eprintln!("{seen:?}, cursors: {without} without, {among} among wide blocks, {inner} inner");
    assert!(without > ROUNDS / 4 && among > ROUNDS && inner > ROUNDS);
    assert!(seen.hits > ROUNDS && seen.margin > ROUNDS / 10 && seen.pushed > ROUNDS);
    assert!(seen.unloaded > ROUNDS / 20 && seen.outside_height > ROUNDS / 20);
}

/// The player tick runs its cursors on the memo: over flat ground only inside the margin, next
/// to a fence among wide blocks; walking (box cursor) and standing (single-axis sweep).
#[test]
fn ticks_use_the_margin_memo() {
    use super::super::{PlayerState, memory_world, tick};
    use crate::{Keys, Packets, TickInput};
    let run = |fence: bool, forward: bool| {
        let id = |b: Block| b.default_state().id();
        let mut w = memory_world();
        w.load_chunks(-2, -2, 2, 2);
        w.fill_raw([-20, 63, -20], [20, 63, 20], id(Block::STONE));
        if fence {
            w.fill_raw([-20, 64, 1], [20, 64, 1], id(Block::OAK_FENCE));
        }
        let mut p = PlayerState::new([0.5, 64.0, 0.5], -90.0, 0.0);
        let mut out = Packets::new();
        let input = TickInput {
            keys: Keys {
                forward,
                ..Keys::NONE
            },
            yaw: -90.0,
            pitch: 0.0,
            using_item: false,
        };
        CURSORS.with(|c| c.set([0; 3]));
        for _ in 0..40 {
            out.clear();
            tick(&mut p, &input, &w, &mut out);
        }
        assert_eq!(p.pos[0] > 4.0, forward);
        CURSORS.with(std::cell::Cell::get)
    };
    for forward in [false, true] {
        let [without, among, inner] = run(false, forward);
        assert_eq!((without, among), (0, 0));
        assert!(inner >= 80, "{inner}");
        let [without, among, _] = run(true, forward);
        assert_eq!(without, 0);
        assert!(among >= 80, "{among}");
    }
}

/// A player that has not moved answers its second standing-pose test of the tick from the first
/// (the tick asserts in debug builds that the test itself agrees): random small worlds, standing
/// still, sneaking on and off, falling, on uneven ground and under low ceilings.
#[test]
fn second_pose_test_of_a_still_player() {
    use super::super::player::STILL;
    use super::super::{PlayerState, Pose, memory_world, tick};
    use crate::{Keys, Packets, TickInput};
    let mut rnd = Rnd(0x1234_5678_9abc_def1);
    let pool = [
        Block::STONE,
        Block::OAK_FENCE,
        Block::SMOOTH_STONE_SLAB,
        Block::SCAFFOLDING,
        Block::WATER,
        Block::SOUL_SAND,
        Block::COBBLESTONE_WALL,
        Block::SHULKER_BOX,
    ]
    .map(|b| b.default_state().id());
    let mut out = Packets::new();
    STILL.with(|c| c.set(0));
    let (mut ticks, mut stood) = (0u32, 0u32);
    for _ in 0..400 {
        let mut w = memory_world();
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
            tick(&mut p, &input, &w, &mut out);
            ticks += 1;
            stood += u32::from(p.pose == Pose::Standing);
        }
    }
    let still = STILL.with(std::cell::Cell::get);
    eprintln!("{still} of {ticks} ticks, {stood} standing");
    assert!(still > ticks / 4 && still < ticks);
}
