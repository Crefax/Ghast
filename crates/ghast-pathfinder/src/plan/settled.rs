//! Ending a search whose answer cannot change any more.
//!
//! A goal nobody can get to (in the air, inside stone, on a pillar, in a closed room) is found
//! out only once every place that can be reached has been expanded: all the loaded terrain. The
//! answer is known much earlier: the way to the reachable node closest to the goal ([`best`]).
//! It is final once no node closer to the goal, or as close, can turn up. [`settled`] proves
//! that from the few cells that lie so close: each is a node expanded already, or can never
//! hold one. The search then ends with the result it would have had in the end, step for step
//! (an expanded node keeps its way from the start).
//!
//! What can never hold a node: a cell nobody can stand, swim or climb in, and one that no move
//! leads to from outside a set of such places ([`within_moves`]) that the search has not
//! entered.
//!
//! [`best`]: SearchState::best

use super::*;

/// When and how thoroughly [`settled`] looks.
#[derive(Clone, Copy, Debug)]
pub(super) struct Looks {
    /// Nodes expanded before the first look; each next one comes at twice as many.
    pub(super) first: usize,
    /// Cells a look may read per node expanded so far (of the plain air round a goal in the air
    /// [`AIR_CELLS`] times as many): a look costs a small part of the search up to it.
    pub(super) cells: usize,
}

impl Default for Looks {
    fn default() -> Looks {
        Looks {
            first: 2048,
            cells: 1,
        }
    }
}

/// Most cells of a look (one look falls into one slice of a search).
const MOST_CELLS: usize = 1 << 14;
/// See [`Looks::cells`].
const AIR_CELLS: usize = 16;
/// Cells read per place that is found closed off, and most such places: round a goal that can be
/// reached there are soon more, and the look ends.
const CELLS_PER_PLACE: usize = 64;
const MOST_PLACES: usize = 64;

/// A set of cells round a goal (the sources of neighbouring places are mostly the same cells).
struct Seen {
    /// The lowest corner of the box it covers.
    min: [i32; 3],
    bits: Vec<u64>,
}

impl Seen {
    /// Blocks covered along x, y and z.
    const SIZE: [i32; 3] = [64, 128, 64];

    fn round(c: [i32; 3]) -> Seen {
        Seen {
            min: [c[0] - 32, c[1] - 32, c[2] - 32],
            bits: vec![0; (Self::SIZE.iter().product::<i32>() / 64) as usize],
        }
    }

    /// Adds `c`: whether it was in the set. (Outside the box: never.)
    fn again(&mut self, c: [i32; 3]) -> bool {
        let [x, y, z] = [0, 1, 2].map(|i| c[i] - self.min[i]);
        let [nx, ny, nz] = Self::SIZE;
        if !((0..nx).contains(&x) && (0..ny).contains(&y) && (0..nz).contains(&z)) {
            return false;
        }
        let word = &mut self.bits[(y * nz + z) as usize];
        let bit = 1u64 << x;
        let was = *word & bit != 0;
        *word |= bit;
        was
    }
}

/// The cells looked at.
struct Look<'a, 'w, S: ?Sized> {
    g: &'a mut Grid<'w, S>,
    cfg: &'a Config,
    index: &'a mut NodeIndex,
    recs: &'a Recs,
    /// The cells taken in already.
    seen: Seen,
    /// Cells left to read, and cells of plain air left to pass over.
    cells: usize,
    air: usize,
    /// Most places in `apart`.
    most: usize,
    /// Places a player could be in that the search has not found: closed off, if the moves that
    /// may lead to them all start in such places too.
    apart: HashSet<[i32; 3]>,
    /// Those of them whose sources are still to be looked at.
    queue: Vec<[i32; 3]>,
}

impl<S: BlockSource + ?Sized> Look<'_, '_, S> {
    /// Takes in cell `c`: an expanded node, no place for one, or a place `apart`. `None`: not
    /// settled (a node still to be expanded, unloaded terrain, too much to look at).
    fn cell(&mut self, c: [i32; 3]) -> Option<()> {
        if self.seen.again(c) {
            return Some(());
        }
        self.cells = self.cells.checked_sub(1)?;
        if let Some(i) = self.index.get(c) {
            return self.recs[i as usize].closed.then_some(());
        }
        let [x, y, z] = c;
        let (lo, hi) = self.g.y_range();
        if y <= lo || y >= hi - 1 {
            return Some(());
        }
        if self.g.unknown(x, y, z) {
            return None;
        }
        // Moves lead to places to be in, and through what a click opens ([`open_block`]).
        let place = spot(self.g, x, y, z).is_some()
            || self.g.class(x, y, z).has(flag::OPENABLE)
            || self.g.class(x, y + 1, z).has(flag::OPENABLE);
        if place && self.apart.insert(c) {
            if self.apart.len() > self.most {
                return None;
            }
            self.queue.push(c);
        }
        Some(())
    }

    /// Looks at every cell a move to a place `apart` may start from, until there are no more.
    fn sources(&mut self) -> Option<()> {
        let deepest = deepest_move(self.cfg);
        while let Some([x, y, z]) = self.queue.pop() {
            // (The nearest first: where the goal can be reached, or nearly, that ends it soon.)
            for r in 0..=jump::REACH {
                for dx in -r..=r {
                    let edge = dx.abs() == r;
                    let mut dz = -r;
                    while dz <= r {
                        for dy in [0, 1, -1, 2] {
                            self.cell([x + dx, y + dy, z + dz])?;
                        }
                        dz += if edge { 1 } else { 2 * r };
                    }
                }
            }
            for (dx, dz) in CARDINALS {
                for dy in 3..=deepest {
                    self.cell([x + dx, y + dy, z + dz])?;
                }
            }
        }
        Some(())
    }

    /// Looks at every cell round the centre of `part` (a goal round one place, `goal` or one of
    /// its alternatives) that is no further from `goal` than `best` (estimate, then blocks
    /// left), and at every one that may satisfy it.
    fn round(
        &mut self,
        part: &Goal,
        goal: &Goal,
        heur: &Heuristic,
        best: (f64, f64),
    ) -> Option<()> {
        let (c, _) = part.place()?;
        // The goal itself: most often it can be reached, and this ends here.
        self.cell(c)?;
        self.sources()?;
        // The estimate grows with the distance along each axis, so the cells wanted lie in the
        // columns whose estimate at the centre's height is low enough, no higher and no lower
        // than those of the centre's own column.
        let near = |dx: i32, dy: i32, dz: i32| {
            part.estimate([c[0] + dx, c[1] + dy, c[2] + dz], heur) <= best.0
        };
        let extent = |f: &dyn Fn(i32) -> bool| (1..=256).find(|&d| !f(d)).map(|d| d - 1);
        let up = extent(&|d| near(0, d, 0))?;
        let down = extent(&|d| near(0, -d, 0))?;
        let side = extent(&|d| near(d, 0, 0))?;
        let (lo, hi) = self.g.y_range();
        let (y0, y1) = ((c[1] - down).max(lo + 1), (c[1] + up).min(hi - 2));
        if y0 > y1 {
            return Some(());
        }
        let tall = (y1 - y0 + 1) as usize;
        for dx in 0..=side {
            for dz in 0..=side {
                if !near(dx, 0, dz) {
                    break;
                }
                for (sx, sz) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
                    if (dx == 0 && sx < 0) || (dz == 0 && sz < 0) {
                        continue;
                    }
                    self.air = self.air.checked_sub(tall)?;
                    let (x, z) = (c[0] + dx * sx, c[2] + dz * sz);
                    let mut below = self.g.index(x, y0 - 1, z);
                    let mut here = self.g.index(x, y0, z);
                    for y in y0..=y1 {
                        let above = self.g.index(x, y + 1, z);
                        let nothing = [below, here, above] == [Grid::<S>::AIR; 3];
                        (below, here) = (here, above);
                        if nothing {
                            // In the air (and nothing to open): no place for a player.
                            continue;
                        }
                        let p = [x, y, z];
                        let h = goal.estimate(p, heur);
                        if h == 0.0 || h < best.0 || (h == best.0 && goal.blocks_left(p) <= best.1)
                        {
                            self.cell(p)?;
                            self.sources()?;
                        }
                    }
                }
            }
        }
        Some(())
    }
}

/// The goals round one place each that `goal` is satisfied by any of; `None` for goals of
/// another kind (a column, a height, away from something, several at once, the caller's own).
fn parts(goal: &Goal, out: &mut Vec<Goal>) -> Option<()> {
    match goal {
        Goal::Block(_) | Goal::Near { .. } | Goal::Reach { .. } => out.push(goal.clone()),
        Goal::GetToBlock(b) => out.extend(crate::goal::beside(*b).map(Goal::Block)),
        Goal::AnyOf(gs) => {
            for g in gs {
                parts(g, out)?;
            }
        }
        _ => return None,
    }
    Some(())
}

/// Whether the search is as good as over: the goal cannot be reached, and the node closest to
/// it, already expanded, stays the closest. For a search without digging, placing and
/// constraints. `false`: not sure.
#[cold]
#[inline(never)]
pub(super) fn settled<S: BlockSource + ?Sized>(
    g: &mut Grid<'_, S>,
    cfg: &Config,
    (goal, heur): (&Goal, &Heuristic),
    looks: Looks,
    st: &mut SearchState,
) -> bool {
    // (A goal reached swimming can be reached; in the hazard the search started in, places are
    // open that are none later.)
    if st.wet_end.is_some() || !st.escape.is_empty() {
        return false;
    }
    let b = &st.recs[st.best as usize];
    let mut goals = Vec::new();
    if !b.closed || parts(goal, &mut goals).is_none() {
        return false;
    }
    let Some((centre, _)) = goals.first().and_then(Goal::place) else {
        return false;
    };
    // (Far outside any world the cells round it have no `i32` coordinates.)
    let far = |(p, _): ([i32; 3], f64)| p.iter().any(|c| c.unsigned_abs() > 1 << 30);
    if goals.iter().filter_map(|g| g.place()).any(far) {
        return false;
    }
    let best = (b.h, goal.blocks_left(b.pos));
    let cells = (st.expanded * looks.cells).min(MOST_CELLS);
    let mut look = Look {
        g,
        cfg,
        index: &mut st.index,
        recs: &st.recs,
        seen: Seen::round(centre),
        cells,
        air: cells * AIR_CELLS,
        most: (cells / CELLS_PER_PLACE).min(MOST_PLACES),
        apart: HashSet::new(),
        queue: Vec::new(),
    };
    goals
        .iter()
        .all(|part| look.round(part, goal, heur, best).is_some())
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
#[path = "settled_tests.rs"]
mod tests;
