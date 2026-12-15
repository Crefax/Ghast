//! Terrain generators and course replicas for measuring how paths run: a rich random terrain
//! (smoothed heights, 1×1 pools, deep holes, low ceilings, fences, pillars, slabs, soul sand,
//! the odd lava pit), the rolling terrain of `validation.rs`, and offline copies of the
//! courses of a live comparison (rough ground, mazes, a parkour corridor, a low-ceiling climb).
//!
//! [`Tally`] runs a path one tick at a time and counts the ticks each kind of move took.

use std::collections::BTreeMap;

use ghast_pathfinder::{Config, Goal, MoveKind, Path, SimOutcome, SimReport, Version};

use super::{B, World};

/// Sprinting speed on the ground, blocks per tick (the lower bound of a straight run).
pub const SPRINT: f64 = 0.2806;

/// xorshift64.
pub fn rng(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

/// A uniform `f64` in `[0, 1)`.
fn unit(s: &mut u64) -> f64 {
    (rng(s) >> 11) as f64 / (1u64 << 53) as f64
}

/// The seed of terrain index `i` (the same mapping as the sweeps of `validation.rs`).
pub fn seed_of(i: u64) -> u64 {
    i.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5eed
}

/// A generated terrain: the world, the start and the goal feet blocks.
pub struct Terrain {
    pub world: World,
    pub from: [i32; 3],
    pub to: [i32; 3],
}

/// The rolling terrain of `validation.rs` (`terrain`): 25×25, heights 0..=3, some slabs,
/// soul sand and holes; from (-10, 64, -10) to (10, 64, 10).
pub fn rolling(v: Version, seed: u64) -> Terrain {
    let mut w = World::flat(v, 4);
    let mut s = seed | 1;
    for x in -12..=12 {
        for z in -12..=12 {
            let r = rng(&mut s);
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
    for p in [[-10, 64, -10], [10, 64, 10]] {
        w.fill([p[0], 63, p[2]], [p[0], 63, p[2]], B::Stone);
        w.fill(p, [p[0], 70, p[2]], B::Air);
    }
    Terrain {
        world: w,
        from: [-10, 64, -10],
        to: [10, 64, 10],
    }
}

/// Rich terrain, 41×41: smoothed heights 0..=4 (a coarse grid every 4 blocks, bilinear),
/// 2-deep 1×1 water pools, deep 1×1 holes (gap jumps; one hole in four has lava at the
/// bottom), ceilings 2 or 3 blocks over the floor, fences, 2-high glass pillars, slabs and
/// soul sand; from (-18, ·, -18) to (18, ·, 18).
pub fn rich(v: Version, seed: u64) -> Terrain {
    let mut w = World::flat(v, 4);
    w.fill([-64, 55, -64], [79, 63, 79], B::Stone);
    let mut s = seed | 1;
    let n = 12;
    let mut g = vec![0i32; (n * n) as usize];
    for v in g.iter_mut() {
        *v = (rng(&mut s) % 5) as i32;
    }
    let hgt = |x: i32, z: i32| -> i32 {
        let fx = f64::from(x + 20) / 4.0;
        let fz = f64::from(z + 20) / 4.0;
        let (ix, iz) = (fx.floor() as i32, fz.floor() as i32);
        let (tx, tz) = (fx - f64::from(ix), fz - f64::from(iz));
        let at = |a: i32, b: i32| f64::from(g[(a.min(n - 1) * n + b.min(n - 1)) as usize]);
        let v = at(ix, iz) * (1. - tx) * (1. - tz)
            + at(ix + 1, iz) * tx * (1. - tz)
            + at(ix, iz + 1) * (1. - tx) * tz
            + at(ix + 1, iz + 1) * tx * tz;
        v.round() as i32
    };
    for x in -20..=20 {
        for z in -20..=20 {
            let r = rng(&mut s);
            let h = hgt(x, z) + i32::from((r >> 40).is_multiple_of(6));
            if h > 0 {
                w.fill([x, 64, z], [x, 63 + h, z], B::Stone);
            }
            let top = 63 + h;
            match (r >> 8) % 50 {
                0..=2 => w.set([x, top + 1, z], B::Slab),
                3..=4 => w.set([x, top, z], B::SoulSand),
                5..=7 => w.fill([x, top - 1, z], [x, top, z], B::Water),
                8..=10 => w.fill([x, 58, z], [x, top, z], B::Air),
                11 => {
                    w.fill([x, 58, z], [x, top, z], B::Air);
                    w.set([x, 58, z], B::Lava);
                }
                12..=14 => w.set([x, top + 3, z], B::Stone),
                15 => w.set([x, top + 1, z], B::Fence),
                16 => w.fill([x, top + 1, z], [x, top + 2, z], B::Glass),
                17 => w.set([x, top + 4, z], B::Stone),
                _ => {}
            }
        }
    }
    let mut out = [[0; 3]; 2];
    for (k, p) in [[-18, 0, -18], [18, 0, 18]].iter().enumerate() {
        let h = hgt(p[0], p[2]);
        w.fill([p[0], 55, p[2]], [p[0], 63 + h, p[2]], B::Stone);
        w.fill([p[0], 64 + h, p[2]], [p[0], 75, p[2]], B::Air);
        out[k] = [p[0], 64 + h, p[2]];
    }
    Terrain {
        world: w,
        from: out[0],
        to: out[1],
    }
}

/// Ground top of the course replicas (feet stand at `G + 1`).
const G: i32 = 63;

/// A walled lane of rough ground `length` blocks long along +X (centred on x = 0, z = 0):
/// value-noise heights 0..=6 (a coarse 8-grid plus a fine 3-grid), bottom slabs (12 %) and
/// stairs (10 %) toward a higher neighbour, 2-high log pillars (1.5 %), flat 3×3 pads at the
/// start and the goal, and 12-high walls around it.
pub fn rough(v: Version, length: i32, seed: u64) -> Terrain {
    let mut w = World::flat(v, 6);
    let mut s = seed | 1;
    let ox = -length / 2;
    let (x0, x1): (i32, i32) = (-8, length + 8);
    let (z0, z1): (i32, i32) = (-20, 20);
    let grid = |s: &mut u64, cell: i32, lo: f64, hi: f64| {
        let mut m = BTreeMap::new();
        for cx in x0.div_euclid(cell) - 1..=x1.div_euclid(cell) + 2 {
            for cz in z0.div_euclid(cell) - 1..=z1.div_euclid(cell) + 2 {
                m.insert((cx, cz), lo + (hi - lo) * unit(s));
            }
        }
        m
    };
    let coarse = grid(&mut s, 8, 0.0, 5.5);
    let fine = grid(&mut s, 3, -1.0, 1.0);
    let interp = |m: &BTreeMap<(i32, i32), f64>, cell: i32, x: i32, z: i32| {
        let (fx, fz) = (
            f64::from(x) / f64::from(cell),
            f64::from(z) / f64::from(cell),
        );
        let (ix, iz) = (fx.floor() as i32, fz.floor() as i32);
        let (tx, tz) = (fx - f64::from(ix), fz - f64::from(iz));
        let (tx, tz) = (tx * tx * (3.0 - 2.0 * tx), tz * tz * (3.0 - 2.0 * tz));
        let a = m[&(ix, iz)] * (1.0 - tx) + m[&(ix + 1, iz)] * tx;
        let b = m[&(ix, iz + 1)] * (1.0 - tx) + m[&(ix + 1, iz + 1)] * tx;
        a * (1.0 - tz) + b * tz
    };
    let mut h = BTreeMap::new();
    for x in x0..=x1 {
        for z in z0..=z1 {
            let v = interp(&coarse, 8, x, z) + interp(&fine, 3, x, z);
            h.insert((x, z), (v.round() as i32).clamp(0, 6));
        }
    }
    let (sx, gx) = (0, length);
    let mut pad = Vec::new();
    for px in [sx, gx] {
        let hp = h[&(px, 0)];
        for dx in -1..=1 {
            for dz in -1..=1 {
                h.insert((px + dx, dz), hp);
                pad.push((px + dx, dz));
            }
        }
    }
    for (&(x, z), &hh) in &h {
        if hh > 0 {
            w.fill([ox + x, G + 1, z], [ox + x, G + hh, z], B::Stone);
        }
    }
    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)];
    for x in x0 + 1..x1 {
        for z in z0 + 1..z1 {
            if pad.contains(&(x, z)) {
                continue;
            }
            let r = unit(&mut s);
            let here = h[&(x, z)];
            let up: Vec<u8> = (0u8..4)
                .filter(|&d| {
                    let (dx, dz) = dirs[usize::from(d)];
                    h[&(x + dx, z + dz)] == here + 1
                })
                .collect();
            let top = G + here + 1;
            if !up.is_empty() && r < 0.12 {
                w.set([ox + x, top, z], B::Slab);
            } else if !up.is_empty() && r < 0.22 {
                let d = up[(rng(&mut s) % up.len() as u64) as usize];
                w.set([ox + x, top, z], B::Stairs(d));
            } else if r < 0.235 {
                w.fill([ox + x, top, z], [ox + x, top + 1, z], B::Log);
            }
        }
    }
    for zz in [z0 - 1, z1 + 1] {
        w.fill(
            [ox + x0 - 1, G + 1, zz],
            [ox + x1 + 1, G + 12, zz],
            B::Stone,
        );
    }
    for xx in [x0 - 1, x1 + 1] {
        w.fill(
            [ox + xx, G + 1, z0 - 1],
            [ox + xx, G + 12, z1 + 1],
            B::Stone,
        );
    }
    Terrain {
        world: w,
        from: [ox + sx, G + 1 + h[&(sx, 0)], 0],
        to: [ox + gx, G + 1 + h[&(gx, 0)], 0],
    }
}

/// A perfect maze of `n`×`n` cells (a grid of `2n + 1` blocks, walls 3 high, open on top),
/// centred on (0, 0); from the first cell to the last.
pub fn maze(v: Version, n: i32, seed: u64) -> Terrain {
    let mut w = World::flat(v, 3);
    let size = 2 * n + 1;
    let (ox, oz) = (-size / 2, -size / 2);
    w.fill(
        [ox, G + 1, oz],
        [ox + size - 1, G + 3, oz + size - 1],
        B::Stone,
    );
    let mut s = seed | 1;
    let carve = |w: &mut World, gx: i32, gz: i32| {
        w.fill([ox + gx, G + 1, oz + gz], [ox + gx, G + 3, oz + gz], B::Air);
    };
    let mut seen = vec![false; (n * n) as usize];
    seen[0] = true;
    let mut stack = vec![(0, 0)];
    carve(&mut w, 1, 1);
    while let Some(&(cx, cz)) = stack.last() {
        let nb: Vec<(i32, i32)> = [(1, 0), (-1, 0), (0, 1), (0, -1)]
            .iter()
            .map(|&(dx, dz)| (cx + dx, cz + dz))
            .filter(|&(x, z)| {
                (0..n).contains(&x) && (0..n).contains(&z) && !seen[(x * n + z) as usize]
            })
            .collect();
        if nb.is_empty() {
            stack.pop();
            continue;
        }
        let (nx, nz) = nb[(rng(&mut s) % nb.len() as u64) as usize];
        seen[(nx * n + nz) as usize] = true;
        carve(&mut w, 2 * nx + 1, 2 * nz + 1);
        carve(&mut w, cx + nx + 1, cz + nz + 1);
        stack.push((nx, nz));
    }
    Terrain {
        world: w,
        from: [ox + 1, G + 1, oz + 1],
        to: [ox + size - 2, G + 1, oz + size - 2],
    }
}

/// A 3-wide walled corridor along +X with 5-deep pits across it: gaps of 1, 2 and 3 blocks,
/// a 1-gap onto a floor one block higher, a 2-gap back down, and a 3-gap.
pub fn parkour(v: Version) -> Terrain {
    let mut w = World::flat(v, 3);
    let ox = -30;
    let (za, zb) = (-1, 1);
    let (x0, x1) = (-3, 60);
    // Solid ground under the corridor, so a pit has a bottom.
    w.fill([ox + x0, G - 6, za - 1], [ox + x1, G, zb + 1], B::Stone);
    w.fill([ox + x0, G + 1, za - 1], [ox + x1, G + 8, za - 1], B::Stone);
    w.fill([ox + x0, G + 1, zb + 1], [ox + x1, G + 8, zb + 1], B::Stone);
    w.fill([ox + x0, G + 1, za], [ox + x0, G + 8, zb], B::Stone);
    w.fill([ox + x1, G + 1, za], [ox + x1, G + 8, zb], B::Stone);
    let pit = |w: &mut World, a: i32, b: i32| {
        w.fill([ox + a, G - 4, za], [ox + b, G, zb], B::Air);
    };
    pit(&mut w, 8, 8);
    pit(&mut w, 14, 15);
    pit(&mut w, 21, 23);
    pit(&mut w, 29, 29);
    w.fill([ox + 30, G + 1, za], [ox + 36, G + 1, zb], B::Stone);
    pit(&mut w, 37, 38);
    pit(&mut w, 45, 47);
    Terrain {
        world: w,
        from: [ox, G + 1, 0],
        to: [ox + 55, G + 1, 0],
    }
}

/// A 3-wide walled corridor along +X climbing five 1-block steps, each from a 3-high space
/// into a 2-high one (the ceiling steps up two blocks after the floor).
pub fn low_ceiling(v: Version) -> Terrain {
    let mut w = World::flat(v, 3);
    let ox = -20;
    let (za, zb) = (-1, 1);
    let (x0, x1) = (-3, 44);
    w.fill(
        [ox + x0, G + 1, za - 1],
        [ox + x1, G + 16, za - 1],
        B::Stone,
    );
    w.fill(
        [ox + x0, G + 1, zb + 1],
        [ox + x1, G + 16, zb + 1],
        B::Stone,
    );
    w.fill([ox + x0, G + 1, za], [ox + x0, G + 16, zb], B::Stone);
    w.fill([ox + x1, G + 1, za], [ox + x1, G + 16, zb], B::Stone);
    for x in x0 + 1..x1 {
        let ftop = G + if x < 10 { 0 } else { ((x - 10) / 4 + 1).min(5) };
        if ftop > G {
            w.fill([ox + x, G + 1, za], [ox + x, ftop, zb], B::Stone);
        }
        if x < 34 {
            let cy = G + 4 + (x - 8).div_euclid(4).max(0);
            w.fill([ox + x, cy, za], [ox + x, cy, zb], B::Stone);
        }
    }
    Terrain {
        world: w,
        from: [ox, G + 1, 0],
        to: [ox + 40, G + 6, 0],
    }
}

/// Flat ground, 40 blocks along a heading between the axis and the diagonal (walks and
/// diagonals taking turns).
pub fn flat_mixed(v: Version) -> Terrain {
    Terrain {
        world: World::flat(v, 3),
        from: [-20, G + 1, -8],
        to: [20, G + 1, 9],
    }
}

/// The class of a step for the tick counts: its kind, with walks split into the first step,
/// a walk right after a turn and a walk onto or off a half step.
pub fn step_class(path: &Path, k: usize) -> String {
    let s = &path.steps[k];
    let p = &path.steps[k - 1];
    let name = match s.kind {
        MoveKind::Parkour { .. } => "Parkour".to_string(),
        MoveKind::Door { .. } => "Door".to_string(),
        other => format!("{other:?}"),
    };
    if k == 1 {
        return format!("first {name}");
    }
    if s.kind == MoveKind::Descend {
        return format!("{name} {:.1}", p.feet_y - s.feet_y);
    }
    if s.kind == MoveKind::Swim {
        use ghast_pathfinder::NodeKind as N;
        let horiz = s.pos[0] != p.pos[0] || s.pos[2] != p.pos[2];
        return match (p.node, s.node) {
            (N::Ground, N::Swim) => "Swim in",
            (N::Swim, N::Ground) => "Swim out",
            (N::Swim, N::Swim) if !horiz => "Swim vertical",
            (N::Swim, N::Swim) => "Swim across",
            _ => "Swim wade",
        }
        .to_string();
    }
    if s.kind == MoveKind::Ascend {
        let d = |a: [i32; 3], b: [i32; 3]| ((b[0] - a[0]).signum(), (b[2] - a[2]).signum());
        let prev = &path.steps[k - 2];
        if p.kind == MoveKind::Ascend || p.feet_y > prev.feet_y + 0.6 {
            return format!("{name} after climb");
        }
        if d(prev.pos, p.pos) != d(p.pos, s.pos) {
            return format!("{name} after turn");
        }
        return name;
    }
    if matches!(s.kind, MoveKind::Walk | MoveKind::Diagonal) {
        if s.feet_y - p.feet_y > 0.75 {
            // Up a stair by two half step-ups.
            return format!("{name} stair up");
        }
        let half = |y: f64| (y - y.round()).abs() > 1e-6;
        if (half(s.feet_y) || half(p.feet_y)) && (s.feet_y - p.feet_y).abs() > 1e-6 {
            let way = if s.feet_y > p.feet_y { "up" } else { "down" };
            return format!("{name} half {way}");
        }
        let d = |a: [i32; 3], b: [i32; 3]| ((b[0] - a[0]).signum(), (b[2] - a[2]).signum());
        if d(path.steps[k - 2].pos, p.pos) != d(p.pos, s.pos) {
            return format!("{name} after turn");
        }
    }
    name
}

/// Ticks per class of move (from runs that arrived).
#[derive(Default)]
pub struct Tally {
    /// Class -> (steps, ticks, slow ticks moving < 0.1 block).
    pub moves: BTreeMap<String, (u64, u64, u64)>,
}

impl Tally {
    /// Adds a traced run (`at[i]`: the last step reached when tick `i` ran).
    pub fn add(&mut self, path: &Path, rep: &SimReport, at: &[usize]) {
        let mut per = vec![(0u64, 0u64); path.steps.len()];
        for (i, &r) in at.iter().enumerate() {
            let k = (r + 1).min(path.steps.len() - 1);
            let a = if i == 0 {
                path.steps[0].target()
            } else {
                rep.trace[i - 1]
            };
            let b = rep.trace[i];
            per[k].0 += 1;
            if (b[0] - a[0]).hypot(b[2] - a[2]) < 0.1 {
                per[k].1 += 1;
            }
        }
        for (k, &(t, slow)) in per.iter().enumerate().skip(1) {
            let e = self.moves.entry(step_class(path, k)).or_default();
            e.0 += 1;
            e.1 += t;
            e.2 += slow;
        }
    }

    /// One line per class: steps, ticks per step, slow-tick share.
    pub fn lines(&self) -> Vec<String> {
        self.moves
            .iter()
            .map(|(k, &(n, t, slow))| {
                format!(
                    "  {k:<22} steps {n:>7}  ticks/step {:>6.2}  slow {:>3.0} %",
                    t as f64 / n.max(1) as f64,
                    100.0 * slow as f64 / t.max(1) as f64
                )
            })
            .collect()
    }
}

/// Why a raw plan failed: the failing move and the one after it, and the blocks over the
/// origin and the destination (`dceil2`: a block at the destination's feet + 2, `oceil3`: at
/// the origin's feet + 3).
pub fn failure_class(w: &World, path: &Path, rep: &SimReport) -> String {
    let name = |k: usize| {
        path.steps.get(k).map_or("-".to_string(), |s| match s.kind {
            MoveKind::Parkour { .. } => "Parkour".to_string(),
            other => format!("{other:?}"),
        })
    };
    let mut c = format!(
        "{:?} {}>{}",
        rep.outcome,
        name(rep.reached),
        name(rep.reached + 1)
    );
    if let (Some(a), Some(b)) = (path.steps.get(rep.reached), path.steps.get(rep.reached + 1)) {
        let water = u32::from(super::raw(w.version(), B::Water));
        let solid = |p: [i32; 3]| w.raw_at(p).is_some_and(|r| r != 0 && r != water);
        let (o, d) = (a.pos, b.pos);
        for (n, q) in [
            ("dceil2", [d[0], d[1] + 2, d[2]]),
            ("oceil3", [o[0], o[1] + 3, o[2]]),
        ] {
            if solid(q) {
                c += " ";
                c += n;
            }
        }
    }
    c
}

/// The result of one planned and simulated run.
pub struct Run {
    pub path: Option<Path>,
    pub report: Option<SimReport>,
}

/// Plans from `t.from` to `t.to` with `cfg` and simulates the path one tick at a time.
pub fn run(t: &Terrain, cfg: Config, tally: Option<&mut Tally>) -> Run {
    let t0 = std::time::Instant::now();
    let planned = t.world.try_plan(cfg, t.from, &Goal::Block(t.to));
    TIMES.with(|c| c.set((c.get().0 + t0.elapsed().as_secs_f64(), c.get().1)));
    let Ok(path) = planned else {
        return Run {
            path: None,
            report: None,
        };
    };
    if std::env::var_os("GHAST_PLAN_ONLY").is_some() {
        return Run {
            path: Some(path),
            report: None,
        };
    }
    if std::env::var_os("GHAST_TIME_SIM").is_some() {
        let t0 = std::time::Instant::now();
        let _ = t.world.simulate(&path);
        TIMES.with(|c| c.set((c.get().0, c.get().1 + t0.elapsed().as_secs_f64())));
    }
    let (rep, at) = t.world.simulate_traced(&path);
    if let Some(tally) = tally
        && rep.outcome == SimOutcome::Arrived
    {
        tally.add(&path, &rep, &at);
    }
    Run {
        path: Some(path),
        report: Some(rep),
    }
}

thread_local! {
    /// Seconds spent planning and (with `GHAST_TIME_SIM` set) simulating in [`run`].
    pub static TIMES: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) };
}

/// Horizontal length of a path through its steps' centres.
pub fn path_length(path: &Path) -> f64 {
    path.steps
        .windows(2)
        .map(|w| {
            let (a, b) = (w[0].target(), w[1].target());
            (b[0] - a[0]).hypot(b[2] - a[2])
        })
        .sum()
}
