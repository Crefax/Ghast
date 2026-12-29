//! The blocks of a path the follower watches for changes.

#[cfg(doc)]
use super::Follower;
use crate::Version;
use crate::class::{Table, table};
use crate::control::Controller;
use crate::moves::MoveKind;
use crate::world::BlockSource;

/// [`Leg::watch`](super::state::Leg::watch) entry of an unloaded block.
pub(super) const NO_BLOCK: u16 = u16::MAX;

/// Blocks watched per step at most ([`watched`]).
/// (A diagonal gap jump's modes sweep up to 24 cells at feet and head height.)
pub(super) const WATCH_CELLS: usize = 32;

/// Most blocks of a drop's column watched above the landing's head.
const WATCH_DROP: i32 = 4;

/// The blocks the move from `prev` into `s` needs as they were planned: the floor, feet and
/// head blocks of `s`, and by kind the side columns of a diagonal, the room above the head
/// at the take-off of a jump-up or a gap jump, the column a drop falls through and the cells
/// a gap jump flies over (of a diagonal one, those its measured modes sweep at the take-off's
/// feet and head height first). Returns them and how many there are.
pub(super) fn watched(
    version: Version,
    prev: Option<&crate::Step>,
    s: &crate::Step,
) -> ([[i32; 3]; WATCH_CELLS], usize) {
    let [x, y, z] = s.pos;
    let mut out = [[x, y, z]; WATCH_CELLS];
    out[0] = [x, y - 1, z];
    out[2] = [x, y + 1, z];
    let mut n = 3;
    let mut push = |p: [i32; 3]| {
        if n < WATCH_CELLS && !out[..n].contains(&p) {
            out[n] = p;
            n += 1;
        }
    };
    let Some(prev) = prev else {
        return (out, n);
    };
    let a = prev.pos;
    match s.kind {
        MoveKind::Diagonal => {
            for (sx, sz) in [(a[0], z), (x, a[2])] {
                push([sx, y, sz]);
                push([sx, y + 1, sz]);
            }
        }
        MoveKind::Ascend => push([a[0], a[1] + 2, a[2]]),
        MoveKind::Descend => {
            for cy in (y + 2..=a[1] + 1).take(WATCH_DROP as usize) {
                push([x, cy, z]);
            }
        }
        MoveKind::Parkour { gap } => {
            push([a[0], a[1] + 2, a[2]]);
            match crate::jump::Frame::of((x - a[0], z - a[2])) {
                Some((frame, along, side)) if side != 0 => {
                    // A diagonal jump: the cells its modes sweep (relative to the start
                    // block), at the take-off's feet and head height first, then the rest
                    // while there is room.
                    let key = crate::jump::Key {
                        gap,
                        dy: (s.feet_y - prev.feet_y).round() as i8,
                        run: u8::try_from(along - i32::from(gap) - 1).unwrap_or(0),
                        side: u8::try_from(side).unwrap_or(0),
                    };
                    let modes = crate::jump::Jumps::of(version).modes(key);
                    for low in [true, false] {
                        for c in modes.iter().flat_map(|m| m.cells) {
                            if c.speed || (0..=1).contains(&c.up) != low {
                                continue;
                            }
                            push(frame.at(a, c.along, c.side, c.up));
                        }
                    }
                }
                _ => {
                    let (dx, dz) = ((x - a[0]).signum(), (z - a[2]).signum());
                    for i in 1..=i32::from(gap) {
                        let (cx, cz) = (a[0] + dx * i, a[2] + dz * i);
                        push([cx, a[1], cz]);
                        push([cx, a[1] + 1, cz]);
                    }
                }
            }
        }
        _ => {}
    }
    (out, n)
}

/// The class index of the block at `p` ([`NO_BLOCK`] when unloaded).
pub(super) fn index_at<W: BlockSource + ?Sized>(t: &Table, w: &W, p: [i32; 3]) -> u16 {
    w.raw_block(p[0], p[1], p[2])
        .map_or(NO_BLOCK, |raw| t.index(raw))
}

/// [`Leg::watch`](super::state::Leg::watch) for the path of `c` in `w` ([`WATCH_CELLS`] entries per step).
pub(super) fn snapshot<W: BlockSource + ?Sized>(c: &Controller, w: &W) -> Vec<u16> {
    let t = table(c.path().version);
    let steps = &c.path().steps;
    let mut v = vec![NO_BLOCK; steps.len() * WATCH_CELLS];
    for (k, s) in steps.iter().enumerate() {
        let (cells, n) = watched(c.path().version, k.checked_sub(1).map(|j| &steps[j]), s);
        for (i, p) in cells[..n].iter().enumerate() {
            v[k * WATCH_CELLS + i] = index_at(t, w, *p);
        }
    }
    v
}
