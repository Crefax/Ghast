//! What the page's files about the screen hold: sprites, images, font and particles. The TypeScript side
//! of this contract, with the meaning of every field, is `web/src/shared/gui-data.ts`; names and defaults
//! here follow it.

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

use super::super::data::{Alpha, Num};

/// The pictures with the sprites, in the order [`Sprite::atlas`] counts: keys of the manifest's files.
pub const ATLASES: [&str; 3] = ["guiHud", "guiContainer", "guiMap"];
/// The packs with the images, in the order [`Image::pack`] counts.
pub const IMAGE_PACKS: [&str; 2] = ["skyPack", "screenPack"];
/// The packs with the unicode pages, in the order [`UnicodePages::pages`] counts.
pub const UNICODE_PACKS: [&str; 3] = ["unicodePack", "unicodeHanPack", "unicodeRestPack"];

fn is_first(v: &usize) -> bool {
    *v == 0
}
fn is_false(v: &bool) -> bool {
    !*v
}
fn is_solid(v: &Alpha) -> bool {
    *v == Alpha::Solid
}
fn none<T>(v: &Option<T>) -> bool {
    v.is_none()
}

/// An animation: `(frame, ticks)`; empty: none.
pub type Frames = Vec<(u32, u32)>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Gui {
    /// Width and height of each of [`ATLASES`].
    pub atlases: Vec<[u32; 2]>,
    pub sprites: BTreeMap<String, Sprite>,
    pub images: BTreeMap<&'static str, Image>,
    pub stars: Stars,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub waypoints: BTreeMap<String, Waypoints>,
}

/// The pictures of a point on the locator bar by distance.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Waypoints {
    pub near: u32,
    pub far: u32,
    pub sprites: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Sprite {
    #[serde(skip_serializing_if = "is_first")]
    pub atlas: usize,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    #[serde(skip_serializing_if = "none")]
    pub nine: Option<Nine>,
    #[serde(skip_serializing_if = "none")]
    pub tile: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frames: Frames,
    #[serde(skip_serializing_if = "is_false")]
    pub interpolate: bool,
}

/// A sprite whose borders keep their size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Nine {
    /// Left, top, right, bottom.
    pub border: [u32; 4],
    pub size: [u32; 2],
    #[serde(skip_serializing_if = "is_false")]
    pub stretch: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Image {
    pub w: u32,
    pub h: u32,
    #[serde(skip_serializing_if = "is_first")]
    pub pack: usize,
    pub at: usize,
    pub len: usize,
    #[serde(skip_serializing_if = "is_solid")]
    pub alpha: Alpha,
    #[serde(skip_serializing_if = "is_false")]
    pub blur: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub clamp: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Stars {
    pub seed: u32,
    pub count: u32,
    pub size: Num,
    pub spread: Num,
    pub distance: u32,
}

impl Stars {
    /// The client's, which no version changed.
    pub const VANILLA: Stars = Stars {
        seed: 10842,
        count: 1500,
        size: Num(0.15),
        spread: Num(0.1),
        distance: 100,
    };
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Fonts {
    pub w: u32,
    pub h: u32,
    pub fonts: BTreeMap<String, Font>,
    #[serde(skip_serializing_if = "none")]
    pub unicode: Option<UnicodePages>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Font {
    pub spaces: BTreeMap<char, Num>,
    pub sets: Vec<GlyphSet>,
}

/// Glyphs in a grid of equal cells.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct GlyphSet {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub columns: u32,
    pub height: i32,
    pub ascent: i32,
    /// One per cell; U+0000: an empty one.
    #[serde(serialize_with = "text")]
    pub chars: Vec<char>,
    pub advance: Vec<i32>,
}

fn text<S: Serializer>(chars: &[char], s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(&chars.iter().collect::<String>())
}

/// The pages of 256 glyphs of the versions before 26.x.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct UnicodePages {
    /// Page → pack, and the PNG file there.
    pub pages: BTreeMap<u32, (usize, usize, usize)>,
    /// The file with the 65536 sizes.
    pub sizes: &'static str,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Particles {
    pub w: u32,
    pub h: u32,
    pub sprites: BTreeMap<String, ParticleSprite>,
    pub particles: BTreeMap<String, Vec<String>>,
    /// Names by number (legacy family).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
}

/// A rectangle, and the frames when it is animated.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParticleSprite {
    pub at: [u32; 4],
    pub frames: Frames,
}

impl Serialize for ParticleSprite {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let [x, y, w, h] = self.at;
        if self.frames.is_empty() {
            (x, y, w, h).serialize(s)
        } else {
            (x, y, w, h, &self.frames).serialize(s)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json(v: &impl Serialize) -> String {
        serde_json::to_string(v).unwrap()
    }

    #[test]
    fn defaults_are_left_out() {
        let mut sprite = Sprite {
            w: 9,
            h: 9,
            ..Sprite::default()
        };
        assert_eq!(json(&sprite), r#"{"x":0,"y":0,"w":9,"h":9}"#);
        sprite.atlas = 1;
        sprite.nine = Some(Nine {
            border: [4; 4],
            size: [9, 9],
            stretch: false,
        });
        sprite.frames = vec![(0, 2), (1, 3)];
        assert_eq!(
            json(&sprite),
            r#"{"atlas":1,"x":0,"y":0,"w":9,"h":9,"nine":{"border":[4,4,4,4],"size":[9,9]},"frames":[[0,2],[1,3]]}"#
        );
        let mut particle = ParticleSprite {
            at: [1, 2, 8, 8],
            frames: Vec::new(),
        };
        assert_eq!(json(&particle), "[1,2,8,8]");
        particle.frames = vec![(0, 1)];
        assert_eq!(json(&particle), "[1,2,8,8,[[0,1]]]");
    }

    #[test]
    fn glyphs_are_one_text() {
        let set = GlyphSet {
            columns: 2,
            chars: vec!['A', '\0', '"', 'é'],
            advance: vec![6, 0, 4, 6],
            ..GlyphSet::default()
        };
        assert!(json(&set).contains(r#""chars":"A\u0000\"é","advance":[6,0,4,6]"#));
    }

    /// The page finds the pictures by the names in `gui-data.ts` (not part of the package).
    #[test]
    fn the_page_knows_the_same_files() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/web/src/shared/gui-data.ts");
        let Ok(ts) = std::fs::read_to_string(path) else {
            return;
        };
        for (name, list) in [
            ("GUI_ATLASES", &ATLASES[..]),
            ("IMAGE_PACKS", &IMAGE_PACKS),
            ("UNICODE_PACKS", &UNICODE_PACKS),
        ] {
            let names: Vec<String> = list.iter().map(|n| format!("'{n}'")).collect();
            let line = format!("export const {name} = [{}] as const;", names.join(", "));
            assert!(ts.contains(&line), "gui-data.ts: {line}");
        }
    }
}
