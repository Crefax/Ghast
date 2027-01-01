//! Small helpers shared by the per-version worlds (each one is the same code in every version
//! that uses it).

#[cfg(any(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
use crate::Applied;

/// [`Applied::Changed`] when `b`, else [`Applied::Ignored`].
#[cfg(any(
    feature = "v1_8",
    feature = "v1_12",
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[inline]
pub(crate) fn changed(b: bool) -> Applied {
    if b {
        Applied::Changed
    } else {
        Applied::Ignored
    }
}

/// Bytes of one light array per section (1.8 and 1.12 send light inside the chunk packet).
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) const LIGHT_BYTES: usize = 2048;

/// Same block id, any meta (1.8 and 1.12): the condition under which vanilla keeps a block
/// entity across a block change.
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) fn same_block_id(a: u16, b: u16) -> bool {
    a >> 4 == b >> 4
}

/// Copies one light array out of a chunk packet (`s` is exactly [`LIGHT_BYTES`] long).
#[cfg(any(feature = "v1_8", feature = "v1_12"))]
pub(crate) fn nibbles(s: &[u8]) -> Box<[u8; LIGHT_BYTES]> {
    let mut b = Box::new([0u8; LIGHT_BYTES]);
    b.copy_from_slice(s);
    b
}

/// A wire block-state id as a raw state, with ids outside `0..STATE_COUNT` as air (the
/// flattened versions, where the raw state is the global id).
#[cfg(any(
    feature = "v1_16_5",
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
#[inline]
pub(crate) fn raw_state_or_air<const STATE_COUNT: usize>(v: i64) -> u16 {
    u16::try_from(v)
        .ok()
        .filter(|&r| usize::from(r) < STATE_COUNT)
        .unwrap_or(0)
}

/// The border that the physics' collision reads (1.8, 1.12 and 1.16.5: the current size).
#[cfg(all(
    feature = "physics",
    any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")
))]
pub(crate) fn physics_border(b: &crate::Border) -> ghast_physics::WorldBorder {
    let (center_x, center_z) = b.center();
    ghast_physics::WorldBorder {
        center_x,
        center_z,
        size: b.size(),
    }
    .within(b.portal_boundary)
}

/// Minimal cursor over section data.
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub(crate) struct Cursor<'a> {
    pub(crate) buf: &'a [u8],
}

#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
impl<'a> Cursor<'a> {
    #[inline]
    pub(crate) fn u8(&mut self) -> Option<u8> {
        let (&b, rest) = self.buf.split_first()?;
        self.buf = rest;
        Some(b)
    }

    #[inline]
    pub(crate) fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.buf.len() < n {
            return None;
        }
        let (a, b) = self.buf.split_at(n);
        self.buf = b;
        Some(a)
    }

    #[inline]
    pub(crate) fn varint(&mut self) -> Option<i32> {
        let mut v: u32 = 0;
        for i in 0..5 {
            let b = self.u8()?;
            v |= u32::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                return Some(v as i32);
            }
        }
        None
    }
}

/// How a version writes the block container of a section (1.9 – 1.17: bits per block, palette,
/// long array).
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub(crate) struct ContainerLayout {
    /// Bits per block of the global palette.
    pub(crate) global_bits: u32,
    /// The global palette comes with a (meaningless) length too.
    pub(crate) global_len: bool,
    /// Longs for so many values of so many bits.
    pub(crate) longs: fn(u32, usize) -> usize,
}

/// Length of the block container at the start of `buf` when it is worth looking up in a
/// [`crate::SharedChunks`] store: `None` when it is malformed (the decoder then reports the
/// error) and when every block is seen to have the same value (nothing on the heap).
#[cfg(any(feature = "v1_12", feature = "v1_16_5"))]
pub(crate) fn shareable_len(buf: &[u8], layout: &ContainerLayout) -> Option<usize> {
    let mut c = Cursor { buf };
    let bits = match c.u8()? as i8 {
        i8::MIN..=4 => 4,
        sent @ 5..=8 => sent as u32,
        _ => layout.global_bits,
    };
    if bits <= 8 {
        let len = usize::try_from(c.varint()?).ok()?;
        if (bits == 4 && len > 16) || len > c.buf.len() {
            return None;
        }
        for _ in 0..len {
            c.varint()?;
        }
    } else if layout.global_len {
        c.varint()?;
    }
    let need = (layout.longs)(bits, crate::section::SECTION_VOLUME);
    if usize::try_from(c.varint()?).ok()? != need {
        return None;
    }
    let data = c.take(need * 8)?;
    let first = data[0];
    let one_value = first == 0 || bits == 8 || (bits == 4 && first >> 4 == first & 15);
    if one_value && data[1..] == data[..data.len() - 1] {
        return None;
    }
    Some(buf.len() - c.buf.len())
}
