//! Tiles of wire revision 2: what a block entity adds to its block's state, reduced to what the
//! page draws and in one shape for every version (`docs/protocol.md` lists the kinds). The block
//! says what to look for; most block entities have nothing to show.

use ghast_protocol::nbt::{AnonNbt, Compound, RawNbt, Tag};
use ghast_world::BlockEntity;
use serde_json::{Map, Value, json};

use crate::limits;
use crate::skins::parse_textures;
use crate::tiles::{PATTERNS, list, num, owner_url, pot_contents, string};
use crate::version::Version;

/// The dyes in the order of 1.13 and later (0 white); before, NBT counts from black.
const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

/// Whether a block's look depends on its block entity.
pub(crate) fn has_tile(block: &str) -> bool {
    kind(block).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sign,
    Banner,
    Head,
    Bed,
    Pot,
    Sherds,
    Items(usize),
    Brushed,
    Spawner,
    Vault,
    Beacon,
    Moving,
}

fn kind(block: &str) -> Option<Kind> {
    Some(match block {
        "decorated_pot" => Kind::Sherds,
        // (from 1.13 on every plant has its own pot, every colour its own bed)
        "flower_pot" => Kind::Pot,
        "bed" => Kind::Bed,
        // other heads have no owner
        "skull" | "player_head" | "player_wall_head" => Kind::Head,
        "suspicious_sand" | "suspicious_gravel" => Kind::Brushed,
        "spawner" | "mob_spawner" | "trial_spawner" => Kind::Spawner,
        "vault" => Kind::Vault,
        "beacon" => Kind::Beacon,
        "moving_piston" | "piston_extension" => Kind::Moving,
        _ if block.ends_with("sign") => Kind::Sign,
        _ if block.ends_with("banner") => Kind::Banner,
        _ if block.ends_with("campfire") => Kind::Items(4),
        _ if block.ends_with("_shelf") => Kind::Items(3),
        _ => return None,
    })
}

/// The tile of the block `state` with this block entity, `None` when there is nothing to show.
/// `skin(url)` is the served path of a skin (`None`: not here yet).
pub(crate) fn tile(
    v: &Version,
    state: u32,
    be: &BlockEntity,
    skin: impl FnOnce(&str) -> Option<String>,
) -> Option<Value> {
    let kind = kind((v.block)(state))?;
    let nbt = match be {
        BlockEntity::Sign(lines) => {
            let lines = lines.each_ref().map(|l| parsed(l));
            return (kind == Kind::Sign)
                .then(|| sign_side(lines, None, false))?
                .map(|front| json!({"kind": "sign", "front": front}));
        }
        BlockEntity::Nbt { nbt, .. } => nbt.clone(),
        #[allow(unreachable_patterns)]
        _ => return None,
    };
    let root = if v.named_nbt {
        RawNbt::from_bytes(nbt).ok()?.parse().ok()??.tag
    } else {
        AnonNbt::from_bytes(nbt).ok()?.parse().ok()??
    };
    let c = root.as_compound()?;
    match kind {
        Kind::Sign => sign(c),
        Kind::Banner => banner(v, c),
        Kind::Head => {
            let mut j = json!({"kind": "head"});
            if v.legacy {
                let types = [
                    "skeleton",
                    "wither_skeleton",
                    "zombie",
                    "player",
                    "creeper",
                    "dragon",
                ];
                let ty = usize::try_from(num(c.get("SkullType"))).unwrap_or(0);
                j["type"] = (*types.get(ty).unwrap_or(&types[0])).into();
                j["rot"] = (num(c.get("Rot")) & 15).into();
            }
            if let Some(path) = head_url(c).and_then(|url| skin(&url)) {
                j["skin"] = path.into();
            }
            (v.legacy || j.get("skin").is_some()).then_some(j)
        }
        Kind::Bed => {
            // (a bed of 1.12 is red by itself)
            let colour = c.get("color").map_or(14, |t| num(Some(t)) & 15);
            v.legacy
                .then(|| json!({"kind": "bed", "color": DYES[colour as usize]}))
        }
        Kind::Pot => pot(v, c),
        Kind::Sherds => {
            // a list of ids, from 26.4 on an item for each side by name
            let sides: [Option<&Tag>; 4] = match c.get("sherds")? {
                Tag::Compound(c) => ["back", "left", "right", "front"].map(|side| c.get(side)),
                sides => std::array::from_fn(|i| list(Some(sides)).get(i)),
            };
            let id = |side: Option<&Tag>| match side {
                Some(Tag::Compound(item)) => string(item.get("id")).map(str::to_string),
                side => string(side).map(str::to_string),
            };
            let sherds = sides.map(|s| id(s).unwrap_or_else(|| "minecraft:brick".into()));
            Some(json!({"kind": "sherds", "sherds": sherds}))
        }
        Kind::Items(places) => {
            let mut items = vec![Value::Null; places];
            for it in list(c.get("Items")).iter().filter_map(Tag::as_compound) {
                let slot = usize::try_from(num(it.get("Slot"))).unwrap_or(places);
                if let (Some(place), Some(item)) = (items.get_mut(slot), item(it)) {
                    *place = item;
                }
            }
            if items.iter().all(Value::is_null) {
                return None;
            }
            let mut j = json!({"kind": "items", "items": items});
            if num(c.get("align_items_to_bottom")) != 0 {
                j["bottom"] = true.into();
            }
            Some(j)
        }
        Kind::Brushed => {
            let side = num(Some(c.get("hit_direction")?));
            let item = item(c.get("item")?.as_compound()?)?;
            Some(json!({"kind": "brushed", "item": item, "side": side}))
        }
        Kind::Spawner => {
            let data = c.get("SpawnData").or_else(|| c.get("spawn_data"));
            let data = data.and_then(Tag::as_compound);
            // 1.18 and later wrap the entity
            let entity = data
                .and_then(|d| d.get("entity"))
                .and_then(Tag::as_compound);
            let id = string(entity.or(data).and_then(|e| e.get("id")))
                .or_else(|| string(c.get("EntityId")))
                .filter(|id| !id.is_empty())?;
            Some(json!({"kind": "spawner", "entity": limits::name(id)}))
        }
        Kind::Vault => {
            let shared = c.get("shared_data")?.as_compound()?;
            let item = item(shared.get("display_item")?.as_compound()?)?;
            Some(json!({"kind": "vault", "item": item}))
        }
        Kind::Beacon => {
            let levels = num(c.get("Levels"));
            (levels > 0).then(|| json!({"kind": "beacon", "levels": levels}))
        }
        Kind::Moving => moving(v, c),
    }
}

/// An item in a block's NBT, with what changes its look (nobody reads a tooltip of it).
fn item(c: &Compound) -> Option<Value> {
    let id = string(c.get("id")).filter(|id| !id.is_empty())?;
    let count = c.get("count").or_else(|| c.get("Count"));
    let mut j = json!({"id": limits::name(id)});
    match count.map_or(1, |n| num(Some(n))) {
        1 => {}
        n if n <= 0 => return None,
        n => j["count"] = n.into(),
    }
    let colour = |t: &Tag| num(Some(t)) & 0xff_ffff;
    // to 1.20.4
    if let Some(tag) = c.get("tag").and_then(Tag::as_compound) {
        if !list(tag.get("Enchantments").or_else(|| tag.get("ench"))).is_empty() {
            j["glint"] = true.into();
        }
        let display = tag.get("display").and_then(Tag::as_compound);
        if let Some(c) = display.and_then(|d| d.get("color")) {
            j["dye"] = colour(c).into();
        }
        if let Some(n) = tag.get("CustomModelData") {
            j["cmd"] = num(Some(n)).into();
        }
    }
    if let Some(parts) = c.get("components").and_then(Tag::as_compound) {
        let part = |name: &str| parts.get(&format!("minecraft:{name}"));
        let enchanted = part("enchantments").and_then(Tag::as_compound);
        if enchanted.is_some_and(|e| !e.0.is_empty()) {
            j["glint"] = true.into();
        }
        if let Some(says) = part("enchantment_glint_override") {
            j["glint"] = (num(Some(says)) != 0).into();
        }
        if let Some(c) = part("dyed_color") {
            j["dye"] = colour(c).into();
        }
        if let Some(model) = string(part("item_model")) {
            j["model"] = limits::name(model).into();
        }
    }
    Some(j)
}

fn sign(c: &Compound) -> Option<Value> {
    let side = |key: &str| -> Option<Value> {
        let c = c.get(key)?.as_compound()?;
        let messages = list(c.get("messages"));
        let lines = std::array::from_fn(|i| messages.get(i).map_or("".into(), component));
        sign_side(
            lines,
            string(c.get("color")),
            num(c.get("has_glowing_text")) != 0,
        )
    };
    let (front, back) = if c.get("front_text").is_some() || c.get("back_text").is_some() {
        (side("front_text"), side("back_text"))
    } else {
        // before 1.20: one side, the lines json in strings
        let lines = ["Text1", "Text2", "Text3", "Text4"]
            .map(|k| string(c.get(k)).map_or("".into(), parsed));
        (sign_side(lines, string(c.get("Color")), false), None)
    };
    if front.is_none() && back.is_none() {
        return None;
    }
    let blank = || json!({"lines": ["", "", "", ""]});
    let mut j = json!({"kind": "sign", "front": front.unwrap_or_else(blank)});
    if let Some(back) = back {
        j["back"] = back;
    }
    Some(j)
}

/// One side of a sign, `None` when nothing is written on it.
fn sign_side(lines: [Value; 4], colour: Option<&str>, glow: bool) -> Option<Value> {
    if lines.iter().all(is_blank) {
        return None;
    }
    let mut j = json!({"lines": lines.map(|l| limits::text(l, limits::SHORT))});
    if let Some(c) = colour.filter(|c| *c != "black") {
        j["color"] = limits::name(c).into();
    }
    if glow {
        j["glow"] = true.into();
    }
    Some(j)
}

fn is_blank(text: &Value) -> bool {
    match text {
        Value::String(s) => s.is_empty(),
        Value::Object(o) => o.iter().all(|(k, v)| match k.as_str() {
            "text" => v == "",
            "extra" => v.as_array().is_some_and(|l| l.iter().all(is_blank)),
            "translate" | "score" | "selector" | "keybind" | "nbt" | "sprite" | "player" => false,
            _ => true,
        }),
        Value::Array(l) => l.iter().all(is_blank),
        _ => false,
    }
}

/// A text component that comes as json; what is no json is its own text.
fn parsed(raw: &str) -> Value {
    match serde_json::from_str(raw) {
        Ok(Value::Null) => "".into(),
        Ok(v) => v,
        Err(_) => raw.into(),
    }
}

/// A text component that comes as NBT, as json: styles are booleans there, and a list of mixed
/// types wraps what is no compound in `{"": …}`.
pub(crate) fn component(tag: &Tag) -> Value {
    match tag {
        Tag::Byte(v) => (*v).into(),
        Tag::Short(v) => (*v).into(),
        Tag::Int(v) => (*v).into(),
        Tag::Long(v) => (*v).into(),
        Tag::Float(v) => f64::from(*v).into(),
        Tag::Double(v) => (*v).into(),
        Tag::String(s) => s.as_str().into(),
        Tag::List(l) => l.items.iter().map(component).collect(),
        Tag::Compound(Compound(entries)) => {
            if let [(key, only)] = &entries[..]
                && key.is_empty()
            {
                return component(only);
            }
            let entry = |(k, v): &(String, Tag)| {
                let v = match (k.as_str(), v) {
                    (
                        "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated"
                        | "interpret" | "hat",
                        Tag::Byte(b),
                    ) => (*b != 0).into(),
                    _ => component(v),
                };
                (k.clone(), v)
            };
            Value::Object(entries.iter().map(entry).collect::<Map<_, _>>())
        }
        Tag::ByteArray(b) => b.iter().map(|&b| Value::from(b as i8)).collect(),
        Tag::IntArray(l) => l.iter().map(|&v| Value::from(v)).collect(),
        Tag::LongArray(l) => l.iter().map(|&v| Value::from(v)).collect(),
    }
}

/// A dye by its number in NBT (`legacy`: counted from black).
pub(crate) fn dye(legacy: bool, t: Option<&Tag>) -> &'static str {
    let n = (num(t) & 15) as usize;
    DYES[if legacy { 15 - n } else { n }]
}

/// The layers of a banner's or shield's block entity, `(pattern, dye)` from the bottom one up.
pub(crate) fn patterns(legacy: bool, c: &Compound) -> Vec<(&str, &str)> {
    // to 1.20.4 by code and number, then by name
    let old = (list(c.get("Patterns")).iter())
        .filter_map(Tag::as_compound)
        .filter_map(|p| {
            let name = pattern_name(string(p.get("Pattern"))?);
            Some((name, dye(legacy, p.get("Color"))))
        });
    let new = (list(c.get("patterns")).iter())
        .filter_map(Tag::as_compound)
        .filter_map(|p| {
            // (a pattern without a name comes with its asset)
            let inline = p.get("pattern").and_then(Tag::as_compound);
            let name = string(p.get("pattern")).or_else(|| string(inline?.get("asset_id")))?;
            let name = name.strip_prefix("minecraft:").unwrap_or(name);
            Some((limits::name(name), limits::name(string(p.get("color"))?)))
        });
    (old.chain(new).filter(|p| !p.0.is_empty()))
        .take(limits::LAYERS)
        .collect()
}

fn banner(v: &Version, c: &Compound) -> Option<Value> {
    let patterns = patterns(v.legacy, c);
    let mut j = json!({"kind": "banner", "patterns": patterns});
    if v.legacy {
        j["base"] = dye(v.legacy, c.get("Base")).into();
    }
    (v.legacy || !patterns.is_empty()).then_some(j)
}

/// The name of a pattern code (one this list does not have stays as it is).
fn pattern_name(code: &str) -> &str {
    match code {
        "glb" => "globe",
        "pig" => "piglin",
        _ => PATTERNS.iter().find(|p| p.1 == code).map_or(code, |p| p.0),
    }
}

/// The skin URL of a player head: `Owner` (1.8.9, 1.12.2), `SkullOwner` (1.16.5), `profile`.
fn head_url(c: &Compound) -> Option<String> {
    if let Some(owner) = c.get("Owner").or_else(|| c.get("SkullOwner")) {
        return owner_url(owner.as_compound()?);
    }
    (list(c.get("profile")?.as_compound()?.get("properties")).iter())
        .filter_map(Tag::as_compound)
        .filter(|p| string(p.get("name")) == Some("textures"))
        .find_map(|p| parse_textures(string(p.get("value"))?)?.skin)
}

fn pot(v: &Version, c: &Compound) -> Option<Value> {
    if !v.legacy {
        return None;
    }
    let plant = match c.get("Item")? {
        Tag::String(s) => s.as_str(),
        id => (v.block)((num(Some(id)) as u32) << 4),
    };
    let contents = pot_contents(plant, num(c.get("Data")));
    (contents != "empty").then(|| json!({"kind": "pot", "contents": contents}))
}

fn moving(v: &Version, c: &Compound) -> Option<Value> {
    let state = if v.legacy {
        ((num(c.get("blockId")) as u32 & 0xff) << 4) | (num(c.get("blockData")) as u32 & 15)
    } else {
        let block = c.get("blockState")?.as_compound()?;
        let name = string(block.get("Name"))?;
        let props: Vec<(&str, &str)> = (block.get("Properties").and_then(Tag::as_compound))
            .map_or(&[][..], |p| &p.0)
            .iter()
            .filter_map(|(k, v)| Some((k.as_str(), string(Some(v))?)))
            .collect();
        (v.state)(name.strip_prefix("minecraft:").unwrap_or(name), &props)?
    };
    let progress = match c.get("progress") {
        Some(Tag::Float(p)) if p.is_finite() => p.clamp(0.0, 1.0),
        _ => 0.0,
    };
    let mut j = json!({
        "kind": "moving",
        "state": state,
        "dir": num(c.get("facing")),
        "extending": num(c.get("extending")) != 0,
        "progress": progress,
    });
    if num(c.get("source")) != 0 {
        j["source"] = true.into();
    }
    Some(j)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ghast_client::GameVersion as G;
    use ghast_protocol::nbt::{List, NamedTag};

    fn text(s: &str) -> Tag {
        Tag::String(s.into())
    }

    fn map(l: Vec<(&str, Tag)>) -> Tag {
        Tag::Compound(Compound(
            l.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ))
    }

    fn many(items: Vec<Tag>) -> Tag {
        let elem_type = items.first().map_or(0, Tag::type_id);
        Tag::List(List { elem_type, items })
    }

    /// The tile of `block` (its default state) in a session of `game`.
    fn read(game: G, block: &str, nbt: Vec<(&str, Tag)>) -> Option<Value> {
        let v = crate::version::of(game).unwrap();
        let state = (v.state)(block, &[]).unwrap_or_else(|| panic!("{game:?} {block}"));
        let tag = map(nbt);
        let nbt = if v.named_nbt {
            let root = NamedTag {
                name: String::new(),
                tag,
            };
            RawNbt::from_named(&root).unwrap().as_bytes().clone()
        } else {
            AnonNbt::from_tag(&tag).unwrap().as_bytes().clone()
        };
        let be = BlockEntity::Nbt { action: 0, nbt };
        tile(v, state, &be, |url| {
            (url == "http://t/1").then(|| "skins/a.png".into())
        })
    }

    /// The 26.x versions this build has.
    fn modern() -> impl Iterator<Item = G> {
        [G::V26_1, G::V26_2, G::V26_3, G::V26_4]
            .into_iter()
            .filter(|&v| crate::version::of(v).is_some())
    }

    /// `{"textures":{"SKIN":{"url":"http://t/1"}}}`
    const TEXTURES: &str = "eyJ0ZXh0dXJlcyI6eyJTS0lOIjp7InVybCI6Imh0dHA6Ly90LzEifX19";

    #[test]
    fn signs_have_one_shape() {
        let v = crate::version::of(G::V1_8_9).unwrap();
        let state = (v.state)("wall_sign", &[]).unwrap();
        let lines = [r#"{"text":"a"}"#, "\"\"", "null", "no json"].map(Box::<str>::from);
        let old = tile(v, state, &BlockEntity::Sign(lines), |_| None);
        let front = json!({"lines": [{"text": "a"}, "", "", "no json"]});
        assert_eq!(old, Some(json!({"kind": "sign", "front": front})));
        let blank = [
            r#"{"text":""}"#,
            "\"\"",
            "null",
            r#"{"extra":[""],"text":""}"#,
        ];
        let blank = BlockEntity::Sign(blank.map(Box::<str>::from));
        assert_eq!(tile(v, state, &blank, |_| None), None);

        let dyed = vec![
            ("Text1", text(r#"{"text":"a"}"#)),
            ("Text2", text("\"\"")),
            ("Text3", text("\"\"")),
            ("Text4", text(r#""§cb""#)),
            ("Color", text("red")),
        ];
        assert_eq!(
            read(G::V1_16_5, "oak_wall_sign", dyed),
            Some(
                json!({"kind": "sign", "front": {"lines": [{"text": "a"}, "", "", "§cb"], "color": "red"}})
            )
        );
        for game in modern() {
            let side = |line: Tag, glow| {
                map(vec![
                    ("messages", many(vec![line, text(""), text(""), text("")])),
                    ("color", text("black")),
                    ("has_glowing_text", Tag::Byte(glow)),
                ])
            };
            let empty = side(text(""), 1);
            let styled = map(vec![("text", text("x")), ("bold", Tag::Byte(1))]);
            // (a list of mixed types)
            let mixed = map(vec![(
                "messages",
                many(vec![
                    styled,
                    map(vec![("", text("y"))]),
                    map(vec![("", text(""))]),
                    map(vec![("", text(""))]),
                ]),
            )]);
            let sign = vec![("front_text", empty.clone()), ("back_text", mixed)];
            assert_eq!(
                read(game, "cherry_hanging_sign", sign),
                Some(json!({
                    "kind": "sign",
                    "front": {"lines": ["", "", "", ""]},
                    "back": {"lines": [{"text": "x", "bold": true}, "y", "", ""]},
                })),
                "{game:?}"
            );
            let front = vec![
                ("front_text", side(text("x"), 1)),
                ("back_text", empty.clone()),
            ];
            assert_eq!(
                read(game, "oak_sign", front),
                Some(json!({"kind": "sign", "front": {"lines": ["x", "", "", ""], "glow": true}}))
            );
            let blank = vec![("front_text", empty.clone()), ("back_text", empty)];
            assert_eq!(read(game, "oak_sign", blank), None);
        }
    }

    #[test]
    fn banners_have_one_shape() {
        let layer = |code: &str, c: i32| map(vec![("Pattern", text(code)), ("Color", Tag::Int(c))]);
        let old = |base| {
            vec![
                ("Base", Tag::Int(base)),
                ("Patterns", many(vec![layer("cre", 15), layer("bs", 1)])),
            ]
        };
        // 1.8.9 and 1.12.2 count from black
        for game in [G::V1_8_9, G::V1_12_2] {
            assert_eq!(
                read(game, "wall_banner", old(4)),
                Some(json!({
                    "kind": "banner",
                    "base": "blue",
                    "patterns": [["creeper", "white"], ["stripe_bottom", "red"]],
                }))
            );
            let plain = vec![("Base", Tag::Int(0))];
            assert_eq!(
                read(game, "standing_banner", plain),
                Some(json!({"kind": "banner", "base": "black", "patterns": []}))
            );
        }
        assert_eq!(
            read(G::V1_16_5, "red_banner", old(4)),
            Some(json!({
                "kind": "banner",
                "patterns": [["creeper", "black"], ["stripe_bottom", "orange"]],
            }))
        );
        assert_eq!(read(G::V1_16_5, "red_banner", vec![]), None);
        for game in modern() {
            let layer = |p: Tag, c: &str| map(vec![("pattern", p), ("color", text(c))]);
            let own = map(vec![
                ("asset_id", text("pack:dot")),
                ("translation_key", text("k")),
            ]);
            let layers = vec![layer(text("minecraft:flow"), "lime"), layer(own, "red")];
            assert_eq!(
                read(game, "red_wall_banner", vec![("patterns", many(layers))]),
                Some(
                    json!({"kind": "banner", "patterns": [["flow", "lime"], ["pack:dot", "red"]]})
                )
            );
        }
    }

    #[test]
    fn heads_take_the_owners_skin() {
        let owner = || {
            let value = many(vec![map(vec![("Value", text(TEXTURES))])]);
            map(vec![("Properties", map(vec![("textures", value)]))])
        };
        for game in [G::V1_8_9, G::V1_12_2] {
            let player = vec![
                ("SkullType", Tag::Byte(3)),
                ("Rot", Tag::Byte(7)),
                ("Owner", owner()),
            ];
            assert_eq!(
                read(game, "skull", player),
                Some(json!({"kind": "head", "type": "player", "rot": 7, "skin": "skins/a.png"}))
            );
            assert_eq!(
                read(game, "skull", vec![("SkullType", Tag::Byte(1))]),
                Some(json!({"kind": "head", "type": "wither_skeleton", "rot": 0}))
            );
        }
        let skin = Some(json!({"kind": "head", "skin": "skins/a.png"}));
        let nbt = vec![("SkullOwner", owner())];
        assert_eq!(read(G::V1_16_5, "player_head", nbt.clone()), skin);
        assert_eq!(read(G::V1_16_5, "creeper_head", nbt), None);
        for game in modern() {
            let property = map(vec![("name", text("textures")), ("value", text(TEXTURES))]);
            let profile = map(vec![("properties", many(vec![property]))]);
            let nbt = vec![("profile", profile)];
            assert_eq!(read(game, "player_wall_head", nbt), skin);
            let name = vec![("profile", text("somebody"))];
            assert_eq!(read(game, "player_head", name), None);
        }
    }

    #[test]
    fn blocks_with_items_in_them() {
        let item = |id: &str, slot: i8| {
            let count = Tag::Int(if slot == 0 { 2 } else { 1 });
            map(vec![
                ("Slot", Tag::Byte(slot)),
                ("id", text(id)),
                ("count", count.clone()),
                ("Count", count),
            ])
        };
        let nbt = || {
            vec![(
                "Items",
                many(vec![item("a:b", 0), item("c:d", 2), item("e:f", 9)]),
            )]
        };
        let want = json!([{"id": "a:b", "count": 2}, null, {"id": "c:d"}, null]);
        assert_eq!(
            read(G::V1_16_5, "campfire", nbt()),
            Some(json!({"kind": "items", "items": want}))
        );
        assert_eq!(read(G::V1_16_5, "soul_campfire", vec![]), None);
        for game in modern() {
            let mut shelf = nbt();
            shelf.push(("align_items_to_bottom", Tag::Byte(1)));
            assert_eq!(
                read(game, "oak_shelf", shelf),
                Some(
                    json!({"kind": "items", "items": want.as_array().unwrap()[..3], "bottom": true})
                )
            );
            let sand = vec![("item", item("a:b", 1)), ("hit_direction", Tag::Int(4))];
            assert_eq!(
                read(game, "suspicious_sand", sand),
                Some(json!({"kind": "brushed", "item": {"id": "a:b"}, "side": 4}))
            );
            let not_brushed = vec![("item", item("a:b", 1))];
            assert_eq!(read(game, "suspicious_sand", not_brushed), None);
            let vault = vec![("shared_data", map(vec![("display_item", item("a:b", 1))]))];
            assert_eq!(
                read(game, "vault", vault),
                Some(json!({"kind": "vault", "item": {"id": "a:b"}}))
            );
            let want = Some(
                json!({"kind": "sherds", "sherds": ["x:a", "minecraft:brick", "minecraft:brick", "minecraft:brick"]}),
            );
            let list = vec![("sherds", many(vec![text("x:a")]))];
            assert_eq!(read(game, "decorated_pot", list), want);
            for back in [text("x:a"), map(vec![("id", text("x:a"))])] {
                let sides = vec![("sherds", map(vec![("back", back)]))];
                assert_eq!(read(game, "decorated_pot", sides), want);
            }
            assert_eq!(read(game, "decorated_pot", vec![]), None);
            // names that only look alike
            assert!(!has_tile("chiseled_bookshelf") && !has_tile("bookshelf"));
        }
    }

    #[test]
    fn spawners_beacons_pots_and_beds() {
        let zombie = Some(json!({"kind": "spawner", "entity": "minecraft:zombie"}));
        let id = || map(vec![("id", text("minecraft:zombie"))]);
        let nbt = vec![("SpawnData", id())];
        assert_eq!(read(G::V1_12_2, "mob_spawner", nbt.clone()), zombie);
        assert_eq!(read(G::V1_16_5, "spawner", nbt), zombie);
        assert_eq!(
            read(G::V1_8_9, "mob_spawner", vec![("EntityId", text("Pig"))]),
            Some(json!({"kind": "spawner", "entity": "Pig"}))
        );
        for game in modern() {
            let nested = || map(vec![("entity", id())]);
            assert_eq!(read(game, "spawner", vec![("SpawnData", nested())]), zombie);
            let trial = vec![("spawn_data", nested())];
            assert_eq!(read(game, "trial_spawner", trial), zombie);
            assert_eq!(read(game, "spawner", vec![]), None);
        }
        for game in [G::V1_8_9, G::V1_12_2, G::V1_16_5]
            .into_iter()
            .chain(modern())
        {
            let on = vec![("Levels", Tag::Int(3))];
            assert_eq!(
                read(game, "beacon", on),
                Some(json!({"kind": "beacon", "levels": 3}))
            );
            assert_eq!(read(game, "beacon", vec![("Levels", Tag::Int(0))]), None);
            // a chest's block says everything
            assert_eq!(read(game, "chest", vec![("Lock", text("x"))]), None);
        }
        let pot = vec![
            ("Item", text("minecraft:red_flower")),
            ("Data", Tag::Int(4)),
        ];
        let tulip = Some(json!({"kind": "pot", "contents": "red_tulip"}));
        assert_eq!(read(G::V1_8_9, "flower_pot", pot), tulip);
        let by_number = vec![("Item", Tag::Int(38)), ("Data", Tag::Int(4))];
        assert_eq!(read(G::V1_8_9, "flower_pot", by_number), tulip);
        assert_eq!(
            read(G::V1_16_5, "flower_pot", vec![("Item", Tag::Int(38))]),
            None
        );
        assert_eq!(
            read(G::V1_12_2, "bed", vec![("color", Tag::Int(3))]),
            Some(json!({"kind": "bed", "color": "light_blue"}))
        );
    }

    #[test]
    fn blocks_on_the_move() {
        let rest = || {
            vec![
                ("facing", Tag::Int(5)),
                ("progress", Tag::Float(0.5)),
                ("extending", Tag::Byte(1)),
                ("source", Tag::Byte(0)),
            ]
        };
        let want = |state: u32| {
            Some(
                json!({"kind": "moving", "state": state, "dir": 5, "extending": true, "progress": 0.5}),
            )
        };
        let mut old = rest();
        old.extend([("blockId", Tag::Int(35)), ("blockData", Tag::Int(14))]);
        assert_eq!(read(G::V1_8_9, "piston_extension", old), want(35 << 4 | 14));
        for game in [G::V1_16_5].into_iter().chain(modern()) {
            let mut nbt = rest();
            let log = vec![
                ("Name", text("minecraft:oak_log")),
                ("Properties", map(vec![("axis", text("x"))])),
            ];
            nbt.push(("blockState", map(log)));
            let v = crate::version::of(game).unwrap();
            let state = (v.state)("oak_log", &[("axis", "x")]).unwrap();
            assert_eq!(read(game, "moving_piston", nbt), want(state), "{game:?}");
        }
    }
}
