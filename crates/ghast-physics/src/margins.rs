//! The margin cells of the collision cursor (1.14 on) that can count, remembered for one tick.

use std::cell::Cell;

use crate::world::CACHE_SIDE;

/// Which cells of the per-tick cache cube hold a block that can collide outside its own cell.
///
/// From 1.14 on, vanilla's collision cursor visits a margin of one cell around the box it tests,
/// because a few shapes leave their cube (fences, walls, shulker boxes, moving pistons). A margin
/// cell with any other block is read and then ignored, and the queries of one tick visit nearly
/// the same margin again and again. The memo looks at each cell once per tick; the cursor then
/// goes straight to the cells that can count, in its usual order.
///
/// It lives in the tick's block cache (`TickCache`), so it sees exactly the blocks the tick sees
/// (overlays included) and is gone with the tick; or in the cache many ticks of one unchanging view
/// share (`SharedCache`), which resets it whenever it forgets its blocks. A cursor that leaves the
/// cube is walked without it.
//
// Not exported: a world outside this crate cannot name it, so it cannot answer for the blocks.
#[doc(hidden)]
#[allow(unnameable_types)]
pub struct Margins {
    origin: Cell<[i32; 3]>,
    /// Look at the box round everything seen so far, not only at the cursor's: more cells at once,
    /// but the cursors of many ticks (going their own ways from one place) are soon all inside.
    grow: bool,
    /// A box of cells that are all known, its corners excepted (`lo`, `hi` in the cube; empty at
    /// first).
    seen: Cell<([u8; 3], [u8; 3])>,
    /// Some known cell of the cube is a wide one.
    any: Cell<bool>,
    /// The cells looked at so far: one bit per x, rows by y, then z.
    known: [Cell<u8>; (CACHE_SIDE * CACHE_SIDE) as usize],
    /// The known cells whose block can collide outside its cell.
    wide: [Cell<u8>; (CACHE_SIDE * CACHE_SIDE) as usize],
}

/// The memo a tick's block cache carries: [`Margins`], or nothing where no cursor asks.
pub(crate) trait Memo {
    fn new(origin: [i32; 3]) -> Self;
    fn get(&self) -> Option<&Margins>;
}

/// No memo: the collision of 1.8 and 1.12 visits no margin cells.
#[cfg_attr(not(any(feature = "v1_8", feature = "v1_12")), allow(dead_code))]
pub(crate) struct NoMargins;

impl Memo for NoMargins {
    #[inline(always)]
    fn new(_: [i32; 3]) -> NoMargins {
        NoMargins
    }

    #[inline(always)]
    fn get(&self) -> Option<&Margins> {
        None
    }
}

impl Memo for Margins {
    #[inline(always)]
    fn new(origin: [i32; 3]) -> Margins {
        Margins {
            origin: Cell::new(origin),
            grow: false,
            seen: Cell::new(([u8::MAX; 3], [0; 3])),
            any: Cell::new(false),
            known: [const { Cell::new(0) }; (CACHE_SIDE * CACHE_SIDE) as usize],
            wide: [const { Cell::new(0) }; (CACHE_SIDE * CACHE_SIDE) as usize],
        }
    }

    #[inline(always)]
    fn get(&self) -> Option<&Margins> {
        Some(self)
    }
}

impl Margins {
    /// A memo for many ticks (see [`Margins::grow`]); [`Margins::reset`] before use.
    pub(crate) fn growing() -> Margins {
        Margins {
            grow: true,
            ..<Margins as Memo>::new([0; 3])
        }
    }

    /// Forgets everything, for the cube at `origin`.
    pub(crate) fn reset(&self, origin: [i32; 3]) {
        self.origin.set(origin);
        self.seen.set(([u8::MAX; 3], [0; 3]));
        self.any.set(false);
        for c in self.known.iter().chain(&self.wide) {
            c.set(0);
        }
    }

    /// Looks at the cells `lo..=hi` of a cursor (its margin included) that are not known yet, the
    /// eight corners excepted: no cursor counts those. `ys` limits the rows that are read (the
    /// build height; no block is outside it). `wide` tells whether the block at a position can
    /// collide outside its cell; it must be the same question for the whole tick.
    ///
    /// `None`: the box leaves the cube, nothing is known.
    #[inline]
    pub(crate) fn look(
        &self,
        lo: [i32; 3],
        hi: [i32; 3],
        ys: (i32, i32),
        wide: impl Fn(i32, i32, i32) -> bool,
    ) -> Option<Near<'_>> {
        let o = self.origin.get();
        let l = [0, 1, 2].map(|a| lo[a].wrapping_sub(o[a]) as u32);
        let h = [0, 1, 2].map(|a| hi[a].wrapping_sub(o[a]) as u32);
        // The side is a power of two: every offset is below it when their union is.
        if (l[0] | l[1] | l[2] | h[0] | h[1] | h[2]) >= CACHE_SIDE as u32 {
            #[cfg(test)]
            count_cursor(0);
            return None;
        }
        let (sl, sh) = self.seen.get();
        if !(0..3).all(|a| l[a] >= u32::from(sl[a]) && h[a] <= u32::from(sh[a])) {
            self.fill(l, h, ys, wide);
        }
        #[cfg(test)]
        count_cursor(if self.any.get() { 1 } else { 2 });
        Some(Near {
            margins: self,
            first: (l[1] * CACHE_SIDE as u32 + l[2]) * CACHE_SIDE as u32 + l[0],
            any: self.any.get(),
        })
    }

    // (`grow` is asked here and not in `look`: the plain tick pays for every instruction there.)
    #[inline(never)]
    fn fill(
        &self,
        mut l: [u32; 3],
        mut h: [u32; 3],
        ys: (i32, i32),
        wide: impl Fn(i32, i32, i32) -> bool,
    ) {
        if self.grow {
            let (sl, sh) = self.seen.get();
            for a in 0..3 {
                l[a] = l[a].min(u32::from(sl[a]));
                h[a] = h[a].max(u32::from(sh[a]));
            }
        }
        if l[0] > h[0] || l[1] > h[1] || l[2] > h[2] {
            return;
        }
        let o = self.origin.get();
        let all = (u8::MAX >> (CACHE_SIDE as u32 - 1 - h[0])) & (u8::MAX << l[0]);
        let inner = all & !(1 << l[0]) & !(1 << h[0]);
        for z in l[2]..=h[2] {
            for y in l[1]..=h[1] {
                let wy = o[1].wrapping_add(y as i32);
                if wy < ys.0 || wy > ys.1 {
                    continue;
                }
                let corner = (y == l[1] || y == h[1]) && (z == l[2] || z == h[2]);
                let r = (y * CACHE_SIDE as u32 + z) as usize;
                let mut todo = (if corner { inner } else { all }) & !self.known[r].get();
                self.known[r].set(self.known[r].get() | todo);
                while todo != 0 {
                    let x = todo.trailing_zeros();
                    if wide(o[0].wrapping_add(x as i32), wy, o[2].wrapping_add(z as i32)) {
                        self.wide[r].set(self.wide[r].get() | 1 << x);
                        self.any.set(true);
                    }
                    todo &= todo - 1;
                }
            }
        }
        // Remember one box. A corner of it lies in a smaller box only as that box's corner.
        let (sl, sh) = self.seen.get();
        if (0..3).all(|a| l[a] <= u32::from(sl[a]) && h[a] >= u32::from(sh[a])) {
            self.seen.set((l.map(|v| v as u8), h.map(|v| v as u8)));
        }
    }
}

/// What [`Margins::look`] knows about the cells of one cursor. Offsets are from its low corner and
/// must stay inside it; the cursor's own corners read as not wide.
#[derive(Clone, Copy)]
pub(crate) struct Near<'a> {
    margins: &'a Margins,
    /// The cursor's low corner as a cell number: x, then z, then y.
    first: u32,
    /// `false`: no cell of the cursor holds a wide block, so only the cells inside the margin can
    /// count. `true`: some cell of the cube does.
    pub(crate) any: bool,
}

impl Near<'_> {
    /// The wide cells of the row at the offsets `(dy, dz)`, bit 0 for the cursor's first x.
    #[inline(always)]
    pub(crate) fn row(&self, dy: i32, dz: i32) -> u64 {
        let wide = &self.margins.wide;
        let r = (self.first >> 3) as usize + (dy * CACHE_SIDE + dz) as usize;
        u64::from(wide[r & (wide.len() - 1)].get()) >> (self.first & 7)
    }
}

/// Single cells, for the single-axis sweep of 1.16.5.
#[cfg(feature = "v1_16_5")]
impl Near<'_> {
    /// How far [`Near::wide`]'s argument moves per cell along x, y and z.
    pub(crate) const STRIDE: [i32; 3] = [1, CACHE_SIDE * CACHE_SIDE, CACHE_SIDE];

    /// Whether the cell at an offset (summed over the axes with [`Near::STRIDE`]) is a wide one.
    #[inline(always)]
    pub(crate) fn wide(&self, at: i32) -> bool {
        let wide = &self.margins.wide;
        let i = self.first.wrapping_add(at as u32);
        wide[(i >> 3) as usize & (wide.len() - 1)].get() >> (i & 7) & 1 != 0
    }
}

#[cfg(test)]
thread_local! {
    /// How the cursors of this thread ran: without the memo, among wide blocks, inside the
    /// margin only.
    pub(crate) static CURSORS: Cell<[u32; 3]> = const { Cell::new([0; 3]) };
}

#[cfg(test)]
fn count_cursor(k: usize) {
    CURSORS.with(|c| {
        let mut v = c.get();
        v[k] += 1;
        c.set(v);
    });
}
