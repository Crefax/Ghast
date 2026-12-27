//! Biome storage of a section with one biome per block (26.4 on).

use crate::paletted::{Packed, Section, VOLUME};

/// Words of 2 bits per block.
const WORDS: usize = VOLUME / 32;

/// The biome ids of the 4096 blocks of a section that has 2 to 4 different ones, index
/// `y << 8 | z << 4 | x`: 2 bits per block (1 KB) and the ids. It holds what a [`Section`] holds
/// ([`PackedBiomes::to_section`]); the ids are in place, so that a read costs what a read of a
/// plain array does.
#[derive(Clone)]
pub struct PackedBiomes {
    /// Which of `ids` a block has, 2 bits each, lowest first.
    words: Box<[u64; WORDS]>,
    /// The ids, each once; the first one again in the places of missing ones.
    ids: [u16; 4],
}

/// The bits of `v` with a 0 above each.
fn spread(v: u32) -> u64 {
    let mut v = u64::from(v);
    v = (v | v << 16) & 0x0000_FFFF_0000_FFFF;
    v = (v | v << 8) & 0x00FF_00FF_00FF_00FF;
    v = (v | v << 4) & 0x0F0F_0F0F_0F0F_0F0F;
    v = (v | v << 2) & 0x3333_3333_3333_3333;
    (v | v << 1) & 0x5555_5555_5555_5555
}

impl PackedBiomes {
    /// A copy of a wire container with 1 or 2 bits per value (big-endian longs), whose values
    /// are below `palette.len()`. `None` where a copy will not do: more bits, an id twice in the
    /// palette, the same value for every block.
    pub(crate) fn from_wire(bits: u32, palette: &[u16], data: &[u8]) -> Option<Self> {
        if bits > 2 || (1..palette.len()).any(|k| palette[..k].contains(&palette[k])) {
            return None;
        }
        let from = data.as_chunks::<8>().0.iter();
        let from = from.map(|b| u64::from_be_bytes(*b));
        let mask = (1u64 << bits) - 1;
        let every = (from.clone().next()? & mask) * (u64::MAX / mask);
        if from.clone().all(|w| w == every) {
            return None;
        }
        let mut words = Box::new([0; WORDS]);
        if bits == 2 {
            words.iter_mut().zip(from).for_each(|(d, w)| *d = w);
        } else {
            for ([lo, hi], w) in words.as_chunks_mut::<2>().0.iter_mut().zip(from) {
                *lo = spread(w as u32);
                *hi = spread((w >> 32) as u32);
            }
        }
        Some(Self::new(words, palette))
    }

    fn new(words: Box<[u64; WORDS]>, palette: &[u16]) -> Self {
        let ids = std::array::from_fn(|k| *palette.get(k).unwrap_or(&palette[0]));
        PackedBiomes { words, ids }
    }

    /// From the id of every block; `None` with more than 4 different ones.
    pub(crate) fn from_ids(blocks: &[u16]) -> Option<Self> {
        let mut words = Box::new([0; WORDS]);
        let mut ids = Vec::with_capacity(4);
        for (i, b) in blocks.iter().enumerate() {
            let k = match ids.iter().position(|id| id == b) {
                Some(k) => k,
                None if ids.len() < 4 => {
                    ids.push(*b);
                    ids.len() - 1
                }
                None => return None,
            };
            words[i >> 5] |= (k as u64) << ((i & 31) * 2);
        }
        Some(Self::new(words, &ids))
    }

    /// The biome of block `i` (`0..4096`, as [`crate::block_index`]).
    #[inline(always)]
    #[must_use]
    pub fn get(&self, i: usize) -> u16 {
        let w = self.words[(i >> 5) & (WORDS - 1)];
        self.ids[(w >> ((i & 31) * 2)) as usize & 3]
    }

    /// The different biome ids.
    #[must_use]
    pub fn ids(&self) -> &[u16] {
        let again = (1..4).find(|&k| self.ids[k] == self.ids[0]);
        &self.ids[..again.unwrap_or(4)]
    }

    /// The same biomes as a paletted section (a copy).
    #[must_use]
    pub fn to_section(&self) -> Section {
        Section::Bits2(Packed::from_words(self.words.iter().copied(), self.ids()))
    }

    /// Heap bytes.
    #[must_use]
    pub fn heap_bytes(&self) -> usize {
        size_of_val(&*self.words)
    }
}

impl std::fmt::Debug for PackedBiomes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PackedBiomes").field(&self.ids()).finish()
    }
}

/// The same biome at every block.
impl PartialEq for PackedBiomes {
    fn eq(&self, other: &Self) -> bool {
        (0..VOLUME).all(|i| self.get(i) == other.get(i))
    }
}

impl Eq for PackedBiomes {}
