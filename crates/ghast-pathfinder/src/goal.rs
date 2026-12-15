//! Where to go.

/// A path goal. Positions are feet blocks (the block the player's feet are in).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Goal {
    /// Stand with the feet in this block.
    Block([i32; 3]),
    /// Feet block centre within `radius` blocks (3D distance) of this block's centre.
    Near {
        /// Centre block.
        pos: [i32; 3],
        /// Radius in blocks.
        radius: f64,
    },
    /// Any height in this column.
    Xz {
        /// Block X.
        x: i32,
        /// Block Z.
        z: i32,
    },
    /// Feet at this block Y anywhere.
    Y(i32),
    /// Any of the goals (the nearest reachable one wins).
    AnyOf(Vec<Goal>),
}

impl Goal {
    /// `true` when standing with the feet in `p` satisfies the goal.
    #[must_use]
    pub fn is_reached(&self, p: [i32; 3]) -> bool {
        match self {
            Goal::Block(b) => *b == p,
            Goal::Near { pos, radius } => dist2(*pos, p) <= radius * radius + 1e-9,
            Goal::Xz { x, z } => p[0] == *x && p[2] == *z,
            Goal::Y(y) => p[1] == *y,
            Goal::AnyOf(gs) => gs.iter().any(|g| g.is_reached(p)),
        }
    }

    /// Whether a path should rather end standing on a floor than swimming or on a ladder when
    /// such an end is only a little further: goals that name an area (`Near`, `Xz`, `Y`), not
    /// an exact block.
    pub(crate) fn prefers_ground(&self) -> bool {
        match self {
            Goal::Block(_) => false,
            Goal::AnyOf(gs) => gs.iter().any(Goal::prefers_ground),
            _ => true,
        }
    }

    /// Distance in blocks from feet block `p` to the nearest block that satisfies the goal
    /// (0 when reached; `Y`: the height difference).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn distance(&self, p: [i32; 3]) -> f64 {
        match self {
            Goal::Block(b) => dist2(*b, p).sqrt(),
            Goal::Near { pos, radius } => (dist2(*pos, p).sqrt() - radius).max(0.0),
            Goal::Xz { x, z } => f64::from(x - p[0]).hypot(f64::from(z - p[2])),
            Goal::Y(y) => f64::from(y - p[1]).abs(),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.distance(p))
                .fold(f64::INFINITY, f64::min),
        }
    }

    /// Admissible estimate of the remaining cost (ticks) from `p`.
    pub(crate) fn estimate(&self, p: [i32; 3], h: &Heuristic) -> f64 {
        match self {
            Goal::Block(b) => h.between(p, *b),
            Goal::Near { pos, radius } => {
                if dist2(*pos, p) <= radius * radius + 1e-9 {
                    0.0
                } else {
                    // Every goal block lies within `radius` of the centre, and the estimate obeys
                    // the triangle inequality: at most `radius` blocks' worth below the
                    // centre's.
                    (h.between(p, *pos) - radius * h.per_radius()).max(0.0)
                }
            }
            Goal::Xz { x, z } => h.horizontal(f64::from(x - p[0]).abs(), f64::from(z - p[2]).abs()),
            Goal::Y(y) => h.vertical(y - p[1]),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.estimate(p, h))
                .fold(f64::INFINITY, f64::min),
        }
    }
}

impl Goal {
    /// Blocks left to the goal, horizontal (octile) plus vertical: not a cost bound, only a
    /// measure of progress (a move gets closer when it lowers it).
    pub(crate) fn blocks_left(&self, p: [i32; 3]) -> f64 {
        let octile = |dx: i32, dz: i32| {
            let (a, b) = (f64::from(dx.abs()), f64::from(dz.abs()));
            let (a, b) = if a > b { (a, b) } else { (b, a) };
            a - b + b * std::f64::consts::SQRT_2
        };
        match self {
            Goal::Block(b) => octile(b[0] - p[0], b[2] - p[2]) + f64::from((b[1] - p[1]).abs()),
            Goal::Near { pos, radius } => {
                let d = octile(pos[0] - p[0], pos[2] - p[2]) + f64::from((pos[1] - p[1]).abs());
                (d - radius).max(0.0)
            }
            Goal::Xz { x, z } => octile(x - p[0], z - p[2]),
            Goal::Y(y) => f64::from((y - p[1]).abs()),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.blocks_left(p))
                .fold(f64::INFINITY, f64::min),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Goal, Heuristic};

    /// The `Near` estimate never exceeds the estimate to the nearest goal block (A* finds the
    /// cheapest path only with an estimate that never overestimates).
    #[test]
    fn near_estimate_is_admissible() {
        let h = Heuristic {
            per_block: 3.56,
            per_up: 4.06,
            per_down: 1.17,
        };
        for radius in [1.0, 2.0, 3.0, 5.5] {
            let pos = [0, 64, 0];
            let goal = Goal::Near { pos, radius };
            let r = radius as i32 + 1;
            let blocks: Vec<[i32; 3]> = (-r..=r)
                .flat_map(|x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| [x, 64 + y, z])))
                .filter(|&q| goal.is_reached(q))
                .collect();
            for x in -14..=14 {
                for z in -14..=14 {
                    for y in 56..=72 {
                        let p = [x, y, z];
                        let best = blocks
                            .iter()
                            .map(|&q| h.between(p, q))
                            .fold(f64::INFINITY, f64::min);
                        let est = goal.estimate(p, &h);
                        assert!(est <= best + 1e-9, "{p:?} r {radius}: {est} > {best}");
                    }
                }
            }
        }
    }
}

fn dist2(a: [i32; 3], b: [i32; 3]) -> f64 {
    let d = |i: usize| f64::from(a[i] - b[i]);
    d(0) * d(0) + d(1) * d(1) + d(2) * d(2)
}

/// Lower bounds of the cost per block, from the cheapest move of each kind.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Heuristic {
    /// Cost per horizontal block (straight).
    pub(crate) per_block: f64,
    /// Cost per block up.
    pub(crate) per_up: f64,
    /// Cost per block down.
    pub(crate) per_down: f64,
}

impl Heuristic {
    pub(crate) fn horizontal(&self, dx: f64, dz: f64) -> f64 {
        let (a, b) = if dx > dz { (dx, dz) } else { (dz, dx) };
        // Octile distance: diagonals cost sqrt(2) straight blocks.
        (a - b + b * std::f64::consts::SQRT_2) * self.per_block
    }

    pub(crate) fn vertical(&self, dy: i32) -> f64 {
        if dy > 0 {
            f64::from(dy) * self.per_up
        } else {
            f64::from(-dy) * self.per_down
        }
    }

    /// The most [`Heuristic::between`] grows per block of straight-line distance in any
    /// direction (the octile distance is at most `sqrt(4 - 2 sqrt(2))` times the Euclidean).
    pub(crate) fn per_radius(&self) -> f64 {
        const OCTILE_MAX: f64 = 1.082_392_200_292_394;
        (OCTILE_MAX * self.per_block)
            .max(self.per_up)
            .max(self.per_down)
    }

    pub(crate) fn between(&self, a: [i32; 3], b: [i32; 3]) -> f64 {
        let h = self.horizontal(f64::from(b[0] - a[0]).abs(), f64::from(b[2] - a[2]).abs());
        let v = self.vertical(b[1] - a[1]);
        h.max(v)
    }
}
