//! The lid of a shulker box block, as the client's block entity animates it (1.12 on): the
//! version-independent part (the animation, the box the block collides with, the box it pushes
//! out of).
//!
//! The server's block event (type 1, data = viewer count) starts the lid: a count of 1 opens it,
//! 0 closes it, other counts change nothing. Every client tick (block entities tick after the
//! entities) the progress moves by `0.1` (in `f32`) towards open or closed; while it moves, the
//! block entity pushes the entities in the lid's way out along the facing by the overlap plus
//! `0.01` (an ordinary entity move: collisions, no sneak edge guard, no piston budget). The final
//! opening step pushes once more, with the progress past 1, before the progress is set to 1.
//! While the lid is not closed the block collides as the block entity's box: the unit cube
//! stretched along the facing by half the progress (`lerp(1, previous, current)` in `f32`).
//! A replaced block or a reloaded chunk gives a new, closed block entity; a box that is already
//! open when its chunk arrives is closed on the client too (the stage is not in the chunk data).

use crate::math::Aabb;

/// A direction id: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.
pub(crate) type Facing = u8;

/// `AnimationStage` (in declaration order: the oracle records the ordinal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Closed = 0,
    Opening = 1,
    Opened = 2,
    Closing = 3,
}

/// The animation state of one shulker box block entity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Anim {
    pub stage: Stage,
    pub progress: f32,
    pub last: f32,
}

impl Anim {
    /// A new block entity: closed.
    pub(crate) const CLOSED: Anim = Anim {
        stage: Stage::Closed,
        progress: 0.0,
        last: 0.0,
    };

    /// Nothing to remember: a new block entity would behave the same.
    #[inline]
    pub(crate) fn at_rest(&self) -> bool {
        self.stage == Stage::Closed && self.progress == 0.0 && self.last == 0.0
    }

    /// `onSyncedBlockEvent(1, count)`.
    pub(crate) fn viewers(&mut self, count: u8) {
        match count {
            0 => self.stage = Stage::Closing,
            1 => self.stage = Stage::Opening,
            _ => {}
        }
    }

    /// The first part of `updateAnimation`. `true`: the opening reached its end; the lid pushes
    /// now, with the progress past 1 (call [`Anim::finish_open`] after that push).
    pub(crate) fn begin_tick(&mut self) -> bool {
        self.last = self.progress;
        match self.stage {
            Stage::Closed => self.progress = 0.0,
            Stage::Opening => {
                self.progress += 0.1;
                if self.progress >= 1.0 {
                    return true;
                }
            }
            Stage::Closing => {
                self.progress -= 0.1;
                if self.progress <= 0.0 {
                    self.stage = Stage::Closed;
                    self.progress = 0.0;
                }
            }
            Stage::Opened => self.progress = 1.0,
        }
        false
    }

    /// The end of an opening (after its push).
    pub(crate) fn finish_open(&mut self) {
        self.stage = Stage::Opened;
        self.progress = 1.0;
    }

    /// `tick`'s push condition after `updateAnimation`.
    #[inline]
    pub(crate) fn moving(&self) -> bool {
        matches!(self.stage, Stage::Opening | Stage::Closing)
    }

    /// One whole tick; returns the number of pushes (tests).
    #[cfg(test)]
    fn tick(&mut self) -> usize {
        let mut n = 0;
        if self.begin_tick() {
            n += 1;
            self.finish_open();
        }
        n + usize::from(self.moving())
    }

    /// `getAnimationProgress(1.0F)`: `MathHelper.lerp` in `f32`.
    #[inline]
    pub(crate) fn shape_progress(&self) -> f32 {
        self.last + 1.0 * (self.progress - self.last)
    }

    /// The block suffocates (the client's push-out probe counts it): only a closed lid.
    #[inline]
    pub(crate) fn suffocates(&self) -> bool {
        self.stage == Stage::Closed
    }
}

/// Block offset of a direction id.
#[inline]
pub(crate) const fn offset(f: Facing) -> [i32; 3] {
    match f {
        0 => [0, -1, 0],
        1 => [0, 1, 0],
        2 => [0, 0, -1],
        3 => [0, 0, 1],
        4 => [-1, 0, 0],
        _ => [1, 0, 0],
    }
}

/// `Box.stretch`: a negative value moves the minimum, a positive one the maximum.
fn stretch(b: &mut Aabb, v: [f64; 3]) {
    if v[0] < 0.0 {
        b.min_x += v[0];
    } else if v[0] > 0.0 {
        b.max_x += v[0];
    }
    if v[1] < 0.0 {
        b.min_y += v[1];
    } else if v[1] > 0.0 {
        b.max_y += v[1];
    }
    if v[2] < 0.0 {
        b.min_z += v[2];
    } else if v[2] > 0.0 {
        b.max_z += v[2];
    }
}

/// `getBoundingBox(facing)` in block space: the unit cube stretched along `facing` by
/// `0.5 * f` (computed in `f32`).
pub(crate) fn bounding_box(f: f32, facing: Facing) -> Aabb {
    let o = offset(facing);
    let mut b = Aabb::new(0.0, 0.0, 0.0, 1.0, 1.0, 1.0);
    stretch(
        &mut b,
        [
            f64::from(0.5f32 * f * o[0] as f32),
            f64::from(0.5f32 * f * o[1] as f32),
            f64::from(0.5f32 * f * o[2] as f32),
        ],
    );
    b
}

/// `getCollisionBox(facing)` at block `pos`: the part of the bounding box outside the cube
/// (`shrink` by the opposite direction's offset), where the lid pushes.
pub(crate) fn push_box(f: f32, facing: Facing, pos: [i32; 3]) -> Aabb {
    let mut b = bounding_box(f, facing);
    // `Box.shrink(x, y, z)` by the opposite offset: a negative value raises the minimum, a
    // positive one lowers the maximum.
    let o = offset(facing ^ 1);
    let v = [f64::from(o[0]), f64::from(o[1]), f64::from(o[2])];
    if v[0] < 0.0 {
        b.min_x -= v[0];
    } else if v[0] > 0.0 {
        b.max_x -= v[0];
    }
    if v[1] < 0.0 {
        b.min_y -= v[1];
    } else if v[1] > 0.0 {
        b.max_y -= v[1];
    }
    if v[2] < 0.0 {
        b.min_z -= v[2];
    } else if v[2] > 0.0 {
        b.max_z -= v[2];
    }
    let (x, y, z) = (f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]));
    Aabb::new(
        b.min_x + x,
        b.min_y + y,
        b.min_z + z,
        b.max_x + x,
        b.max_y + y,
        b.max_z + z,
    )
}

/// The move `pushEntities` gives an entity with box `e` out of push box `b` (lid facing
/// `facing`): the overlap along the facing plus `0.01`, in the facing's direction.
pub(crate) fn push_move(b: &Aabb, facing: Facing, e: &Aabb) -> [f64; 3] {
    let o = offset(facing);
    let positive = facing & 1 == 1;
    let (mut d, mut ee, mut g) = (0.0, 0.0, 0.0);
    match facing >> 1 {
        0 => {
            ee = if positive {
                b.max_y - e.min_y
            } else {
                e.max_y - b.min_y
            } + 0.01;
        }
        1 => {
            g = if positive {
                b.max_z - e.min_z
            } else {
                e.max_z - b.min_z
            } + 0.01;
        }
        _ => {
            d = if positive {
                b.max_x - e.min_x
            } else {
                e.max_x - b.min_x
            } + 0.01;
        }
    }
    [
        d * f64::from(o[0]),
        ee * f64::from(o[1]),
        g * f64::from(o[2]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The opening takes ten ticks and ends with one push past the end; the closing takes ten.
    #[test]
    fn open_and_close_steps() {
        let mut a = Anim::CLOSED;
        a.viewers(1);
        let mut n = 0;
        loop {
            let p = a.tick();
            n += 1;
            assert_eq!(p, 1);
            if a.stage == Stage::Opened {
                break;
            }
        }
        assert_eq!(n, 10);
        a.viewers(0);
        let mut n = 0;
        while a.stage != Stage::Closed {
            a.tick();
            n += 1;
        }
        assert_eq!(n, 10);
        assert_eq!(a.shape_progress(), 0.0);
        a.tick();
        assert!(a.at_rest());
    }
}
