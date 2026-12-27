//! A text component kept as the server sent it and read as JSON when somebody asks
//! ([`Component`], [`nbt_to_json`]): with its colours, fonts, translation keys and hover texts,
//! where the plain text functions of [`super`] keep the words only.

use crate::codec::{DecodeResult, Reader};
use crate::nbt::{self, AnonNbt, tag};

/// Levels of lists and compounds one component's JSON has at most: what is nested deeper is left
/// out. (Real components have a handful; `serde_json` reads 127, and a reader wants a few levels
/// around it.)
const MAX_JSON_DEPTH: usize = 100;

/// Bytes after which [`nbt_to_json`] stops adding text, entries and elements (it only closes what
/// is open then): far beyond any real component.
const MAX_JSON: usize = 1 << 18;

/// The JSON form of a network NBT text component (1.20.3+), as the game's own JSON components
/// have it:
///
/// - the style switches (`bold`, `italic`, `underlined`, `strikethrough`, `obfuscated`) and
///   `interpret`, `hat` are `true` / `false` (NBT has bytes);
/// - an element of a mixed list, which NBT wraps in a compound with an empty key, is unwrapped;
/// - fractional and 64-bit numbers among a translation's arguments are strings, as the client
///   shows them (`20.0`): a JSON reader would print the first ones without their `.0` and round the
///   others.
///
/// Always one valid JSON value: NBT that does not decode gives an empty string (`""`), nesting
/// beyond 100 levels is left out, and after 256 KiB the rest is. Nothing but the output is
/// allocated for most components (no tree is built).
pub fn nbt_to_json(nbt: &AnonNbt) -> String {
    let mut w = JsonWriter { out: String::new() };
    let mut r = Reader::new(nbt.as_bytes());
    let ok = (r.read_u8()).and_then(|ty| w.value(&mut r, ty, 0, Place::Plain));
    if ok.is_err() || w.out.is_empty() {
        return "\"\"".to_owned();
    }
    w.out
}

/// Where a value stands in its component.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// Anywhere without a rule of its own.
    Plain,
    /// The value of a switch: a byte is `true` / `false`.
    Switch,
    /// The value of `with`: its elements are [`Place::Argument`]s.
    Arguments,
    /// An argument of a translation.
    Argument,
}

struct JsonWriter {
    out: String,
}

impl JsonWriter {
    fn full(&self) -> bool {
        self.out.len() >= MAX_JSON
    }

    /// One tag's payload. Once [`JsonWriter::full`], the reader's position no longer counts: every
    /// open container only closes.
    fn value(&mut self, r: &mut Reader<'_>, ty: u8, depth: usize, at: Place) -> DecodeResult<()> {
        match ty {
            tag::END => self.out.push_str("\"\""),
            tag::BYTE => {
                let v = r.read_i8()?;
                if at == Place::Switch {
                    self.out.push_str(if v != 0 { "true" } else { "false" });
                } else {
                    self.number(i64::from(v));
                }
            }
            tag::SHORT => self.number(i64::from(r.read_i16()?)),
            tag::INT => self.number(i64::from(r.read_i32()?)),
            tag::LONG => {
                let v = r.read_i64()?;
                if at == Place::Argument {
                    self.string(&v.to_string());
                } else {
                    self.number(v);
                }
            }
            // The shortest digits of a float, not those of the double it converts to.
            tag::FLOAT => {
                let v = r.read_f32()?;
                self.fraction(f64::from(v), v.to_string(), at);
            }
            tag::DOUBLE => {
                let v = r.read_f64()?;
                self.fraction(v, v.to_string(), at);
            }
            tag::STRING => {
                let s = nbt::read_mutf8(r)?;
                self.string(&s);
            }
            tag::BYTE_ARRAY => self.array(r, 1, |r| r.read_i8().map(i64::from))?,
            tag::INT_ARRAY => self.array(r, 4, |r| r.read_i32().map(i64::from))?,
            tag::LONG_ARRAY => self.array(r, 8, |r| r.read_i64())?,
            tag::LIST => self.list(r, depth, at)?,
            _ => self.compound(r, depth)?,
        }
        Ok(())
    }

    fn list(&mut self, r: &mut Reader<'_>, depth: usize, at: Place) -> DecodeResult<()> {
        if depth >= MAX_JSON_DEPTH {
            self.out.push_str("\"\"");
            return nbt::skip_payload(r, tag::LIST, depth);
        }
        let elem = r.read_u8()?;
        let n = nbt::read_list_len(r, elem)?;
        let at = if at == Place::Arguments {
            Place::Argument
        } else {
            Place::Plain
        };
        self.out.push('[');
        for i in 0..n {
            if self.full() {
                break;
            }
            if i > 0 {
                self.out.push(',');
            }
            // `{"": x}` in a list is `x`
            if elem == tag::COMPOUND
                && let &[inner, 0, 0, ..] = r.rest_slice()
                && inner != tag::END
            {
                let start = self.out.len();
                r.skip(3)?;
                // (one level more: it may be a compound after all)
                self.value(r, inner, depth + 2, at)?;
                if self.full() {
                    break;
                }
                if r.peek_u8()? == tag::END {
                    r.skip(1)?;
                } else {
                    // More entries: a compound after all.
                    self.out.insert_str(start, "{\"\":");
                    self.entries(r, depth + 1, false)?;
                }
            } else {
                self.value(r, elem, depth + 1, at)?;
            }
        }
        self.out.push(']');
        Ok(())
    }

    fn compound(&mut self, r: &mut Reader<'_>, depth: usize) -> DecodeResult<()> {
        if depth >= MAX_JSON_DEPTH {
            self.out.push_str("\"\"");
            return nbt::skip_payload(r, tag::COMPOUND, depth);
        }
        self.out.push('{');
        self.entries(r, depth, true)
    }

    /// A compound's (remaining) entries and its closing brace.
    fn entries(&mut self, r: &mut Reader<'_>, depth: usize, mut first: bool) -> DecodeResult<()> {
        while !self.full() {
            let ty = r.read_u8()?;
            if ty == tag::END {
                break;
            }
            let name = nbt::read_mutf8(r)?;
            if !first {
                self.out.push(',');
            }
            first = false;
            self.string(&name);
            self.out.push(':');
            let at = match name.as_str() {
                "with" => Place::Arguments,
                "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated" | "interpret"
                | "hat" => Place::Switch,
                _ => Place::Plain,
            };
            self.value(r, ty, depth + 1, at)?;
        }
        self.out.push('}');
        Ok(())
    }

    fn array(
        &mut self,
        r: &mut Reader<'_>,
        size: usize,
        read: impl Fn(&mut Reader<'_>) -> DecodeResult<i64>,
    ) -> DecodeResult<()> {
        let n = nbt::read_array_len(r, size)?;
        self.out.push('[');
        for i in 0..n {
            if self.full() {
                break;
            }
            if i > 0 {
                self.out.push(',');
            }
            let v = read(r)?;
            self.number(v);
        }
        self.out.push(']');
        Ok(())
    }

    fn number(&mut self, v: i64) {
        self.out.push_str(&v.to_string());
    }

    /// A float or double with its shortest `digits`.
    fn fraction(&mut self, v: f64, digits: String, at: Place) {
        if at == Place::Argument {
            let s = if v.is_finite() && v.fract() == 0.0 && v.abs() < 1e7 {
                super::java_float(v)
            } else {
                digits
            };
            self.string(&s);
        } else if v.is_finite() {
            self.out.push_str(&digits);
        } else {
            // (JSON has no such numbers)
            self.out.push_str("null");
        }
    }

    /// A string, cut where the output is full.
    fn string(&mut self, s: &str) {
        json_string(&mut self.out, s, MAX_JSON);
    }
}

/// Appends `s` as a JSON string, its text cut (between characters) once `out` has `max` bytes.
fn json_string(out: &mut String, s: &str, max: usize) {
    out.push('"');
    for c in s.chars() {
        if out.len() >= max {
            break;
        }
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u00");
                out.push(char::from(b'0' + (c as u8 >> 4)));
                out.push(char::from(b"0123456789abcdef"[usize::from(c as u8 & 15)]));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A text component as the server sent it: keeping one costs its bytes, and
/// [`Component::to_json`] converts it when it is read.
///
/// ```
/// use ghast_protocol::chat::Component;
/// let c = Component::from_json(r#"{"text":"Hi","color":"red"}"#);
/// assert_eq!(c.to_json(), r#"{"text":"Hi","color":"red"}"#);
/// assert_eq!(c.to_value()["color"], "red");
/// assert_eq!(c.to_plain_text(), "Hi");
/// // Up to 1.12.2 some texts are strings with formatting codes.
/// assert_eq!(Component::from_text("\u{a7}cHi").to_json(), "\"\u{a7}cHi\"");
/// ```
#[cfg(feature = "chat-json")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component(Form);

#[cfg(feature = "chat-json")]
#[derive(Debug, Clone, PartialEq, Eq)]
enum Form {
    /// Plain text, perhaps with `§` codes.
    Text(Box<str>),
    /// JSON as sent (to 1.20.2).
    Json(crate::types::ByteString),
    /// Network NBT (1.20.3+).
    Nbt(AnonNbt),
}

#[cfg(feature = "chat-json")]
impl Component {
    /// Plain text (legacy `§` codes are kept): what 1.8 to 1.12.2 send for scoreboards and item
    /// names.
    pub fn from_text(text: impl Into<Box<str>>) -> Self {
        Component(Form::Text(text.into()))
    }

    /// A JSON component as sent (1.8 to 1.20.2), not checked here.
    pub fn from_json(json: impl Into<crate::types::ByteString>) -> Self {
        Component(Form::Json(json.into()))
    }

    /// A network NBT component (1.20.3+). To keep one that was just read from a packet, copy it out
    /// of the receive buffer first ([`AnonNbt::detach`]).
    pub fn from_nbt(nbt: AnonNbt) -> Self {
        Component(Form::Nbt(nbt))
    }

    /// The JSON as sent, when it was sent as JSON (perhaps no valid one: [`Component::to_json`]).
    pub fn json(&self) -> Option<&str> {
        match &self.0 {
            Form::Json(j) => Some(j),
            _ => None,
        }
    }

    /// The NBT, when it was sent as NBT.
    pub fn nbt(&self) -> Option<&AnonNbt> {
        match &self.0 {
            Form::Nbt(n) => Some(n),
            _ => None,
        }
    }

    /// The component as JSON: a string (perhaps with `§` codes), an object or a list. JSON is
    /// returned as sent, NBT converted by [`nbt_to_json`]. Always one valid JSON value, at most
    /// 100 levels deep: JSON that is not (some servers send bare text) is that text as a string.
    pub fn to_json(&self) -> String {
        match &self.0 {
            Form::Json(j) if parse_shallow(j).is_some() => j.to_string(),
            Form::Text(_) | Form::Json(_) => self.to_value().to_string(),
            Form::Nbt(n) => nbt_to_json(n),
        }
    }

    /// [`Component::to_json`] as a parsed value.
    pub fn to_value(&self) -> serde_json::Value {
        match &self.0 {
            Form::Text(t) => (&**t).into(),
            Form::Json(j) => parse_shallow(j).unwrap_or_else(|| (&**j).into()),
            Form::Nbt(n) => serde_json::from_str(&nbt_to_json(n)).unwrap_or_default(),
        }
    }

    /// The words only: [`to_plain_text`](super::to_plain_text) or
    /// [`nbt_to_plain_text`](super::nbt_to_plain_text), with legacy `§` codes kept.
    pub fn to_plain_text(&self) -> String {
        match &self.0 {
            Form::Text(t) => t.to_string(),
            Form::Json(j) => super::to_plain_text(j),
            Form::Nbt(n) => super::nbt_to_plain_text(n),
        }
    }
}

/// `json` parsed, `None` when it is no JSON or nested beyond [`MAX_JSON_DEPTH`].
#[cfg(feature = "chat-json")]
fn parse_shallow(json: &str) -> Option<serde_json::Value> {
    use serde_json::Value;
    fn fits(v: &Value, left: usize) -> bool {
        match v {
            Value::Array(a) => left > 0 && a.iter().all(|v| fits(v, left - 1)),
            Value::Object(o) => left > 0 && o.values().all(|v| fits(v, left - 1)),
            _ => true,
        }
    }
    super::parse(json).ok().filter(|v| fits(v, MAX_JSON_DEPTH))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nbt::{Compound, List, Tag};

    fn s(v: &str) -> Tag {
        Tag::String(v.into())
    }

    fn list(items: Vec<Tag>) -> Tag {
        Tag::List(List {
            elem_type: items.first().map_or(tag::END, Tag::type_id),
            items,
        })
    }

    fn compound(entries: Vec<(&str, Tag)>) -> Tag {
        Tag::Compound(Compound(
            entries.into_iter().map(|(k, v)| (k.into(), v)).collect(),
        ))
    }

    fn json(t: &Tag) -> String {
        nbt_to_json(&AnonNbt::from_tag(t).unwrap())
    }

    #[test]
    fn styles_are_booleans_and_mixed_lists_are_unwrapped() {
        let t = compound(vec![
            ("text", s("a \"b\" \\ \n\u{1}\u{1f}\u{a7}é😀")),
            ("bold", Tag::Byte(1)),
            ("italic", Tag::Byte(0)),
            ("color", s("#ff0000")),
            ("shadow_color", Tag::Int(-1)),
            (
                "extra",
                list(vec![
                    compound(vec![("", s("bare"))]),
                    compound(vec![("text", s("x")), ("hat", Tag::Byte(1))]),
                    compound(vec![("", s("not wrapped")), ("bold", Tag::Byte(1))]),
                    compound(vec![]),
                    compound(vec![("", list(vec![s("in"), s("list")]))]),
                ]),
            ),
            (
                "hover_event",
                compound(vec![("id", Tag::IntArray(vec![1, -2]))]),
            ),
        ]);
        assert_eq!(
            json(&t),
            concat!(
                r#"{"text":"a \"b\" \\ \n\u0001\u001f§é😀","bold":true,"italic":false,"#,
                r##""color":"#ff0000","shadow_color":-1,"extra":["bare",{"text":"x","hat":true},"##,
                r#"{"":"not wrapped","bold":true},{},["in","list"]],"hover_event":{"id":[1,-2]}}"#
            )
        );
        assert_eq!(json(&s("bare")), "\"bare\"");
        assert_eq!(json(&list(vec![])), "[]");
        assert_eq!(nbt_to_json(&AnonNbt::END), "\"\"");
    }

    #[test]
    fn arguments_print_as_the_client_prints_them() {
        let wrap = |t: Tag| compound(vec![("", t)]);
        let t = compound(vec![
            ("translate", s("k")),
            (
                "with",
                list(vec![
                    wrap(Tag::Int(3)),
                    wrap(Tag::Byte(1)),
                    wrap(Tag::Float(20.0)),
                    wrap(Tag::Float(0.1)),
                    wrap(Tag::Double(2.5)),
                    wrap(Tag::Long(i64::MAX)),
                    compound(vec![("text", s("x"))]),
                ]),
            ),
            ("width", Tag::Float(0.1)),
            ("seed", Tag::Long(5)),
            ("bad", Tag::Double(f64::NAN)),
        ]);
        assert_eq!(
            json(&t),
            concat!(
                r#"{"translate":"k","with":[3,1,"20.0","0.1","2.5","9223372036854775807",{"text":"x"}],"#,
                r#""width":0.1,"seed":5,"bad":null}"#
            )
        );
        // A list of plain numbers is not wrapped.
        let t = compound(vec![(
            "with",
            list(vec![Tag::Double(1.0), Tag::Double(0.5)]),
        )]);
        assert_eq!(json(&t), r#"{"with":["1.0","0.5"]}"#);
    }

    /// Deep nesting, huge strings and long lists: valid JSON of a bounded size and depth, on the
    /// 2 MiB stack of a worker thread.
    #[test]
    fn hostile_components_stay_bounded() {
        let deep = |levels: usize| {
            (0..levels).fold(s("end"), |t, i| {
                if i % 2 == 0 {
                    list(vec![t])
                } else {
                    compound(vec![("extra", t)])
                }
            })
        };
        let check = |t: &Tag| {
            let j = json(t);
            assert!(j.len() <= MAX_JSON + 1000, "{} bytes", j.len());
            serde_json::from_str::<serde_json::Value>(&j).expect("valid JSON")
        };
        assert!(check(&deep(90)).to_string().contains("end"));
        for levels in [101, 500] {
            assert!(!check(&deep(levels)).to_string().contains("end"));
        }
        // Wrapped in wrapped, and compounds that only look like it.
        for more in [false, true] {
            check(&(0..200).fold(s("x"), |t, _| {
                let mut wrap = vec![("", t)];
                if more {
                    wrap.push(("a", s("b")));
                }
                list(vec![compound(wrap)])
            }));
        }
        let long = "\u{1}".repeat(60_000);
        check(&s(&long));
        check(&list(vec![s(&long); 20]));
        check(&list(vec![compound(vec![]); 1_000_000]));
        check(&compound(vec![(
            "a",
            Tag::LongArray(vec![i64::MIN; 100_000]),
        )]));
        check(&list(vec![
            compound(vec![
                ("text", s(&long)),
                ("with", list(vec![s(&long); 9]))
            ]);
            4
        ]));
        // Text that does not decode.
        let bad = AnonNbt::from_bytes(vec![tag::STRING, 0, 1, 0xff].into()).unwrap();
        assert_eq!(nbt_to_json(&bad), "\"\"");
    }

    #[cfg(feature = "chat-json")]
    #[test]
    fn components_read_as_json() {
        let nbt = |t: &Tag| Component::from_nbt(AnonNbt::from_tag(t).unwrap());
        let c = nbt(&compound(vec![("text", s("hi")), ("bold", Tag::Byte(1))]));
        assert_eq!(c.to_json(), r#"{"text":"hi","bold":true}"#);
        assert_eq!(c.to_value()["bold"], true);
        assert_eq!(c.to_plain_text(), "hi");
        assert!(c.nbt().is_some());
        // As sent, to the space.
        let sent = r#"{"text": "a", "extra": [ "b" ]}"#;
        assert_eq!(Component::from_json(sent).to_json(), sent);
        assert_eq!(Component::from_json(sent).to_plain_text(), "ab");
        // Not JSON, or too deep: text.
        assert_eq!(
            Component::from_json("Hello \"x\"").to_json(),
            r#""Hello \"x\"""#
        );
        assert_eq!(Component::from_json("").to_json(), "\"\"");
        for levels in [101, 5000] {
            let deep = "[".repeat(levels) + &"]".repeat(levels);
            let v = Component::from_json(deep.as_str()).to_value();
            assert_eq!(v, serde_json::Value::from(deep.as_str()));
        }
        assert_eq!(Component::from_text("\u{a7}cx").to_value(), "\u{a7}cx");
    }
}
