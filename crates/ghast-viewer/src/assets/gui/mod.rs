//! What the screen around the world is made of: sprites, containers, overlays, the sky's pictures, and
//! beside them the font, the texts and the particles. `data` has what comes out.
//!
//! One set of names for all versions: 26.x has a file for each picture, the older ones have sheets that
//! `sheets` cuts up.

pub mod data;
pub mod font;
pub mod lang;
pub mod particles;
mod sheets;

use std::collections::{BTreeMap, HashMap};
use std::io::Result;

use serde_json::Value;

use super::atlas;
use super::data::Alpha;
use super::items::facts;
use super::jar::Zip;
use super::png::{self, Image};
use super::store::Built;
use super::versions::{AssetVersion, Family};
use data::{ATLASES, Frames, Gui, IMAGE_PACKS, Nine, Sprite, Stars, UNICODE_PACKS, Waypoints};

const TEXTURES: &str = "assets/minecraft/textures/";
const SPRITES: &str = "assets/minecraft/textures/gui/sprites/";
/// Larger than any picture of the screen.
const MAX_SIDE: u32 = 1024;

/// Whether these files are made from this file of the jar.
#[must_use]
pub fn wants(name: &str) -> bool {
    let Some(name) = name.strip_prefix("assets/minecraft/") else {
        return false;
    };
    let folders = ["font/", "lang/", "particles/", "waypoint_style/"];
    let pictures = [
        "effect",
        "environment/",
        "font/",
        "gui/",
        "map/",
        "misc/",
        "mob_effect/",
        "particle/",
        // (the empty places of armour, and what was no particle texture yet)
        "item/empty_",
        "items/empty_",
        "entity/explosion.",
        "entity/sweep.",
    ];
    folders.iter().any(|f| name.starts_with(f))
        || name
            .strip_prefix("textures/")
            .is_some_and(|n| pictures.iter().any(|p| n.starts_with(p)))
}

/// The files of the screen, the font, the texts and the particles.
pub fn build(zip: &mut Zip, v: &'static AssetVersion) -> Result<Vec<Built>> {
    let file = |what, ext, body| Built { what, ext, body };
    let screen = screen(zip, v)?;
    let mut problems = screen.problems;
    let mut files = vec![file("gui", "json", serde_json::to_vec(&screen.gui)?)];
    let atlases = ATLASES.into_iter().zip(screen.atlases);
    files.extend(atlases.map(|(what, body)| file(what, "png", body)));
    let packs = IMAGE_PACKS.into_iter().zip(screen.packs);
    files.extend(packs.map(|(what, body)| file(what, "bin", body)));

    let text = font::text(zip, v)?;
    problems.extend(text.problems);
    files.push(file("font", "json", serde_json::to_vec(&text.fonts)?));
    files.push(file("fontImage", "png", text.image));
    if let Some((sizes, packs)) = text.unicode {
        files.push(file(font::SIZES, "bin", sizes));
        let packs = UNICODE_PACKS.into_iter().zip(packs);
        files.extend(packs.map(|(what, body)| file(what, "bin", body)));
    }

    let texts = lang::texts(zip)?;
    if texts.is_empty() {
        problems.push("no English texts".to_string());
    }
    files.push(file("lang", "json", serde_json::to_vec(&texts)?));

    let sparks = particles::particles(zip, v)?;
    problems.extend(sparks.problems);
    let particles = serde_json::to_vec(&sparks.particles)?;
    files.push(file("particles", "json", particles));
    files.push(file("particleAtlas", "png", sparks.atlas));
    if !problems.is_empty() {
        log::warn!(
            "[viewer] {} assets: {} pictures of the screen are missing",
            v.id,
            problems.len()
        );
        log::debug!("[viewer] {problems:?}");
    }
    Ok(files)
}

/// The files and what was not as expected.
#[derive(Debug)]
pub struct Screen {
    pub gui: Gui,
    /// PNG, in the order of [`ATLASES`].
    pub atlases: Vec<Vec<u8>>,
    /// In the order of [`IMAGE_PACKS`].
    pub packs: [Vec<u8>; IMAGE_PACKS.len()],
    pub problems: Vec<String>,
}

/// A picture of the jar by its path below `textures/`, and its mcmeta file.
fn read(zip: &mut Zip, name: &str) -> Result<Option<(Image, Value)>> {
    let Some(file) = zip.read(&format!("{TEXTURES}{name}.png"))? else {
        return Ok(None);
    };
    let Ok(image) = png::decode(&file) else {
        return Ok(None);
    };
    let meta = zip.read(&format!("{TEXTURES}{name}.png.mcmeta"))?;
    let meta = meta.and_then(|m| serde_json::from_slice(&m).ok());
    Ok(Some((image, meta.unwrap_or(Value::Null))))
}

fn size(v: &Value) -> Option<u32> {
    v.as_u64().and_then(|v| u32::try_from(v).ok())
}

/// Height of a frame, the playing order and whether frames are blended; the frames lie below each other.
/// `None`: the picture does not hold whole frames.
fn animation(image: &Image, meta: &Value) -> Option<(u32, Frames, bool)> {
    let anim = &meta["animation"];
    if !anim.is_object() {
        return Some((image.height, Vec::new(), false));
    }
    let (w, h) = (image.width, image.height);
    let height = size(&anim["height"]).unwrap_or_else(|| size(&anim["width"]).unwrap_or(w.min(h)));
    let count = h.checked_div(height).filter(|n| n * height == h)?;
    let every = size(&anim["frametime"]).unwrap_or(1).max(1);
    let frames: Frames = match anim["frames"].as_array() {
        None => (0..count).map(|i| (i, every)).collect(),
        Some(list) => {
            let frame = |f: &Value| match size(f) {
                Some(i) => Some((i, every)),
                None => Some((size(&f["index"])?, size(&f["time"]).unwrap_or(every).max(1))),
            };
            let known = list.iter().filter_map(frame);
            known.filter(|f| f.0 < count).collect()
        }
    };
    let blend = anim["interpolate"] == true && frames.len() > 1;
    Some((height, frames, blend))
}

/// How a sprite is drawn in another size.
fn scaling(meta: &Value, sprite: &mut Sprite) {
    let s = &meta["gui"]["scaling"];
    let (Some(w), Some(h)) = (size(&s["width"]), size(&s["height"])) else {
        return;
    };
    match s["type"].as_str() {
        Some("tile") => sprite.tile = Some([w, h]),
        Some("nine_slice") => {
            let b = &s["border"];
            let side = |key: &str| size(b).or_else(|| size(&b[key])).unwrap_or(0);
            sprite.nine = Some(Nine {
                border: ["left", "top", "right", "bottom"].map(side),
                size: [w, h],
                stretch: s["stretch_inner"] == true,
            });
        }
        _ => {}
    }
}

/// The atlas a sprite goes to; `None`: nothing of the viewer shows it.
fn atlas_of(name: &str) -> Option<usize> {
    let (folder, rest) = name.split_once('/').unwrap_or((name, ""));
    Some(match folder {
        "hud" | "boss_bar" | "mob_effect" => 0,
        "icon" if rest.starts_with("ping_") => 0,
        "container" | "tooltip" | "toast" | "book" => 1,
        "widget" if rest.starts_with("page_") => 1,
        "map" => 2,
        _ => return None,
    })
}

/// Collects sprites, then packs them.
#[derive(Default)]
struct Sheet {
    sprites: Vec<(String, Sprite, Image)>,
}

impl Sheet {
    /// `h`: the height of one frame; the picture may hold several.
    fn add(&mut self, name: &str, image: Image, h: u32, meta: &Value) {
        let Some(atlas) = atlas_of(name) else {
            return;
        };
        let mut sprite = Sprite {
            atlas,
            w: image.width,
            h,
            ..Sprite::default()
        };
        scaling(meta, &mut sprite);
        self.sprites.push((name.to_string(), sprite, image));
    }

    fn pack(mut self, gui: &mut Gui) -> Result<Vec<Vec<u8>>> {
        self.sprites.sort_by(|a, b| a.0.cmp(&b.0));
        let mut files = Vec::with_capacity(ATLASES.len());
        for atlas in 0..ATLASES.len() {
            let (mut names, mut pictures) = (Vec::new(), Vec::new());
            for (name, sprite, image) in &mut self.sprites {
                if sprite.atlas == atlas {
                    names.push((name.clone(), sprite.clone()));
                    pictures.push(std::mem::replace(image, atlas::blank(0, 0)));
                }
            }
            let (all, corners) = atlas::pack(&pictures)?;
            gui.atlases.push([all.width, all.height]);
            for ((name, mut sprite), (x, y)) in names.into_iter().zip(corners) {
                (sprite.x, sprite.y) = (x, y);
                gui.sprites.insert(name, sprite);
            }
            files.push(atlas::png(&all)?);
        }
        Ok(files)
    }
}

/// Everything of the screen but text and particles.
pub fn screen(zip: &mut Zip, v: &'static AssetVersion) -> Result<Screen> {
    let mut problems = Vec::new();
    let mut sheet = Sheet::default();
    if v.family == Family::Modern {
        files(zip, &mut sheet, &mut problems)?;
    } else {
        parts(zip, v, &mut sheet, &mut problems)?;
    }
    if v.family != Family::Legacy {
        for name in below(zip, &format!("{TEXTURES}mob_effect/")) {
            let name = format!("mob_effect/{name}");
            match read(zip, &name)? {
                Some((image, meta)) => {
                    let h = image.height;
                    sheet.add(&name, image, h, &meta);
                }
                None => problems.push(format!("{name}: no picture")),
            }
        }
    }
    let mut gui = Gui {
        atlases: Vec::new(),
        sprites: BTreeMap::new(),
        images: BTreeMap::new(),
        stars: Stars::VANILLA,
        waypoints: waypoints(zip)?,
    };
    let atlases = sheet.pack(&mut gui)?;
    let packs = images(zip, v, &mut gui, &mut problems)?;
    Ok(Screen {
        gui,
        atlases,
        packs,
        problems,
    })
}

/// The names of the PNG files in a folder and those below it, sorted.
fn below(zip: &Zip, folder: &str) -> Vec<String> {
    let name = |n: &str| Some(n.strip_prefix(folder)?.strip_suffix(".png")?.to_string());
    let mut names: Vec<String> = zip.names().filter_map(name).collect();
    names.sort_unstable();
    names
}

/// 26.x: a file for each sprite; the backgrounds are in files of 256 by 256.
fn files(zip: &mut Zip, sheet: &mut Sheet, problems: &mut Vec<String>) -> Result<()> {
    for name in below(zip, SPRITES) {
        if atlas_of(&name).is_none() {
            continue;
        }
        let read = read(zip, &format!("gui/sprites/{name}"))?;
        let fits = |(i, _): &(Image, Value)| i.width <= MAX_SIDE && i.height <= MAX_SIDE;
        let Some((image, meta)) = read.filter(fits) else {
            problems.push(format!("{name}: no usable picture"));
            continue;
        };
        let Some((h, frames, interpolate)) = animation(&image, &meta) else {
            problems.push(format!("{name}: no whole frames"));
            continue;
        };
        sheet.add(&name, image, h, &meta);
        if let Some((n, sprite, _)) = sheet.sprites.last_mut()
            && *n == name
        {
            (sprite.frames, sprite.interpolate) = (frames, interpolate);
        }
    }
    let backgrounds = below(zip, &format!("{TEXTURES}gui/container/"));
    let mut whole: Vec<(String, String)> = backgrounds
        .into_iter()
        // (the switcher is a menu of the client)
        .filter(|n| n != "gamemode_switcher")
        .map(|n| (format!("container/{n}"), format!("gui/container/{n}")))
        .collect();
    whole.push(("book".into(), "gui/book".into()));
    whole.push(("map/background".into(), "map/map_background".into()));
    let checkerboard = "map/map_background_checkerboard";
    whole.push(("map/background_checkerboard".into(), checkerboard.into()));
    for name in below(zip, &format!("{TEXTURES}map/decorations/")) {
        let name = format!("map/decorations/{name}");
        whole.push((name.clone(), name));
    }
    for (name, file) in whole {
        let Some((image, meta)) = read(zip, &file)? else {
            problems.push(format!("{file}: no picture"));
            continue;
        };
        // the backgrounds up to where something is, the icons as they are: they are drawn by their middle
        let (w, h) = match name.as_str() {
            "book" => (192.min(image.width), 192.min(image.height)),
            n if n.starts_with("container/") => atlas::used(&image),
            _ => (image.width, image.height),
        };
        match atlas::cut(&image, [0, 0, w, h]).filter(|i| i.width <= MAX_SIDE) {
            Some(image) => sheet.add(&name, image, h, &meta),
            None => problems.push(format!("{file}: empty")),
        }
    }
    Ok(())
}

/// Before: parts of sheets.
fn parts(
    zip: &mut Zip,
    v: &AssetVersion,
    sheet: &mut Sheet,
    problems: &mut Vec<String>,
) -> Result<()> {
    let mut all = sheets::parts(v);
    if v.family == Family::Legacy {
        for e in facts::effects(v) {
            if let Some((x, y)) = e.icon(v) {
                all.push((
                    format!("mob_effect/{}", e.name),
                    "container/inventory".to_string(),
                    [18 * x, 198 + 18 * y, 18, 18],
                ));
            }
        }
    }
    let mut open: HashMap<String, Option<Image>> = HashMap::new();
    for (name, file, at) in all {
        if !open.contains_key(&file) {
            let path = match file.strip_prefix('/') {
                Some(path) => path.to_string(),
                None => format!("gui/{file}"),
            };
            let image = read(zip, &path)?.map(|(i, _)| i);
            open.insert(file.clone(), image);
        }
        let image = open[&file].as_ref().and_then(|i| {
            // (a changed jar may have finer pictures: twice as many texels, or four times)
            let whole = sheet_size(&file);
            let k = (i.width / whole).max(1);
            atlas::cut(i, at.map(|c| c * k)).map(|i| shrink(i, k))
        });
        match image {
            Some(image) => sheet.add(&name, image, at[3], &Value::Null),
            None => problems.push(format!("{name}: not in {file}")),
        }
    }
    Ok(())
}

/// The width the rectangles in a sheet are counted in.
fn sheet_size(file: &str) -> u32 {
    match file {
        "container/villager2" => 512,
        "/map/map_icons" | "/map/map_background" | "/map/map_background_checkerboard" => 1 << 16,
        _ if file.contains("/empty_armor_slot_") => 16,
        _ => 256,
    }
}

/// Every k-th texel.
fn shrink(image: Image, k: u32) -> Image {
    if k <= 1 {
        return image;
    }
    let (width, height) = (image.width / k, image.height / k);
    let texel = |i: u32| image.texel(i % width * k, i / width * k);
    Image {
        width,
        height,
        rgba: (0..width * height).flat_map(texel).collect(),
    }
}

/// The styles of the points on the locator bar.
fn waypoints(zip: &mut Zip) -> Result<BTreeMap<String, Waypoints>> {
    let folder = "assets/minecraft/waypoint_style/";
    let name = |n: &str| Some(n.strip_prefix(folder)?.strip_suffix(".json")?.to_string());
    let names: Vec<String> = zip.names().filter_map(name).collect();
    let mut out = BTreeMap::new();
    for name in names {
        let file = zip.read(&format!("{folder}{name}.json"))?;
        let v: Value = file
            .and_then(|f| serde_json::from_slice(&f).ok())
            .unwrap_or_default();
        let sprites = v["sprites"].as_array().into_iter().flatten();
        let sprite = |s: &Value| {
            let name = s.as_str()?;
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            Some(format!("hud/locator_bar_dot/{name}"))
        };
        let style = Waypoints {
            near: size(&v["near_distance"]).unwrap_or(128),
            far: size(&v["far_distance"]).unwrap_or(332),
            sprites: sprites.filter_map(sprite).collect(),
        };
        if !style.sprites.is_empty() {
            out.insert(name, style);
        }
    }
    Ok(out)
}

// ---- images ------------------------------------------------------------------------------------

/// The phases of the moon in their order, a file each in 26.x.
const PHASES: [&str; 8] = [
    "full_moon",
    "waning_gibbous",
    "third_quarter",
    "waning_crescent",
    "new_moon",
    "waxing_crescent",
    "first_quarter",
    "waxing_gibbous",
];

/// Name, pack, and the files it may be, the newest first.
const IMAGES: [(&str, usize, &[&str]); 16] = [
    ("sun", 0, &["environment/celestial/sun", "environment/sun"]),
    ("end_flash", 0, &["environment/celestial/end_flash"]),
    ("end_sky", 0, &["environment/end_sky"]),
    ("clouds", 0, &["environment/clouds"]),
    ("rain", 0, &["environment/rain"]),
    ("snow", 0, &["environment/snow"]),
    ("forcefield", 1, &["misc/forcefield"]),
    ("shadow", 0, &["misc/shadow"]),
    (
        "glint_item",
        1,
        &["misc/enchanted_glint_item", "misc/enchanted_item_glint"],
    ),
    (
        "glint_armor",
        1,
        &["misc/enchanted_glint_armor", "misc/enchanted_item_glint"],
    ),
    ("underwater", 1, &["misc/underwater"]),
    ("powder_snow", 1, &["misc/powder_snow_outline"]),
    ("nausea", 1, &["misc/nausea"]),
    ("pumpkin", 1, &["misc/pumpkinblur"]),
    ("vignette", 1, &["misc/vignette"]),
    ("spyglass", 1, &["misc/spyglass_scope"]),
];

/// Pictures a version does not have.
fn is_newer(v: &AssetVersion, name: &str) -> bool {
    match name {
        "end_flash" | "powder_snow" | "spyglass" => v.family != Family::Modern,
        "nausea" => v.family == Family::Legacy,
        _ => false,
    }
}

fn images(
    zip: &mut Zip,
    v: &'static AssetVersion,
    gui: &mut Gui,
    problems: &mut Vec<String>,
) -> Result<[Vec<u8>; IMAGE_PACKS.len()]> {
    let mut packs: [Vec<u8>; IMAGE_PACKS.len()] = Default::default();
    let mut add = |name: &'static str, pack: usize, image: &Image, file: &[u8], meta: &Value| {
        let class = image.rgba.iter().skip(3).step_by(4).map(|a| match a {
            255 => Alpha::Solid,
            0 => Alpha::Cutout,
            _ => Alpha::Translucent,
        });
        let entry = data::Image {
            w: image.width,
            h: image.height,
            pack,
            at: packs[pack].len(),
            len: file.len(),
            alpha: class.max().unwrap_or_default(),
            blur: meta["texture"]["blur"] == true,
            clamp: meta["texture"]["clamp"] == true,
        };
        packs[pack].extend(file);
        gui.images.insert(name, entry);
    };
    let moon = moon(zip, v)?;
    match &moon {
        Some(moon) => add("moon", 0, moon, &atlas::png(moon)?, &Value::Null),
        None => problems.push("moon: no usable picture".to_string()),
    }
    for (name, pack, files) in IMAGES {
        if is_newer(v, name) {
            continue;
        }
        let mut found = None;
        for file in files {
            if found.is_none()
                && let Some((image, meta)) = read(zip, file)?
            {
                found = Some((image, meta));
            }
        }
        match found {
            // (written anew: smaller than the older files, and never anything but a picture)
            Some((image, meta)) => add(name, pack, &image, &atlas::png(&image)?, &meta),
            None => problems.push(format!("{name}: no picture")),
        }
    }
    Ok(packs)
}

/// The phases of the moon, four in a row.
fn moon(zip: &mut Zip, v: &AssetVersion) -> Result<Option<Image>> {
    if v.family != Family::Modern {
        let sheet = read(zip, "environment/moon_phases")?;
        return Ok(sheet.map(|s| s.0));
    }
    let mut all: Option<Image> = None;
    for (i, phase) in (0..).zip(PHASES) {
        let Some((image, _)) = read(zip, &format!("environment/celestial/moon/{phase}"))? else {
            return Ok(None);
        };
        let (w, h) = (image.width, image.height);
        if w > MAX_SIDE || h > MAX_SIDE {
            return Ok(None);
        }
        let all = all.get_or_insert_with(|| atlas::blank(4 * w, 2 * h));
        if (all.width, all.height) != (4 * w, 2 * h) {
            return Ok(None);
        }
        atlas::put(all, &image, i % 4 * w, i / 4 * h);
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::super::jar::tests::{scratch, zip};
    use super::super::png::tests::encode;
    use super::*;

    /// The screen from a jar with these files: pictures of one colour by size, and texts.
    fn made(
        v: &'static AssetVersion,
        png: &[(&str, [u32; 2], [u8; 4])],
        texts: &[(&str, &str)],
    ) -> Screen {
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for (name, [w, h], color) in png {
            let rgba = color.repeat((w * h) as usize);
            files.push((format!("{TEXTURES}{name}.png"), encode(*w, *h, &rgba)));
        }
        for (name, text) in texts {
            files.push((format!("assets/minecraft/{name}"), text.as_bytes().to_vec()));
        }
        let files: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
        let dir = scratch(&format!("gui-{}-{}", v.id, files.len()));
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), wants).unwrap();
        let out = screen(&mut jar, v).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        out
    }

    /// The first texel of a sprite in its atlas.
    fn color(s: &Screen, name: &str) -> [u8; 4] {
        let at = &s.gui.sprites[name];
        let atlas = png::decode(&s.atlases[at.atlas]).unwrap();
        assert_eq!([atlas.width, atlas.height], s.gui.atlases[at.atlas]);
        atlas.texel(at.x, at.y)
    }

    #[test]
    fn sprites_of_files() {
        let nine = r#"{"gui": {"scaling": {"type": "nine_slice", "width": 20, "height": 10,
            "border": {"left": 1, "top": 2, "right": 3}, "stretch_inner": true}}}"#;
        let frames = r#"{"animation": {"height": 5, "frametime": 3, "frames": [1, {"index": 0, "time": 9}, 7]}}"#;
        let phases: Vec<String> = PHASES
            .iter()
            .map(|p| format!("environment/celestial/moon/{p}"))
            .collect();
        let mut pictures = vec![
            ("gui/sprites/hud/hotbar", [182, 22], [1, 0, 0, 255]),
            ("gui/sprites/tooltip/frame", [20, 10], [2, 0, 0, 255]),
            ("gui/sprites/hud/arrow", [7, 10], [3, 0, 0, 255]),
            ("gui/sprites/hud/broken", [7, 11], [3, 0, 0, 255]),
            ("gui/sprites/friends/tab", [9, 9], [4, 0, 0, 255]),
            ("gui/container/anvil", [176, 166], [5, 0, 0, 255]),
            ("mob_effect/speed", [18, 18], [6, 0, 0, 255]),
            ("map/decorations/player", [8, 8], [7, 0, 0, 255]),
            ("misc/vignette", [16, 16], [8, 0, 0, 90]),
        ];
        for (i, p) in (0u8..).zip(&phases) {
            pictures.push((p, [32, 32], [100 + i, 0, 0, 255]));
        }
        let s = made(
            AssetVersion::ALL[6],
            &pictures,
            &[
                ("textures/gui/sprites/tooltip/frame.png.mcmeta", nine),
                ("textures/gui/sprites/hud/arrow.png.mcmeta", frames),
                ("textures/gui/sprites/hud/broken.png.mcmeta", frames),
                (
                    "textures/misc/vignette.png.mcmeta",
                    r#"{"texture": {"blur": true}}"#,
                ),
                (
                    "waypoint_style/bow.json",
                    r#"{"near_distance": 64, "sprites": ["minecraft:bowtie", "a"]}"#,
                ),
                ("waypoint_style/none.json", "{"),
            ],
        );
        let names: Vec<&str> = s.gui.sprites.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "container/anvil",
                "hud/arrow",
                "hud/hotbar",
                "map/decorations/player",
                "mob_effect/speed",
                "tooltip/frame"
            ]
        );
        for (name, red) in [
            ("hud/hotbar", 1),
            ("container/anvil", 5),
            ("mob_effect/speed", 6),
        ] {
            assert_eq!(color(&s, name), [red, 0, 0, 255], "{name}");
        }
        let frame = s.gui.sprites["tooltip/frame"].nine.unwrap();
        assert_eq!((frame.border, frame.size), ([1, 2, 3, 0], [20, 10]));
        assert!(frame.stretch);
        let arrow = &s.gui.sprites["hud/arrow"];
        assert_eq!((arrow.w, arrow.h), (7, 5));
        assert_eq!(
            arrow.frames,
            [(1, 3), (0, 9)],
            "without the one that is not there"
        );
        assert!(
            s.problems
                .contains(&"hud/broken: no whole frames".to_string())
        );

        let moon = &s.gui.images["moon"];
        assert_eq!((moon.w, moon.h, moon.pack), (128, 64, 0));
        let moon = png::decode(&s.packs[0][moon.at..moon.at + moon.len]).unwrap();
        assert_eq!(moon.texel(0, 0)[0], 100);
        assert_eq!(moon.texel(33, 32)[0], 105, "the sixth is the second below");
        let vignette = &s.gui.images["vignette"];
        assert!(vignette.blur && !vignette.clamp);
        assert_eq!((vignette.pack, vignette.alpha), (1, Alpha::Translucent));
        let bow = &s.gui.waypoints["bow"];
        assert_eq!((bow.near, bow.far), (64, 332));
        assert_eq!(bow.sprites[0], "hud/locator_bar_dot/bowtie");
        assert_eq!(s.gui.waypoints.len(), 1);
    }

    #[test]
    fn sprites_of_sheets() {
        let pictures = [
            ("gui/icons", [256, 256], [1, 0, 0, 255]),
            // (twice as fine as the client's own)
            ("gui/widgets", [512, 512], [2, 0, 0, 255]),
            ("gui/container/inventory", [256, 256], [3, 0, 0, 255]),
            ("items/empty_armor_slot_boots", [16, 16], [4, 0, 0, 255]),
            ("map/map_icons", [32, 32], [5, 0, 0, 255]),
            ("environment/moon_phases", [128, 64], [6, 0, 0, 255]),
        ];
        let s = made(AssetVersion::ALL[0], &pictures, &[]);
        for (name, red, [w, h]) in [
            ("hud/heart/hardcore_full", 1, [9, 9]),
            ("hud/hotbar", 2, [182, 22]),
            ("mob_effect/speed", 3, [18, 18]),
            ("container/inventory", 3, [176, 166]),
            ("container/slot/boots", 4, [16, 16]),
            ("map/decorations/frame", 5, [8, 8]),
        ] {
            assert_eq!(color(&s, name), [red, 0, 0, 255], "{name}");
            let at = &s.gui.sprites[name];
            assert_eq!([at.w, at.h], [w, h], "{name}");
        }
        assert_eq!(s.gui.images["moon"].w, 128);
        assert!(s.gui.waypoints.is_empty());
        let missing = |what: &str| s.problems.iter().any(|p| p.starts_with(what));
        assert!(missing("container/anvil:") && missing("sun:"));
        assert!(!missing("nausea"), "1.8.9 has none");
    }
}
