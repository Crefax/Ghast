//! Chat components.
//!
//! Up to 1.20.2, chat is a JSON string on the wire; packets keep it as the raw string
//! ([`ByteString`](crate::types::ByteString)). Parsing is opt-in: with the `chat-json`
//! feature, [`parse`] and [`to_plain_text`] turn it into a JSON value or plain text.
//!
//! Since 1.20.3 chat is unnamed network NBT ([`AnonNbt`]) with the
//! same structure (a bare string tag, a compound, or a list); [`nbt_to_plain_text`]
//! extracts the text without any extra dependency.

use crate::nbt::{AnonNbt, Tag};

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

/// Formats a translation template with its arguments as the vanilla client does
/// (`TranslatableContents`): `%s` takes the next argument, `%n$s` argument `n`, `%%` is a
/// percent sign. `None` for a template the client rejects (another conversion, a stray `%`,
/// a missing argument); the client then shows the template itself.
fn format_template(template: &str, args: &[String]) -> Option<String> {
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
        out.push_str(&template[lit..i]);
        match conversion {
            Some(b'%') if index.is_none() => out.push('%'),
            Some(b's') => {
                let k = match index {
                    Some(n) => n.checked_sub(1)?,
                    None => {
                        next += 1;
                        next - 1
                    }
                };
                out.push_str(args.get(k)?);
            }
            _ => return None,
        }
        i = (j + 1).min(b.len());
        lit = i;
    }
    out.push_str(&template[lit..]);
    Some(out)
}

/// A translated component: its key's template (or `fallback`, or the key itself) formatted
/// with the arguments; the template unformatted when the client would reject it.
fn translated(
    key: &str,
    fallback: Option<&str>,
    args: &[String],
    tr: &(impl Translate + ?Sized),
) -> String {
    let template = tr.translate(key).or(fallback).unwrap_or(key);
    format_template(template, args).unwrap_or_else(|| template.to_owned())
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
pub fn nbt_to_plain_text_with(nbt: &AnonNbt, tr: &(impl Translate + ?Sized)) -> String {
    let mut out = String::new();
    if let Ok(Some(t)) = nbt.parse() {
        walk_nbt(&t, &mut out, tr);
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
    /// The arguments (`with`) as plain text.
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
        args: nbt_args(&c, tr),
    })
}

fn nbt_args(c: &crate::nbt::Compound, tr: &(impl Translate + ?Sized)) -> Vec<String> {
    match c.get("with") {
        Some(Tag::List(with)) => with
            .items
            .iter()
            .map(|w| {
                let mut s = String::new();
                walk_nbt(w, &mut s, tr);
                s
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn walk_nbt(t: &Tag, out: &mut String, tr: &(impl Translate + ?Sized)) {
    match t {
        Tag::String(s) => out.push_str(s),
        Tag::List(l) => l.items.iter().for_each(|x| walk_nbt(x, out, tr)),
        Tag::Compound(c) => {
            if let Some(t) = c.get("text").or_else(|| c.get("")) {
                walk_nbt(t, out, tr);
            }
            if let Some(Tag::String(key)) = c.get("translate") {
                let fallback = match c.get("fallback") {
                    Some(Tag::String(f)) => Some(f.as_str()),
                    _ => None,
                };
                out.push_str(&translated(key, fallback, &nbt_args(c, tr), tr));
            }
            if let Some(e) = c.get("extra") {
                walk_nbt(e, out, tr);
            }
        }
        Tag::Byte(v) => out.push_str(&v.to_string()),
        Tag::Short(v) => out.push_str(&v.to_string()),
        Tag::Int(v) => out.push_str(&v.to_string()),
        Tag::Long(v) => out.push_str(&v.to_string()),
        Tag::Float(v) => out.push_str(&java_float(f64::from(*v))),
        Tag::Double(v) => out.push_str(&java_float(*v)),
        _ => {}
    }
}

/// [`to_plain_text`] with `translate` components rendered through a language table, as
/// [`nbt_to_plain_text_with`]. Invalid JSON is returned as-is.
#[cfg(feature = "chat-json")]
pub fn to_plain_text_with(json: &str, tr: &(impl Translate + ?Sized)) -> String {
    match parse(json) {
        Ok(v) => {
            let mut out = String::new();
            walk_json(&v, &mut out, tr);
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
        args: json_args(&v, tr),
    })
}

#[cfg(feature = "chat-json")]
fn json_args(o: &serde_json::Value, tr: &(impl Translate + ?Sized)) -> Vec<String> {
    match o.get("with") {
        Some(serde_json::Value::Array(with)) => with
            .iter()
            .map(|w| {
                let mut s = String::new();
                walk_json(w, &mut s, tr);
                s
            })
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(feature = "chat-json")]
fn walk_json(v: &serde_json::Value, out: &mut String, tr: &(impl Translate + ?Sized)) {
    use serde_json::Value;
    match v {
        Value::String(s) => out.push_str(s),
        Value::Array(a) => a.iter().for_each(|x| walk_json(x, out, tr)),
        Value::Object(o) => {
            if let Some(t) = o.get("text") {
                walk_json(t, out, tr);
            }
            if let Some(Value::String(key)) = o.get("translate") {
                let fallback = o.get("fallback").and_then(Value::as_str);
                out.push_str(&translated(key, fallback, &json_args(v, tr), tr));
            }
            if let Some(e) = o.get("extra") {
                walk_json(e, out, tr);
            }
        }
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Null => {}
    }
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
        let f = |k: &str, args: &[&str]| translated(k, None, &a(args), &t);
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
        assert_eq!(
            translated("nope", Some("got %s"), &a(&["it"]), &t),
            "got it"
        );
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
