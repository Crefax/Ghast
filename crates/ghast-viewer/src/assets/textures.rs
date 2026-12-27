//! Block textures: animation, alpha class, mip chains, and the pack that carries them to the page.
//!
//! Mipmaps follow the version, because they decide how leaves and grass look from afar: 26.x keeps the
//! covered share of a cut-out texture on every level, the versions before average the visible texels in
//! gamma space and drop faint ones.

use std::collections::HashMap;
use std::io::Result;
use std::sync::LazyLock;

use serde_json::Value;

use super::data::{Alpha, Mip, Texture};
use super::jar::Zip;
use super::png::{self, Image};
use super::versions::{AssetVersion, Family};

const PREFIX: &str = "assets/minecraft/textures/";
/// Texels a side at most (a jar with changed textures may have larger ones).
const MAX_SIZE: u32 = 512;

/// One texture as the resolver and the pack need it.
#[derive(Debug)]
struct Loaded {
    name: String,
    /// The whole strip of frames.
    image: Image,
    /// Texels a side of one frame.
    size: u32,
    /// `(frame, ticks)`; empty: not animated.
    frames: Vec<(u32, u32)>,
    interpolate: bool,
    alpha: Alpha,
    mip: Mip,
    /// Added to the alpha of every mip level.
    bias: f32,
}

impl Loaded {
    fn count(&self) -> u32 {
        (self.image.width / self.size) * (self.image.height / self.size)
    }

    /// Where a frame begins in the strip (frames go row by row).
    fn frame_at(&self, frame: u32) -> (u32, u32) {
        let row = self.image.width / self.size;
        (frame % row * self.size, frame / row * self.size)
    }

    /// The class of the texels in a rectangle (`x0, y0, x1, y1`) of every frame that is shown.
    fn alpha_in(&self, [x0, y0, x1, y1]: [u32; 4]) -> Alpha {
        let shown =
            |f: u32| f == 0 && self.frames.is_empty() || self.frames.iter().any(|g| g.0 == f);
        let mut class = Alpha::Solid;
        for frame in (0..self.count()).filter(|f| shown(*f)) {
            let (fx, fy) = self.frame_at(frame);
            for y in y0..y1 {
                for x in x0..x1 {
                    class = class.max(match self.image.texel(fx + x, fy + y)[3] {
                        0 => Alpha::Cutout,
                        255 => Alpha::Solid,
                        _ => Alpha::Translucent,
                    });
                }
            }
        }
        class
    }
}

/// The textures the models of a version use, read from the jar when first asked for.
#[derive(Debug)]
pub struct Textures {
    family: Family,
    list: Vec<Loaded>,
    index: HashMap<String, usize>,
    /// Names that are not in the jar, or not usable.
    pub missing: Vec<String>,
}

impl Textures {
    /// Index 0 is the missing texture.
    #[must_use]
    pub fn new(v: &AssetVersion) -> Textures {
        let texel = |i: u32| match (i % 16 < 8) == (i / 16 < 8) {
            true => [0, 0, 0, 255],
            false => [248, 0, 248, 255],
        };
        let missing = Loaded {
            name: String::new(),
            image: Image {
                width: 16,
                height: 16,
                rgba: (0..256).flat_map(texel).collect(),
            },
            size: 16,
            frames: Vec::new(),
            interpolate: false,
            alpha: Alpha::Solid,
            mip: Mip::Mean,
            bias: 0.0,
        };
        Textures {
            family: v.family,
            list: vec![missing],
            // (some 26.x models ask for it by this name)
            index: HashMap::from([("missingno".to_string(), 0)]),
            missing: Vec::new(),
        }
    }

    /// The index of a texture (`block/stone`), 0 when there is no usable one of that name.
    pub fn get(&mut self, zip: &mut Zip, name: &str) -> Result<usize> {
        if let Some(&i) = self.index.get(name) {
            return Ok(i);
        }
        let i = match self.load(zip, name)? {
            Ok(t) => {
                self.list.push(t);
                self.list.len() - 1
            }
            Err(e) => {
                self.missing.push(format!("{name}: {e}"));
                0
            }
        };
        self.index.insert(name.to_string(), i);
        Ok(i)
    }

    /// The index of a texture that is loaded already.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// Adds a picture that was made, not read; a texture of the same name is no longer found then.
    pub fn add(&mut self, name: &str, image: Image) -> std::result::Result<usize, String> {
        self.list.push(self.describe(name, image, &Value::Null)?);
        self.index.insert(name.to_string(), self.list.len() - 1);
        Ok(self.list.len() - 1)
    }

    fn load(&self, zip: &mut Zip, name: &str) -> Result<std::result::Result<Loaded, String>> {
        let Some(file) = zip.read(&format!("{PREFIX}{name}.png"))? else {
            return Ok(Err("not in the jar".into()));
        };
        let meta = zip.read(&format!("{PREFIX}{name}.png.mcmeta"))?;
        let meta: Value = match meta {
            Some(m) => serde_json::from_slice(&m).unwrap_or_default(),
            None => Value::Null,
        };
        Ok(png::decode(&file).and_then(|image| self.describe(name, image, &meta)))
    }

    fn describe(
        &self,
        name: &str,
        image: Image,
        meta: &Value,
    ) -> std::result::Result<Loaded, String> {
        let (w, h) = (image.width, image.height);
        let anim = &meta["animation"];
        let (fw, fh) = if anim.is_object() {
            let side = |k: &str| anim[k].as_u64().map(|v| v as u32);
            match (side("width"), side("height")) {
                (Some(fw), Some(fh)) => (fw, fh),
                (Some(fw), None) => (fw, h),
                (None, Some(fh)) => (w, fh),
                (None, None) => (w.min(h), w.min(h)),
            }
        } else {
            (w, h)
        };
        let usable =
            fw == fh && fw.is_power_of_two() && fw <= MAX_SIZE && w % fw == 0 && h % fh == 0;
        if !usable {
            return Err(format!("{w}x{h} with frames of {fw}x{fh}"));
        }
        let mut t = Loaded {
            name: name.to_string(),
            size: fw,
            frames: Vec::new(),
            interpolate: anim["interpolate"] == true,
            alpha: Alpha::Solid,
            mip: Mip::Legacy,
            bias: 0.0,
            image,
        };
        if anim.is_object() {
            t.frames = frames(anim, t.count());
        }
        if t.frames.len() <= 1 {
            // (a list of one frame stands still, on frame 0)
            t.frames.clear();
            t.interpolate = false;
        }
        t.alpha = t.alpha_in([0, 0, fw, fw]);
        if self.family == Family::Modern {
            let section = &meta["texture"];
            t.mip = match section["mipmap_strategy"].as_str() {
                Some("mean") => Mip::Mean,
                Some("cutout") => Mip::Cutout,
                Some("strict_cutout") => Mip::StrictCutout,
                Some("dark_cutout") => Mip::DarkCutout,
                _ if t.image.rgba.chunks(4).any(|t| t[3] == 0) => Mip::Cutout,
                _ => Mip::Mean,
            };
            t.bias = section["alpha_cutoff_bias"].as_f64().unwrap_or(0.0) as f32;
        }
        Ok(t)
    }

    /// The class of the texels a face with this `uv` (0..16) shows.
    #[must_use]
    pub fn alpha_of(&self, texture: usize, uv: [f64; 4]) -> Alpha {
        let t = &self.list[texture];
        if t.alpha == Alpha::Solid {
            return Alpha::Solid;
        }
        let size = f64::from(t.size);
        let texel = |v: f64| (v / 16.0 * size).clamp(0.0, size);
        let range = |a: f64, b: f64| {
            let (lo, hi) = (texel(a.min(b)).floor(), texel(a.max(b)).ceil());
            (lo as u32, hi as u32)
        };
        let ((x0, x1), (y0, y1)) = (range(uv[0], uv[2]), range(uv[1], uv[3]));
        if (x1 - x0, y1 - y0) == (t.size, t.size) {
            return t.alpha;
        }
        t.alpha_in([x0, y0, x1, y1])
    }

    /// The page's list of textures and the pack with their pixels.
    #[must_use]
    pub fn pack(&self) -> (Vec<Texture>, Vec<u8>) {
        let (mut out, mut pack) = (Vec::with_capacity(self.list.len()), Vec::new());
        for t in &self.list {
            let at = pack.len();
            let levels = self.levels(t);
            for frame in 0..t.count() {
                let (x, y) = t.frame_at(frame);
                for (l, image) in levels.iter().enumerate() {
                    let (x, y, side) = (x >> l, y >> l, t.size >> l);
                    for row in y..y + side {
                        let from = 4 * (row * image.width + x) as usize;
                        pack.extend_from_slice(&image.rgba[from..from + 4 * side as usize]);
                    }
                }
            }
            out.push(Texture {
                name: t.name.clone(),
                size: t.size,
                at,
                count: t.count(),
                frames: t.frames.clone(),
                interpolate: t.interpolate,
                alpha: t.alpha,
                mip: t.mip,
            });
        }
        (out, pack)
    }

    /// The strip on every mip level, down to frames of one texel.
    fn levels(&self, t: &Loaded) -> Vec<Image> {
        let depth = t.size.ilog2();
        match (t.mip, self.family) {
            (Mip::Legacy, Family::Legacy) => legacy_levels(&t.image, depth, |i| {
                // these clients look for a transparent texel among the first five of a frame only
                let (fx, fy) = (i % t.image.width / t.size, i / t.image.width / t.size);
                let first = 4 * (fy * t.size * t.image.width + fx * t.size) as usize;
                (0..5).any(|k| t.image.rgba[first + 4 * k + 3] == 0)
            }),
            (Mip::Legacy, _) => {
                let clear = t.image.rgba.chunks(4).any(|t| t[3] == 0);
                legacy_levels(&t.image, depth, |_| clear)
            }
            _ => modern_levels(&t.image, depth, t.mip, t.bias, t.name.starts_with("item/")),
        }
    }
}

/// The playing order of an animation: its list, or every frame once.
fn frames(anim: &Value, count: u32) -> Vec<(u32, u32)> {
    let ticks = |v: &Value| v.as_f64().map(|t| t as u32).filter(|t| *t > 0);
    let every = ticks(&anim["frametime"]).unwrap_or(1);
    let Some(list) = anim["frames"].as_array() else {
        return (0..count).map(|i| (i, every)).collect();
    };
    list.iter()
        .filter_map(|f| {
            let index = f.as_u64().or_else(|| f["index"].as_u64())? as u32;
            let time = f.get("time").map_or(Some(every), ticks)?;
            (index < count).then_some((index, time))
        })
        .collect()
}

/// A level of half the size; `mix` blends four texels, given the first one's index in the full image.
fn halve(from: &Image, level: u32, mix: impl Fn(u32, [[u8; 4]; 4]) -> [u8; 4]) -> Image {
    let (width, height) = (from.width / 2, from.height / 2);
    let mut rgba = Vec::with_capacity(4 * (width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let four = [(0, 0), (1, 0), (0, 1), (1, 1)];
            let first = ((y << level) * (width << level)) + (x << level);
            rgba.extend(mix(
                first,
                four.map(|(i, j)| from.texel(2 * x + i, 2 * y + j)),
            ));
        }
    }
    Image {
        width,
        height,
        rgba,
    }
}

// ---- before 26.x -------------------------------------------------------------------------------

/// Fainter averages than this vanish.
const FAINT: u8 = 96;

/// Averages in gamma 2.2; `clear` says for a texel of the full image whether its texture counts as one
/// with holes: transparent texels are black then.
fn legacy_levels(image: &Image, depth: u32, clear: impl Fn(u32) -> bool) -> Vec<Image> {
    static LINEAR: LazyLock<[f32; 256]> =
        LazyLock::new(|| std::array::from_fn(|i| (f64::from(i as f32 / 255.0)).powf(2.2) as f32));
    // (rounded to a float on the way in one case and not in the other: one step of 255 apart)
    let gamma = |mean: f32, holes: bool| {
        let root = f64::from(mean).powf(1.0 / 2.2);
        let root = if holes { root } else { f64::from(root as f32) };
        (root * 255.0) as u8
    };
    let mut levels = vec![image.clone()];
    for level in 1..=depth {
        let next = halve(&levels[level as usize - 1], level, |first, four| {
            let holes = clear(first);
            let mean = |c: usize| {
                let seen = four.iter().filter(|t| !holes || t[3] != 0);
                let sum: f32 = seen.map(|t| LINEAR[usize::from(t[c])]).sum();
                gamma(sum / 4.0, holes)
            };
            let mut t = [0, 1, 2, 3].map(mean);
            if holes && t[3] < FAINT {
                t[3] = 0;
            }
            t
        });
        levels.push(next);
    }
    levels
}

// ---- 26.x --------------------------------------------------------------------------------------

/// sRGB to linear light in steps of 1/1023, and back: the client mixes with these tables.
struct Srgb {
    linear: [u16; 256],
    srgb: [u8; 1024],
}

static SRGB: LazyLock<Srgb> = LazyLock::new(|| {
    let linear = |i: usize| {
        let c = i as f32 / 255.0;
        let l = if c >= 0.04045 {
            ((f64::from(c) + 0.055) / 1.055).powf(2.4) as f32
        } else {
            c / 12.92
        };
        (l * 1023.0).round() as u16
    };
    let srgb = |i: usize| {
        let l = i as f32 / 1023.0;
        let c = if l >= 0.003_130_8 {
            (1.055 * f64::from(l).powf(1.0 / 2.4) - 0.055) as f32
        } else {
            12.92 * l
        };
        (c * 255.0).round() as u8
    };
    Srgb {
        linear: std::array::from_fn(linear),
        srgb: std::array::from_fn(srgb),
    }
});

/// The share of the area whose alpha, taken between texel centres and multiplied by `scale`, is above
/// `cutoff` (4x4 samples between each four texels). `None` for images one texel wide or high.
fn coverage(image: &Image, cutoff: f32, scale: f32) -> Option<f32> {
    let (w, h) = (image.width - 1, image.height - 1);
    if w == 0 || h == 0 {
        return None;
    }
    let alpha = |x, y| (f32::from(image.texel(x, y)[3]) / 255.0 * scale).clamp(0.0, 1.0);
    let steps = [0.125f32, 0.375, 0.625, 0.875];
    let mut hits = 0u32;
    for y in 0..h {
        for x in 0..w {
            let corners = [
                alpha(x, y),
                alpha(x + 1, y),
                alpha(x, y + 1),
                alpha(x + 1, y + 1),
            ];
            // (most cells of a texture are all in or all out)
            if corners.iter().all(|a| *a <= cutoff) {
                continue;
            }
            for v in steps {
                for u in steps {
                    let [a, b, c, d] = corners;
                    let at = a * (1.0 - u) * (1.0 - v)
                        + b * u * (1.0 - v)
                        + c * (1.0 - u) * v
                        + d * u * v;
                    hits += u32::from(at > cutoff);
                }
            }
        }
    }
    Some(hits as f32 / 16.0 / (w * h) as f32)
}

/// Finds the factor on the alpha (by halving 0..4, five tries) that brings the coverage nearest to
/// `wanted`, and applies it.
fn keep_coverage(image: &mut Image, wanted: Option<f32>, cutoff: f32, bias: f32) {
    let (mut low, mut high, mut scale) = (0.0f32, 4.0f32, 1.0f32);
    let mut best = (f32::MAX, 1.0);
    for _ in 0..5 {
        let (Some(now), Some(wanted)) = (coverage(image, cutoff, scale), wanted) else {
            break;
        };
        let error = (now - wanted).abs();
        if error < best.0 {
            best = (error, scale);
        }
        if now < wanted {
            low = scale;
        } else if now > wanted {
            high = scale;
        } else {
            break;
        }
        scale = (low + high) * 0.5;
    }
    for t in image.rgba.chunks_mut(4) {
        let a = f32::from(t[3]) / 255.0 * best.1 + bias + 0.025;
        t[3] = (a.clamp(0.0, 1.0) * 255.0) as u8;
    }
}

/// Gives transparent texels the colour of the nearest visible one, so that mixing does not bring in
/// whatever colour the file has there.
fn bleed(image: &mut Image) {
    let (w, h) = (image.width as usize, image.height as usize);
    // (column by column: between equally near texels the first one wins)
    let mut queue: Vec<usize> = (0..w)
        .flat_map(|x| (0..h).map(move |y| y * w + x))
        .collect();
    queue.retain(|i| image.rgba[4 * i + 3] != 0);
    let mut seen = vec![false; w * h];
    for &i in &queue {
        seen[i] = true;
    }
    let mut next = 0;
    while let Some(&i) = queue.get(next) {
        next += 1;
        let (x, y) = (i % w, i / w);
        let color = [0, 1, 2].map(|c| image.rgba[4 * i + c]);
        let around = [
            (x + 1 < w).then(|| i + 1),
            (x > 0).then(|| i - 1),
            (y + 1 < h).then(|| i + w),
            (y > 0).then(|| i - w),
        ];
        for j in around.into_iter().flatten() {
            if !std::mem::replace(&mut seen[j], true) {
                image.rgba[4 * j..4 * j + 3].copy_from_slice(&color);
                queue.push(j);
            }
        }
    }
}

/// Gives transparent texels three quarters of the darkest visible colour.
fn darken(image: &mut Image) {
    let visible = image.rgba.chunks(4).filter(|t| t[3] != 0);
    let darkest = visible.min_by_key(|t| t[..3].iter().map(|c| u32::from(*c)).sum::<u32>());
    let color = darkest.map_or([191; 3], |t| {
        [t[0], t[1], t[2]].map(|c| (3 * u16::from(c) / 4) as u8)
    });
    for t in image.rgba.chunks_mut(4).filter(|t| t[3] == 0) {
        t[..3].copy_from_slice(&color);
    }
}

fn modern_levels(image: &Image, depth: u32, mip: Mip, bias: f32, item: bool) -> Vec<Image> {
    let srgb = &*SRGB;
    let mut full = image.clone();
    match mip {
        Mip::Cutout | Mip::StrictCutout if !item => bleed(&mut full),
        Mip::DarkCutout if !item => darken(&mut full),
        _ => {}
    }
    let cutoff = if mip == Mip::StrictCutout { 0.3 } else { 0.5 };
    let wanted = coverage(&full, cutoff, 1.0);
    let linear = |c: u8| u32::from(srgb.linear[usize::from(c)]);
    let mut levels = vec![full];
    for level in 1..=depth {
        let mut next = halve(&levels[level as usize - 1], level, |_, four| {
            if mip == Mip::DarkCutout {
                // transparent texels count as black, and the alpha is mixed like a colour
                let mean = |c: usize| {
                    let seen = four.iter().filter(|t| t[3] != 0);
                    let sum: f32 = seen.map(|t| linear(t[c]) as f32 / 1023.0).sum();
                    srgb.srgb[(sum / 4.0 * 1023.0) as usize]
                };
                return [0, 1, 2, 3].map(mean);
            }
            let mean = |c: usize| {
                let sum: u32 = four.iter().map(|t| linear(t[c])).sum();
                srgb.srgb[sum as usize / 4]
            };
            let alpha: u16 = four.iter().map(|t| u16::from(t[3])).sum();
            [mean(0), mean(1), mean(2), (alpha / 4) as u8]
        });
        if mip != Mip::Mean {
            keep_coverage(&mut next, wanted, cutoff, bias);
        }
        levels.push(next);
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::super::jar::tests::{scratch, zip};
    use super::super::png::tests::encode;
    use super::*;

    const V1_8_9: &AssetVersion = AssetVersion::ALL[0];
    const V1_16_5: &AssetVersion = AssetVersion::ALL[2];
    const V26_4: &AssetVersion = AssetVersion::ALL[6];

    /// Name, size, texel by place and mcmeta file.
    type Made<'a> = (&'a str, [u32; 2], &'a dyn Fn(u32, u32) -> [u8; 4], &'a str);

    /// The textures `block/<name>` from a jar.
    fn textures(v: &AssetVersion, list: &[Made<'_>]) -> Textures {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, [w, h], texel, meta) in list {
            let rgba: Vec<u8> = (0..w * h).flat_map(|i| texel(i % w, i / w)).collect();
            files.push((format!("{PREFIX}block/{name}.png"), encode(*w, *h, &rgba)));
            if !meta.is_empty() {
                let file = format!("{PREFIX}block/{name}.png.mcmeta");
                files.push((file, meta.as_bytes().to_vec()));
            }
        }
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        let dir = scratch(&format!("textures-{}-{}", v.id, list[0].0));
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let mut t = Textures::new(v);
        for (i, (name, ..)) in list.iter().enumerate() {
            let at = t.get(&mut jar, &format!("block/{name}")).unwrap();
            assert!(at == i + 1 || t.missing.last().unwrap().contains(name));
        }
        let _ = std::fs::remove_dir_all(&dir);
        t
    }

    /// The mip chain of a frame in a pack.
    fn chain<'a>(t: &Texture, pack: &'a [u8], frame: usize) -> Vec<&'a [u8]> {
        let sizes: Vec<usize> = (0..=t.size.ilog2())
            .map(|l| 4 << (2 * (t.size.ilog2() - l)))
            .collect();
        let mut at = t.at + frame * sizes.iter().sum::<usize>();
        let mut out = Vec::new();
        for s in sizes {
            out.push(&pack[at..at + s]);
            at += s;
        }
        out
    }

    #[test]
    fn frames_and_their_order() {
        let shade = |_: u32, y: u32| [(y / 16) as u8 * 100, 0, 0, 255];
        let t = textures(
            V26_4,
            &[
                ("still", [16, 16], &shade, ""),
                (
                    "plain",
                    [16, 48],
                    &shade,
                    r#"{"animation":{"frametime":3}}"#,
                ),
                (
                    "list",
                    [16, 48],
                    &shade,
                    r#"{"animation":{"interpolate":true,"frametime":2,"frames":[2,{"index":0,"time":9},7,{"index":1,"time":0}]}}"#,
                ),
                ("one", [16, 32], &shade, r#"{"animation":{"frames":[1]}}"#),
                ("strip", [16, 32], &shade, ""),
            ],
        );
        assert_eq!(t.missing, ["block/strip: 16x32 with frames of 16x32"]);
        let (list, pack) = t.pack();
        let info: Vec<_> = list
            .iter()
            .map(|t| (t.name.as_str(), t.count, t.frames.clone(), t.interpolate))
            .collect();
        assert_eq!(
            info,
            [
                ("", 1, vec![], false),
                ("block/still", 1, vec![], false),
                ("block/plain", 3, vec![(0, 3), (1, 3), (2, 3)], false),
                ("block/list", 3, vec![(2, 2), (0, 9)], true),
                ("block/one", 2, vec![], false),
            ]
        );
        for frame in 0..3 {
            let c = chain(&list[2], &pack, frame);
            assert_eq!(
                c.iter().map(|l| l.len()).collect::<Vec<_>>(),
                [1024, 256, 64, 16, 4]
            );
            let shades: Vec<u8> = c.iter().map(|l| l[0]).collect();
            let near = |s: &u8| s.abs_diff(frame as u8 * 100) <= 1;
            assert!(shades.iter().all(near), "own mipmaps: {shades:?}");
        }
        let end = list[4].at + 2 * 1364;
        assert_eq!(pack.len(), end);
        assert_eq!(pack[..4], [0, 0, 0, 255], "the missing texture");
        assert_eq!(pack[4 * 8..4 * 9], [248, 0, 248, 255]);
    }

    #[test]
    fn a_face_has_the_class_of_its_texels() {
        // left half solid, then a transparent quarter, then a translucent one, in frame 1 only
        let texel = |x: u32, y: u32| {
            let a = match (y / 16, x) {
                (1, 8..12) => 0,
                (1, 12..) => 100,
                _ => 255,
            };
            [9, 9, 9, a]
        };
        let animated = r#"{"animation":{}}"#;
        let first = r#"{"animation":{"frames":[0]}}"#;
        let t = textures(
            V26_4,
            &[
                ("a", [16, 32], &texel, animated),
                ("b", [16, 32], &texel, first),
            ],
        );
        let of = |uv| t.alpha_of(1, uv);
        assert_eq!(of([0.0, 0.0, 16.0, 16.0]), Alpha::Translucent);
        assert_eq!(of([0.0, 0.0, 8.0, 16.0]), Alpha::Solid);
        assert_eq!(of([0.0, 0.0, 8.1, 16.0]), Alpha::Cutout, "part of a texel");
        assert_eq!(of([12.0, 16.0, 6.0, 0.0]), Alpha::Cutout, "mirrored");
        assert_eq!(of([13.0, 1.0, 14.0, 2.0]), Alpha::Translucent);
        assert_eq!(of([20.0, 0.0, 24.0, 2.0]), Alpha::Solid, "outside: nothing");
        assert_eq!(
            t.alpha_of(2, [0.0, 0.0, 16.0, 16.0]),
            Alpha::Solid,
            "never shown"
        );
        let (list, _) = t.pack();
        assert_eq!(list[1].alpha, Alpha::Translucent);
    }

    #[test]
    fn a_picture_can_be_added() {
        let mut t = textures(V26_4, &[("a", [16, 16], &|_, _| [1, 2, 3, 255], "")]);
        assert_eq!((t.find("block/a"), t.find("made")), (Some(1), None));
        let made = |width: u32, height: u32| Image {
            width,
            height,
            rgba: [9, 8, 7, 0].repeat((width * height) as usize),
        };
        assert_eq!(t.add("made", made(32, 32)), Ok(2));
        assert_eq!(t.find("made"), Some(2));
        assert!(t.add("wide", made(32, 16)).is_err());
        assert_eq!(t.find("wide"), None);
        let (list, _) = t.pack();
        let last = &list[2];
        assert_eq!((last.size, last.alpha, list.len()), (32, Alpha::Cutout, 3));
    }

    /// Leaves from afar: 26.x keeps about as much covered, the older versions thin out.
    #[test]
    fn mipmaps_follow_the_version() {
        // a third of the texels visible, light green; the holes are red in the file
        let leaf = |x: u32, y: u32| match (x * 7 + y * 11) % 3 {
            0 => [100, 200, 100, 255],
            _ => [255, 0, 0, 0],
        };
        let visible =
            |l: &[u8]| l.chunks(4).filter(|t| t[3] > 127).count() as f32 / (l.len() / 4) as f32;
        let level2 = |v: &AssetVersion, meta: &str| {
            let t = textures(v, &[("leaf", [16, 16], &leaf, meta)]);
            let (list, pack) = t.pack();
            (
                list[1].mip,
                chain(&list[1], &pack, 0)[2].to_vec(),
                pack[list[1].at..][..1024].to_vec(),
            )
        };
        let (mip, far, full) = level2(V26_4, "");
        assert_eq!(mip, Mip::Cutout);
        let near = leaf(1, 0);
        assert_eq!(near[3], 0);
        assert_eq!(
            full[4..8],
            [100, 200, 100, 0],
            "holes take the leaves' colour"
        );
        assert!(
            far.chunks(4).all(|t| t[1] > 195 && t[0] < 105),
            "and no red gets in"
        );
        assert!(visible(&far) > 0.2, "{}", visible(&far));

        let (mip, far, _) = level2(V26_4, r#"{"texture":{"mipmap_strategy":"dark_cutout"}}"#);
        assert_eq!(mip, Mip::DarkCutout);
        assert!(far.chunks(4).all(|t| t[1] < 195), "darker inside");
        let (mip, ..) = level2(V26_4, r#"{"texture":{"mipmap_strategy":"strict_cutout"}}"#);
        assert_eq!(mip, Mip::StrictCutout);
        let (_, far, _) = level2(V26_4, r#"{"texture":{"mipmap_strategy":"mean"}}"#);
        assert!(
            // (5 or 6 of 16 texels)
            far.chunks(4).all(|t| (78..=96).contains(&t[3])),
            "a plain mean"
        );
        let bias = r#"{"texture":{"alpha_cutoff_bias":0.9}}"#;
        assert_eq!(visible(&level2(V26_4, bias).1), 1.0);

        for v in [V1_8_9, V1_16_5] {
            let (mip, far, full) = level2(v, "");
            assert_eq!(mip, Mip::Legacy);
            assert_eq!(full[4..8], [255, 0, 0, 0], "as in the file");
            assert!(far.chunks(4).all(|t| t[1] < 180), "black holes mixed in");
        }
    }

    #[test]
    fn a_plain_texture_is_averaged_in_linear_light() {
        let bars = |x: u32, _: u32| [if x % 2 == 0 { 0 } else { 255 }, 80, 0, 255];
        let first = |v: &AssetVersion| {
            let (list, pack) = textures(v, &[("bars", [16, 16], &bars, "")]).pack();
            chain(&list[1], &pack, 0)[1][..4].to_vec()
        };
        // half of full light is sRGB 188, 187 in steps of 1/1023; gamma 2.2 has it at 186
        assert_eq!(first(V26_4), [187, 80, 0, 255]);
        let old = first(V1_16_5);
        assert_eq!((old[0], old[3]), (186, 255));
        assert!((79..=80).contains(&old[1]), "{}", old[1]);
    }
}
