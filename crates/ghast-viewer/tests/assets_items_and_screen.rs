//! Items, sprites, fonts, texts and particles from real client jars; see `assets_from_jars.rs` for how to run
//! these:
//!
//! ```text
//! GHAST_VIEWER_JARS=<folder> cargo test -p ghast-viewer --test assets_items_and_screen -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ghast_viewer::assets::store::{AssetStore, Built};
use ghast_viewer::assets::versions::{AssetVersion, Family};
use ghast_viewer::assets::{build, gui, items};
use serde_json::Value;

fn jars() -> Vec<(&'static AssetVersion, PathBuf)> {
    let dir = std::env::var_os("GHAST_VIEWER_JARS").expect("GHAST_VIEWER_JARS: a folder of jars");
    let at = |v: &'static AssetVersion| (v, Path::new(&dir).join(format!("{}.jar", v.id)));
    let found: Vec<_> = AssetVersion::ALL
        .into_iter()
        .map(at)
        .filter(|(_, p)| p.is_file())
        .collect();
    assert!(!found.is_empty(), "no jar in {}", Path::new(&dir).display());
    found
}

/// The number for a version; those of 26.x patches differ a little and are listed one by one.
fn of<T: Copy>(v: &AssetVersion, by_version: [T; 7]) -> T {
    let i = AssetVersion::ALL.iter().position(|w| *w == v);
    by_version[i.expect("a known version")]
}

/// The leaves of an item's tree: models, and what the entity renderer draws.
fn leaves<'a>(node: &'a Value, models: &mut Vec<usize>, special: &mut Vec<&'a Value>) {
    if let Some(model) = node.as_u64() {
        models.push(model as usize);
        return;
    }
    match node["type"].as_str() {
        Some("model") => models.push(node["model"].as_u64().unwrap() as usize),
        Some("special") => {
            models.push(node["base"].as_u64().unwrap() as usize);
            special.push(&node["special"]);
        }
        Some("bundle/selected_item" | "empty") => {}
        _ => {
            let list = |key: &str| node[key].as_array().into_iter().flatten();
            let below = list("models")
                .chain(list("cases").map(|c| &c["model"]))
                .chain(list("entries").map(|e| &e["model"]))
                .chain(
                    ["on_true", "on_false", "fallback"]
                        .iter()
                        .filter_map(|k| node.get(k)),
                );
            let below: Vec<&Value> = below.collect();
            assert!(!below.is_empty(), "a node without a model: {node}");
            for n in below {
                leaves(n, models, special);
            }
        }
    }
}

/// Every item draws something that is there, and every number points at something.
#[test]
#[ignore = "needs client jars"]
fn every_item_can_be_drawn() {
    for (v, jar) in jars() {
        let mut zip = build::open(&jar).unwrap();
        let mut r = build::resolve(&mut zip, v).unwrap();
        let looks = items::items(&mut zip, v, &r.blocks, &mut r.textures).unwrap();
        let (block_textures, _) = r.textures.pack();
        let id = v.id;
        // the client of 1.12.2 asks for a model of the petrified slab that its jar does not have
        let expected: &[&str] = match id {
            "1.12.2" => &["item/old_wood_slab: no model item/old_wood_slab"],
            _ => &[],
        };
        assert_eq!(looks.problems, expected, "{id}");
        let out = serde_json::to_value(&looks.items).unwrap();
        let (models, textures) = (&out["models"], &out["textures"]);

        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        let (mut block, mut flat, mut boxes) = (0, 0, 0);
        for (name, node) in out["items"].as_object().unwrap() {
            let (mut used, mut special) = (Vec::new(), Vec::new());
            leaves(node, &mut used, &mut special);
            for s in &special {
                *kinds.entry(s["kind"].as_str().unwrap().into()).or_default() += 1;
            }
            for i in used {
                let m = &models[i];
                assert!(i > 0 || name == "old_wood_slab", "{id}: {name}");
                let drawn = ["block", "flat", "boxes"]
                    .iter()
                    .any(|k| m.get(k).is_some());
                let ok = drawn || !special.is_empty() || name == "air";
                assert!(ok, "{id}: {name} draws nothing");
            }
        }
        for m in models.as_array().unwrap() {
            let list = if m["blockTextures"] == true {
                block_textures.len()
            } else {
                textures.as_array().unwrap().len()
            };
            let texture = |t: &Value| {
                let t = t.as_u64().unwrap() as usize;
                assert!(t > 0 && t < list, "{id}: texture {t} of {m}");
            };
            if let Some(b) = m["block"].as_u64() {
                assert!((b as usize) < r.blocks.models.len());
                block += 1;
            }
            if let Some(l) = m["flat"].as_array() {
                l.iter().for_each(texture);
                flat += 1;
            }
            if let Some(l) = m["boxes"].as_array() {
                let faces = l.iter().filter_map(|e| e["faces"].as_object());
                faces
                    .flat_map(|f| f.values())
                    .for_each(|f| texture(&f["tex"]));
                boxes += 1;
            }
            let display = m["display"].as_u64().unwrap_or(0) as usize;
            assert!(display < out["displays"].as_array().unwrap().len(), "{id}");
        }
        let count = out["items"].as_object().unwrap().len();
        println!(
            "{id}: {count} items; models: {block} of blocks, {flat} flat, {boxes} with boxes; \
             {} textures; {kinds:?}",
            textures.as_array().unwrap().len()
        );
        assert_eq!(
            count,
            of(v, [522, 643, 975, 1506, 1537, 1658, 1686]),
            "{id}"
        );
        // (beds are blocks like others from 26.2 on)
        let beds = kinds.get("bed").copied().unwrap_or(0);
        assert_eq!(beds, of(v, [0, 32, 32, 32, 0, 0, 0]), "{id}");
        let known = [
            "banner",
            "bed",
            "chest",
            "conduit",
            "copper_golem_statue",
            "decorated_pot",
            "head",
            "shield",
            "shulker_box",
            "trident",
        ];
        assert!(kinds.keys().all(|k| known.contains(&k.as_str())), "{id}");
        assert_eq!(kinds["banner"], 16, "{id}");
        let worn = out["wear"].as_object().unwrap().len();
        assert_eq!(worn, of(v, [24, 41, 47, 75, 75, 75, 75]), "{id}");
        for name in out["foil"].as_array().unwrap() {
            let name = name.as_str().unwrap();
            let known =
                out["items"].get(name).is_some() || ["322:1", "golden_apple:1"].contains(&name);
            assert!(known, "{id}: {name}");
        }
        for name in out["ids"].as_object().into_iter().flatten().map(|i| i.1) {
            assert!(out["items"].get(name.as_str().unwrap()).is_some(), "{id}");
        }
    }
}

/// Things that look the same in all versions, and how a few items choose.
#[test]
#[ignore = "needs client jars"]
fn known_items_look_right() {
    for (v, jar) in jars() {
        let mut zip = build::open(&jar).unwrap();
        let mut r = build::resolve(&mut zip, v).unwrap();
        let looks = items::items(&mut zip, v, &r.blocks, &mut r.textures).unwrap();
        let out = serde_json::to_value(&looks.items).unwrap();
        let id = v.id;
        let item = |old: &str, new: &str| {
            let name = if v.family == Family::Legacy { old } else { new };
            out["items"][name].clone()
        };
        let model = |i: &Value| out["models"][i.as_u64().unwrap() as usize].clone();
        let shown = |m: &Value, place: &str| -> Vec<f64> {
            let t = &out["displays"][m["display"].as_u64().unwrap_or(0) as usize][place];
            let list = t.as_array().into_iter().flatten();
            list.map(|n| n.as_f64().unwrap()).collect()
        };
        let near = |a: &[f64], b: &[f64]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
        };

        let stone = model(&item("stone", "stone"));
        assert!(
            stone.get("block").is_some() && stone.get("front").is_none(),
            "{id}"
        );
        assert!(
            near(
                &shown(&stone, "ground"),
                &[0.0, 0.0, 0.0, 0.0, 0.1875, 0.0, 0.25, 0.25, 0.25]
            ),
            "{id}"
        );
        assert!((shown(&stone, "gui")[6] - 0.625).abs() < 1e-6, "{id}");
        let apple = model(&item("apple", "apple"));
        assert_eq!(
            (
                apple["front"].clone(),
                apple["flat"].as_array().unwrap().len()
            ),
            (true.into(), 1)
        );
        assert!(shown(&apple, "gui").is_empty(), "{id}: as it is");
        assert!(
            near(
                &shown(&apple, "ground"),
                &[0.0, 0.0, 0.0, 0.0, 0.125, 0.0, 0.5, 0.5, 0.5]
            ),
            "{id}"
        );

        let grass = item("grass", "grass_block");
        let green = grass["tints"][0].as_u64().unwrap();
        assert_eq!(green, 0x7c_bd6b, "{id}");
        let helmet = item("leather_helmet", "leather_helmet");
        let text = helmet.to_string();
        assert!(
            text.contains(r#""type":"dye""#) || text.contains(r#""dye""#),
            "{id}"
        );
        let bow = item("bow", "bow").to_string();
        assert!(bow.contains("use_duration"), "{id}");
        let compass = item("compass", "compass").to_string();
        assert!(compass.contains("spawn"), "{id}");
        assert_eq!(
            compass.contains("lodestone"),
            v.family != Family::Legacy,
            "{id}"
        );
        let needles = compass.matches("threshold").count();
        assert_eq!(needles, of(v, [32, 33, 66, 66, 66, 66, 66]), "{id}");
        let clock = item("clock", "clock").to_string();
        assert!(
            clock.contains("daytime") && clock.contains("random"),
            "{id}"
        );
        let chest = item("chest", "chest").to_string();
        assert_eq!(
            chest.contains("christmas"),
            v.family == Family::Modern,
            "{id}"
        );
    }
}

fn file<'a>(files: &'a [Built], what: &str) -> &'a Built {
    let found = files.iter().find(|f| f.what == what);
    found.unwrap_or_else(|| panic!("no {what}"))
}

fn parsed(files: &[Built], what: &str) -> Value {
    serde_json::from_slice(&file(files, what).body).unwrap()
}

/// Nothing of the screen is missing, and the pictures are where the lists say.
#[test]
#[ignore = "needs client jars"]
fn the_screen_is_complete() {
    for (v, jar) in jars() {
        let mut zip = build::open(&jar).unwrap();
        let id = v.id;
        let screen = gui::screen(&mut zip, v).unwrap();
        assert!(screen.problems.is_empty(), "{id}: {:?}", screen.problems);
        assert_eq!(
            screen.gui.sprites.len(),
            of(v, [139, 187, 253, 362, 362, 367, 367]),
            "{id}"
        );
        assert_eq!(
            screen.gui.images.len(),
            of(v, [13, 13, 14, 17, 17, 17, 17]),
            "{id}"
        );
        for (name, s) in &screen.gui.sprites {
            let [w, h] = screen.gui.atlases[s.atlas];
            let frames = s.frames.iter().map(|f| f.0 + 1).max().unwrap_or(1);
            assert!(s.x + s.w <= w && s.y + s.h * frames <= h, "{id}: {name}");
        }
        for name in [
            "hud/hotbar",
            "hud/hotbar_selection",
            "hud/heart/container",
            "hud/heart/withered_half",
            "hud/food_full_hunger",
            "hud/armor_half",
            "hud/air_bursting",
            "hud/crosshair",
            "hud/experience_bar_progress",
            "hud/jump_bar_background",
            "boss_bar/pink_progress",
            "icon/ping_1",
            "mob_effect/regeneration",
            "container/generic_54",
            "container/inventory",
            "container/slot/helmet",
            "container/furnace/lit_progress",
            "map/decorations/player",
        ] {
            assert!(screen.gui.sprites.contains_key(name), "{id}: {name}");
        }
        for (name, i) in &screen.gui.images {
            let png = &screen.packs[i.pack][i.at..i.at + i.len];
            assert!(png.starts_with(b"\x89PNG"), "{id}: {name}");
        }
        assert_eq!(
            screen.gui.waypoints.len(),
            of(v, [0, 0, 0, 2, 2, 2, 2]),
            "{id}"
        );
        assert_eq!(screen.gui.images["moon"].w, 128);

        let sparks = gui::particles::particles(&mut zip, v).unwrap();
        assert!(sparks.problems.is_empty(), "{id}: {:?}", sparks.problems);
        let p = &sparks.particles;
        let missing = p
            .particles
            .values()
            .flatten()
            .filter(|s| !p.sprites.contains_key(*s));
        assert_eq!(missing.count(), 0, "{id}");
        assert_eq!(p.particles["smoke"].len(), 8, "{id}");
        assert_eq!(p.particles["smoke"][0], "generic_7", "{id}");
        assert_eq!(p.particles["enchant"].len(), 26, "{id}");
        println!(
            "{id}: {} particles of {} sprites; not listed: {:?}",
            p.particles.len(),
            p.sprites.len(),
            gui::particles::unlisted(&zip, p)
        );
    }
}

/// The widths of the client's font; 1.13 made some signs narrower.
#[test]
#[ignore = "needs client jars"]
fn the_font_is_as_wide_as_the_clients() {
    for (v, jar) in jars() {
        let mut zip = build::open(&jar).unwrap();
        let id = v.id;
        let text = gui::font::text(&mut zip, v).unwrap();
        assert!(text.problems.is_empty(), "{id}: {:?}", text.problems);
        let font = &text.fonts.fonts["default"];
        let mut widths: BTreeMap<char, i32> = BTreeMap::new();
        for set in font.sets.iter().rev() {
            assert_eq!(set.chars.len(), set.advance.len());
            assert!(set.x + set.w * set.columns <= text.fonts.w, "{id}");
            let rows = (set.chars.len() as u32).div_ceil(set.columns);
            assert!(set.y + set.h * rows <= text.fonts.h, "{id}");
            let glyphs = set.chars.iter().copied().zip(set.advance.iter().copied());
            widths.extend(glyphs.filter(|g| g.0 != '\0'));
        }
        assert_eq!(font.spaces[&' '].0, 4.0, "{id}");
        let mut known = vec![
            (2, "!,.:;i|"),
            (3, "`l"),
            (4, "It[]"),
            (5, "<>fk"),
            (7, "@~"),
        ];
        known.push((
            6,
            "ABCDEFGHJKLMNOPQRSTUVWXYZabcdeghjmnopqrsuvwxyz0123456789#$%&+-/=?\\^_",
        ));
        if v.family == Family::Legacy {
            known.extend([(5, "\"()*{}"), (3, "'")]);
        } else {
            known.extend([(4, "\"()*{}"), (2, "'")]);
        }
        for (width, chars) in known {
            for c in chars.chars() {
                assert_eq!(widths[&c], width, "{id}: {c}");
            }
        }
        let pages = text.fonts.unicode.as_ref().map_or(0, |u| u.pages.len());
        assert_eq!(pages, of(v, [222, 222, 222, 0, 0, 0, 0]), "{id}");
        if let Some((sizes, _)) = &text.unicode {
            // (a Chinese and a Korean character fill their cells, a space in the pages has none)
            assert!(sizes[0x4e2d] & 15 >= 14 && sizes[0xd55c] & 15 >= 13, "{id}");
        }
        println!("{id}: {} characters, {pages} pages", widths.len());

        let texts = gui::lang::texts(&mut zip).unwrap();
        let key = |old: &str, new: &str| {
            let key = if v.family == Family::Legacy { old } else { new };
            texts[key].clone()
        };
        assert_eq!(
            key("tile.stone.stone.name", "block.minecraft.stone"),
            "Stone"
        );
        assert_eq!(texts["chat.type.text"], "<%s> %s", "{id}");
        let numbers = texts
            .values()
            .filter(|t| t.contains("%d") || t.contains("$d"));
        assert_eq!(numbers.count(), 0, "{id}");
        assert!(!texts.keys().any(|k| k.starts_with("options.")), "{id}");
        // (the language file of 26.x has old texts under keys that mean something else now)
        let changes = zip.read("assets/minecraft/lang/deprecated.json").unwrap();
        assert_eq!(changes.is_some(), v.family == Family::Modern, "{id}");
        if let Some(changes) = changes {
            let changes: Value = serde_json::from_slice(&changes).unwrap();
            let renamed = changes["renamed"].as_object().unwrap();
            let moved = renamed
                .iter()
                .filter(|(from, to)| to.as_str() != Some(from));
            for (from, _) in moved {
                assert!(!texts.contains_key(from), "{id}: {from}");
            }
            let template = "item.minecraft.dune_armor_trim_smithing_template";
            assert_eq!(texts[template], "Dune Armor Trim", "{id}");
            let effect = &texts["commands.effect.give.success.single"];
            assert_eq!(effect.matches("%s").count(), 2, "{id}: {effect}");
        }
    }
}

/// Writes the data sets as the bot serves them, unpacked, for work on the page without a bot:
/// `<folder>/v2/<version>.json` and the files it names.
///
/// ```text
/// GHAST_VIEWER_JARS=<folder> GHAST_VIEWER_OUT=<folder> cargo test -p ghast-viewer \
///     --test assets_items_and_screen write_the_files -- --ignored --nocapture
/// ```
#[test]
#[ignore = "needs client jars and a folder to write to"]
fn write_the_files() {
    let Some(out) = std::env::var_os("GHAST_VIEWER_OUT") else {
        println!("GHAST_VIEWER_OUT is not set: nothing written");
        return;
    };
    let out = Path::new(&out).join("v2");
    std::fs::create_dir_all(&out).unwrap();
    let cache = std::env::temp_dir().join(format!("ghast-assets-out-{}", std::process::id()));
    for (v, jar) in jars() {
        let set = AssetStore::new(&cache).jar_file(Some(jar)).get(v).unwrap();
        let manifest = format!("{}.json", v.id);
        for name in set.names().iter().chain([&manifest]) {
            let file = set.read(name).unwrap().unwrap().unpacked().unwrap();
            std::fs::write(out.join(name), file).unwrap();
        }
        println!("{}", out.join(manifest).display());
    }
    let _ = std::fs::remove_dir_all(&cache);
}

/// The names in the manifest's type are the ones that are built, and what a page loads first stays small.
#[test]
#[ignore = "needs client jars"]
fn files_and_first_load() {
    // (what the world, the hotbar and the chat need; the rest is fetched when something of it is shown)
    let first = [
        "blocks",
        "states",
        "blockPack",
        "biomes",
        "colormaps",
        "items",
        "itemPack",
        "gui",
        "guiHud",
        "skyPack",
        "font",
        "fontImage",
        "lang",
    ];
    let types = concat!(env!("CARGO_MANIFEST_DIR"), "/web/src/shared/data.ts");
    let types = std::fs::read_to_string(types).unwrap_or_default();
    for (v, jar) in jars() {
        let files = build::build(&jar, v).unwrap();
        let names: BTreeSet<&str> = files.iter().map(|f| f.what).collect();
        assert_eq!(names.len(), files.len(), "{}: a name twice", v.id);
        let (mut all, mut start) = (0, 0);
        for f in &files {
            let known = ["?: string;", ": string;"].map(|end| format!("    {}{end}", f.what));
            let listed = known.iter().any(|k| types.contains(k.as_str()));
            assert!(types.is_empty() || listed, "data.ts: {}", f.what);
            all += f.body.len();
        }
        for what in first {
            use std::io::Write as _;
            let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(&file(&files, what).body).unwrap();
            start += z.finish().unwrap().len();
        }
        println!(
            "{}: {} files, {} KB; first load {} KB gzipped",
            v.id,
            files.len(),
            all >> 10,
            start >> 10
        );
        assert!(start < 3 << 20, "{}: {start}", v.id);
        let gui = parsed(&files, "gui");
        assert!(gui["sprites"]["hud/hotbar"].is_object(), "{}", v.id);
    }
}
