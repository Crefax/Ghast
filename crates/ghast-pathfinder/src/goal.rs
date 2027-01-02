//! Where to go.

use std::sync::Arc;

use crate::Version;
use crate::sight::{self, EYE_HEIGHT, REACH};
use crate::world::BlockSource;

/// A path goal. Positions are feet blocks (the block the player's feet are in).
///
/// ```
/// use ghast_pathfinder::Goal;
///
/// // Stand beside the chest at (10, 64, 3) or on top of it.
/// let beside = Goal::GetToBlock([10, 64, 3]);
/// assert!(beside.is_reached([11, 64, 3]) && beside.is_reached([10, 65, 3]));
/// // Close enough to click it (survival reach, a ray from the eyes to one of its faces).
/// let click = Goal::reach([10, 64, 3]);
/// // Get away from two points.
/// let flee = Goal::Away { from: vec![[0, 64, 0], [4, 64, 0]], distance: 16.0 };
/// assert!(flee.is_reached([20, 64, 0]) && !flee.is_reached([10, 64, 0]));
/// // Both at once: within 5 blocks of a point and at height 70.
/// let both = Goal::AllOf(vec![Goal::Near { pos: [0, 70, 0], radius: 5.0 }, Goal::Y(70)]);
/// # let _ = (click, both);
/// ```
#[derive(Clone, Debug)]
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
    /// Any of the goals (the nearest reachable one wins). An empty list is never reached
    /// (planning answers [`crate::PlanError::NoPath`] at once).
    AnyOf(Vec<Goal>),
    /// Stand next to this block (feet or head beside one of its four sides) or on top of it:
    /// to open a chest or a door, to pick a crop.
    GetToBlock([i32; 3]),
    /// Stand where the eyes (a standing player's, 1.62 above the feet) are within `range` of
    /// the block and a ray from them hits it first (the version's crosshair ray, as the client
    /// targets it): to dig it, use it or place against it. [`Goal::reach`] takes the default
    /// survival reach. [`Goal::is_reached`] checks the distance only (it has no world); the
    /// planner and the follower check the ray too. The planner judges every node with a
    /// standing player's eyes; the follower's arrival check uses the live eyes (lower while
    /// sneaking: 1.54 on 1.8.9 – 1.12.2, 1.27 on 1.16.5 and 26.x). A 26.x player swimming or
    /// crawling (eyes 0.4 above the feet) is still judged with the standing eyes: the client
    /// does not track those poses.
    Reach {
        /// The block.
        pos: [i32; 3],
        /// Reach in blocks from the eyes (survival 4.5).
        range: f64,
    },
    /// Feet block centre at least `distance` blocks (3D) from every block of `from`: run away
    /// from a mob or several. The nearest such place wins.
    Away {
        /// Blocks to get away from.
        from: Vec<[i32; 3]>,
        /// The least distance in blocks.
        distance: f64,
    },
    /// All of the goals at once (an empty list is reached anywhere).
    AllOf(Vec<Goal>),
    /// A goal of the caller's own ([`CustomGoal`]). Two custom goals are equal when they are
    /// the same `Arc`.
    Custom(Arc<dyn CustomGoal>),
}

/// A goal of the caller's own for [`Goal::Custom`]. `UnwindSafe` and `RefUnwindSafe` like the
/// rest of the planner's types (a goal with a `Mutex` or atomics inside is fine; a `Cell` /
/// `RefCell` is not).
///
/// ```
/// use std::sync::Arc;
/// use ghast_pathfinder::{CustomGoal, Goal};
///
/// /// Any block on the plane x + z = 20.
/// #[derive(Debug)]
/// struct Diagonal;
///
/// impl CustomGoal for Diagonal {
///     fn is_reached(&self, p: [i32; 3]) -> bool {
///         p[0] + p[2] == 20
///     }
///     fn estimate(&self, p: [i32; 3]) -> f64 {
///         // The straight-line distance to the plane: never more than the real way.
///         f64::from((20 - p[0] - p[2]).abs()) / std::f64::consts::SQRT_2
///     }
/// }
///
/// let goal = Goal::Custom(Arc::new(Diagonal));
/// assert!(goal.is_reached([10, 64, 10]));
/// ```
pub trait CustomGoal:
    std::fmt::Debug + Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe
{
    /// `true` when standing with the feet in `p` satisfies the goal.
    fn is_reached(&self, p: [i32; 3]) -> bool;
    /// A lower bound of the straight-line (3D) distance in blocks from feet block `p` to the
    /// nearest feet block that satisfies the goal. It must never be larger than that distance
    /// (else the planner may miss the shortest path); `0.0` is always allowed but makes the
    /// search look everywhere.
    fn estimate(&self, p: [i32; 3]) -> f64 {
        let _ = p;
        0.0
    }
}

impl PartialEq for Goal {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Goal::Block(a), Goal::Block(b)) | (Goal::GetToBlock(a), Goal::GetToBlock(b)) => a == b,
            (Goal::Near { pos: a, radius: r }, Goal::Near { pos: b, radius: s }) => {
                a == b && r == s
            }
            (Goal::Xz { x: a, z: c }, Goal::Xz { x: b, z: d }) => a == b && c == d,
            (Goal::Y(a), Goal::Y(b)) => a == b,
            (Goal::AnyOf(a), Goal::AnyOf(b)) | (Goal::AllOf(a), Goal::AllOf(b)) => a == b,
            (Goal::Reach { pos: a, range: r }, Goal::Reach { pos: b, range: s }) => {
                a == b && r == s
            }
            (
                Goal::Away {
                    from: a,
                    distance: r,
                },
                Goal::Away {
                    from: b,
                    distance: s,
                },
            ) => a == b && r == s,
            (Goal::Custom(a), Goal::Custom(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// The feet blocks of [`Goal::GetToBlock`]: beside the block (feet level and one below, the
/// head beside it) and on top.
pub(crate) fn beside(b: [i32; 3]) -> [[i32; 3]; 9] {
    [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 0, 1],
        [0, 0, -1],
        [1, -1, 0],
        [-1, -1, 0],
        [0, -1, 1],
        [0, -1, -1],
        [0, 1, 0],
    ]
    // (wrapping: a block at the limits lies in no world)
    .map(|d| [0, 1, 2].map(|i| b[i].wrapping_add(d[i])))
}

/// Slack of [`Goal::Reach`]'s feet-block radius over its range: the eyes are 1.12 to 2.12
/// above the feet block's centre (feet anywhere in the block), and the nearest point of the
/// block at most `sqrt(3) / 2` from its centre.
const REACH_SLACK: f64 = 3.0;

impl Goal {
    /// [`Goal::Reach`] with the default survival reach (4.5 blocks).
    #[must_use]
    pub fn reach(pos: [i32; 3]) -> Goal {
        Goal::Reach { pos, range: REACH }
    }

    /// `true` when standing with the feet in `p` satisfies the goal ([`Goal::Reach`]: the
    /// distance from the eyes of a player standing at the bottom of `p`, without the ray).
    #[must_use]
    pub fn is_reached(&self, p: [i32; 3]) -> bool {
        match self {
            Goal::Block(b) => *b == p,
            Goal::Near { pos, radius } => dist2(*pos, p) <= radius * radius + 1e-9,
            Goal::Xz { x, z } => p[0] == *x && p[2] == *z,
            Goal::Y(y) => p[1] == *y,
            Goal::AnyOf(gs) => gs.iter().any(|g| g.is_reached(p)),
            Goal::GetToBlock(b) => beside(*b).contains(&p),
            Goal::Reach { pos, range } => {
                sight::cube_dist2(eye(p, f64::from(p[1])), *pos) <= range * range
            }
            Goal::Away { from, distance } => away(from, p) >= *distance - 1e-9,
            Goal::AllOf(gs) => gs.iter().all(|g| g.is_reached(p)),
            Goal::Custom(c) => c.is_reached(p),
        }
    }

    /// Whether [`Goal::reached_at`] needs the world (a [`Goal::Reach`] inside).
    pub(crate) fn needs_world(&self) -> bool {
        match self {
            Goal::Reach { .. } => true,
            Goal::AnyOf(gs) | Goal::AllOf(gs) => gs.iter().any(Goal::needs_world),
            _ => false,
        }
    }

    /// [`Goal::is_reached`] for a player whose feet stand at `feet` (exact position, in block
    /// `p`) with the eyes `eye` above them, with [`Goal::Reach`]'s distance from the real
    /// eyes and its ray in `world`.
    pub(crate) fn reached_at<S: BlockSource + ?Sized>(
        &self,
        p: [i32; 3],
        feet: [f64; 3],
        eye: f64,
        version: Version,
        world: &S,
    ) -> bool {
        match self {
            Goal::Reach { pos, range } => {
                let e = [feet[0], feet[1] + eye, feet[2]];
                sight::sees(version, world, e, *pos, *range)
            }
            Goal::AnyOf(gs) => gs
                .iter()
                .any(|g| g.reached_at(p, feet, eye, version, world)),
            Goal::AllOf(gs) => gs
                .iter()
                .all(|g| g.reached_at(p, feet, eye, version, world)),
            g => g.is_reached(p),
        }
    }

    /// Whether no block can satisfy the goal (an empty [`Goal::AnyOf`], two different
    /// [`Goal::Block`]s in one [`Goal::AllOf`], a negative radius or reach).
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Goal::AnyOf(gs) => gs.iter().all(Goal::is_empty),
            Goal::AllOf(gs) => {
                let mut block = None;
                for g in gs {
                    if g.is_empty() {
                        return true;
                    }
                    if let Goal::Block(b) = g {
                        if block.is_some_and(|a| a != *b) {
                            return true;
                        }
                        block = Some(*b);
                    }
                }
                false
            }
            Goal::Near { radius: r, .. } | Goal::Reach { range: r, .. } => r.is_nan() || *r < 0.0,
            Goal::Away { distance, .. } => distance.is_nan(),
            _ => false,
        }
    }

    /// Whether a path should rather end standing on a floor than swimming or on a ladder when
    /// such an end is only a little further: goals that name an area (`Near`, `Xz`, `Y`), not
    /// an exact block.
    pub(crate) fn prefers_ground(&self) -> bool {
        match self {
            Goal::Block(_) => false,
            Goal::AnyOf(gs) => gs.iter().any(Goal::prefers_ground),
            Goal::AllOf(gs) => gs.iter().all(Goal::prefers_ground),
            _ => true,
        }
    }

    /// The block whose chunk columns hold all of the goal's places, with the radius they lie
    /// within (`None`: the goal has no place, like a height).
    pub(crate) fn place(&self) -> Option<([i32; 3], f64)> {
        match self {
            Goal::Block(p) => Some((*p, 0.0)),
            Goal::Near { pos, radius } => Some((*pos, *radius)),
            Goal::GetToBlock(p) => Some((*p, 1.0)),
            Goal::Reach { pos, range } => Some((*pos, range + REACH_SLACK)),
            _ => None,
        }
    }

    /// Distance in blocks from feet block `p` to the nearest block that satisfies the goal
    /// (0 when reached; `Y`: the height difference; custom goals: their estimate).
    #[cfg_attr(not(feature = "client"), allow(dead_code))]
    pub(crate) fn distance(&self, p: [i32; 3]) -> f64 {
        match self {
            Goal::Block(b) => dist2(*b, p).sqrt(),
            Goal::Near { pos, radius } => (dist2(*pos, p).sqrt() - radius).max(0.0),
            Goal::Xz { x, z } => diff(*x, p[0]).hypot(diff(*z, p[2])),
            Goal::Y(y) => diff(*y, p[1]).abs(),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.distance(p))
                .fold(f64::INFINITY, f64::min),
            Goal::GetToBlock(b) => beside(*b)
                .iter()
                .map(|q| dist2(*q, p).sqrt())
                .fold(f64::INFINITY, f64::min),
            Goal::Reach { pos, range } => (dist2(*pos, p).sqrt() - range).max(0.0),
            Goal::Away { from, distance } => (distance - away(from, p)).max(0.0),
            Goal::AllOf(gs) => gs.iter().map(|g| g.distance(p)).fold(0.0, f64::max),
            Goal::Custom(c) => c.estimate(p).max(0.0),
        }
    }

    /// Admissible estimate of the remaining cost (ticks) from `p`.
    pub(crate) fn estimate(&self, p: [i32; 3], h: &Heuristic) -> f64 {
        match self {
            Goal::Block(b) => h.between(p, *b),
            Goal::Near { pos, radius } => near_estimate(*pos, *radius, p, h),
            Goal::Xz { x, z } => h.horizontal(diff(*x, p[0]).abs(), diff(*z, p[2]).abs()),
            Goal::Y(y) => h.vertical(diff(*y, p[1])),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.estimate(p, h))
                .fold(f64::INFINITY, f64::min),
            Goal::GetToBlock(b) => beside(*b)
                .iter()
                .map(|q| h.between(p, *q))
                .fold(f64::INFINITY, f64::min),
            // Every place within reach has its feet block centre within the range plus
            // [`REACH_SLACK`] of the block's centre.
            Goal::Reach { pos, range } => near_estimate(*pos, range + REACH_SLACK, p, h),
            // Each block of the way changes the distance to the nearest point by at most one.
            Goal::Away { from, distance } => (distance - away(from, p)).max(0.0) * h.per_distance(),
            Goal::AllOf(gs) => gs.iter().map(|g| g.estimate(p, h)).fold(0.0, f64::max),
            Goal::Custom(c) => c.estimate(p).max(0.0) * h.per_distance(),
        }
    }
}

impl Goal {
    /// Blocks left to the goal, horizontal (octile) plus vertical: not a cost bound, only a
    /// measure of progress (a move gets closer when it lowers it).
    pub(crate) fn blocks_left(&self, p: [i32; 3]) -> f64 {
        let octile = |dx: f64, dz: f64| {
            let (a, b) = (dx.abs(), dz.abs());
            let (a, b) = if a > b { (a, b) } else { (b, a) };
            a - b + b * std::f64::consts::SQRT_2
        };
        let to = |b: [i32; 3]| octile(diff(b[0], p[0]), diff(b[2], p[2])) + diff(b[1], p[1]).abs();
        match self {
            Goal::Block(b) => to(*b),
            Goal::Near { pos, radius } => (to(*pos) - radius).max(0.0),
            Goal::Xz { x, z } => octile(diff(*x, p[0]), diff(*z, p[2])),
            Goal::Y(y) => diff(*y, p[1]).abs(),
            Goal::AnyOf(gs) => gs
                .iter()
                .map(|g| g.blocks_left(p))
                .fold(f64::INFINITY, f64::min),
            Goal::GetToBlock(b) => beside(*b)
                .iter()
                .map(|q| to(*q))
                .fold(f64::INFINITY, f64::min),
            Goal::Reach { pos, range } => (to(*pos) - range).max(0.0),
            Goal::Away { from, distance } => (distance - away(from, p)).max(0.0),
            Goal::AllOf(gs) => gs.iter().map(|g| g.blocks_left(p)).fold(0.0, f64::max),
            Goal::Custom(c) => c.estimate(p).max(0.0),
        }
    }
}

/// The eyes of a player standing with the feet at height `floor` in block `p`'s centre.
fn eye(p: [i32; 3], floor: f64) -> [f64; 3] {
    [
        f64::from(p[0]) + 0.5,
        floor + EYE_HEIGHT,
        f64::from(p[2]) + 0.5,
    ]
}

/// Distance from `p` to the nearest block of `from` (infinite for none).
fn away(from: &[[i32; 3]], p: [i32; 3]) -> f64 {
    from.iter()
        .map(|q| dist2(*q, p))
        .fold(f64::INFINITY, f64::min)
        .sqrt()
}

/// The estimate of [`Goal::Near`].
fn near_estimate(pos: [i32; 3], radius: f64, p: [i32; 3], h: &Heuristic) -> f64 {
    if dist2(pos, p) <= radius * radius + 1e-9 {
        0.0
    } else {
        // Every goal block lies within `radius` of the centre, and the estimate obeys the
        // triangle inequality: at most `radius` blocks' worth below the centre's.
        (h.between(p, pos) - radius * h.per_radius()).max(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Goal, Heuristic};

    const H: Heuristic = Heuristic {
        per_block: 3.56,
        per_up: 4.06,
        per_down: 1.17,
    };

    /// Every goal block near `[0, 64, 0]` (within `r` blocks on each axis).
    fn goal_blocks(goal: &Goal, r: i32) -> Vec<[i32; 3]> {
        (-r..=r)
            .flat_map(|x| (-r..=r).flat_map(move |y| (-r..=r).map(move |z| [x, 64 + y, z])))
            .filter(|&q| goal.is_reached(q))
            .collect()
    }

    /// The estimate never exceeds the estimate to the nearest goal block (A* finds the cheapest
    /// path only with an estimate that never overestimates).
    fn admissible(goal: &Goal, blocks: &[[i32; 3]], span: i32) {
        for x in -span..=span {
            for z in -span..=span {
                for y in 64 - span / 2..=64 + span / 2 {
                    let p = [x, y, z];
                    let best = blocks
                        .iter()
                        .map(|&q| H.between(p, q))
                        .fold(f64::INFINITY, f64::min);
                    let est = goal.estimate(p, &H);
                    assert!(est <= best + 1e-9, "{goal:?} {p:?}: {est} > {best}");
                }
            }
        }
    }

    /// The `Near` estimate never exceeds the estimate to the nearest goal block.
    #[test]
    fn near_estimate_is_admissible() {
        for radius in [1.0, 2.0, 3.0, 5.5] {
            let goal = Goal::Near {
                pos: [0, 64, 0],
                radius,
            };
            admissible(&goal, &goal_blocks(&goal, radius as i32 + 1), 14);
        }
    }

    /// The new goal kinds' estimates are admissible too.
    #[test]
    fn new_goal_estimates_are_admissible() {
        let near = Goal::Near {
            pos: [3, 64, 0],
            radius: 2.0,
        };
        for goal in [
            Goal::GetToBlock([0, 64, 0]),
            Goal::reach([0, 64, 0]),
            Goal::Reach {
                pos: [0, 66, 0],
                range: 2.0,
            },
            Goal::Away {
                from: vec![[0, 64, 0], [2, 64, 1]],
                distance: 6.0,
            },
            Goal::AllOf(vec![near.clone(), Goal::Y(64)]),
            Goal::AllOf(vec![near, Goal::GetToBlock([3, 64, 0])]),
        ] {
            let blocks = goal_blocks(&goal, 12);
            assert!(!blocks.is_empty(), "{goal:?}");
            admissible(&goal, &blocks, 10);
        }
    }

    #[test]
    fn get_to_block_and_reach_geometry() {
        let g = Goal::GetToBlock([0, 64, 0]);
        assert_eq!(goal_blocks(&g, 3).len(), 9);
        assert!(!g.is_reached([0, 64, 0]) && !g.is_reached([1, 64, 1]));
        let r = Goal::reach([0, 64, 0]);
        // Feet 4 blocks to the side: the eyes are 4 from the near face.
        assert!(r.is_reached([4, 64, 0]) && !r.is_reached([6, 64, 0]));
        // Above: the eyes 1.62 + 4 over the top face.
        assert!(r.is_reached([0, 67, 0]) && !r.is_reached([0, 69, 0]));
    }

    /// Goals at the limits of `i32`, from either side: far away, not reached, and no overflow.
    #[test]
    fn goals_at_the_limits() {
        let far = [i32::MIN, i32::MAX];
        for (a, b) in [(far[0], far[1]), (far[1], far[0]), (far[0], far[0])] {
            let pos = [a, b, a];
            for goal in [
                Goal::Block(pos),
                Goal::Near { pos, radius: 2.0 },
                Goal::Xz { x: a, z: b },
                Goal::Y(a),
                Goal::GetToBlock(pos),
                Goal::reach(pos),
            ] {
                for p in [[0, 64, 0], [-7, -64, 9]] {
                    assert!(!goal.is_reached(p), "{goal:?}");
                    let all = [goal.distance(p), goal.estimate(p, &H), goal.blocks_left(p)];
                    assert!(all.iter().all(|d| *d > 2e9 && d.is_finite()), "{goal:?}");
                }
            }
            let away = Goal::Away {
                from: vec![pos],
                distance: 8.0,
            };
            assert!(away.is_reached([0, 64, 0]) && away.estimate([0, 64, 0], &H) == 0.0);
        }
        // the estimate orders the nodes: the same bits as with whole numbers, no negative zero
        for d in -300..=300 {
            let (whole, rate) = if d > 0 {
                (f64::from(d), H.per_up)
            } else {
                (f64::from(-d), H.per_down)
            };
            let v = Goal::Y(64 + d).estimate([0, 64, 0], &H);
            assert_eq!(v.to_bits(), (whole * rate).to_bits(), "{d}");
        }
    }

    #[test]
    fn empty_goals() {
        assert!(Goal::AnyOf(vec![]).is_empty());
        assert!(Goal::AllOf(vec![Goal::Block([0, 0, 0]), Goal::Block([1, 0, 0])]).is_empty());
        assert!(!Goal::AllOf(vec![]).is_empty() && Goal::AllOf(vec![]).is_reached([5, 5, 5]));
        assert!(!Goal::AllOf(vec![Goal::Block([1, 0, 0]), Goal::Y(0)]).is_empty());
    }
}

/// `a - b`, exact: as `i32` it overflows for a goal near the limits.
fn diff(a: i32, b: i32) -> f64 {
    f64::from(a) - f64::from(b)
}

fn dist2(a: [i32; 3], b: [i32; 3]) -> f64 {
    let d = |i: usize| diff(a[i], b[i]);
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

    pub(crate) fn vertical(&self, dy: f64) -> f64 {
        if dy > 0.0 {
            dy * self.per_up
        } else {
            // (`abs`: no negative zero, which sorts before zero)
            dy.abs() * self.per_down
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

    /// The least [`Heuristic::between`] grows per block of straight-line distance: it is at
    /// least the cheapest rate times the larger of the horizontal and vertical distance, which
    /// is at least the straight-line distance over `sqrt(2)`.
    pub(crate) fn per_distance(&self) -> f64 {
        self.per_block.min(self.per_up).min(self.per_down) / std::f64::consts::SQRT_2
    }

    pub(crate) fn between(&self, a: [i32; 3], b: [i32; 3]) -> f64 {
        let h = self.horizontal(diff(b[0], a[0]).abs(), diff(b[2], a[2]).abs());
        let v = self.vertical(diff(b[1], a[1]));
        h.max(v)
    }
}

/// Planning and following the goal kinds on 1.8.9 and 26.4 worlds.
#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
mod world_tests {
    use std::sync::Arc;

    use super::{CustomGoal, Goal};
    use crate::constraints::tests::{Raws, both};
    use crate::world::BlockSource;
    use crate::{Config, Path, Pathfinder, PlanError, Version};

    fn floor(fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), r: Raws) {
        fill([-12, 63, -12], [24, 63, 12], r.stone);
    }

    fn plan(v: Version, w: &dyn BlockSource, goal: &Goal) -> Result<Path, PlanError> {
        Pathfinder::new(Config::default()).plan(v, w, [0, 64, 0], goal)
    }

    fn end(p: &Path) -> [i32; 3] {
        p.steps.last().unwrap().pos
    }

    /// The end of `p` sees block `b` from the eyes of a player standing there.
    fn sees_from_end(v: Version, w: &dyn BlockSource, p: &Path, goal: &Goal) -> bool {
        let s = p.steps.last().unwrap();
        let feet = [
            f64::from(s.pos[0]) + 0.5,
            s.feet_y,
            f64::from(s.pos[2]) + 0.5,
        ];
        goal.reached_at(s.pos, feet, crate::sight::EYE_HEIGHT, v, w)
    }

    /// A plan to a goal at the limits of `i32` ends like one to any other out of reach.
    #[test]
    fn goals_at_the_limits() {
        both(floor, |v, w| {
            for a in [i32::MIN, i32::MAX] {
                let pos = [a, a, a];
                for goal in [
                    Goal::Block(pos),
                    Goal::Block([3, a, 0]),
                    Goal::Near { pos, radius: 2.0 },
                    Goal::Xz { x: a, z: a },
                    Goal::Y(a),
                    Goal::GetToBlock(pos),
                    Goal::reach(pos),
                ] {
                    let r = plan(v, w, &goal);
                    let out =
                        matches!(&r, Err(PlanError::NoPath)) || r.as_ref().is_ok_and(|p| p.partial);
                    assert!(out, "{v:?} {goal:?}: {r:?}");
                }
            }
        });
    }

    #[test]
    fn get_to_block() {
        both(
            |fill, r| {
                floor(fill, r);
                fill([8, 64, 0], [8, 64, 0], r.obsidian);
            },
            |v, w| {
                let p = plan(v, w, &Goal::GetToBlock([8, 64, 0])).unwrap();
                assert!(!p.partial, "{v:?}");
                assert_eq!(end(&p), [7, 64, 0], "{v:?}");
            },
        );
    }

    #[test]
    fn reach_stops_in_reach_and_in_sight() {
        both(
            |fill, r| {
                floor(fill, r);
                fill([8, 64, 0], [8, 64, 0], r.obsidian);
            },
            |v, w| {
                let goal = Goal::reach([8, 64, 0]);
                let p = plan(v, w, &goal).unwrap();
                assert!(!p.partial, "{v:?}");
                assert!(sees_from_end(v, w, &p, &goal), "{v:?}");
                // The eyes reach 4.5 blocks: the near face (x = 8) from feet at x = 3.5.
                assert_eq!(end(&p)[0], 4, "{v:?}: {p:?}");
            },
        );
    }

    #[test]
    fn reach_goes_round_a_wall_for_the_ray() {
        both(
            |fill, r| {
                floor(fill, r);
                fill([8, 66, 0], [8, 66, 0], r.obsidian);
                fill([6, 64, -9], [6, 72, 9], r.obsidian);
            },
            |v, w| {
                let goal = Goal::reach([8, 66, 0]);
                // Within reach right behind the wall, but the wall hides the block there.
                assert!(goal.is_reached([5, 64, 0]));
                let p = plan(v, w, &goal).unwrap();
                assert!(!p.partial, "{v:?}");
                assert!(sees_from_end(v, w, &p, &goal), "{v:?}");
                assert!(end(&p)[0] > 6, "{v:?}: round the wall: {p:?}");
            },
        );
    }

    #[test]
    fn hidden_and_empty_goals_answer_at_once() {
        both(
            |fill, r| {
                floor(fill, r);
                fill([7, 64, -1], [9, 65, 1], r.obsidian);
            },
            |v, w| {
                let pf = Pathfinder::new(Config::default());
                for goal in [Goal::reach([8, 64, 0]), Goal::AnyOf(vec![])] {
                    let mut s = pf.search(v, [0, 64, 0], goal.clone(), Default::default());
                    let r = s.step(w, crate::Budget::nodes(1));
                    assert_eq!(r, Some(Err(PlanError::NoPath)), "{v:?} {goal:?}");
                    assert_eq!(s.expanded(), 0);
                }
            },
        );
    }

    #[test]
    fn away_all_of_custom() {
        #[derive(Debug)]
        struct Plane;
        impl CustomGoal for Plane {
            fn is_reached(&self, p: [i32; 3]) -> bool {
                p[0] + p[2] == 10
            }
            fn estimate(&self, p: [i32; 3]) -> f64 {
                f64::from((10 - p[0] - p[2]).abs()) / std::f64::consts::SQRT_2
            }
        }
        both(floor, |v, w| {
            let away = Goal::Away {
                from: vec![[0, 64, 0], [-1, 64, 2]],
                distance: 6.0,
            };
            let p = plan(v, w, &away).unwrap();
            assert!(!p.partial && away.is_reached(end(&p)), "{v:?}");
            let d = super::away(&[[0, 64, 0], [-1, 64, 2]], end(&p));
            assert!(d < 7.5, "{v:?}: the nearest place far enough: {p:?}");
            let all = Goal::AllOf(vec![
                Goal::Near {
                    pos: [6, 64, 0],
                    radius: 2.0,
                },
                Goal::Xz { x: 6, z: 2 },
            ]);
            let p = plan(v, w, &all).unwrap();
            assert_eq!(end(&p), [6, 64, 2], "{v:?}");
            let custom = Goal::Custom(Arc::new(Plane));
            let p = plan(v, w, &custom).unwrap();
            assert!(!p.partial && custom.is_reached(end(&p)), "{v:?}");
            assert_eq!(custom, custom.clone());
        });
    }

    /// The follower walks to a block's reach and stops in sight of it, and runs away.
    #[cfg(feature = "client")]
    fn follow<P: crate::physics::Physics, W: BlockSource>(w: &W, goal: Goal) {
        use crate::follower::sim_io::drive;
        use crate::{FollowConfig, Follower};
        let f = Follower::new(Pathfinder::new(Config::default()), FollowConfig::default());
        let d = drive::<P, W>(w, [0.5, 64.0, 0.5], f, goal.clone(), 600);
        assert_eq!(d.status, crate::FollowStatus::Arrived, "{goal:?}");
        let p = Pathfinder::start_block(d.end);
        assert!(
            goal.reached_at(p, d.end, crate::sight::EYE_HEIGHT, P::VERSION, w),
            "{goal:?} at {:?}",
            d.end
        );
    }

    #[cfg(feature = "client")]
    #[test]
    fn follower_reaches_and_runs_away() {
        use crate::constraints::tests::{R18, r264};
        let course = |fill: &mut dyn FnMut([i32; 3], [i32; 3], u16), r: Raws| {
            floor(fill, r);
            fill([8, 66, 0], [8, 66, 0], r.obsidian);
            fill([6, 64, -9], [6, 72, 9], r.obsidian);
        };
        let goals = [
            Goal::reach([8, 66, 0]),
            Goal::Away {
                from: vec![[0, 64, 0]],
                distance: 5.0,
            },
        ];
        let mut w = ghast_physics::v1_8::memory_world();
        w.load_chunks(-2, -2, 2, 2);
        course(&mut |a, b, r| w.fill_raw(a, b, r), R18);
        let mut m = ghast_physics::modern::memory_world_26_4();
        m.load_chunks(-2, -2, 2, 2);
        course(&mut |a, b, r| m.fill_raw(a, b, r), r264());
        for g in goals {
            follow::<crate::physics::P18, _>(&w, g.clone());
            follow::<crate::physics::P264, _>(&m, g);
        }
    }
}
