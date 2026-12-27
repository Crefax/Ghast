//! Block entities the page draws: sign text, skulls, banners and flower pots, converted from the
//! block entities ghast keeps per column (`WorldConfig::with_block_entities(true)`).

use ghast_protocol::chat::nbt_to_plain_text;
use ghast_protocol::nbt::{AnonNbt, Compound, RawNbt, Tag};

use crate::protocol::{SignText, Tile, TileKind};
use crate::skins::parse_textures;
use ghast_world::{BlockEntity, Column};

/// One block entity as the page needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Entry {
    Sign([String; 4]),
    /// Skull type, floor rotation and a player skull's skin URL.
    Skull {
        skull: u8,
        rot: u8,
        url: Option<String>,
    },
    Banner {
        base: u8,
        patterns: Vec<(String, u8)>,
    },
    Pot {
        contents: String,
    },
}

/// The signs (with text) and tiles of a column. `block_name(id)` names a numeric flower pot
/// item; `skin(url)` turns a player skull's skin URL into its served path ('' while not here).
pub fn column_tiles(
    col: &Column,
    block_name: impl Fn(i32) -> Option<&'static str>,
    mut skin: impl FnMut(&str) -> String,
) -> (Vec<SignText>, Vec<Tile>) {
    let (mut signs, mut tiles) = (Vec::new(), Vec::new());
    for ([x, y, z], be) in col.block_entities() {
        let entry = match be {
            BlockEntity::Sign(lines) => Some(Entry::Sign(lines.clone().map(|l| chat_text(&l)))),
            BlockEntity::Nbt { nbt, .. } => RawNbt::from_bytes(nbt.clone())
                .ok()
                .and_then(|n| entry_from_nbt(&n, &block_name)),
            #[allow(unreachable_patterns)]
            _ => None,
        };
        let Some(entry) = entry else { continue };
        let (x, y, z) = (x & 15, y, z & 15);
        match entry {
            Entry::Sign(lines) => {
                if lines.iter().any(|l| !l.is_empty()) {
                    signs.push(SignText { x, y, z, lines });
                }
            }
            Entry::Skull { skull, rot, url } => tiles.push(Tile {
                x,
                y,
                z,
                kind: TileKind::Skull {
                    skull,
                    rot,
                    skin: url.as_deref().map(&mut skin).unwrap_or_default(),
                },
            }),
            Entry::Banner { base, patterns } => tiles.push(Tile {
                x,
                y,
                z,
                kind: TileKind::Banner { base, patterns },
            }),
            Entry::Pot { contents } => tiles.push(Tile {
                x,
                y,
                z,
                kind: TileKind::Pot { contents },
            }),
        }
    }
    (signs, tiles)
}

/// Whether a page state (1.8) is a head or a banner.
pub(crate) const fn is_head_or_banner(page: u16) -> bool {
    matches!(page >> 4, 144 | 176 | 177)
}

/// Whether the page draws a block (its 1.8 state) with what its block entity holds: a head, a
/// banner or a sign.
pub(crate) const fn draws_block_entity(page: u16) -> bool {
    matches!(page >> 4, 63 | 68) || is_head_or_banner(page)
}

/// The 1.8 dye damage of a colour name (1.13+ numbers them the other way round).
pub(crate) fn dye_damage(colour: &str) -> Option<u8> {
    const DYES: [&str; 16] = [
        "black",
        "red",
        "green",
        "brown",
        "blue",
        "purple",
        "cyan",
        "light_gray",
        "gray",
        "pink",
        "lime",
        "yellow",
        "light_blue",
        "magenta",
        "orange",
        "white",
    ];
    DYES.iter().position(|d| *d == colour).map(|i| i as u8)
}

/// 26.x banner pattern names → the codes 1.8 has for them (later patterns are left out).
pub(crate) const PATTERNS: [(&str, &str); 38] = [
    ("square_bottom_left", "bl"),
    ("square_bottom_right", "br"),
    ("square_top_left", "tl"),
    ("square_top_right", "tr"),
    ("stripe_bottom", "bs"),
    ("stripe_top", "ts"),
    ("stripe_left", "ls"),
    ("stripe_right", "rs"),
    ("stripe_center", "cs"),
    ("stripe_middle", "ms"),
    ("stripe_downright", "drs"),
    ("stripe_downleft", "dls"),
    ("small_stripes", "ss"),
    ("cross", "cr"),
    ("straight_cross", "sc"),
    ("triangle_bottom", "bt"),
    ("triangle_top", "tt"),
    ("triangles_bottom", "bts"),
    ("triangles_top", "tts"),
    ("diagonal_left", "ld"),
    ("diagonal_up_right", "rd"),
    ("diagonal_up_left", "lud"),
    ("diagonal_right", "rud"),
    ("circle", "mc"),
    ("rhombus", "mr"),
    ("half_vertical", "vh"),
    ("half_horizontal", "hh"),
    ("half_vertical_right", "vhr"),
    ("half_horizontal_bottom", "hhb"),
    ("border", "bo"),
    ("curly_border", "cbo"),
    ("gradient", "gra"),
    ("gradient_up", "gru"),
    ("bricks", "bri"),
    ("creeper", "cre"),
    ("skull", "sku"),
    ("flower", "flo"),
    ("mojang", "moj"),
];

/// Adds to a head or banner read from its block state what only the block entity has: a
/// banner's patterns and a player head's skin. `named`: the NBT root has a name (before 1.20.2).
pub(crate) fn add_block_entity(
    kind: &mut TileKind,
    be: &BlockEntity,
    named: bool,
    skin: impl FnOnce(&str) -> String,
) {
    if !matches!(
        kind,
        TileKind::Banner { .. } | TileKind::Skull { skull: 3, .. }
    ) {
        return;
    }
    let root = root(be, named);
    let Some(c) = root.as_ref().and_then(Tag::as_compound) else {
        return;
    };
    match kind {
        TileKind::Banner { patterns, .. } => *patterns = state_banner_patterns(c),
        TileKind::Skull { skin: path, .. } => {
            if let Some(url) = state_head_url(c) {
                *path = skin(&url);
            }
        }
        TileKind::Pot { .. } => {}
    }
}

/// The root tag of a block entity's NBT.
fn root(be: &BlockEntity, named: bool) -> Option<Tag> {
    let BlockEntity::Nbt { nbt, .. } = be else {
        return None;
    };
    if named {
        let nbt = RawNbt::from_bytes(nbt.clone()).and_then(|n| n.parse());
        nbt.ok().flatten().map(|n| n.tag)
    } else {
        let nbt = AnonNbt::from_bytes(nbt.clone()).and_then(|n| n.parse());
        nbt.ok().flatten()
    }
}

/// The lines of a sign (plain text): 1.16.5 `Text1` … `Text4` (JSON), 26.x the front's
/// `messages` (components; the page draws one side). `None` without any text. `named` as in
/// [`add_block_entity`].
pub(crate) fn sign_lines(be: &BlockEntity, named: bool) -> Option<[String; 4]> {
    let root = root(be, named)?;
    let c = root.as_compound()?;
    let lines = if named {
        ["Text1", "Text2", "Text3", "Text4"]
            .map(|k| string(c.get(k)).map(chat_text).unwrap_or_default())
    } else {
        let messages = list(c.get("front_text")?.as_compound()?.get("messages"));
        std::array::from_fn(|i| {
            let line = messages.get(i).and_then(|m| AnonNbt::from_tag(m).ok());
            line.map_or_else(String::new, |l| strip_codes(&nbt_to_plain_text(&l)))
        })
    };
    lines.iter().any(|l| !l.is_empty()).then_some(lines)
}

/// A banner's patterns as 1.8 codes and dye damages: 1.16.5 `Patterns` (the codes, colours
/// numbered from white) or 26.x `patterns` (names).
fn state_banner_patterns(c: &Compound) -> Vec<(String, u8)> {
    let old = list(c.get("Patterns"))
        .iter()
        .filter_map(Tag::as_compound)
        .filter_map(|p| {
            let code = string(p.get("Pattern"))?;
            Some((code.to_string(), 15 - (num(p.get("Color")) & 15) as u8))
        });
    let new = list(c.get("patterns"))
        .iter()
        .filter_map(Tag::as_compound)
        .filter_map(|p| {
            let name = string(p.get("pattern"))?;
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            let code = PATTERNS.iter().find(|k| k.0 == name)?.1;
            Some((code.to_string(), dye_damage(string(p.get("color"))?)?))
        });
    old.chain(new).collect()
}

/// The skin URL of a player head: 1.16.5 `SkullOwner` (as 1.8's `Owner`), 26.x `profile`.
fn state_head_url(c: &Compound) -> Option<String> {
    if let Some(owner) = c.get("SkullOwner") {
        return owner_url(owner.as_compound()?);
    }
    let profile = c.get("profile")?.as_compound()?;
    list(profile.get("properties"))
        .iter()
        .filter_map(Tag::as_compound)
        .filter(|p| string(p.get("name")) == Some("textures"))
        .find_map(|p| parse_textures(string(p.get("value"))?)?.skin)
}

/// Plain text of a 1.8 sign line (a chat component as JSON, or plain), formatting codes removed.
#[must_use]
pub fn chat_text(raw: &str) -> String {
    fn walk(v: &serde_json::Value, out: &mut String) {
        match v {
            serde_json::Value::String(s) => out.push_str(s),
            serde_json::Value::Number(n) => out.push_str(&n.to_string()),
            serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            serde_json::Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
            serde_json::Value::Object(o) => {
                if let Some(t) = o.get("text") {
                    match t {
                        serde_json::Value::String(s) => out.push_str(s),
                        serde_json::Value::Null => {}
                        other => out.push_str(&other.to_string()),
                    }
                }
                if let Some(serde_json::Value::Array(e)) = o.get("extra") {
                    e.iter().for_each(|c| walk(c, out));
                }
            }
            serde_json::Value::Null => {}
        }
    }
    let text = match serde_json::from_str::<serde_json::Value>(raw) {
        Ok(v) => {
            let mut s = String::new();
            walk(&v, &mut s);
            s
        }
        Err(_) => raw.to_string(),
    };
    strip_codes(&text)
}

/// Removes `§x` formatting codes.
#[must_use]
pub fn strip_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '§' {
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// The wood names in planks / sapling order.
pub const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];

/// The flower pot's blockstates "contents" from its block entity (the item's block name, with
/// or without `minecraft:`, and its data value). Unknown plants: `"empty"`.
#[must_use]
pub fn pot_contents(item: &str, data: i32) -> String {
    let name = item.strip_prefix("minecraft:").unwrap_or(item);
    let flowers = [
        "rose",
        "blue_orchid",
        "allium",
        "houstonia",
        "red_tulip",
        "orange_tulip",
        "white_tulip",
        "pink_tulip",
        "oxeye_daisy",
    ];
    let s = match name {
        "red_flower" => usize::try_from(data)
            .ok()
            .and_then(|i| flowers.get(i))
            .copied()
            .unwrap_or("empty")
            .to_string(),
        "yellow_flower" => "dandelion".into(),
        "sapling" => format!(
            "{}_sapling",
            WOODS.get((data & 7) as usize).copied().unwrap_or("oak")
        ),
        "tallgrass" => (if data == 2 { "fern" } else { "empty" }).into(),
        "deadbush" => "dead_bush".into(),
        "cactus" => "cactus".into(),
        "red_mushroom" => "mushroom_red".into(),
        "brown_mushroom" => "mushroom_brown".into(),
        _ => "empty".into(),
    };
    if name == "sapling" && WOODS.get((data & 7) as usize).is_none() {
        return "empty".into();
    }
    s
}

pub(crate) fn num(t: Option<&Tag>) -> i32 {
    match t {
        Some(Tag::Byte(v)) => i32::from(*v),
        Some(Tag::Short(v)) => i32::from(*v),
        Some(Tag::Int(v)) => *v,
        Some(Tag::Long(v)) => *v as i32,
        Some(Tag::Float(v)) => *v as i32,
        Some(Tag::Double(v)) => *v as i32,
        Some(Tag::String(s)) => s.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn string(t: Option<&Tag>) -> Option<&str> {
    match t {
        Some(Tag::String(s)) => Some(s),
        _ => None,
    }
}

pub(crate) fn list(t: Option<&Tag>) -> &[Tag] {
    match t {
        Some(Tag::List(l)) => &l.items,
        _ => &[],
    }
}

/// The skin URL of a player skull's `Owner.Properties.textures`.
fn skull_url(c: &Compound) -> Option<String> {
    owner_url(c.get("Owner")?.as_compound()?)
}

/// The skin URL in a game profile compound (`Properties.textures`).
pub(crate) fn owner_url(owner: &Compound) -> Option<String> {
    let props = owner.get("Properties")?.as_compound()?;
    list(props.get("textures"))
        .iter()
        .filter_map(Tag::as_compound)
        .find_map(|p| parse_textures(string(p.get("Value"))?)?.skin)
}

/// The entry for a 1.8 `tile_entity_data` NBT (skull, banner, flower pot), `None` for other
/// block entities. `block_name(id)` names a numeric flower pot item.
#[must_use]
pub fn entry_from_nbt(
    nbt: &RawNbt,
    block_name: &impl Fn(i32) -> Option<&'static str>,
) -> Option<Entry> {
    let root = nbt.parse().ok()??;
    let c = root.tag.as_compound()?;
    let id = string(c.get("id")).unwrap_or("");
    // 1.12 / 1.16.5 signs come with the chunk (1.8 ones as `update_sign`)
    if c.get("Text1").is_some() {
        let line = |k: &str| string(c.get(k)).map(chat_text).unwrap_or_default();
        return Some(Entry::Sign([
            line("Text1"),
            line("Text2"),
            line("Text3"),
            line("Text4"),
        ]));
    }
    if id == "Skull" || c.get("SkullType").is_some() {
        let skull = num(c.get("SkullType")).clamp(0, 255) as u8;
        let url = if skull == 3 { skull_url(c) } else { None };
        return Some(Entry::Skull {
            skull,
            rot: (num(c.get("Rot")) & 15) as u8,
            url,
        });
    }
    if id == "Banner" || c.get("Base").is_some() || c.get("Patterns").is_some() {
        let patterns = list(c.get("Patterns"))
            .iter()
            .filter_map(Tag::as_compound)
            .filter_map(|p| {
                let name = string(p.get("Pattern"))?;
                (!name.is_empty()).then(|| (name.to_string(), (num(p.get("Color")) & 15) as u8))
            })
            .collect();
        return Some(Entry::Banner {
            base: (num(c.get("Base")) & 15) as u8,
            patterns,
        });
    }
    if id == "FlowerPot" || c.get("Item").is_some() {
        let name = match c.get("Item") {
            Some(Tag::String(s)) => s.clone(),
            Some(t) => block_name(num(Some(t))).unwrap_or("").to_string(),
            None => String::new(),
        };
        let contents = pot_contents(&name, num(c.get("Data")));
        return (contents != "empty").then_some(Entry::Pot { contents });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_lines_are_plain_text() {
        assert_eq!(
            chat_text(r#"{"text":"§aHi ","extra":[{"text":"there"},"!"]}"#),
            "Hi there!"
        );
        assert_eq!(chat_text("\"plain\""), "plain");
        assert_eq!(chat_text("not json §cred"), "not json red");
        assert_eq!(chat_text(r#"{"extra":[{"text":"a"}],"text":""}"#), "a");
    }

    /// Only the block entity has a banner's patterns and a player head's skin: 1.16.5 (named
    /// root) and 26.x (unnamed root) formats. `{"textures":{"SKIN":{"url":"http://t/1"}}}`.
    #[test]
    fn state_tiles_take_patterns_and_skins_from_the_block_entity() {
        use ghast_protocol::nbt::{List, NamedTag};
        const TEXTURES: &str = "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90LzEifX19";
        let text = |s: &str| Tag::String(s.into());
        let map = |l: Vec<(&str, Tag)>| {
            Tag::Compound(Compound(
                l.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
            ))
        };
        let many = |l: Vec<Tag>| {
            Tag::List(List {
                elem_type: 10,
                items: l,
            })
        };
        let read = |mut kind: TileKind, tag: Tag, named: bool| {
            let nbt = if named {
                let root = NamedTag {
                    name: String::new(),
                    tag,
                };
                RawNbt::from_named(&root).unwrap().as_bytes().clone()
            } else {
                AnonNbt::from_tag(&tag).unwrap().as_bytes().clone()
            };
            let be = BlockEntity::Nbt { action: 0, nbt };
            add_block_entity(&mut kind, &be, named, |url| format!("served {url}"));
            kind
        };
        let banner = |patterns: &[(&str, u8)]| TileKind::Banner {
            base: 4,
            patterns: patterns.iter().map(|p| (p.0.to_string(), p.1)).collect(),
        };
        let head = |skull: u8, skin: &str| TileKind::Skull {
            skull,
            rot: 7,
            skin: skin.into(),
        };

        // 1.16.5: 0 is white, 14 red
        let layer = |code: &str, colour: i32| {
            map(vec![("Pattern", text(code)), ("Color", Tag::Int(colour))])
        };
        let nbt = map(vec![(
            "Patterns",
            many(vec![layer("cre", 0), layer("bo", 14)]),
        )]);
        assert_eq!(
            read(banner(&[]), nbt, true),
            banner(&[("cre", 15), ("bo", 1)])
        );
        let owner = |value: Tag| map(vec![("Properties", map(vec![("textures", value)]))]);
        let nbt = map(vec![(
            "SkullOwner",
            owner(many(vec![map(vec![("Value", text(TEXTURES))])])),
        )]);
        assert_eq!(
            read(head(3, ""), nbt.clone(), true),
            head(3, "served http://t/1")
        );
        // no other head has an owner
        assert_eq!(read(head(4, ""), nbt, true), head(4, ""));

        // 26.x: names; one 1.8 does not have is left out
        let layer =
            |name: &str, colour: &str| map(vec![("pattern", text(name)), ("color", text(colour))]);
        let nbt = map(vec![(
            "patterns",
            many(vec![
                layer("minecraft:creeper", "white"),
                layer("minecraft:guster", "red"),
                layer("minecraft:border", "light_blue"),
            ]),
        )]);
        assert_eq!(
            read(banner(&[]), nbt, false),
            banner(&[("cre", 15), ("bo", 12)])
        );
        let property = map(vec![("name", text("textures")), ("value", text(TEXTURES))]);
        let nbt = map(vec![(
            "profile",
            map(vec![("properties", many(vec![property]))]),
        )]);
        assert_eq!(read(head(3, ""), nbt, false), head(3, "served http://t/1"));
        assert_eq!(
            read(head(3, ""), map(vec![("profile", text("name"))]), false),
            head(3, "")
        );
    }

    #[test]
    fn signs_from_the_chunk() {
        use ghast_protocol::nbt::{Compound, NamedTag};
        let text = |s: &str| Tag::String(s.into());
        let nbt = RawNbt::from_named(&NamedTag {
            name: String::new(),
            tag: Tag::Compound(Compound(vec![
                ("id".into(), text("minecraft:sign")),
                ("Text1".into(), text(r#"{"text":"Hello"}"#)),
                ("Text2".into(), text(r#"{"text":""}"#)),
                (
                    "Text3".into(),
                    text(r#"{"extra":[{"text":"a"}],"text":"b "}"#),
                ),
                ("Text4".into(), text("\"\"")),
            ])),
        })
        .unwrap();
        assert_eq!(
            entry_from_nbt(&nbt, &|_| None),
            Some(Entry::Sign([
                "Hello".into(),
                String::new(),
                "b a".into(),
                String::new()
            ]))
        );
    }

    #[test]
    fn pot_contents_match_the_blockstates() {
        assert_eq!(pot_contents("minecraft:red_flower", 4), "red_tulip");
        assert_eq!(pot_contents("red_flower", 20), "empty");
        assert_eq!(pot_contents("minecraft:sapling", 5), "dark_oak_sapling");
        assert_eq!(pot_contents("tallgrass", 2), "fern");
        assert_eq!(pot_contents("tallgrass", 1), "empty");
        assert_eq!(pot_contents("minecraft:stone", 0), "empty");
    }
}
