//! Joining paths: which moves are plain enough to walk before the plan is final, and the way
//! from a leg being walked onto a finished path.

use crate::control::{Controller, Progress};
use crate::moves::MoveKind;
use crate::plan::Path;

/// Largest drop of a move walked on an offered part of the way (a step down and a half).
pub(super) const OFFER_DROP: f64 = 1.5;

/// Whether the move from `a` into `b` is one the follower walks before the search has decided
/// on it: a walk, a diagonal, a step up, a swim or a small drop, with nothing to dig, place or
/// open (the player can turn back from it if the finished path goes another way).
pub(super) fn plain_move(a: &crate::Step, b: &crate::Step) -> bool {
    b.dig.is_empty()
        && b.place.is_none()
        && match b.kind {
            MoveKind::Walk | MoveKind::Diagonal | MoveKind::Ascend | MoveKind::Swim => true,
            MoveKind::Descend => a.feet_y - b.feet_y <= OFFER_DROP + 1e-9,
            _ => false,
        }
}

/// Whether the move out of step `k` of `path` (if any) is a [`plain_move`].
pub(super) fn plain_from(path: &Path, k: usize) -> bool {
    match (path.steps.get(k), path.steps.get(k + 1)) {
        (Some(a), Some(b)) => plain_move(a, b),
        _ => true,
    }
}

/// The same node of the planner's graph.
pub(super) fn same_node(a: &crate::Step, b: &crate::Step) -> bool {
    a.pos == b.pos && a.node == b.node && (a.feet_y - b.feet_y).abs() < 1e-6
}

/// Whether the player is under way from the step `c` reached to the next one.
pub(super) fn under_way(c: &Controller) -> bool {
    c.progress() == Progress::Moving && c.reached() + 1 < c.path().steps.len()
}

/// The way from step `reached` of `leg` onto `path`: the leg's steps up to the first one (from
/// `reached` on) that `path` passes, then `path` on from there. `None` when `path` passes none
/// of them (it goes another way). With `moving` (the player is under way to the next step)
/// the way may leave the leg at the step reached only where `path` goes on to that next step
/// too (a turn there would start behind the player). The first step becomes the start.
pub(super) fn splice(leg: &Path, reached: usize, path: &Path, moving: bool) -> Option<Path> {
    let (k, j) = leg
        .steps
        .iter()
        .enumerate()
        .skip(reached)
        .find_map(|(k, s)| {
            let j = path.steps.iter().rposition(|p| same_node(p, s))?;
            let behind = moving
                && k == reached
                && !matches!(
                    (path.steps.get(j + 1), leg.steps.get(k + 1)),
                    (Some(a), Some(b)) if same_node(a, b)
                );
            (!behind).then_some((k, j))
        })?;
    let mut steps = leg.steps[reached..=k].to_vec();
    steps.extend_from_slice(&path.steps[j + 1..]);
    let s0 = &mut steps[0];
    s0.kind = MoveKind::Start;
    s0.dig.clear();
    s0.place = None;
    Some(Path {
        steps,
        cost: path.cost,
        partial: path.partial,
        expanded: path.expanded,
        version: path.version,
    })
}
