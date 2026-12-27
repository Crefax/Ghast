//! The bodies of `COLUMN` and `BIOMES`: packed cells close to how ghast-world stores them, so
//! encoding is a copy.

use super::Pos;
use crate::protocol::{Reader, Truncated, Writer};

/// `n` values with a palette, borrowed from where they are stored.
#[derive(Debug, Clone, Copy)]
pub enum Cells<'a> {
    /// All the same.
    Uniform(u16),
    /// Palette indices of `bits` 1, 2, 4 or 8, packed from the low bits up. An index past the
    /// palette means its first entry.
    Packed {
        bits: u8,
        palette: &'a [u16],
        words: &'a [u64],
    },
    /// The values themselves.
    Direct(&'a [u16]),
}

impl Cells<'_> {
    /// `u8` bits, `u16` palette size, the palette, then `n · bits / 8` bytes.
    fn write(self, w: &mut Writer) {
        match self {
            Cells::Uniform(v) => {
                w.u8(0).u16(1).u16(v);
            }
            Cells::Packed {
                bits,
                palette,
                words,
            } => {
                w.u8(bits).u16(palette.len() as u16);
                for &p in palette {
                    w.u16(p);
                }
                for word in words {
                    w.bytes(&word.to_le_bytes());
                }
            }
            Cells::Direct(values) => {
                w.u8(16).u16(0);
                for &v in values {
                    w.u16(v);
                }
            }
        }
    }
}

/// [`Cells`] packed here, for values that are not stored packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedCells {
    bits: u8,
    palette: Vec<u16>,
    words: Vec<u64>,
    direct: Vec<u16>,
}

impl PackedCells {
    /// Packs `values` (64, 256 or 4096 of them) at the smallest width.
    #[must_use]
    pub fn new(values: &[u16]) -> Self {
        let mut palette: Vec<u16> = Vec::new();
        let mut at = Vec::with_capacity(values.len());
        // the last hit first: neighbours are mostly the same
        let mut last = 0;
        for &v in values {
            if palette.get(last) != Some(&v) {
                last = palette.iter().position(|&p| p == v).unwrap_or_else(|| {
                    palette.push(v);
                    palette.len() - 1
                });
                if palette.len() > 256 {
                    return PackedCells {
                        bits: 16,
                        palette: Vec::new(),
                        words: Vec::new(),
                        direct: values.to_vec(),
                    };
                }
            }
            at.push(last as u8);
        }
        // bits per value and values per word
        let (bits, per) = match palette.len() {
            0..=1 => (0, 0),
            2 => (1, 64),
            3..=4 => (2, 32),
            5..=16 => (4, 16),
            _ => (8, 8),
        };
        let word = |part: &[u8]| {
            (part.iter().enumerate()).fold(0u64, |w, (i, &k)| w | u64::from(k) << (i * bits))
        };
        let words = match per {
            0 => Vec::new(),
            _ => at.chunks(per).map(word).collect(),
        };
        PackedCells {
            bits: bits as u8,
            palette,
            words,
            direct: Vec::new(),
        }
    }

    /// To encode them.
    #[must_use]
    pub fn as_cells(&self) -> Cells<'_> {
        match self.bits {
            16 => Cells::Direct(&self.direct),
            0 => Cells::Uniform(self.palette.first().copied().unwrap_or(0)),
            bits => Cells::Packed {
                bits,
                palette: &self.palette,
                words: &self.words,
            },
        }
    }
}

/// The biomes of a column.
#[derive(Debug, Clone)]
pub enum Biomes<'a> {
    /// Not known.
    None,
    /// 1.8.9, 1.12.2: one per (x, z), `x + 16 · z`.
    Flat(Cells<'a>),
    /// 1.16.5 to 26.3: per section one per 4×4×4 cell, `x + 4 · (z + 4 · y)`.
    Cells(Vec<Cells<'a>>),
    /// From 26.4 on: per section one per block.
    Blocks(Vec<Cells<'a>>),
}

impl Biomes<'_> {
    fn write(&self, w: &mut Writer, sections: usize) {
        match self {
            Biomes::None => {
                w.u8(0);
            }
            Biomes::Flat(c) => {
                w.u8(1);
                c.write(w);
            }
            Biomes::Cells(list) | Biomes::Blocks(list) => {
                w.u8(if matches!(self, Biomes::Cells(_)) {
                    2
                } else {
                    3
                });
                for i in 0..sections {
                    list.get(i).copied().unwrap_or(Cells::Uniform(0)).write(w);
                }
            }
        }
    }
}

/// What goes into the body of a `COLUMN`.
#[derive(Debug, Clone)]
pub struct ColumnBody<'a> {
    /// World y of the bottom section / 16.
    pub min_section: i32,
    /// Every section of the dimension, bottom up, in `x + 16 · (z + 16 · y)` order.
    pub sections: Vec<Cells<'a>>,
    pub biomes: Biomes<'a>,
    /// Block entities at world positions, json.
    pub tiles: Vec<(Pos, Vec<u8>)>,
}

/// The body of a `COLUMN` (to be deflated).
#[must_use]
pub fn encode_column(c: &ColumnBody<'_>) -> Vec<u8> {
    let mut w = Writer::with_capacity(48 * 1024);
    let sections = &c.sections[..c.sections.len().min(255)];
    w.u8(c.min_section as i8 as u8).u8(sections.len() as u8);
    for sec in sections {
        sec.write(&mut w);
    }
    c.biomes.write(&mut w, sections.len());
    let tiles = &c.tiles[..c.tiles.len().min(0xffff)];
    w.u16(tiles.len() as u16);
    for ([x, y, z], json) in tiles {
        w.u8(((x & 15) | ((z & 15) << 4)) as u8)
            .u16(*y as i16 as u16);
        w.u32(json.len() as u32).bytes(json);
    }
    w.into_vec()
}

/// The body of a `BIOMES` (to be deflated) for a column of `sections` sections.
#[must_use]
pub fn encode_biomes(b: &Biomes<'_>, sections: usize) -> Vec<u8> {
    let sections = sections.min(255);
    let mut w = Writer::with_capacity(4096);
    w.u8(sections as u8);
    b.write(&mut w, sections);
    w.into_vec()
}

/// A decoded `COLUMN` body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub min_section: i32,
    pub sections: Vec<Vec<u16>>,
    /// As [`decode_biomes`].
    pub biomes: Vec<Vec<u16>>,
    /// Chunk-local x and z, world y, json.
    pub tiles: Vec<([i32; 3], Vec<u8>)>,
}

fn read_cells(r: &mut Reader<'_>, n: usize) -> Result<Vec<u16>, Truncated> {
    let bits = usize::from(r.u8()?);
    let palette = (0..r.u16()?)
        .map(|_| r.u16())
        .collect::<Result<Vec<_>, _>>()?;
    let first = palette.first().copied();
    match bits {
        0 => Ok(vec![first.ok_or(Truncated)?; n]),
        16 => (0..n).map(|_| r.u16()).collect(),
        1 | 2 | 4 | 8 => {
            let (first, data) = (first.ok_or(Truncated)?, r.take(n * bits / 8)?);
            let mask = ((1u16 << bits) - 1) as u8;
            Ok((0..n * bits)
                .step_by(bits)
                .map(|at| usize::from((data[at / 8] >> (at % 8)) & mask))
                .map(|i| palette.get(i).copied().unwrap_or(first))
                .collect())
        }
        _ => Err(Truncated),
    }
}

fn read_biomes(r: &mut Reader<'_>, sections: usize) -> Result<Vec<Vec<u16>>, Truncated> {
    let (n, values) = match r.u8()? {
        0 => (0, 0),
        1 => (1, 256),
        2 => (sections, 64),
        3 => (sections, 4096),
        _ => return Err(Truncated),
    };
    (0..n).map(|_| read_cells(r, values)).collect()
}

/// The (inflated) body of a `COLUMN`.
pub fn decode_column(body: &[u8]) -> Result<Column, Truncated> {
    let mut r = Reader::new(body);
    let min_section = i32::from(r.u8()? as i8);
    let n = usize::from(r.u8()?);
    let sections = (0..n)
        .map(|_| read_cells(&mut r, 4096))
        .collect::<Result<_, _>>()?;
    let biomes = read_biomes(&mut r, n)?;
    let tiles = (0..r.u16()?)
        .map(|_| {
            let (xz, y) = (i32::from(r.u8()?), i32::from(r.u16()? as i16));
            let len = r.u32()? as usize;
            Ok(([xz & 15, y, xz >> 4], r.take(len)?.to_vec()))
        })
        .collect::<Result<_, _>>()?;
    Ok(Column {
        min_section,
        sections,
        biomes,
        tiles,
    })
}

/// The (inflated) body of a `BIOMES`: nothing, one list of 256 (`x + 16 · z`), or per section 64
/// or 4096 values.
pub fn decode_biomes(body: &[u8]) -> Result<Vec<Vec<u16>>, Truncated> {
    let mut r = Reader::new(body);
    let n = usize::from(r.u8()?);
    read_biomes(&mut r, n)
}
