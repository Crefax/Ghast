//! The section builder of the 1.8.9, 1.12.2 and 1.16.5 worlds: raw block states or wire palette
//! indices in, a [`Section`] at the smallest width that holds its distinct states out.
//!
//! Raw states are `u16` values (1.8 and 1.12: `id << 4 | meta`, 1.16.5: global palette id),
//! already mapped the way vanilla reads them (unknown values are air), so a lookup never needs
//! to validate anything. All-air sections are not built at all: the column keeps `None`, which
//! is what vanilla does for sections the server did not send.

use crate::paletted::{self, Section};

pub use crate::paletted::block_index;

/// Number of blocks in a section.
pub const SECTION_VOLUME: usize = paletted::VOLUME;

/// A built section and its number of blocks that are not raw state 0 (never 0: an all-air
/// section is `None`).
pub(crate) type Counted = (Section, u16);

/// Builds sections from decoded raw states (shared by every chunk format).
///
/// The builder keeps a reusable scratch table so decoding allocates only the section itself.
#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
    allow(dead_code)
)]
pub(crate) struct SectionBuilder {
    /// `state -> palette index + 1` (0 = not in the palette yet), sized for the largest state
    /// space handed to [`SectionBuilder::push_states`].
    lookup: Vec<u16>,
}

#[cfg_attr(
    not(any(feature = "v1_8", feature = "v1_12", feature = "v1_16_5")),
    allow(dead_code)
)]
impl SectionBuilder {
    pub(crate) fn new(state_space: usize) -> Self {
        SectionBuilder {
            lookup: vec![0; state_space],
        }
    }

    /// Builds a section from 4096 raw states (already mapped the way vanilla reads them;
    /// values outside the state space are treated as air).
    pub(crate) fn build(&mut self, states: &[u16; SECTION_VOLUME]) -> Option<Counted> {
        if states.iter().fold(0, |a, &s| a | s) == 0 {
            return None;
        }
        let space = self.lookup.len();
        let mut idx = [0u8; SECTION_VOLUME];
        let mut palette = [0u16; 256];
        let mut len = 0usize;
        let mut overflow = false;
        for (dst, &s) in idx.iter_mut().zip(states.iter()) {
            let s = if usize::from(s) < space { s } else { 0 };
            let slot = &mut self.lookup[usize::from(s)];
            if *slot == 0 {
                if len == 256 {
                    overflow = true;
                    break;
                }
                palette[len] = s;
                len += 1;
                *slot = len as u16;
            }
            *dst = (*slot - 1) as u8;
        }
        self.reset(&palette[..len]);
        if overflow {
            let mut d = Box::new(*states);
            let mut non_air = 0u16;
            for s in d.iter_mut() {
                if usize::from(*s) >= space {
                    *s = 0;
                }
                non_air += u16::from(*s != 0);
            }
            return Some((Section::Direct(d), non_air));
        }
        // Counted from the indices: out-of-space values became air.
        let non_air = match palette[..len].iter().position(|&s| s == 0) {
            Some(_) if len == 1 => return None,
            Some(air) => idx.iter().map(|&p| u16::from(p != air as u8)).sum(),
            None => SECTION_VOLUME as u16,
        };
        Some((paletted::build_from_buffer(&palette[..len], &idx), non_air))
    }

    /// Builds a section from 1.16-style packed palette indices: `bits` (`4..=8`) per value in
    /// big-endian words `data` (at least `words_needed(bits, 4096)` words), and `remap` = the
    /// wire palette already mapped to raw states. Indices past the palette read as air.
    #[cfg_attr(not(feature = "v1_16_5"), allow(dead_code))]
    pub(crate) fn build_packed(
        &mut self,
        remap: &[u16],
        bits: u32,
        data: &[u8],
    ) -> Option<Counted> {
        self.build_packed_layout(remap, bits, data, false)
    }

    /// [`SectionBuilder::build_packed`] with the word layout chosen: `spanning` = the 1.9 – 1.15
    /// layout where values may span two words.
    #[cfg_attr(not(any(feature = "v1_12", feature = "v1_16_5")), allow(dead_code))]
    pub(crate) fn build_packed_layout(
        &mut self,
        remap: &[u16],
        bits: u32,
        data: &[u8],
        spanning: bool,
    ) -> Option<Counted> {
        debug_assert!((4..=8).contains(&bits));
        if bits == 4
            && let Some(decided) = self.build_nibbles(remap, data)
        {
            return decided;
        }
        let reachable = 1usize << bits;
        // Deduplicate the reachable palette entries (plus air for indices past the palette).
        let mut palette = [0u16; 256];
        let mut len = 0usize;
        let mut to_palette = [0u8; 256];
        let space = self.lookup.len();
        for (w, slot_out) in to_palette.iter_mut().enumerate().take(reachable) {
            let s = remap.get(w).copied().unwrap_or(0);
            let s = if usize::from(s) < space { s } else { 0 };
            let slot = &mut self.lookup[usize::from(s)];
            if *slot == 0 {
                palette[len] = s;
                len += 1;
                *slot = len as u16;
            }
            *slot_out = (*slot - 1) as u8;
            if w >= remap.len() {
                // Every further index maps to air too.
                let air = *slot_out;
                to_palette[w..reachable].fill(air);
                break;
            }
        }
        self.reset(&palette[..len]);

        let mut idx = [0u8; SECTION_VOLUME];
        let mut hist = [0u16; 256];
        let mut put = |i: usize, v: u32| {
            let p = to_palette[(v & 255) as usize];
            idx[i] = p;
            hist[usize::from(p)] += 1;
        };
        if spanning {
            crate::packed::unpack_spanning_be(bits, data, SECTION_VOLUME, &mut put);
        } else {
            crate::packed::unpack_be(bits, data, SECTION_VOLUME, &mut put);
        }
        // Keep only used palette entries.
        let mut remap2 = [0u8; 256];
        let mut n = 0usize;
        let mut non_air = 0u16;
        for p in 0..len {
            if hist[p] != 0 {
                remap2[p] = n as u8;
                palette[n] = palette[p];
                if palette[p] != 0 {
                    non_air += hist[p];
                }
                n += 1;
            }
        }
        if non_air == 0 {
            return None;
        }
        if n != len {
            for p in &mut idx {
                *p = remap2[usize::from(*p)];
            }
        }
        Some((paletted::build_from_buffer(&palette[..n], &idx), non_air))
    }

    /// [`SectionBuilder::build_packed_layout`] for 4 bits per value, where both layouts are the
    /// same and are the packing we keep: with 5 to 16 distinct states in use the words are
    /// copied, renumbered when the wire palette has unused or repeated entries. `None`: 2 to 4
    /// distinct states, not decided here.
    #[cfg_attr(not(any(feature = "v1_12", feature = "v1_16_5")), allow(dead_code))]
    fn build_nibbles(&self, remap: &[u16], data: &[u8]) -> Option<Option<Counted>> {
        let words = || {
            let words = data.as_chunks::<8>().0.iter().take(SECTION_VOLUME / 16);
            words.map(|b| u64::from_be_bytes(*b))
        };
        // Blocks per wire value, counted two values at a time.
        let mut pairs = [0u16; 256];
        for w in words() {
            for b in w.to_ne_bytes() {
                pairs[usize::from(b)] += 1;
            }
        }
        let mut count = [0u16; 16];
        for (b, &n) in pairs.iter().enumerate() {
            count[b & 15] += n;
            count[b >> 4] += n;
        }
        // The states in use, each once, and the wire values' places among them.
        let mut palette = [0u16; 16];
        let mut len = 0usize;
        let mut place = [0u8; 16];
        let mut non_air = 0u16;
        let mut same = true;
        for (v, &n) in count.iter().enumerate() {
            if n == 0 {
                continue;
            }
            let s = remap.get(v).copied().unwrap_or(0);
            let s = if usize::from(s) < self.lookup.len() {
                s
            } else {
                0
            };
            if s != 0 {
                non_air += n;
            }
            let p = match palette[..len].iter().position(|&q| q == s) {
                Some(p) => p,
                None => {
                    palette[len] = s;
                    len += 1;
                    len - 1
                }
            };
            place[v] = p as u8;
            same &= p == v;
        }
        if non_air == 0 {
            return Some(None);
        }
        let palette = &palette[..len];
        let section = match len {
            1 => Section::Uniform(palette[0]),
            2..=4 => return None,
            _ if same => Section::Bits4(paletted::Packed::from_words(words(), palette)),
            _ => {
                let pair: [u8; 256] = std::array::from_fn(|b| place[b & 15] | place[b >> 4] << 4);
                let words = words()
                    .map(|w| u64::from_ne_bytes(w.to_ne_bytes().map(|b| pair[usize::from(b)])));
                Section::Bits4(paletted::Packed::from_words(words, palette))
            }
        };
        Some(Some((section, non_air)))
    }

    fn reset(&mut self, palette: &[u16]) {
        for &s in palette {
            self.lookup[usize::from(s)] = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_eq(s: &Option<Counted>, expect: &[u16]) {
        for (i, &e) in expect.iter().enumerate() {
            let got = s.as_ref().map_or(0, |(s, _)| s.get(i));
            assert_eq!(got, e, "index {i}");
        }
        let non_air = expect.iter().filter(|&&v| v != 0).count();
        assert_eq!(s.as_ref().map_or(0, |(_, n)| usize::from(*n)), non_air);
    }

    #[test]
    fn build_variants() {
        let mut b = SectionBuilder::new(4096);
        assert!(b.build(&[0; 4096]).is_none());
        assert!(matches!(
            b.build(&[16; 4096]),
            Some((Section::Uniform(16), 4096))
        ));
        for (distinct, bits) in [
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 4),
            (7, 4),
            (16, 4),
            (17, 8),
            (256, 8),
            (257, 16),
            (300, 16),
        ] {
            // with air among the states and without
            for first in [0, 1] {
                let v: Vec<u16> = (0..4096).map(|i| (i % distinct) as u16 + first).collect();
                let s = b.build(v.as_slice().try_into().unwrap());
                assert_eq!(s.as_ref().unwrap().0.bits(), bits, "{distinct} states");
                check_eq(&s, &v);
            }
        }
        // Scratch table is clean afterwards.
        assert!(b.lookup.iter().all(|&x| x == 0));
    }

    /// Values outside the state space are air, in the count and the width too.
    #[test]
    fn out_of_space_states_are_air() {
        let mut b = SectionBuilder::new(1000);
        assert!(b.build(&[1000; 4096]).is_none());
        for distinct in [2u32, 5, 40, 400] {
            let v: Vec<u16> = (0..4096)
                .map(|i| {
                    if i % 3 == 0 {
                        1000 + (i % 700) as u16
                    } else {
                        (i % distinct) as u16
                    }
                })
                .collect();
            let s = b.build(v.as_slice().try_into().unwrap());
            let want: Vec<u16> = v.iter().map(|&s| if s < 1000 { s } else { 0 }).collect();
            check_eq(&s, &want);
        }
        assert!(b.lookup.iter().all(|&x| x == 0));
    }
}
