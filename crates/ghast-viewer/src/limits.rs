//! What a server can make a page hold is bounded here: a title of a megabyte or a tab list of ten
//! thousand made-up players must not fill the frame that carries the bot's pose. The limits are far
//! above what fits on a screen; `docs/protocol.md` ("Limits") lists them.

use serde_json::Value;

/// Characters of a title, a team's prefix, a boss bar's or window's name, an item's name …
pub(crate) const SHORT: usize = 512;
/// Characters of a chat line, the tab list's header and footer.
pub(crate) const LONG: usize = 2048;
/// Characters of a name: a player, a team, an objective.
pub(crate) const NAME: usize = 128;
/// Parts (objects and list entries) of one text.
const PARTS: usize = 256;
/// Levels of one text within each other.
const DEPTH: usize = 32;
/// Bytes of a text's other fields (colours, fonts, … and whatever a server makes up), for each
/// character it may have.
const LOOKS: usize = 16;

/// Lines of an item's lore.
pub(crate) const LORE: usize = 40;
/// Characters of an item's whole lore.
pub(crate) const LORE_CHARS: usize = 4096;
/// Enchantments of an item.
pub(crate) const ENCHANTMENTS: usize = 64;
/// Layers of a banner (16 is the most the game draws).
pub(crate) const LAYERS: usize = 16;
/// Bursts of a firework (the page draws as many).
pub(crate) const BURSTS: usize = 16;
/// Colours of a burst, and as many it fades to.
pub(crate) const COLOURS: usize = 32;
/// Effects whose swirls are around somebody (26.x tells each).
pub(crate) const SWIRLS: usize = 32;
/// Players of the tab list, in the order the game shows them (it shows 80).
pub(crate) const PLAYERS: usize = 100;
/// Teams, and names with their team.
pub(crate) const TEAMS: usize = 400;
/// Boss bars.
pub(crate) const BARS: usize = 32;
/// Slots of a window and the inventory under it.
pub(crate) const SLOTS: usize = 128;
/// Properties of a window.
pub(crate) const PROPERTIES: usize = 32;
/// Status effects of the bot, and running cooldowns.
pub(crate) const EFFECTS: usize = 128;
/// Names with a number behind or below them.
pub(crate) const SCORES: usize = 400;

/// Lines of the sidebar.
pub(crate) const LINES: usize = 15;
/// Trades of a villager.
pub(crate) const OFFERS: usize = 64;
/// Chat lines in one tick.
pub(crate) const CHAT: usize = 100;
/// Bytes of an item (one over it loses its lore).
pub(crate) const ITEM_BYTES: usize = 16 * 1024;
/// Bytes of one panel's tables: rows over it are left out.
pub(crate) const PANEL_BYTES: usize = 512 * 1024;

/// Biomes of a world: ids over it have no entry.
pub(crate) const BIOMES: usize = 4096;
/// Bytes of a biome's registry entry (the game's own are below 2 KB): a larger one is left out.
pub(crate) const BIOME_BYTES: usize = 16 * 1024;
/// Bytes of a dimension type's registry entry.
pub(crate) const TYPE_BYTES: usize = 64 * 1024;

/// About how many bytes `v` takes as JSON.
pub(crate) fn weight(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len() + 3,
        Value::Array(l) => 2 + l.iter().map(weight).sum::<usize>(),
        Value::Object(o) => {
            2 + (o.iter())
                .map(|(k, v)| k.len() + 4 + weight(v))
                .sum::<usize>()
        }
        _ => 5,
    }
}

/// Lets rows through until they are [`PANEL_BYTES`] together.
pub(crate) struct Budget(usize);

impl Budget {
    pub(crate) fn new() -> Self {
        Budget(PANEL_BYTES)
    }

    pub(crate) fn fits(&mut self, row: &Value) -> bool {
        let w = weight(row);
        if w > self.0 {
            return false;
        }
        self.0 -= w;
        true
    }
}

/// What may still come of a text.
struct Left {
    chars: usize,
    parts: usize,
    /// Bytes of the fields that are no text.
    looks: usize,
}

/// A text component of at most `chars` characters, without what is never drawn: what happens on
/// a click or below the mouse can be a whole item or entity.
pub(crate) fn text(mut component: Value, chars: usize) -> Value {
    let mut left = Left {
        chars,
        parts: PARTS,
        looks: chars * LOOKS,
    };
    cut_component(&mut component, &mut left, 0);
    component
}

fn cut_component(v: &mut Value, left: &mut Left, depth: usize) {
    if depth >= DEPTH || left.parts == 0 {
        *v = "".into();
        return;
    }
    left.parts -= 1;
    match v {
        Value::String(s) => cut_string(s, &mut left.chars),
        Value::Array(list) => {
            let mut kept = 0;
            for part in list.iter_mut() {
                if left.chars == 0 || left.parts == 0 {
                    break;
                }
                cut_component(part, left, depth + 1);
                kept += 1;
            }
            // (an empty list is no text)
            list.truncate(kept.max(1));
        }
        Value::Object(o) => {
            for key in [
                "hoverEvent",
                "clickEvent",
                "hover_event",
                "click_event",
                "insertion",
            ] {
                o.remove(key);
            }
            let shown = |k: &str| matches!(k, "text" | "translate" | "fallback");
            // (there may be any number of them, under names of any length)
            o.retain(|k, v| {
                if shown(k) || matches!(k.as_str(), "extra" | "with") {
                    return true;
                }
                let long = match v {
                    Value::String(s) => {
                        let mut most = NAME;
                        cut_string(s, &mut most);
                        s.len()
                    }
                    _ => 2,
                };
                let rest = left.looks.checked_sub(k.len() + long + 6);
                left.looks = rest.unwrap_or(left.looks);
                rest.is_some()
            });
            // (the text before the parts behind it)
            for own in [true, false] {
                for (_, v) in o.iter_mut().filter(|(k, _)| shown(k) == own) {
                    match v {
                        Value::String(s) if own => cut_string(s, &mut left.chars),
                        Value::Object(_) | Value::Array(_) => cut_component(v, left, depth + 1),
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

/// Cuts `s` to `left` characters and takes them off.
fn cut_string(s: &mut String, left: &mut usize) {
    // (no more characters than bytes: almost always the end of it)
    if s.len() <= *left {
        *left -= s.len();
        return;
    }
    match s.char_indices().nth(*left) {
        Some((at, _)) => {
            s.truncate(at);
            *left = 0;
        }
        None => *left -= s.chars().count(),
    }
}

/// A name of at most [`NAME`] characters.
pub(crate) fn name(s: &str) -> &str {
    s.char_indices().nth(NAME).map_or(s, |(at, _)| &s[..at])
}

/// A number JSON can hold: what is none (NaN, infinite) is `or`.
pub(crate) fn finite(v: f32, or: f32) -> f32 {
    if v.is_finite() { v } else { or }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ordinary_texts_stay_as_they_are() {
        for t in [
            json!("§cHello"),
            json!({"text": "", "extra": [{"text": "a", "color": "red"}, "b"]}),
            json!({"translate": "chat.type.text", "with": ["Steve", {"text": "hi", "bold": true}]}),
            json!(["", {"keybind": "key.jump"}, 5]),
        ] {
            assert_eq!(text(t.clone(), SHORT), t);
        }
    }

    #[test]
    fn a_text_ends_at_its_limit() {
        assert_eq!(text(json!("héllo"), 3), json!("hél"));
        let t = json!({"extra": ["cd", "ef", "gh"], "text": "ab"});
        assert_eq!(text(t, 5), json!({"extra": ["cd", "e"], "text": "ab"}));
        let megabyte = json!({"text": "x".repeat(1 << 20), "font": "f".repeat(1 << 20)});
        assert!(text(megabyte, SHORT).to_string().len() < 1000);
        // many small parts, and parts within parts
        let many: Vec<Value> = (0..100_000).map(|_| json!({"text": ""})).collect();
        assert!(text(json!({"extra": many}), SHORT).to_string().len() < 4000);
        let mut deep = json!("end");
        for _ in 0..90 {
            deep = json!({"text": "", "extra": [deep]});
        }
        let cut = text(deep, SHORT).to_string();
        assert!(!cut.contains("end") && cut.len() < 1000, "{cut}");
    }

    /// Fields nobody knows are fields all the same, wherever they are.
    #[test]
    fn made_up_fields_end_too() {
        let made_up = |n: usize| {
            let mut fields = serde_json::Map::new();
            for i in 0..n {
                fields.insert(format!("a{i}"), i.into());
                fields.insert(format!("b{i}"), "x".into());
            }
            fields.insert("text".into(), "hi".into());
            Value::Object(fields)
        };
        let mut long = made_up(0);
        long["y".repeat(1 << 20)] = 1.into();
        let parts: Vec<Value> = (0..200).map(|_| made_up(200)).collect();
        for t in [made_up(50_000), long, json!({"text": "hi", "extra": parts})] {
            let cut = text(t, SHORT);
            assert_eq!(cut["text"], "hi");
            assert!(cut.to_string().len() < 20_000, "{}", cut.to_string().len());
        }
        // a style for every letter of a long title is not that much
        let rainbow = |i: usize| json!({"text": "x", "color": format!("#{i:06x}"), "bold": true});
        let rainbow: Vec<Value> = (0..200).map(rainbow).collect();
        let t = json!({"text": "", "extra": rainbow});
        assert_eq!(text(t.clone(), SHORT), t);
    }

    #[test]
    fn what_a_click_does_is_not_sent() {
        let t = json!({"text": "a", "hoverEvent": {"action": "show_item", "value": "x"}, "extra": [
            {"text": "b", "click_event": {"action": "run_command", "command": "/x"}, "insertion": "b"},
        ]});
        assert_eq!(
            text(t, SHORT),
            json!({"text": "a", "extra": [{"text": "b"}]})
        );
    }

    #[test]
    fn names() {
        assert_eq!(name("Steve"), "Steve");
        assert_eq!(name(&"é".repeat(300)).chars().count(), NAME);
    }
}
