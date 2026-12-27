//! The game's fonts: which cell of which picture a character has, and how far the pen moves on, measured the
//! way the client does it.

use std::collections::{BTreeMap, HashMap};
use std::io::Result;

use serde_json::Value;

use super::super::atlas;
use super::super::data::Num;
use super::super::jar::Zip;
use super::super::png::{self, Image};
use super::super::versions::{AssetVersion, Family};
use super::data::{Font, Fonts, GlyphSet, UNICODE_PACKS, UnicodePages};
use super::read;

/// Fonts refer to others; deeper than this it is a circle.
const MAX_DEPTH: usize = 8;
/// Characters of the pages of the older versions.
const PLANE: usize = 1 << 16;
/// Name of the file with their widths.
pub const SIZES: &str = "unicodeSizes";

/// The cells of `ascii.png` up to 1.12.2: 16 rows of 16. After the first two rows it is the character set
/// of the first PCs (code page 437).
const ASCII: [&str; 16] = [
    "ÀÁÂÈÊËÍÓÔÕÚßãõğİ",
    "ıŒœŞşŴŵžȇ\0\0\0\0\0\0\0",
    " !\"#$%&'()*+,-./",
    "0123456789:;<=>?",
    "@ABCDEFGHIJKLMNO",
    "PQRSTUVWXYZ[\\]^_",
    "`abcdefghijklmno",
    "pqrstuvwxyz{|}~\0",
    "ÇüéâäàåçêëèïîìÄÅ",
    "ÉæÆôöòûùÿÖÜø£Ø×ƒ",
    "áíóúñÑªº¿®¬½¼¡«»",
    "░▒▓│┤╡╢╖╕╣║╗╝╜╛┐",
    "└┴┬├─┼╞╟╚╔╩╦╠═╬╧",
    "╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀",
    "αβΓπΣσμτΦΘΩδ∞∅∈∩",
    "≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\0",
];

/// The files, and what was not as expected.
#[derive(Debug)]
pub struct Text {
    pub fonts: Fonts,
    /// PNG.
    pub image: Vec<u8>,
    /// Before 26.x: the widths and the packs of the pages, in the order of [`UNICODE_PACKS`].
    pub unicode: Option<(Vec<u8>, [Vec<u8>; UNICODE_PACKS.len()])>,
    pub problems: Vec<String>,
}

/// Collects the fonts; each picture is taken in once.
struct Collector<'a> {
    zip: &'a mut Zip,
    pictures: Vec<Image>,
    index: HashMap<String, Option<usize>>,
    /// Which picture each set of glyphs is in, by font.
    of: Vec<(String, Font, Vec<usize>)>,
    problems: Vec<String>,
}

impl Collector<'_> {
    fn picture(&mut self, name: &str) -> Result<Option<usize>> {
        if let Some(i) = self.index.get(name) {
            return Ok(*i);
        }
        let i = read(self.zip, name)?.map(|(image, _)| {
            self.pictures.push(image);
            self.pictures.len() - 1
        });
        self.index.insert(name.to_string(), i);
        Ok(i)
    }

    /// Glyphs from a grid of characters over a picture.
    fn grid(
        &mut self,
        file: &str,
        rows: &[Vec<char>],
        [height, ascent]: [i32; 2],
    ) -> Result<Option<(GlyphSet, usize)>> {
        let columns = rows.first().map_or(0, Vec::len);
        if columns == 0 || rows.iter().any(|r| r.len() != columns) {
            self.problems.push(format!("{file}: not a grid"));
            return Ok(None);
        }
        let Some(i) = self.picture(file)? else {
            self.problems.push(format!("{file}: no picture"));
            return Ok(None);
        };
        let image = &self.pictures[i];
        let (w, h) = (
            image.width / columns as u32,
            image.height / rows.len() as u32,
        );
        if w == 0 || h == 0 || ascent > height {
            self.problems.push(format!("{file}: too small"));
            return Ok(None);
        }
        let scale = height as f32 / h as f32;
        let advance = |cell: usize| {
            let (x, y) = ((cell % columns) as u32 * w, (cell / columns) as u32 * h);
            let filled = |column: &u32| (0..h).any(|row| image.texel(x + column, y + row)[3] != 0);
            let used = (0..w).rev().find(filled).map_or(0, |last| last + 1);
            (0.5 + f64::from(used as f32 * scale)) as i32 + 1
        };
        // of a character that is there twice the last one counts
        let mut chars: Vec<char> = rows.concat();
        let mut seen = std::collections::HashSet::new();
        for c in chars.iter_mut().rev() {
            if *c != '\0' && !seen.insert(*c) {
                *c = '\0';
            }
        }
        let cells = chars.iter().enumerate();
        let advance = cells.map(|(i, c)| if *c == '\0' { 0 } else { advance(i) });
        let advance = advance.collect();
        let set = GlyphSet {
            x: 0,
            y: 0,
            w,
            h,
            columns: columns as u32,
            height,
            ascent,
            chars,
            advance,
        };
        Ok(Some((set, i)))
    }

    /// Adds what a font file lists; `true`: also the unicode pages.
    fn providers(
        &mut self,
        name: &str,
        font: &mut Font,
        pictures: &mut Vec<usize>,
        depth: usize,
    ) -> Result<bool> {
        let file = self
            .zip
            .read(&format!("assets/minecraft/font/{name}.json"))?;
        let json: Value = file
            .and_then(|f| serde_json::from_slice(&f).ok())
            .unwrap_or_default();
        let mut pages = false;
        for p in json["providers"].as_array().into_iter().flatten() {
            let short = |v: &Value| {
                let name = v.as_str().unwrap_or_default();
                name.strip_prefix("minecraft:").unwrap_or(name).to_string()
            };
            // (for the options of the client, which are all off here)
            let off = |f: &Value| f.as_object().is_some_and(|f| f.values().any(|v| v == true));
            if p.get("filter").is_some_and(off) {
                continue;
            }
            match short(&p["type"]).as_str() {
                "space" => {
                    for (c, width) in p["advances"].as_object().into_iter().flatten() {
                        if let (Some(c), Some(width)) = (c.chars().next(), width.as_f64()) {
                            font.spaces.entry(c).or_insert(Num(width));
                        }
                    }
                }
                "bitmap" => {
                    let rows = p["chars"].as_array().into_iter().flatten();
                    let rows: Vec<Vec<char>> = rows
                        .map(|r| r.as_str().unwrap_or_default().chars().collect())
                        .collect();
                    let file = short(&p["file"]);
                    let file = file.strip_suffix(".png").unwrap_or(&file);
                    let number = |key: &str, or: i32| {
                        let v = p[key].as_i64().and_then(|v| i32::try_from(v).ok());
                        v.unwrap_or(or)
                    };
                    let size = [number("height", 8), number("ascent", 7)];
                    if let Some((set, picture)) = self.grid(file, &rows, size)? {
                        font.sets.push(set);
                        pictures.push(picture);
                    }
                }
                "reference" if depth < MAX_DEPTH => {
                    let id = short(&p["id"]);
                    pages |= self.providers(&id, font, pictures, depth + 1)?;
                }
                "legacy_unicode" => pages = true,
                // (GNU Unifont, which is not in the jar, and fonts of resource packs)
                "unihex" | "ttf" | "reference" => {}
                other => {
                    self.problems.push(format!("font {name}: {other:?}"));
                }
            }
        }
        Ok(pages)
    }
}

/// The fonts of a version.
pub fn text(zip: &mut Zip, v: &AssetVersion) -> Result<Text> {
    let mut names: Vec<String> = Vec::new();
    if v.family != Family::Legacy {
        let name = |n: &str| {
            let name = n.strip_prefix("assets/minecraft/font/")?;
            let name = name.strip_suffix(".json")?;
            // (those in folders are parts of others)
            (!name.contains('/')).then(|| name.to_string())
        };
        names = zip.names().filter_map(name).collect();
        names.sort_unstable();
    }
    let mut c = Collector {
        zip,
        pictures: Vec::new(),
        index: HashMap::new(),
        of: Vec::new(),
        problems: Vec::new(),
    };
    let mut pages = v.family == Family::Legacy;
    for name in &names {
        let (mut font, mut pictures) = (Font::default(), Vec::new());
        pages |= c.providers(name, &mut font, &mut pictures, 0)?;
        if v.family == Family::Classic {
            font.spaces.insert(' ', Num(4.0));
        }
        c.of.push((name.clone(), font, pictures));
    }
    if v.family == Family::Legacy {
        let rows: Vec<Vec<char>> = ASCII.iter().map(|r| r.chars().collect()).collect();
        for (name, file) in [("default", "font/ascii"), ("alt", "font/ascii_sga")] {
            let mut font = Font::default();
            font.spaces.insert(' ', Num(4.0));
            let mut pictures = Vec::new();
            if let Some((set, picture)) = c.grid(file, &rows, [8, 7])? {
                font.sets.push(set);
                pictures.push(picture);
            }
            c.of.push((name.to_string(), font, pictures));
        }
        // (what the client's option "force unicode" shows)
        c.of.push(("uniform".to_string(), Font::default(), Vec::new()));
    }

    let (all, corners) = atlas::pack(&c.pictures)?;
    let mut fonts = Fonts {
        w: all.width,
        h: all.height,
        ..Fonts::default()
    };
    for (name, mut font, pictures) in std::mem::take(&mut c.of) {
        for (set, picture) in font.sets.iter_mut().zip(pictures) {
            (set.x, set.y) = corners[picture];
        }
        fonts.fonts.insert(name, font);
    }
    let mut problems = std::mem::take(&mut c.problems);
    let unicode = if pages {
        let (list, sizes, packs) = unicode(c.zip, &mut problems)?;
        fonts.unicode = Some(list);
        Some((sizes, packs))
    } else {
        None
    };
    Ok(Text {
        fonts,
        image: atlas::png(&all)?,
        unicode,
        problems,
    })
}

/// The pages: where each is, the widths of all characters, and the packs with the pictures.
fn unicode(
    zip: &mut Zip,
    problems: &mut Vec<String>,
) -> Result<(UnicodePages, Vec<u8>, [Vec<u8>; UNICODE_PACKS.len()])> {
    let mut sizes = zip
        .read("assets/minecraft/font/glyph_sizes.bin")?
        .unwrap_or_default();
    if sizes.len() != PLANE {
        problems.push(format!("glyph_sizes.bin: {} bytes", sizes.len()));
        sizes.resize(PLANE, 0);
    }
    let mut packs: [Vec<u8>; UNICODE_PACKS.len()] = Default::default();
    let mut pages = BTreeMap::new();
    for page in 0..256u32 {
        let name = format!("assets/minecraft/textures/font/unicode_page_{page:02x}.png");
        let file = zip.read(&name)?;
        let widths = &mut sizes[256 * page as usize..][..256];
        let usable = file.filter(|f| {
            let image = png::decode(f);
            image.is_ok_and(|i| (i.width, i.height) == (256, 256))
        });
        let Some(file) = usable else {
            widths.fill(0);
            continue;
        };
        for w in widths.iter_mut() {
            if *w >> 4 > *w & 15 {
                *w = 0;
            }
        }
        let pack = match page {
            0x00..=0x33 => 0,
            0x34..=0x9f => 1,
            _ => 2,
        };
        pages.insert(page, (pack, packs[pack].len(), file.len()));
        packs[pack].extend(file);
    }
    if pages.is_empty() {
        problems.push("no unicode pages".to_string());
    }
    Ok((
        UnicodePages {
            pages,
            sizes: SIZES,
        },
        sizes,
        packs,
    ))
}

#[cfg(test)]
mod tests {
    use super::super::super::jar::tests::{scratch, zip};
    use super::super::super::png::tests::encode;
    use super::*;

    fn of(v: &AssetVersion, files: &[(&str, Vec<u8>)]) -> Text {
        let files: Vec<(String, &[u8])> = files
            .iter()
            .map(|(n, b)| (format!("assets/minecraft/{n}"), &b[..]))
            .collect();
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), *b)).collect();
        let dir = scratch(&format!("font-{}-{}", v.id, files.len()));
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let text = text(&mut jar, v).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        text
    }

    /// Cells of `w` by `h`, `columns` in a row; cell i has its first `filled[i]` columns painted.
    fn picture(w: u32, h: u32, columns: u32, filled: &[u32]) -> Vec<u8> {
        let (width, height) = (w * columns, h * (filled.len() as u32).div_ceil(columns));
        let texel = |i: u32| {
            let (x, y) = (i % width, i / width);
            let cell = (y / h * columns + x / w) as usize;
            // (one texel in each column is enough)
            let on = y % h == h - 1 && x % w < filled[cell];
            [255, 255, 255, if on { 255 } else { 0 }]
        };
        let rgba: Vec<u8> = (0..width * height).flat_map(texel).collect();
        encode(width, height, &rgba)
    }

    #[test]
    fn a_font_of_files() {
        let default = r#"{"providers": [
            {"type": "reference", "id": "minecraft:include/space"},
            {"type": "reference", "id": "minecraft:include/main", "filter": {"uniform": false}},
            {"type": "reference", "id": "minecraft:include/main", "filter": {"jp": true}},
            {"type": "reference", "id": "minecraft:default"},
            {"type": "unihex"}, {"type": "minecraft:odd"}]}"#;
        let space = r#"{"providers": [{"type": "space", "advances": {" ": 4, "‌": 0}}]}"#;
        let main = r#"{"providers": [
            {"type": "bitmap", "file": "minecraft:font/a.png", "ascent": 7, "chars": ["ab", "a\u0000"]},
            {"type": "bitmap", "file": "minecraft:font/b.png", "height": 12, "ascent": 10, "chars": ["é"]},
            {"type": "bitmap", "file": "minecraft:font/none.png", "ascent": 7, "chars": ["x"]},
            {"type": "bitmap", "file": "minecraft:font/a.png", "ascent": 7, "chars": ["xy", "z"]}]}"#;
        let t = of(
            AssetVersion::ALL[6],
            &[
                ("font/default.json", default.into()),
                ("font/include/space.json", space.into()),
                ("font/include/main.json", main.into()),
                ("textures/font/a.png", picture(8, 8, 2, &[5, 0, 3, 8])),
                // (twice as fine: 24 texels for 12 pixels)
                ("textures/font/b.png", picture(18, 24, 1, &[9])),
            ],
        );
        assert_eq!(t.fonts.fonts.len(), 1, "parts are no fonts");
        let font = &t.fonts.fonts["default"];
        assert_eq!(font.spaces[&' '], Num(4.0));
        assert_eq!(font.spaces[&'\u{200c}'], Num(0.0));
        let [a, b] = &font.sets[..2] else {
            panic!("{font:?}")
        };
        assert_eq!(a.chars, ['\0', 'b', 'a', '\0'], "the last one counts");
        assert_eq!(a.advance, [0, 1, 4, 0], "an empty glyph moves on by 1");
        assert_eq!((b.w, b.h, b.height, b.ascent), (18, 24, 12, 10));
        assert_eq!(
            b.advance,
            [6],
            "9 texels are 4.5 pixels: rounded, and one more"
        );
        assert!((a.x, a.y) != (b.x, b.y));
        assert!(t.unicode.is_none() && t.fonts.unicode.is_none());
        let image = png::decode(&t.image).unwrap();
        assert_eq!((image.width, image.height), (t.fonts.w, t.fonts.h));
        assert_eq!(image.texel(a.x + 2, a.y + 15)[3], 255, "glyph a");
        assert!(t.problems.iter().any(|p| p.contains("odd")));
        assert!(t.problems.iter().any(|p| p.contains("none")));
        assert!(t.problems.iter().any(|p| p.contains("not a grid")));
    }

    #[test]
    fn the_font_of_code() {
        assert!(ASCII.iter().all(|r| r.chars().count() == 16));
        let filled: Vec<u32> = (0..256).map(|i| i % 9).collect();
        let mut sizes = vec![0u8; PLANE];
        (sizes[0x100], sizes[0x101], sizes[0x5000], sizes[0x241]) = (0x2a, 0xa2, 0x0f, 0x0f);
        let page = picture(256, 256, 1, &[3]);
        let t = of(
            AssetVersion::ALL[0],
            &[
                ("textures/font/ascii.png", picture(8, 8, 16, &filled)),
                ("textures/font/ascii_sga.png", picture(8, 8, 16, &filled)),
                ("font/glyph_sizes.bin", sizes),
                ("textures/font/unicode_page_01.png", page.clone()),
                ("textures/font/unicode_page_50.png", page.clone()),
                ("textures/font/unicode_page_02.png", picture(8, 8, 1, &[1])),
            ],
        );
        let set = &t.fonts.fonts["default"].sets[0];
        let at = |c: char| set.chars.iter().position(|k| *k == c).unwrap();
        assert_eq!(at('A'), 65);
        assert_eq!(set.advance[at('A')], 65 % 9 + 1);
        assert_eq!(at('²'), 253);
        let (sizes, packs) = t.unicode.unwrap();
        assert_eq!(
            (sizes[0x100], sizes[0x101]),
            (0x2a, 0),
            "ends before it begins"
        );
        assert_eq!(sizes[0x241], 0, "a page that is no page");
        let pages = &t.fonts.unicode.unwrap().pages;
        assert_eq!(pages[&1], (0, 0, page.len()));
        assert_eq!(pages[&0x50], (1, 0, page.len()));
        assert_eq!((pages.len(), packs[2].len()), (2, 0));
    }
}
