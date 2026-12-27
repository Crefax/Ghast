//! Biome colours: from the data files in a 26.x jar, else from what the client has in code; and the
//! colour maps of grass and leaves.

use std::io::Result;

use ghast_data::BiomeInfo;
use serde_json::{Map, Value, json};

use super::data::{Biome, Biomes, Num};
use super::jar::Zip;
use super::png;
use super::versions::{AssetVersion, Family};

const BIOMES: &str = "data/minecraft/worldgen/biome/";
const VISUAL: &str = "minecraft:visual/";
/// The colour maps in the order of their file.
const MAPS: [&str; 3] = ["grass", "foliage", "dry_foliage"];
/// Bytes of one colour map.
const MAP_SIZE: usize = 256 * 256 * 3;

/// The biomes of a version.
pub fn biomes(zip: &mut Zip, v: &AssetVersion) -> Result<Biomes> {
    let list = match v.id {
        "1.8.9" => ghast_data::v1_8::biomes(),
        "1.12.2" => ghast_data::v1_12::biomes(),
        "1.16.5" => ghast_data::v1_16_5::biomes(),
        _ => return from_jar(zip),
    };
    let biomes = list.iter().map(|b| from_code(v.family, b)).collect();
    Ok(Biomes { biomes })
}

/// The colour maps one after the other, RGB; one the version does not have is black.
pub fn colormaps(zip: &mut Zip) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(MAPS.len() * MAP_SIZE);
    for (i, name) in MAPS.iter().enumerate() {
        let file = zip.read(&format!("assets/minecraft/textures/colormap/{name}.png"))?;
        if let Some(Ok(map)) = file.as_deref().map(png::decode)
            && (map.width, map.height) == (256, 256)
        {
            out.extend(map.rgba.chunks(4).flat_map(|t| &t[..3]));
        }
        out.resize((i + 1) * MAP_SIZE, 0);
    }
    Ok(out)
}

// ---- 26.x --------------------------------------------------------------------------------------

/// `#rrggbb`, or the number.
fn color(v: &Value) -> Option<u32> {
    match v {
        Value::String(s) => u32::from_str_radix(s.strip_prefix('#')?, 16).ok(),
        _ => Some(v.as_i64()? as u32 & 0xff_ffff),
    }
}

fn parse(name: &str, json: &Value) -> Biome {
    let effects = &json["effects"];
    let number = |k: &str| Num(json[k].as_f64().unwrap_or(0.5));
    let mut visual = Map::new();
    for (key, v) in json["attributes"].as_object().into_iter().flatten() {
        if let Some(key) = key.strip_prefix(VISUAL) {
            visual.insert(key.to_string(), v.clone());
        }
    }
    Biome {
        name: name.to_string(),
        id: None,
        temperature: number("temperature"),
        downfall: number("downfall"),
        precipitation: json["has_precipitation"] != false,
        grass: color(&effects["grass_color"]),
        foliage: color(&effects["foliage_color"]),
        dry_foliage: color(&effects["dry_foliage_color"]),
        grass_modifier: match effects["grass_color_modifier"].as_str() {
            Some("swamp") => Some("swamp"),
            Some("dark_forest") => Some("dark_forest"),
            _ => None,
        },
        water: color(&effects["water_color"]).unwrap_or(WATER),
        visual,
    }
}

fn from_jar(zip: &mut Zip) -> Result<Biomes> {
    let name = |n: &str| Some(n.strip_prefix(BIOMES)?.strip_suffix(".json")?.to_string());
    let mut names: Vec<String> = zip.names().filter_map(name).collect();
    names.sort_unstable();
    let mut out = Biomes::default();
    for n in names {
        if let Some(file) = zip.read(&format!("{BIOMES}{n}.json"))?
            && let Ok(json) = serde_json::from_slice(&file)
        {
            out.biomes.push(parse(&n, &json));
        }
    }
    Ok(out)
}

// ---- before ------------------------------------------------------------------------------------

/// The water of most biomes since 1.13.
const WATER: u32 = 0x3f_76e4;
const WATER_FOG: u32 = 0x05_0533;
const FOG: u32 = 0xc0_d8ff;

/// The sky over a biome of this temperature (1.16.5): a blue that turns a little with it.
fn sky(temperature: f32) -> u32 {
    let t = (temperature / 3.0).clamp(-1.0, 1.0);
    let (hue, saturation) = (0.622_222_24 - t * 0.05, 0.5 + t * 0.1);
    // (the hue stays between 3/6 and 4/6: from cyan to blue)
    let into = hue * 6.0 - 3.0;
    let byte = |c: f32| (c * 255.0) as u32;
    byte(1.0 - saturation) << 16 | byte(1.0 - into * saturation) << 8 | 255
}

/// What the client has in code, by the names of 1.13 to 1.17 (ghast-data has the older versions'
/// biomes under them too).
fn from_code(family: Family, b: &BiomeInfo) -> Biome {
    let name = b.name;
    let has = |part: &str| name.contains(part);
    let mut out = Biome {
        name: name.to_string(),
        id: Some(b.id),
        // (as the decimal the table has, not as its float)
        temperature: Num(b.temperature.to_string().parse().unwrap_or(0.5)),
        downfall: Num(b.rainfall.to_string().parse().unwrap_or(0.5)),
        precipitation: b.precipitation != "none",
        ..Biome::default()
    };
    if has("swamp") {
        out.foliage = Some(0x6a_7039);
        out.grass_modifier = Some("swamp");
    } else if has("badlands") {
        out.grass = Some(0x90_814d);
        out.foliage = Some(0x9e_814d);
    } else if has("dark_forest") {
        out.grass_modifier = Some("dark_forest");
    }
    if family == Family::Legacy {
        // a factor on a texture that is blue already
        out.water = if has("swamp") { 0xe0_ffae } else { 0xff_ffff };
        return out;
    }
    let (water, water_fog) = match name {
        "frozen_ocean" | "deep_frozen_ocean" | "frozen_river" => (0x39_38c9, WATER_FOG),
        "cold_ocean" | "deep_cold_ocean" | "snowy_beach" => (0x3d_57d6, WATER_FOG),
        _ if has("snowy_taiga") => (0x3d_57d6, WATER_FOG),
        "lukewarm_ocean" | "deep_lukewarm_ocean" => (0x45_adf2, 0x04_1633),
        "warm_ocean" | "deep_warm_ocean" => (0x43_d5ee, 0x04_1f33),
        _ if has("swamp") => (0x61_7b64, 0x23_2317),
        "basalt_deltas" => (WATER, 0x42_3e42),
        _ => (WATER, WATER_FOG),
    };
    out.water = water;
    // (the void is only listed under the end)
    let end = b.dimension == "end" && name != "the_void";
    let fog = match name {
        "nether_wastes" => 0x33_0808,
        "soul_sand_valley" => 0x1b_4745,
        "basalt_deltas" => 0x68_5f70,
        "crimson_forest" => 0x33_0303,
        "warped_forest" => 0x1a_051a,
        _ if end => 0xa0_80a0,
        _ => FOG,
    };
    let sky = if end { 0 } else { sky(b.temperature) };
    for (key, c) in [
        ("sky_color", sky),
        ("fog_color", fog),
        ("water_fog_color", water_fog),
    ] {
        out.visual.insert(key.into(), json!(format!("#{c:06x}")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::jar::tests::{scratch, zip};
    use super::super::png::tests::encode;
    use super::*;

    fn named<'a>(b: &'a Biomes, name: &str) -> &'a Biome {
        b.biomes.iter().find(|b| b.name == name).unwrap()
    }

    #[test]
    fn a_jar_with_biomes_and_colour_maps() {
        let dir = scratch("biomes");
        let swamp = r##"{"temperature": 0.8, "downfall": 0.9, "has_precipitation": true,
            "effects": {"water_color": "#617b64", "foliage_color": 6975545, "grass_color_modifier": "swamp"},
            "attributes": {"minecraft:visual/sky_color": "#78a7ff", "minecraft:audio/music": 1,
                "minecraft:visual/water_fog_end_distance": {"argument": 0.85, "modifier": "multiply"}}}"##;
        let map = encode(256, 256, &[1, 2, 3, 255].repeat(65536));
        let files: [(&str, &[u8]); 3] = [
            ("data/minecraft/worldgen/biome/swamp.json", swamp.as_bytes()),
            (
                "data/minecraft/worldgen/biome/void.json",
                br#"{"has_precipitation": false}"#,
            ),
            ("assets/minecraft/textures/colormap/foliage.png", &map),
        ];
        std::fs::write(dir.join("x.jar"), zip(&files)).unwrap();
        let mut jar = Zip::open(&dir.join("x.jar"), |_| true).unwrap();
        let b = biomes(&mut jar, AssetVersion::ALL[6]).unwrap();
        assert_eq!(b.biomes.len(), 2);
        let swamp = serde_json::to_value(named(&b, "swamp")).unwrap();
        assert_eq!(
            swamp,
            json!({"name": "swamp", "temperature": 0.8, "downfall": 0.9, "water": 0x61_7b64,
                "foliage": 0x6a_7039, "grassModifier": "swamp", "visual": {"sky_color": "#78a7ff",
                "water_fog_end_distance": {"argument": 0.85, "modifier": "multiply"}}})
        );
        assert!(!named(&b, "void").precipitation);
        let maps = colormaps(&mut jar).unwrap();
        assert_eq!(maps.len(), 3 * MAP_SIZE);
        assert_eq!(maps[MAP_SIZE..MAP_SIZE + 4], [1, 2, 3, 1]);
        assert_eq!((maps[0], maps[2 * MAP_SIZE]), (0, 0), "not in the jar");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn biomes_the_client_has_in_code() {
        let mut none = {
            let path = scratch("biomes-none").join("x.jar");
            std::fs::write(&path, zip(&[])).unwrap();
            Zip::open(&path, |_| true).unwrap()
        };
        let mut of = |i: usize| biomes(&mut none, AssetVersion::ALL[i]).unwrap();
        let (v1_8, v1_16) = (of(0), of(2));
        assert_eq!(named(&v1_8, "swamp_hills").water, 0xe0_ffae);
        assert_eq!(named(&v1_8, "plains").water, 0xff_ffff);
        assert_eq!(named(&v1_8, "eroded_badlands").grass, Some(0x90_814d));
        assert!(named(&v1_8, "plains").visual.is_empty());
        let plains = named(&v1_16, "plains");
        assert_eq!((plains.id, plains.temperature), (Some(1), Num(0.8)));
        assert_eq!(plains.visual["sky_color"], "#78a7ff");
        assert_eq!(plains.visual["fog_color"], "#c0d8ff");
        assert_eq!(named(&v1_16, "desert").visual["sky_color"], "#6eb1ff");
        assert_eq!(named(&v1_16, "end_midlands").visual["sky_color"], "#000000");
        assert_eq!(named(&v1_16, "warm_ocean").water, 0x43_d5ee);
        assert!(!named(&v1_16, "desert").precipitation);
    }
}
