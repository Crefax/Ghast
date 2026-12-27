//! Chat components.
//!
//! Up to 1.20.2, chat is a JSON string on the wire; packets keep it as the raw string
//! ([`ByteString`](crate::types::ByteString)). Parsing is opt-in: with the `chat-json`
//! feature, [`parse`] and [`to_plain_text`] turn it into a JSON value or plain text.
//!
//! Since 1.20.3 chat is unnamed network NBT ([`AnonNbt`]) with the
//! same structure (a bare string tag, a compound, or a list); [`nbt_to_plain_text`]
//! extracts the text without any extra dependency, [`nbt_to_json`] gives the whole component as
//! JSON. `Component` (feature `chat-json`) keeps one as it was sent, in either form.

use crate::nbt::{AnonNbt, Tag};

mod component;

#[cfg(feature = "chat-json")]
pub use component::Component;
pub use component::nbt_to_json;

/// Converts an NBT chat component (1.20.3+) to plain text: `text`, `extra`, and
/// `translate` keys with their `with` arguments appended, like `to_plain_text`.
/// Undecodable NBT gives an empty string.
pub fn nbt_to_plain_text(nbt: &AnonNbt) -> String {
    fn walk(t: &Tag, out: &mut String) {
        match t {
            Tag::String(s) => out.push_str(s),
            Tag::List(l) => l.items.iter().for_each(|x| walk(x, out)),
            Tag::Compound(c) => {
                // A compound with an empty key is a wrapped primitive (vanilla writes
                // heterogeneous lists that way).
                if let Some(t) = c.get("text").or_else(|| c.get("")) {
                    walk(t, out);
                }
                if let Some(Tag::String(t)) = c.get("translate") {
                    out.push_str(t);
                    if let Some(Tag::List(with)) = c.get("with") {
                        for w in &with.items {
                            out.push(' ');
                            walk(w, out);
                        }
                    }
                }
                if let Some(e) = c.get("extra") {
                    walk(e, out);
                }
            }
            Tag::Byte(v) => out.push_str(&v.to_string()),
            Tag::Short(v) => out.push_str(&v.to_string()),
            Tag::Int(v) => out.push_str(&v.to_string()),
            Tag::Long(v) => out.push_str(&v.to_string()),
            Tag::Float(v) => out.push_str(&v.to_string()),
            Tag::Double(v) => out.push_str(&v.to_string()),
            _ => {}
        }
    }
    let mut out = String::new();
    if let Ok(Some(t)) = nbt.parse() {
        walk(&t, &mut out);
    }
    out
}

/// A language table for `translate` components: the template of a translation key (e.g.
/// `commands.list.players` → `There are %s of a max of %s players online: %s`).
///
/// The game's language files are game assets and are not part of this crate: load the one
/// you have (`en_us.json` from the client jar or the asset index of your game version, or a
/// 1.8 – 1.12 `.lang` file) with [`parse_language_json`] / [`parse_lang`], or implement this
/// trait over your own table.
pub trait Translate {
    /// The template of `key`, `None` when the table does not have it.
    fn translate(&self, key: &str) -> Option<&str>;
}

impl<K, V, S> Translate for std::collections::HashMap<K, V, S>
where
    K: std::borrow::Borrow<str> + std::hash::Hash + Eq,
    V: AsRef<str>,
    S: std::hash::BuildHasher,
{
    fn translate(&self, key: &str) -> Option<&str> {
        self.get(key).map(AsRef::as_ref)
    }
}

/// A 1.8 – 1.12 `.lang` file (`key=value` lines; `#` comments and lines without `=` are
/// skipped) as a [`Translate`] table.
pub fn parse_lang(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// A 1.13+ language file (`en_us.json`: one JSON object of key → template) as a
/// [`Translate`] table.
///
/// # Errors
/// The text is not a JSON object of strings.
#[cfg(feature = "chat-json")]
pub fn parse_language_json(
    json: &str,
) -> Result<std::collections::HashMap<String, String>, serde_json::Error> {
    serde_json::from_str(json)
}

/// Most bytes of text one call writes through a language table, the arguments of its
/// translations included. A template can show an argument several times, so translations in
/// translations double the text at every level, and a server chooses both.
const MAX_TRANSLATED: usize = 1 << 20;

/// Renders one component through a language table.
struct Renderer<'t, T: ?Sized> {
    tr: &'t T,
    /// Bytes that may still be written ([`MAX_TRANSLATED`] at the start).
    left: usize,
}

impl<'t, T: Translate + ?Sized> Renderer<'t, T> {
    fn new(tr: &'t T) -> Self {
        Renderer {
            tr,
            left: MAX_TRANSLATED,
        }
    }

    /// Appends `s`, or the characters of it that still fit; nothing is written after a cut.
    fn push(&mut self, out: &mut String, s: &str) {
        if s.len() <= self.left {
            self.left -= s.len();
            out.push_str(s);
        } else {
            let mut n = self.left;
            while !s.is_char_boundary(n) {
                n -= 1;
            }
            out.push_str(&s[..n]);
            self.left = 0;
        }
    }

    /// Formats a translation template with its arguments as the vanilla client does
    /// (`TranslatableContents`): `%s` takes the next argument, `%n$s` argument `n`, `%%` is a
    /// percent sign. `None` for a template the client rejects (another conversion, a stray
    /// `%`, a missing argument); the client then shows the template itself.
    fn format_template(&mut self, template: &str, args: &[String]) -> Option<String> {
        let b = template.as_bytes();
        let mut out = String::with_capacity(template.len());
        let (mut next, mut i, mut lit) = (0usize, 0usize, 0usize);
        while i < b.len() {
            if b[i] != b'%' {
                i += 1;
                continue;
            }
            // `%(?:(\d+)\$)?([A-Za-z%]|$)` at `i`.
            let mut j = i + 1;
            let digits = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let index = if j > digits && j < b.len() && b[j] == b'$' {
                let n: usize = template[digits..j].parse().ok()?;
                j += 1;
                Some(n)
            } else {
                j = i + 1;
                None
            };
            let conversion = b.get(j).copied();
            if conversion.is_some_and(|c| !c.is_ascii_alphabetic() && c != b'%') {
                // No match here: a stray `%`, which the client rejects.
                return None;
            }
            self.push(&mut out, &template[lit..i]);
            match conversion {
                Some(b'%') if index.is_none() => self.push(&mut out, "%"),
                Some(b's') => {
                    let k = match index {
                        Some(n) => n.checked_sub(1)?,
                        None => {
                            next += 1;
                            next - 1
                        }
                    };
                    self.push(&mut out, args.get(k)?);
                }
                _ => return None,
            }
            i = (j + 1).min(b.len());
            lit = i;
        }
        self.push(&mut out, &template[lit..]);
        Some(out)
    }

    /// Appends a translated component: its key's template (or `fallback`, or the key itself)
    /// formatted with the arguments; the template unformatted when the client would reject it.
    fn translated(&mut self, out: &mut String, key: &str, fallback: Option<&str>, args: &[String]) {
        let template = self.tr.translate(key).or(fallback).unwrap_or(key);
        match self.format_template(template, args) {
            // counted while it was formatted
            Some(s) => out.push_str(&s),
            None => self.push(out, template),
        }
    }

    fn nbt_args(&mut self, c: &crate::nbt::Compound) -> Vec<String> {
        match c.get("with") {
            Some(Tag::List(with)) => with
                .items
                .iter()
                .map(|w| {
                    let mut s = String::new();
                    self.walk_nbt(w, &mut s);
                    s
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    fn walk_nbt(&mut self, t: &Tag, out: &mut String) {
        match t {
            Tag::String(s) => self.push(out, s),
            Tag::List(l) => l.items.iter().for_each(|x| self.walk_nbt(x, out)),
            Tag::Compound(c) => {
                if let Some(t) = c.get("text").or_else(|| c.get("")) {
                    self.walk_nbt(t, out);
                }
                if let Some(Tag::String(key)) = c.get("translate") {
                    let fallback = match c.get("fallback") {
                        Some(Tag::String(f)) => Some(f.as_str()),
                        _ => None,
                    };
                    let args = self.nbt_args(c);
                    self.translated(out, key, fallback, &args);
                }
                if let Some(e) = c.get("extra") {
                    self.walk_nbt(e, out);
                }
            }
            Tag::Byte(v) => self.push(out, &v.to_string()),
            Tag::Short(v) => self.push(out, &v.to_string()),
            Tag::Int(v) => self.push(out, &v.to_string()),
            Tag::Long(v) => self.push(out, &v.to_string()),
            Tag::Float(v) => self.push(out, &java_float(f64::from(*v))),
            Tag::Double(v) => self.push(out, &java_float(*v)),
            _ => {}
        }
    }

    #[cfg(feature = "chat-json")]
    fn json_args(&mut self, o: &serde_json::Value) -> Vec<String> {
        match o.get("with") {
            Some(serde_json::Value::Array(with)) => with
                .iter()
                .map(|w| {
                    let mut s = String::new();
                    self.walk_json(w, &mut s);
                    s
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    #[cfg(feature = "chat-json")]
    fn walk_json(&mut self, v: &serde_json::Value, out: &mut String) {
        use serde_json::Value;
        match v {
            Value::String(s) => self.push(out, s),
            Value::Array(a) => a.iter().for_each(|x| self.walk_json(x, out)),
            Value::Object(o) => {
                if let Some(t) = o.get("text") {
                    self.walk_json(t, out);
                }
                if let Some(Value::String(key)) = o.get("translate") {
                    let fallback = o.get("fallback").and_then(Value::as_str);
                    let args = self.json_args(v);
                    self.translated(out, key, fallback, &args);
                }
                if let Some(e) = o.get("extra") {
                    self.walk_json(e, out);
                }
            }
            Value::Number(n) => self.push(out, &n.to_string()),
            Value::Bool(b) => self.push(out, if *b { "true" } else { "false" }),
            Value::Null => {}
        }
    }
}

/// Java's `String.valueOf` of a float / double: integral values keep a `.0`.
fn java_float(v: f64) -> String {
    if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e7 {
        format!("{v:.1}")
    } else {
        v.to_string()
    }
}

/// [`nbt_to_plain_text`] with `translate` components rendered through a language table as the
/// vanilla client shows them (`%s` / `%n$s` arguments, `fallback`, the key itself when the
/// table lacks it). Undecodable NBT gives an empty string.
///
/// At most 1 MiB of text is written, counting the arguments of every translation once more:
/// far beyond any real message, but a hostile one can double its text at every level. What
/// does not fit is cut off.
pub fn nbt_to_plain_text_with(nbt: &AnonNbt, tr: &(impl Translate + ?Sized)) -> String {
    let mut out = String::new();
    if let Ok(Some(t)) = nbt.parse() {
        Renderer::new(tr).walk_nbt(&t, &mut out);
    }
    out
}

/// The `translate` key of a component and its arguments as plain text (each rendered through
/// `tr`), independent of the language: match `commands.list.players` and read its arguments
/// instead of parsing a translated sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Translation {
    /// The translation key.
    pub key: String,
    /// The arguments (`with`) as plain text (1 MiB together, as [`nbt_to_plain_text_with`]).
    pub args: Vec<String>,
}

/// The [`Translation`] of an NBT chat component whose root is a `translate` component
/// (`None` otherwise).
pub fn nbt_translation(nbt: &AnonNbt, tr: &(impl Translate + ?Sized)) -> Option<Translation> {
    let Ok(Some(Tag::Compound(c))) = nbt.parse() else {
        return None;
    };
    let Some(Tag::String(key)) = c.get("translate") else {
        return None;
    };
    Some(Translation {
        key: key.clone(),
        args: Renderer::new(tr).nbt_args(&c),
    })
}

/// [`to_plain_text`] with `translate` components rendered through a language table, as
/// [`nbt_to_plain_text_with`] (with its limit of 1 MiB). Invalid JSON is returned as-is.
#[cfg(feature = "chat-json")]
pub fn to_plain_text_with(json: &str, tr: &(impl Translate + ?Sized)) -> String {
    match parse(json) {
        Ok(v) => {
            let mut out = String::new();
            Renderer::new(tr).walk_json(&v, &mut out);
            out
        }
        Err(_) => json.to_string(),
    }
}

/// The [`Translation`] of a JSON chat component whose root is a `translate` component
/// (`None` otherwise, also for invalid JSON).
#[cfg(feature = "chat-json")]
pub fn json_translation(json: &str, tr: &(impl Translate + ?Sized)) -> Option<Translation> {
    let v = parse(json).ok()?;
    let key = v.get("translate")?.as_str()?.to_owned();
    Some(Translation {
        key,
        args: Renderer::new(tr).json_args(&v),
    })
}

/// Removes legacy `§x` formatting codes from a string.
pub fn strip_formatting(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\u{a7}' {
            it.next();
        } else {
            out.push(c);
        }
    }
    out
}

/// Parses a chat component JSON string.
#[cfg(feature = "chat-json")]
pub fn parse(json: &str) -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(json)
}

/// Converts a chat component JSON string to plain text (`text`, `extra`, and
/// `translate` keys with their `with` arguments appended). Invalid JSON is returned
/// as-is, since some servers send bare strings.
#[cfg(feature = "chat-json")]
pub fn to_plain_text(json: &str) -> String {
    fn walk(v: &serde_json::Value, out: &mut String) {
        use serde_json::Value;
        match v {
            Value::String(s) => out.push_str(s),
            Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
            Value::Object(o) => {
                if let Some(t) = o.get("text") {
                    walk(t, out);
                }
                if let Some(Value::String(t)) = o.get("translate") {
                    out.push_str(t);
                    if let Some(Value::Array(with)) = o.get("with") {
                        for w in with {
                            out.push(' ');
                            walk(w, out);
                        }
                    }
                }
                if let Some(e) = o.get("extra") {
                    walk(e, out);
                }
            }
            Value::Number(n) => out.push_str(&n.to_string()),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Null => {}
        }
    }
    match parse(json) {
        Ok(v) => {
            let mut out = String::new();
            walk(&v, &mut out);
            out
        }
        Err(_) => json.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip() {
        assert_eq!(
            strip_formatting("\u{a7}aHello \u{a7}lworld\u{a7}"),
            "Hello world"
        );
    }

    #[test]
    fn nbt_plain_text() {
        use crate::nbt::{Compound, List, tag};
        let bare = AnonNbt::from_tag(&Tag::String("bare".into())).unwrap();
        assert_eq!(nbt_to_plain_text(&bare), "bare");
        let c = Tag::Compound(Compound(vec![
            ("text".into(), Tag::String("Hi ".into())),
            (
                "extra".into(),
                Tag::List(List {
                    elem_type: tag::STRING,
                    items: vec![Tag::String("there".into()), Tag::String("!".into())],
                }),
            ),
        ]));
        assert_eq!(
            nbt_to_plain_text(&AnonNbt::from_tag(&c).unwrap()),
            "Hi there!"
        );
        let tr = Tag::Compound(Compound(vec![
            ("translate".into(), Tag::String("chat.type.text".into())),
            (
                "with".into(),
                Tag::List(List {
                    elem_type: tag::STRING,
                    items: vec![Tag::String("Bot".into()), Tag::String("hello".into())],
                }),
            ),
        ]));
        assert_eq!(
            nbt_to_plain_text(&AnonNbt::from_tag(&tr).unwrap()),
            "chat.type.text Bot hello"
        );
        assert_eq!(nbt_to_plain_text(&AnonNbt::END), "");
    }

    /// A tiny hand-written language table (not the game's).
    fn table() -> std::collections::HashMap<&'static str, &'static str> {
        [
            ("list", "There are %s of %s online: %s"),
            ("swap", "%2$s before %1$s"),
            ("pct", "100%% sure, %s"),
            ("bad", "%d things"),
            ("stray", "50 % of %s"),
            ("short", "%s and %s"),
            ("end", "trailing %"),
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn templates_format_as_the_client_does() {
        let a = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let t = table();
        let translated = |k: &str, fallback: Option<&str>, args: &[&str]| {
            let mut out = String::new();
            Renderer::new(&t).translated(&mut out, k, fallback, &a(args));
            out
        };
        let f = |k: &str, args: &[&str]| translated(k, None, args);
        assert_eq!(
            f("list", &["3", "20", "A, B, C"]),
            "There are 3 of 20 online: A, B, C"
        );
        assert_eq!(f("swap", &["one", "two"]), "two before one");
        assert_eq!(f("pct", &["yes"]), "100% sure, yes");
        // Rejected templates show themselves.
        assert_eq!(f("bad", &["1"]), "%d things");
        assert_eq!(f("stray", &["x"]), "50 % of %s");
        assert_eq!(f("short", &["x"]), "%s and %s");
        assert_eq!(f("end", &[]), "trailing %");
        // A missing key: the fallback, else the key (itself a template).
        assert_eq!(translated("nope", Some("got %s"), &["it"]), "got it");
        assert_eq!(f("nope.key", &["x"]), "nope.key");
        assert_eq!(java_float(2.0), "2.0");
        assert_eq!(java_float(2.5), "2.5");
        let lang = parse_lang("# c\nlist=%s here\nbroken line\n");
        assert_eq!(lang.translate("list"), Some("%s here"));
        assert_eq!(lang.len(), 1);
    }

    #[test]
    fn nbt_translate_components() {
        use crate::nbt::{Compound, List, tag};
        let s = |v: &str| Tag::String(v.into());
        let with = |items: Vec<Tag>| {
            Tag::List(List {
                elem_type: items.first().map_or(tag::END, Tag::type_id),
                items,
            })
        };
        // A nested translation as an argument, a number argument (wrapped) and an `extra`.
        let inner = Tag::Compound(Compound(vec![
            ("translate".into(), s("swap")),
            ("with".into(), with(vec![s("a"), s("b")])),
        ]));
        let root = Tag::Compound(Compound(vec![
            ("translate".into(), s("list")),
            (
                "with".into(),
                with(vec![
                    Tag::Compound(Compound(vec![("".into(), Tag::Int(3))])),
                    Tag::Compound(Compound(vec![("text".into(), s("20"))])),
                    inner,
                ]),
            ),
            ("extra".into(), with(vec![s("!")])),
        ]));
        let nbt = AnonNbt::from_tag(&root).unwrap();
        assert_eq!(
            nbt_to_plain_text_with(&nbt, &table()),
            "There are 3 of 20 online: b before a!"
        );
        let tr = nbt_translation(&nbt, &table()).unwrap();
        assert_eq!(tr.key, "list");
        assert_eq!(tr.args, ["3", "20", "b before a"]);
        let empty = std::collections::HashMap::<String, String>::new();
        assert_eq!(nbt_to_plain_text_with(&nbt, &empty), "list!");
        assert_eq!(
            nbt_translation(&AnonNbt::from_tag(&s("x")).unwrap(), &empty),
            None
        );
    }

    /// Every level shows its argument twice, so the text doubles: 24 levels are 32 MiB, 250
    /// more than any memory. A test thread has the 2 MiB stack of a tokio worker.
    #[test]
    fn nbt_translations_in_translations_are_bounded() {
        use crate::nbt::{Compound, List, tag};
        let nested = |levels: usize| {
            (0..levels).fold(Tag::String("ab".into()), |arg, _| {
                Tag::Compound(Compound(vec![
                    ("translate".into(), Tag::String("%1$s%1$s".into())),
                    (
                        "with".into(),
                        Tag::List(List {
                            elem_type: arg.type_id(),
                            items: vec![arg],
                        }),
                    ),
                ]))
            })
        };
        let t = table();
        let text = |n| nbt_to_plain_text_with(&AnonNbt::from_tag(&nested(n)).unwrap(), &t);
        assert_eq!(text(10), "ab".repeat(1 << 10));
        for levels in [24, 250] {
            assert!(text(levels).len() <= MAX_TRANSLATED, "{levels} levels");
            let nbt = AnonNbt::from_tag(&nested(levels)).unwrap();
            let tr = nbt_translation(&nbt, &t).unwrap();
            assert!(tr.args[0].len() <= MAX_TRANSLATED, "{levels} levels");
        }
        // Many of them side by side share the limit.
        let wide = Tag::List(List {
            elem_type: tag::COMPOUND,
            items: vec![nested(24); 500],
        });
        let wide = AnonNbt::from_tag(&wide).unwrap();
        assert!(nbt_to_plain_text_with(&wide, &t).len() <= MAX_TRANSLATED);
    }

    #[cfg(feature = "chat-json")]
    #[test]
    fn json_translations_in_translations_are_bounded() {
        let nested = |levels: usize| {
            (0..levels).fold(r#""ab""#.to_owned(), |arg, _| {
                format!(r#"{{"translate":"no.key","fallback":"%s%1$s","with":[{arg}]}}"#)
            })
        };
        let t = table();
        assert_eq!(to_plain_text_with(&nested(10), &t), "ab".repeat(1 << 10));
        for levels in [24, 60] {
            let json = nested(levels);
            let text = to_plain_text_with(&json, &t);
            assert!(text.len() <= MAX_TRANSLATED, "{levels} levels");
            let tr = json_translation(&json, &t).unwrap();
            assert!(tr.args[0].len() <= MAX_TRANSLATED, "{levels} levels");
        }
    }

    /// The text is cut between characters.
    #[test]
    fn the_limit_keeps_characters_whole() {
        let mut out = String::new();
        let mut r = Renderer {
            tr: &table(),
            left: 4,
        };
        r.push(&mut out, "a\u{e9}\u{e9}b");
        assert_eq!(out, "a\u{e9}");
        r.push(&mut out, "c");
        assert_eq!(out, "a\u{e9}");
    }

    #[cfg(feature = "chat-json")]
    #[test]
    fn json_translate_components() {
        let json = r#"{"translate":"list","with":[3,{"text":"20"},{"translate":"swap","with":["a","b"]}],"extra":["!"]}"#;
        assert_eq!(
            to_plain_text_with(json, &table()),
            "There are 3 of 20 online: b before a!"
        );
        let tr = json_translation(json, &table()).unwrap();
        assert_eq!((tr.key.as_str(), tr.args.len()), ("list", 3));
        let lang = parse_language_json(r#"{"list":"%s here"}"#).unwrap();
        assert_eq!(
            to_plain_text_with(r#"{"translate":"list","with":["x"]}"#, &lang),
            "x here"
        );
        assert!(parse_language_json("[1]").is_err());
    }

    #[cfg(feature = "chat-json")]
    #[test]
    fn plain_text() {
        assert_eq!(
            to_plain_text(r#"{"text":"Hi ","extra":[{"text":"there","bold":true},"!"]}"#),
            "Hi there!"
        );
        assert_eq!(to_plain_text(r#""bare""#), "bare");
        assert_eq!(to_plain_text("not json"), "not json");
    }
}
