//! Chunk section data of the modern chunk packet (`map_chunk.chunkData`), as sent by
//! protocol 775 (26.1 – 26.1.2).
//!
//! The packet carries the sections as one byte array; this module walks it without
//! copying. Per section, bottom to top:
//!
//! - `i16` non-empty block count, `i16` fluid count;
//! - block states: a paletted container of 16³ entries;
//! - biomes: a paletted container of 4³ entries.
//!
//! A paletted container is a `u8` bit count, the palette and a long array whose length is
//! implied by the bit count (no length prefix since 1.21.5):
//!
//! | bits (blocks / biomes) | palette | entries |
//! |---|---|---|
//! | 0 | one VarInt id | no longs |
//! | 1–8 / 1–3 | VarInt count + ids | indices into the palette |
//! | larger | none | global ids |
//!
//! Block containers with 1–3 bits are stored with 4 bits (vanilla never sends fewer than
//! 4 for an indirect block palette). Entries are packed little-end first into each long and
//! do not span longs. The number of sections depends on the dimension's height
//! (`dimension_type` registry); [`Sections`] simply reads until the data ends.
//!
//! Protocol 778 (26.4) sends one biome per block: the biome container has 16³ entries
//! (index `y << 8 | z << 4 | x`), an indirect palette for 1–8 bits stored with exactly that
//! many bits, and global ids above (vanilla `Strategy.createForBiomes`; the 4³ noise
//! biomes stay on the server). Read 26.4 sections with [`v778::Sections`]; the same
//! container is the per-section data of 26.4's `chunks_biomes`
//! ([`v778::BiomeContainer::read`]).

use bytes::Bytes;

use crate::codec::{DecodeResult, Reader};
use crate::error::DecodeError;

/// What a paletted container holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerKind {
    /// 4096 block states.
    Blocks,
    /// 64 biomes.
    Biomes,
}

impl ContainerKind {
    /// Number of entries.
    pub const fn entries(self) -> usize {
        match self {
            ContainerKind::Blocks => 4096,
            ContainerKind::Biomes => 64,
        }
    }

    /// Largest bit count that still uses an indirect palette.
    const fn max_indirect(self) -> u8 {
        match self {
            ContainerKind::Blocks => 8,
            ContainerKind::Biomes => 3,
        }
    }

    /// Bits per entry in the long array for a wire bit count.
    const fn storage_bits(self, bits: u8) -> u8 {
        match self {
            ContainerKind::Blocks if bits >= 1 && bits <= 4 => 4,
            _ => bits,
        }
    }
}

/// The palette of a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Palette {
    /// Every entry has this id.
    Single(i32),
    /// Entries are indices into this list of ids.
    Indirect(Vec<i32>),
    /// Entries are global ids.
    Direct,
}

/// One paletted container; the long array stays a zero-copy slice of the packet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PalettedContainer {
    /// Kind (entry count).
    pub kind: ContainerKind,
    /// Bit count as sent.
    pub bits: u8,
    /// The palette.
    pub palette: Palette,
    /// The packed big-endian longs.
    pub data: Bytes,
}

/// The bit count and palette of a container (`max_indirect`: largest bit count with an
/// indirect palette).
fn read_palette(r: &mut Reader<'_>, max_indirect: u8) -> DecodeResult<(u8, Palette)> {
    let bits = r.read_u8()?;
    let palette = if bits == 0 {
        Palette::Single(r.read_varint()?)
    } else if bits <= max_indirect {
        let n = r.read_varint()?;
        let n = r.check_count(i64::from(n), 1)?;
        let mut ids = Vec::with_capacity(n.min(256));
        for _ in 0..n {
            ids.push(r.read_varint()?);
        }
        Palette::Indirect(ids)
    } else {
        Palette::Direct
    };
    Ok((bits, palette))
}

/// Number of longs for `entries` entries of `storage_bits` bits (`None` above 32 bits).
fn longs_for(entries: usize, storage_bits: u8) -> Option<usize> {
    if storage_bits == 0 {
        return Some(0);
    }
    if storage_bits > 32 {
        return None;
    }
    Some(entries.div_ceil(64 / usize::from(storage_bits)))
}

/// The id at `index` of a container with `entries` entries stored with `storage_bits` bits.
fn get_entry(
    palette: &Palette,
    data: &[u8],
    entries: usize,
    storage_bits: u8,
    index: usize,
) -> Option<i32> {
    if index >= entries {
        return None;
    }
    let raw = match palette {
        Palette::Single(id) => return Some(*id),
        _ => {
            let b = usize::from(storage_bits);
            let per_long = 64 / b;
            let (li, slot) = (index / per_long, index % per_long);
            let at = li * 8;
            let long = u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?);
            ((long >> (slot * b)) & ((1u64 << b) - 1)) as usize
        }
    };
    match palette {
        Palette::Indirect(ids) => ids.get(raw).copied(),
        _ => i32::try_from(raw).ok(),
    }
}

impl PalettedContainer {
    /// Reads one container.
    pub fn read(r: &mut Reader<'_>, kind: ContainerKind) -> DecodeResult<Self> {
        let (bits, palette) = read_palette(r, kind.max_indirect())?;
        let longs = Self::long_count(kind, bits).ok_or(DecodeError::Invalid("palette bits"))?;
        let data = r.read_bytes(longs * 8)?;
        Ok(PalettedContainer {
            kind,
            bits,
            palette,
            data,
        })
    }

    /// Number of longs for a wire bit count (`None` if the bit count is invalid).
    pub fn long_count(kind: ContainerKind, bits: u8) -> Option<usize> {
        if bits == 0 {
            return Some(0);
        }
        longs_for(kind.entries(), kind.storage_bits(bits))
    }

    /// The id at entry `index` (`y << 8 | z << 4 | x` for blocks, `y << 4 | z << 2 | x`
    /// for biomes). `None` if the index or a palette index is out of range.
    pub fn get(&self, index: usize) -> Option<i32> {
        get_entry(
            &self.palette,
            &self.data,
            self.kind.entries(),
            self.kind.storage_bits(self.bits),
            index,
        )
    }
}

/// One chunk section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkSection {
    /// Blocks that are not air.
    pub block_count: i16,
    /// Blocks with a fluid.
    pub fluid_count: i16,
    /// Block states.
    pub blocks: PalettedContainer,
    /// Biomes.
    pub biomes: PalettedContainer,
}

impl ChunkSection {
    /// Reads one section.
    pub fn read(r: &mut Reader<'_>) -> DecodeResult<Self> {
        Ok(ChunkSection {
            block_count: r.read_i16()?,
            fluid_count: r.read_i16()?,
            blocks: PalettedContainer::read(r, ContainerKind::Blocks)?,
            biomes: PalettedContainer::read(r, ContainerKind::Biomes)?,
        })
    }
}

/// Iterator over the sections of `map_chunk.chunkData`, bottom to top.
#[derive(Debug, Clone)]
pub struct Sections<'a> {
    r: Reader<'a>,
    failed: bool,
}

impl<'a> Sections<'a> {
    /// Walks `data`.
    pub fn new(data: &'a Bytes) -> Self {
        Sections {
            r: Reader::new(data),
            failed: false,
        }
    }
}

impl Iterator for Sections<'_> {
    type Item = DecodeResult<ChunkSection>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.r.remaining() == 0 {
            return None;
        }
        let s = ChunkSection::read(&mut self.r);
        self.failed = s.is_err();
        Some(s)
    }
}

/// Chunk sections of protocol 778 (26.4): blocks as before, one biome per block.
pub mod v778 {
    use bytes::Bytes;

    use super::{ContainerKind, Palette, PalettedContainer, get_entry, longs_for, read_palette};
    use crate::codec::{DecodeResult, Reader};
    use crate::error::DecodeError;

    /// Entries of a 26.4 biome container (16³).
    pub const BIOME_ENTRIES: usize = 4096;

    /// Largest bit count of a 26.4 biome container that still uses an indirect palette.
    const BIOME_MAX_INDIRECT: u8 = 8;

    /// A 26.4 biome container: one biome per block of the section; the long array stays a
    /// zero-copy slice of the packet.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BiomeContainer {
        /// Bit count as sent (0 single, 1–8 indirect, more = global ids); also the storage
        /// width of the entries.
        pub bits: u8,
        /// The palette.
        pub palette: Palette,
        /// The packed big-endian longs.
        pub data: Bytes,
    }

    impl BiomeContainer {
        /// Reads one container (in a chunk section, or one section of `chunks_biomes`).
        pub fn read(r: &mut Reader<'_>) -> DecodeResult<Self> {
            let (bits, palette) = read_palette(r, BIOME_MAX_INDIRECT)?;
            let longs = Self::long_count(bits).ok_or(DecodeError::Invalid("palette bits"))?;
            let data = r.read_bytes(longs * 8)?;
            Ok(BiomeContainer {
                bits,
                palette,
                data,
            })
        }

        /// Number of longs for a wire bit count (`None` if the bit count is invalid).
        pub fn long_count(bits: u8) -> Option<usize> {
            longs_for(BIOME_ENTRIES, bits)
        }

        /// The biome id at entry `index` (`y << 8 | z << 4 | x`). `None` if the index or a
        /// palette index is out of range.
        pub fn get(&self, index: usize) -> Option<i32> {
            get_entry(&self.palette, &self.data, BIOME_ENTRIES, self.bits, index)
        }
    }

    /// One 26.4 chunk section.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ChunkSection {
        /// Blocks that are not air.
        pub block_count: i16,
        /// Blocks with a fluid.
        pub fluid_count: i16,
        /// Block states.
        pub blocks: PalettedContainer,
        /// Biomes, one per block.
        pub biomes: BiomeContainer,
    }

    impl ChunkSection {
        /// Reads one section.
        pub fn read(r: &mut Reader<'_>) -> DecodeResult<Self> {
            Ok(ChunkSection {
                block_count: r.read_i16()?,
                fluid_count: r.read_i16()?,
                blocks: PalettedContainer::read(r, ContainerKind::Blocks)?,
                biomes: BiomeContainer::read(r)?,
            })
        }
    }

    /// Iterator over the sections of a 26.4 `map_chunk.chunkData`, bottom to top.
    #[derive(Debug, Clone)]
    pub struct Sections<'a> {
        r: Reader<'a>,
        failed: bool,
    }

    impl<'a> Sections<'a> {
        /// Walks `data`.
        pub fn new(data: &'a Bytes) -> Self {
            Sections {
                r: Reader::new(data),
                failed: false,
            }
        }
    }

    impl Iterator for Sections<'_> {
        type Item = DecodeResult<ChunkSection>;

        fn next(&mut self) -> Option<Self::Item> {
            if self.failed || self.r.remaining() == 0 {
                return None;
            }
            let s = ChunkSection::read(&mut self.r);
            self.failed = s.is_err();
            Some(s)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::McWrite;
    use bytes::{BufMut, BytesMut};

    /// 26.4: a biome container with a 1-bit palette is stored with 1 bit per entry (64 longs
    /// for 4096 biomes), not with the 4 bits of a block palette.
    #[test]
    fn per_block_biomes_778() {
        let mut w = BytesMut::new();
        w.put_i16(4096);
        w.put_i16(0);
        w.put_u8(0);
        w.put_varint(1);
        // Biomes: palette [plains 0, desert 7], 1 bit; entry 1 (x = 1) and entry 4095 = desert.
        w.put_u8(1);
        w.put_varint(2);
        w.put_varint(0);
        w.put_varint(7);
        for i in 0..64 {
            w.put_u64(match i {
                0 => 0b10,
                63 => 1 << 63,
                _ => 0,
            });
        }
        let data = w.freeze();
        let s: Vec<v778::ChunkSection> = v778::Sections::new(&data).map(Result::unwrap).collect();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].biomes.get(0), Some(0));
        assert_eq!(s[0].biomes.get(1), Some(7));
        assert_eq!(s[0].biomes.get(4095), Some(7));
        assert_eq!(s[0].biomes.get(4096), None);
        assert_eq!(v778::BiomeContainer::long_count(1), Some(64));
        assert_eq!(v778::BiomeContainer::long_count(6), Some(410));
        assert_eq!(v778::BiomeContainer::long_count(33), None);
        // The pre-26.4 reader takes the same bytes as a 1-bit 4³ container (one long) and
        // then misreads the rest as the next section.
        assert!(Sections::new(&data).nth(1).is_some());
    }

    #[test]
    fn single_and_indirect() {
        let mut w = BytesMut::new();
        // Section 1: all stone (id 1), plains biome (id 0).
        w.put_i16(4096);
        w.put_i16(0);
        w.put_u8(0);
        w.put_varint(1);
        w.put_u8(0);
        w.put_varint(0);
        // Section 2: indirect palette [air, grass] with 4 bits, entry 0 = grass.
        w.put_i16(1);
        w.put_i16(0);
        w.put_u8(4);
        w.put_varint(2);
        w.put_varint(0);
        w.put_varint(9);
        for i in 0..256 {
            w.put_u64(if i == 0 { 1 } else { 0 });
        }
        w.put_u8(0);
        w.put_varint(3);
        let data = w.freeze();
        let s: Vec<ChunkSection> = Sections::new(&data).map(Result::unwrap).collect();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].blocks.get(123), Some(1));
        assert_eq!(s[1].blocks.get(0), Some(9));
        assert_eq!(s[1].blocks.get(1), Some(0));
        assert_eq!(s[1].biomes.get(5), Some(3));
        assert_eq!(s[1].blocks.get(4096), None);
        assert_eq!(
            PalettedContainer::long_count(ContainerKind::Blocks, 15),
            Some(1024)
        );
        assert_eq!(
            PalettedContainer::long_count(ContainerKind::Biomes, 7),
            Some(8)
        );
    }
}
