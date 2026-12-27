//! Many small pictures in one: a packer that puts them side by side, and the PNG file of the result.

use std::io::{Error, Result, Write as _};

use super::png::Image;

/// Transparent texels between two pictures.
const GAP: u32 = 1;
/// Texels a side at most: what every WebGL 2 device can hold.
const MAX_SIDE: u32 = 2048;

/// An empty picture.
#[must_use]
pub fn blank(width: u32, height: u32) -> Image {
    Image {
        width,
        height,
        rgba: vec![0; 4 * width as usize * height as usize],
    }
}

/// Copies the rectangle `x, y, w, h` of a picture; `None` when it is empty or not all inside.
#[must_use]
pub fn cut(from: &Image, [x, y, w, h]: [u32; 4]) -> Option<Image> {
    let inside = |at: u32, size: u32, all: u32| {
        size > 0 && at.checked_add(size).is_some_and(|end| end <= all)
    };
    if !inside(x, w, from.width) || !inside(y, h, from.height) {
        return None;
    }
    let mut out = blank(w, h);
    for row in 0..h {
        let at = 4 * ((y + row) as usize * from.width as usize + x as usize);
        let to = 4 * row as usize * w as usize;
        let len = 4 * w as usize;
        out.rgba[to..to + len].copy_from_slice(&from.rgba[at..at + len]);
    }
    Some(out)
}

/// Puts a picture into another one; what lies outside is left out.
pub fn put(into: &mut Image, from: &Image, x: u32, y: u32) {
    let w = from.width.min(into.width.saturating_sub(x)) as usize;
    for row in 0..from.height.min(into.height.saturating_sub(y)) {
        let at = 4 * row as usize * from.width as usize;
        let to = 4 * ((y + row) as usize * into.width as usize + x as usize);
        into.rgba[to..to + 4 * w].copy_from_slice(&from.rgba[at..at + 4 * w]);
    }
}

/// Width and height up to the last column and row with anything in them.
#[must_use]
pub fn used(image: &Image) -> (u32, u32) {
    let (mut w, mut h) = (0, 0);
    for (i, t) in image.rgba.chunks(4).enumerate() {
        if t[3] != 0 {
            let i = i as u32;
            (w, h) = (w.max(i % image.width + 1), h.max(i / image.width + 1));
        }
    }
    (w, h)
}

/// Where pictures are, by their order.
type Corners = Vec<(u32, u32)>;

/// Finds a place for pictures of these sizes: the size of the whole and the corner of each. They stand on
/// shelves, the tall ones first; of several widths the one with the smallest area is taken.
fn place(sizes: &[(u32, u32)]) -> Option<((u32, u32), Corners)> {
    let mut order: Vec<usize> = (0..sizes.len()).collect();
    order.sort_by_key(|i| {
        (
            std::cmp::Reverse(sizes[*i].1),
            std::cmp::Reverse(sizes[*i].0),
            *i,
        )
    });
    let widest = sizes.iter().map(|s| s.0).max().unwrap_or(1);
    let shelves = |width: u32| {
        let mut at = vec![(0, 0); sizes.len()];
        let (mut x, mut y, mut shelf) = (0, 0, 0);
        for &i in &order {
            let (w, h) = sizes[i];
            if x > 0 && x + w > width {
                (x, y) = (0, y + shelf + GAP);
                shelf = 0;
            }
            at[i] = (x, y);
            x += w + GAP;
            shelf = shelf.max(h);
        }
        (y + shelf, at)
    };
    let widths = [128, 192, 256, 384, 512, 768, 1024, 1536, MAX_SIDE];
    widths
        .into_iter()
        .filter(|w| *w >= widest)
        .map(|w| (w, shelves(w)))
        .filter(|(_, (h, _))| *h <= MAX_SIDE)
        // (as square as it gets among equals)
        .min_by_key(|(w, (h, _))| (u64::from(*w) * u64::from((*h).max(1)), w.abs_diff(*h)))
        .map(|(w, (h, at))| ((w, h.max(1)), at))
}

/// Puts pictures into one; the corners are in the order of the pictures.
pub fn pack(pictures: &[Image]) -> Result<(Image, Corners)> {
    let sizes: Vec<(u32, u32)> = pictures.iter().map(|p| (p.width, p.height)).collect();
    let ((w, h), at) = place(&sizes)
        .ok_or_else(|| Error::other(format!("{} pictures do not fit", pictures.len())))?;
    let mut all = blank(w, h);
    for (p, (x, y)) in pictures.iter().zip(&at) {
        put(&mut all, p, *x, *y);
    }
    Ok((all, at))
}

// ---- PNG ---------------------------------------------------------------------------------------

/// The checksum of a PNG chunk.
fn crc(parts: &[&[u8]]) -> u32 {
    let mut c = !0u32;
    for b in parts.iter().flat_map(|p| p.iter()) {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = c >> 1 ^ if c & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    !c
}

/// The colours of a picture when a palette can hold them, the ones with alpha first; all that is transparent
/// is one of them.
fn palette(image: &Image) -> Option<Vec<[u8; 4]>> {
    let mut colors: Vec<[u8; 4]> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for t in image.rgba.chunks(4) {
        let t = color(t);
        if seen.insert(t) {
            if colors.len() == 256 {
                return None;
            }
            colors.push(t);
        }
    }
    colors.sort_unstable_by_key(|c| (c[3], *c));
    Some(colors)
}

fn color(t: &[u8]) -> [u8; 4] {
    match t[3] {
        0 => [0; 4],
        a => [t[0], t[1], t[2], a],
    }
}

/// The picture as a PNG file: with a palette where 256 colours are enough, else RGBA. Transparent texels
/// lose their colour.
pub fn png(image: &Image) -> Result<Vec<u8>> {
    let width = image.width as usize;
    let mut raw = Vec::new();
    let colors = palette(image);
    if let Some(colors) = &colors {
        let index: std::collections::HashMap<[u8; 4], u8> =
            colors.iter().zip(0..=255).map(|(c, i)| (*c, i)).collect();
        for row in image.rgba.chunks_exact(4 * width) {
            raw.push(0);
            raw.extend(row.chunks(4).map(|t| index[&color(t)]));
        }
    } else {
        let mut up = vec![0u8; 4 * width];
        for row in image.rgba.chunks_exact(4 * width) {
            let row: Vec<u8> = row.chunks(4).flat_map(color).collect();
            // the filter whose differences are smallest: none, to the left, to the row above
            let left = |i: usize| if i < 4 { 0 } else { row[i - 4] };
            let tried = [
                row.clone(),
                (0..row.len())
                    .map(|i| row[i].wrapping_sub(left(i)))
                    .collect(),
                (0..row.len()).map(|i| row[i].wrapping_sub(up[i])).collect(),
            ];
            let weight = |r: &Vec<u8>| -> u64 {
                r.iter()
                    .map(|b| u64::from((*b).min(b.wrapping_neg())))
                    .sum()
            };
            let (filter, best) = tried
                .into_iter()
                .enumerate()
                .min_by_key(|(_, r)| weight(r))
                .ok_or_else(|| Error::other("no filter"))?;
            raw.push(filter as u8);
            raw.extend(best);
            up = row;
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(&raw)?;
    let packed = z.finish()?;

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out.extend(crc(&[kind, body]).to_be_bytes());
    };
    let mut head = [image.width, image.height].map(u32::to_be_bytes).concat();
    head.extend([8, if colors.is_some() { 3 } else { 6 }, 0, 0, 0]);
    chunk(b"IHDR", &head);
    if let Some(colors) = &colors {
        let rgb: Vec<u8> = colors.iter().flat_map(|c| [c[0], c[1], c[2]]).collect();
        chunk(b"PLTE", &rgb);
        let faint = colors.iter().map(|c| c[3]).take_while(|a| *a < 255);
        chunk(b"tRNS", &faint.collect::<Vec<u8>>());
    }
    chunk(b"IDAT", &packed);
    chunk(b"IEND", &[]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::super::png::decode;
    use super::*;

    fn filled(width: u32, height: u32, color: [u8; 4]) -> Image {
        let rgba = color.repeat((width * height) as usize);
        Image {
            width,
            height,
            rgba,
        }
    }

    #[test]
    fn pictures_do_not_touch() {
        let sizes = [
            (182, 22),
            (9, 9),
            (9, 9),
            (24, 24),
            (1, 60),
            (100, 3),
            (9, 9),
        ];
        let pictures: Vec<Image> = sizes
            .iter()
            .enumerate()
            .map(|(i, (w, h))| filled(*w, *h, [i as u8 + 1, 0, 0, 255]))
            .collect();
        let (all, at) = pack(&pictures).unwrap();
        for (i, ((x, y), p)) in at.iter().zip(&pictures).enumerate() {
            assert_eq!(
                cut(&all, [*x, *y, p.width, p.height]).as_ref(),
                Some(p),
                "{i}"
            );
            // the ring around it is empty, or outside
            for (tx, ty) in (x.saturating_sub(1)..=x + p.width)
                .flat_map(|tx| [(tx, y.wrapping_sub(1)), (tx, y + p.height)])
            {
                if tx < all.width && ty < all.height {
                    assert_eq!(all.texel(tx, ty)[3], 0, "{i} at {tx} {ty}");
                }
            }
        }
        assert_eq!(pack(&[]).unwrap().0.height, 1);
        assert!(pack(&[blank(3000, 1)]).is_err());
    }

    #[test]
    fn cutting_and_putting() {
        let mut p = blank(4, 3);
        put(&mut p, &filled(2, 2, [1, 2, 3, 255]), 1, 1);
        assert_eq!(used(&p), (3, 3));
        assert_eq!(cut(&p, [1, 1, 2, 2]), Some(filled(2, 2, [1, 2, 3, 255])));
        for outside in [
            [3, 0, 2, 1],
            [0, 3, 1, 1],
            [0, 0, 0, 1],
            [u32::MAX, 0, 2, 1],
        ] {
            assert_eq!(cut(&p, outside), None, "{outside:?}");
        }
        put(&mut p, &filled(9, 9, [9, 9, 9, 255]), 3, 2);
        assert_eq!(p.texel(3, 2), [9, 9, 9, 255]);
        assert_eq!(used(&blank(5, 5)), (0, 0));
    }

    #[test]
    fn what_is_written_can_be_read() {
        // a few colours, and too many for a palette
        let few = Image {
            width: 3,
            height: 2,
            rgba: [[5, 6, 7, 255], [1, 1, 1, 9], [8, 8, 8, 0]]
                .concat()
                .repeat(2),
        };
        let file = png(&few).unwrap();
        assert_eq!(file[25], 3, "a palette");
        let back = decode(&file).unwrap();
        assert_eq!(back.texel(0, 1), [5, 6, 7, 255]);
        assert_eq!(back.texel(1, 0), [1, 1, 1, 9]);
        assert_eq!(back.texel(2, 0), [0; 4], "transparent is transparent");
        let many = Image {
            width: 40,
            height: 40,
            rgba: (0..1600u32)
                .flat_map(|i| [i as u8, (i >> 3) as u8, (i * 7) as u8, 255])
                .collect(),
        };
        let file = png(&many).unwrap();
        assert_eq!(file[25], 6);
        assert_eq!(decode(&file).unwrap(), many);
        // the checksum everybody knows: that of an empty IEND
        assert_eq!(crc(&[b"IEND", b""]), 0xae42_6082);
    }
}
