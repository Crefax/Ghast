//! A PNG decoder for the client's textures: every colour type and depth, no interlacing (the client
//! has no such file).

use std::io::Read as _;

/// Larger than any texture of the client.
const MAX_SIDE: u32 = 4096;

/// Straight-alpha RGBA, rows from the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    /// The texel at `(x, y)`, which must be inside.
    #[must_use]
    pub fn texel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = 4 * (y as usize * self.width as usize + x as usize);
        [0, 1, 2, 3].map(|c| self.rgba[at + c])
    }
}

/// Undoes a row's filter; `up` is the row above (all 0 for the first), `bpp` the filter's step back.
fn unfilter(filter: u8, row: &mut [u8], up: &[u8], bpp: usize) -> Result<(), String> {
    for i in 0..row.len() {
        let left = if i >= bpp { row[i - bpp] } else { 0 };
        let diagonal = if i >= bpp { up[i - bpp] } else { 0 };
        let guess = match filter {
            0 => return Ok(()),
            1 => left,
            2 => up[i],
            3 => ((u16::from(left) + u16::from(up[i])) / 2) as u8,
            4 => {
                let (a, b, c) = (i16::from(left), i16::from(up[i]), i16::from(diagonal));
                let p = a + b - c;
                let (da, db, dc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
                if da <= db && da <= dc {
                    left
                } else if db <= dc {
                    up[i]
                } else {
                    diagonal
                }
            }
            f => return Err(format!("filter {f}")),
        };
        row[i] = row[i].wrapping_add(guess);
    }
    Ok(())
}

/// Decodes a PNG file.
pub fn decode(file: &[u8]) -> Result<Image, String> {
    let mut rest = file
        .strip_prefix(b"\x89PNG\r\n\x1a\n")
        .ok_or("not a PNG file")?;
    let (mut head, mut palette, mut trns) = (None, &[][..], &[][..]);
    let mut packed = Vec::new();
    while let Some((len, r)) = rest.split_first_chunk::<4>() {
        let len = u32::from_be_bytes(*len) as usize;
        let (Some(ty), Some(body)) = (r.get(..4), r.get(4..4 + len)) else {
            return Err("cut short".into());
        };
        match ty {
            b"IHDR" => head = body.first_chunk::<13>(),
            b"PLTE" => palette = body,
            b"tRNS" => trns = body,
            b"IDAT" => packed.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        rest = r.get(8 + len..).unwrap_or_default();
    }
    let head = head.ok_or("no header")?;
    let side = |at: usize| u32::from_be_bytes([0, 1, 2, 3].map(|i| head[at + i]));
    let (width, height) = (side(0), side(4));
    let (depth, color, interlaced) = (usize::from(head[8]), head[9], head[12] != 0);
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(format!("{width}x{height}"));
    }
    if interlaced {
        return Err("interlaced".into());
    }
    let samples = match (color, depth) {
        (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) => 1,
        (2, 8 | 16) => 3,
        (4, 8 | 16) => 2,
        (6, 8 | 16) => 4,
        _ => return Err(format!("colour type {color} with {depth} bits")),
    };
    let bits = samples * depth;
    let (stride, bpp) = ((width as usize * bits).div_ceil(8), bits.div_ceil(8));
    let mut raw = vec![0; (1 + stride) * height as usize];
    flate2::read::ZlibDecoder::new(&packed[..])
        .read_exact(&mut raw)
        .map_err(|e| format!("pixels: {e}"))?;

    // one sample as the file has it, for comparing with tRNS
    let sample = |row: &[u8], i: usize| -> u16 {
        match depth {
            16 => u16::from_be_bytes([row[2 * i], row[2 * i + 1]]),
            8 => row[i].into(),
            _ => {
                let byte = row[i * depth / 8] >> (8 - depth - i * depth % 8);
                u16::from(byte) & ((1 << depth) - 1)
            }
        }
    };
    let to8 = |v: u16| -> u8 {
        match depth {
            16 => (v >> 8) as u8,
            8 => v as u8,
            _ => (v * 255 / ((1 << depth) - 1)) as u8,
        }
    };
    let clear = |i: usize| {
        trns.get(2 * i..2 * i + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
    };
    let mut rgba = Vec::with_capacity(4 * width as usize * height as usize);
    let mut up = vec![0; stride];
    for line in raw.chunks_exact_mut(1 + stride) {
        let (filter, row) = line.split_first_mut().ok_or("no row")?;
        unfilter(*filter, row, &up, bpp)?;
        for x in 0..width as usize {
            let s = |i: usize| sample(row, x * samples + i);
            rgba.extend(match color {
                0 => {
                    let v = to8(s(0));
                    [v, v, v, if clear(0) == Some(s(0)) { 0 } else { 255 }]
                }
                2 => {
                    let is_clear = (0..3).all(|i| clear(i) == Some(s(i)));
                    let [r, g, b] = [0, 1, 2].map(|i| to8(s(i)));
                    [r, g, b, if is_clear { 0 } else { 255 }]
                }
                3 => {
                    let i = usize::from(s(0));
                    let c = palette.get(3 * i..3 * i + 3).ok_or("palette too short")?;
                    [c[0], c[1], c[2], trns.get(i).copied().unwrap_or(255)]
                }
                4 => {
                    let v = to8(s(0));
                    [v, v, v, to8(s(1))]
                }
                _ => [0, 1, 2, 3].map(|i| to8(s(i))),
            });
        }
        up.copy_from_slice(row);
    }
    Ok(Image {
        width,
        height,
        rgba,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write as _;

    use super::*;

    /// A PNG file; `rows` with their filter bytes, `chunks` between the header and the pixels.
    fn png(
        size: [u32; 2],
        depth: u8,
        color: u8,
        chunks: &[(&[u8], &[u8])],
        rows: &[u8],
    ) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut chunk = |ty: &[u8], body: &[u8]| {
            out.extend((body.len() as u32).to_be_bytes());
            out.extend(ty);
            out.extend(body);
            out.extend([0; 4]); // (the checksum is not looked at)
        };
        let mut head = size.map(u32::to_be_bytes).concat();
        head.extend([depth, color, 0, 0, 0]);
        chunk(b"IHDR", &head);
        for (ty, body) in chunks {
            chunk(ty, body);
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(rows).unwrap();
        let packed = z.finish().unwrap();
        // in two parts, as encoders do
        let (a, b) = packed.split_at(packed.len() / 2);
        chunk(b"IDAT", a);
        chunk(b"IDAT", b);
        chunk(b"IEND", b"");
        out
    }

    /// An RGBA image as a PNG file.
    pub(crate) fn encode(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let rows: Vec<u8> = rgba
            .chunks(4 * width as usize)
            .flat_map(|r| std::iter::once(&0).chain(r).copied())
            .collect();
        png([width, height], 8, 6, &[], &rows)
    }

    fn texels(file: &[u8]) -> Vec<[u8; 4]> {
        let i = decode(file).unwrap();
        let at = |n: u32| i.texel(n % i.width, n / i.width);
        (0..i.width * i.height).map(at).collect()
    }

    #[test]
    fn every_colour_type() {
        let clear = [0, 0, 0, 0];
        let grey = |v: u8| [v, v, v, 255];
        // grey, 1 bit: more than a byte wide
        let ten = png([10, 1], 1, 0, &[], &[0, 0b1010_0000, 0b0100_0000]);
        let want = [255, 0, 255, 0, 0, 0, 0, 0, 0, 255].map(grey);
        assert_eq!(texels(&ten), want);
        // grey, 2 and 4 bits, one value transparent
        let two = png([3, 1], 2, 0, &[(b"tRNS", &[0, 1])], &[0, 0b0001_1000]);
        assert_eq!(texels(&two), [grey(0), [85, 85, 85, 0], grey(170)]);
        let four = png([3, 1], 4, 0, &[], &[0, 0x1f, 0x80]);
        assert_eq!(texels(&four), [17, 255, 136].map(grey));
        let eight = png([2, 1], 8, 0, &[(b"tRNS", &[0, 7])], &[0, 7, 8]);
        assert_eq!(texels(&eight), [[7, 7, 7, 0], grey(8)]);
        // colour, and one colour transparent
        let rgb = png(
            [2, 1],
            8,
            2,
            &[(b"tRNS", &[0, 1, 0, 2, 0, 3])],
            &[0, 1, 2, 3, 1, 2, 4],
        );
        assert_eq!(texels(&rgb), [[1, 2, 3, 0], [1, 2, 4, 255]]);
        // a palette with fewer alphas than colours, 1, 2, 4 and 8 bits
        let colors = [0, 0, 0, 10, 20, 30, 40, 50, 60];
        let chunks: [(&[u8], &[u8]); 2] = [(b"PLTE", &colors), (b"tRNS", &[0, 128])];
        for (depth, row) in [
            (2, &[0, 0b0001_1000][..]),
            (4, &[0, 0x01, 0x20]),
            (8, &[0, 0, 1, 2]),
        ] {
            let file = png([3, 1], depth, 3, &chunks, row);
            assert_eq!(texels(&file), [clear, [10, 20, 30, 128], [40, 50, 60, 255]]);
        }
        let one = png([2, 1], 1, 3, &chunks, &[0, 0b0100_0000]);
        assert_eq!(texels(&one), [clear, [10, 20, 30, 128]]);
        // with alpha, and 16 bits
        let la = png([2, 1], 8, 4, &[], &[0, 9, 1, 8, 255]);
        assert_eq!(texels(&la), [[9, 9, 9, 1], grey(8)]);
        assert_eq!(texels(&encode(1, 2, &[1, 2, 3, 4, 5, 6, 7, 8])).len(), 2);
        let deep = png([1, 1], 16, 6, &[], &[0, 1, 99, 2, 99, 3, 99, 4, 99]);
        assert_eq!(texels(&deep), [[1, 2, 3, 4]]);
    }

    /// The same grey picture with each row filter.
    #[test]
    fn every_filter() {
        let picture = [[10u8, 20, 25, 7], [12, 200, 3, 9], [255, 0, 128, 64]];
        for filter in 0..=4 {
            let (mut rows, mut up) = (Vec::new(), [0u8; 4]);
            for row in picture {
                rows.push(filter);
                for x in 0..4 {
                    let (a, c) = if x > 0 {
                        (row[x - 1], up[x - 1])
                    } else {
                        (0, 0)
                    };
                    let b = up[x];
                    let guess = match filter {
                        0 => 0,
                        1 => a,
                        2 => b,
                        3 => ((u32::from(a) + u32::from(b)) / 2) as u8,
                        _ => {
                            let p = i32::from(a) + i32::from(b) - i32::from(c);
                            // (the first of left, up, diagonal wins a tie)
                            *[a, b, c]
                                .iter()
                                .min_by_key(|v| (p - i32::from(**v)).abs())
                                .unwrap()
                        }
                    };
                    rows.push(row[x].wrapping_sub(guess));
                }
                up = row;
            }
            let got = texels(&png([4, 3], 8, 0, &[], &rows));
            let want = picture.concat();
            assert!(got.iter().map(|t| t[0]).eq(want), "filter {filter}");
        }
    }

    #[test]
    fn broken_files_are_errors() {
        let good = encode(2, 2, &[1; 16]);
        for len in 0..good.len() - 16 {
            assert!(decode(&good[..len]).is_err(), "{len} bytes");
        }
        assert!(decode(&png([1, 1], 8, 3, &[], &[0, 5])).is_err(), "palette");
        assert!(decode(&png([1, 1], 3, 0, &[], &[0, 5])).is_err(), "depth");
        assert!(decode(&png([1, 1], 8, 0, &[], &[5, 5])).is_err(), "filter");
        assert!(decode(&png([1 << 20, 1 << 20], 8, 0, &[], &[0])).is_err());
    }
}
