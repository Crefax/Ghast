//! 26.x player chat as a component: the server sends the sender's name, the message and the target
//! apart, and a chat type (`minecraft:chat_type`) says how the client puts them together
//! (`ChatTypeDecoration.decorate`): a translation with those parts as its arguments, in a style.

use bytes::{BufMut, Bytes, BytesMut};
use ghast_protocol::nbt::{AnonNbt, Compound, Tag, tag};

/// A part of a message (`ChatTypeDecoration.Parameter`, by network id).
const SENDER: i32 = 0;
const TARGET: i32 = 1;
const CONTENT: i32 = 2;

/// Most arguments a chat type may have (vanilla's have two or three): the server chooses their
/// number and the size of the parts, and each argument is a copy of a part.
const MAX_PARAMETERS: usize = 16;

/// Most bytes of a component made of a message's parts: as many as `nbt_to_json` reads of one.
const MAX_MADE: usize = 1 << 18;

/// One chat type of the server's registry: its name and how it shows a message.
#[derive(Debug)]
pub(crate) struct ChatType {
    pub(crate) name: String,
    decoration: Decoration,
}

impl ChatType {
    /// A registry entry: the data the server sent, or (an entry of the vanilla pack comes
    /// without) what vanilla has under that name.
    pub(crate) fn new(name: &str, data: Option<&AnonNbt>) -> Self {
        ChatType {
            name: name.to_owned(),
            decoration: data
                .and_then(Decoration::from_registry)
                .unwrap_or_else(|| Decoration::vanilla(name)),
        }
    }

    pub(crate) fn decoration(&self) -> &Decoration {
        &self.decoration
    }
}

/// How a chat type shows a message.
#[derive(Debug, Clone)]
pub(crate) struct Decoration {
    /// The component up to the arguments: the style, the translation key and the head of the
    /// `with` list.
    head: Bytes,
    /// The arguments.
    parameters: Box<[i32]>,
}

impl Decoration {
    /// `style`: the entries of its compound. `None` with more than [`MAX_PARAMETERS`], and when it
    /// cannot be written (a key over 64 KB).
    pub(crate) fn new(key: &str, parameters: &[i32], style: Compound) -> Option<Self> {
        if parameters.len() > MAX_PARAMETERS {
            return None;
        }
        let Compound(mut entries) = style;
        entries.retain(|(k, _)| k != "translate" && k != "with");
        entries.push(("translate".to_owned(), Tag::String(key.to_owned())));
        let nbt = AnonNbt::from_tag(&Tag::Compound(Compound(entries))).ok()?;
        let nbt = nbt.as_bytes();
        // (without the compound's end)
        let mut head = BytesMut::with_capacity(nbt.len() + 11);
        head.put_slice(&nbt[..nbt.len() - 1]);
        if !parameters.is_empty() {
            head.put_u8(tag::LIST);
            head.put_u16(4);
            head.put_slice(b"with");
            head.put_u8(tag::COMPOUND);
            head.put_i32(i32::try_from(parameters.len()).ok()?);
        }
        Some(Decoration {
            head: head.freeze(),
            parameters: parameters.into(),
        })
    }

    /// The `chat` part of a chat type's registry data.
    fn from_registry(data: &AnonNbt) -> Option<Self> {
        let root = data.parse().ok()??;
        let chat = root.as_compound()?.get("chat")?.as_compound()?;
        let Tag::String(key) = chat.get("translation_key")? else {
            return None;
        };
        let parameters: Vec<i32> = match chat.get("parameters") {
            Some(Tag::List(l)) => l
                .items
                .iter()
                .filter_map(|p| match p {
                    Tag::String(s) if s == "sender" => Some(SENDER),
                    Tag::String(s) if s == "target" => Some(TARGET),
                    Tag::String(s) if s == "content" => Some(CONTENT),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let style = chat.get("style").and_then(Tag::as_compound);
        Decoration::new(key, &parameters, style.cloned().unwrap_or_default())
    }

    /// Vanilla's chat type of this name (an unknown one: the usual chat line).
    pub(crate) fn vanilla(name: &str) -> Self {
        let (key, parameters, whisper): (_, &[i32], _) =
            match name.strip_prefix("minecraft:").unwrap_or(name) {
                "say_command" => ("chat.type.announcement", &[SENDER, CONTENT], false),
                "msg_command_incoming" => {
                    let key = "commands.message.display.incoming";
                    (key, &[SENDER, CONTENT], true)
                }
                "msg_command_outgoing" => {
                    let key = "commands.message.display.outgoing";
                    (key, &[TARGET, CONTENT], true)
                }
                "team_msg_command_incoming" => {
                    ("chat.type.team.text", &[TARGET, SENDER, CONTENT], false)
                }
                "team_msg_command_outgoing" => {
                    ("chat.type.team.sent", &[TARGET, SENDER, CONTENT], false)
                }
                "emote_command" => ("chat.type.emote", &[SENDER, CONTENT], false),
                _ => ("chat.type.text", &[SENDER, CONTENT], false),
            };
        let style = if whisper {
            Compound(vec![
                ("color".to_owned(), Tag::String("gray".to_owned())),
                ("italic".to_owned(), Tag::Byte(1)),
            ])
        } else {
            Compound::default()
        };
        Decoration::new(key, parameters, style).expect("short constant texts")
    }

    /// The message as the NBT of one component: the parts copied together, not read. (Parts at the
    /// limit of nesting are none together, which `AnonNbt::from_bytes` tells.) `None` when it would
    /// have more than [`MAX_MADE`] bytes; nothing is copied then.
    pub(crate) fn decorate(
        &self,
        sender: &AnonNbt,
        content: &AnonNbt,
        target: Option<&AnonNbt>,
    ) -> Option<Bytes> {
        let part = |p: i32| match p {
            SENDER => Some(sender.as_bytes()),
            TARGET => target.map(AnonNbt::as_bytes),
            _ => Some(content.as_bytes()),
        };
        let size: usize = (self.parameters.iter())
            .map(|&p| part(p).map_or(0, Bytes::len) + 8)
            .sum();
        let size = self.head.len() + size + 1;
        if size > MAX_MADE {
            return None;
        }
        let mut w = BytesMut::with_capacity(size);
        w.put_slice(&self.head);
        for &p in &self.parameters {
            match part(p).and_then(|b| b.split_first()) {
                Some((&tag::COMPOUND, payload)) => w.put_slice(payload),
                // another tag, wrapped as in every mixed list
                Some((&ty, payload)) if ty != tag::END => {
                    w.put_slice(&[ty, 0, 0]);
                    w.put_slice(payload);
                    w.put_u8(tag::END);
                }
                // no text
                _ => w.put_slice(&[tag::STRING, 0, 0, 0, 0, tag::END]),
            }
        }
        w.put_u8(tag::END);
        Some(w.freeze())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nbt_to_json(made: Bytes) -> String {
        ghast_protocol::chat::nbt_to_json(&AnonNbt::from_bytes(made).unwrap())
    }

    fn nbt(t: Tag) -> AnonNbt {
        AnonNbt::from_tag(&t).unwrap()
    }

    fn text(s: &str) -> AnonNbt {
        nbt(Tag::String(s.into()))
    }

    fn red(s: &str) -> AnonNbt {
        nbt(Tag::Compound(Compound(vec![
            ("text".into(), Tag::String(s.into())),
            ("color".into(), Tag::String("red".into())),
        ])))
    }

    #[test]
    fn vanilla_types_put_the_parts_together() {
        let json = |name: &str, target: Option<&AnonNbt>| {
            let t = ChatType::new(name, None);
            nbt_to_json(
                t.decoration()
                    .decorate(&red("Ann"), &text("hi"), target)
                    .unwrap(),
            )
        };
        assert_eq!(
            json("minecraft:chat", None),
            r#"{"translate":"chat.type.text","with":[{"text":"Ann","color":"red"},"hi"]}"#
        );
        assert_eq!(
            json("minecraft:msg_command_outgoing", Some(&text("Bob"))),
            concat!(
                r#"{"color":"gray","italic":true,"translate":"commands.message.display.outgoing","#,
                r#""with":["Bob","hi"]}"#
            )
        );
        // A target the server left out is an empty text.
        assert_eq!(
            json("minecraft:team_msg_command_incoming", None),
            concat!(
                r#"{"translate":"chat.type.team.text","#,
                r#""with":["",{"text":"Ann","color":"red"},"hi"]}"#
            )
        );
    }

    /// The server's own data counts, in the order of its parameters.
    #[test]
    fn registry_data_is_read() {
        let s = |v: &str| Tag::String(v.into());
        let data = |parameters: Vec<Tag>| {
            nbt(Tag::Compound(Compound(vec![(
                "chat".into(),
                Tag::Compound(Compound(vec![
                    ("translation_key".into(), s("%s: %s")),
                    (
                        "parameters".into(),
                        Tag::List(ghast_protocol::nbt::List {
                            elem_type: if parameters.is_empty() {
                                tag::END
                            } else {
                                tag::STRING
                            },
                            items: parameters,
                        }),
                    ),
                    (
                        "style".into(),
                        Tag::Compound(Compound(vec![("bold".into(), Tag::Byte(1))])),
                    ),
                ])),
            )])))
        };
        let of = |parameters| {
            let t = ChatType::new("x:y", Some(&data(parameters)));
            nbt_to_json(
                t.decoration()
                    .decorate(&text("A"), &text("m"), None)
                    .unwrap(),
            )
        };
        assert_eq!(
            of(vec![s("content"), s("sender")]),
            r#"{"bold":true,"translate":"%s: %s","with":["m","A"]}"#
        );
        assert_eq!(of(vec![]), r#"{"bold":true,"translate":"%s: %s"}"#);
        // No chat type data at all: the usual line.
        let t = ChatType::new("x:y", Some(&text("?")));
        let made = t.decoration().decorate(&text("A"), &text("m"), None);
        assert!(nbt_to_json(made.unwrap()).contains("chat.type.text"));
        // More arguments than any chat type has: the usual line too.
        let made = |n: usize| {
            let t = ChatType::new("x:y", Some(&data(vec![s("content"); n])));
            nbt_to_json(
                t.decoration()
                    .decorate(&text("A"), &text("m"), None)
                    .unwrap(),
            )
        };
        assert_eq!(made(MAX_PARAMETERS).matches("\"m\"").count(), 16);
        for n in [MAX_PARAMETERS + 1, 100_000] {
            assert_eq!(
                made(n),
                r#"{"translate":"chat.type.text","with":["A","m"]}"#
            );
        }
    }

    /// The style and every part count towards the size of what is made.
    #[test]
    fn what_is_made_has_a_limit() {
        let long = text(&"x".repeat(60_000));
        let sixteen = Decoration::new("k", &[CONTENT; 16], Compound::default()).unwrap();
        assert_eq!(sixteen.decorate(&text("A"), &long, None), None);
        assert!(sixteen.decorate(&long, &text("m"), Some(&long)).is_some());
        let four = Decoration::new("k", &[CONTENT; 4], Compound::default()).unwrap();
        let made = four.decorate(&text("A"), &long, None).unwrap();
        assert!((240_000..=MAX_MADE).contains(&made.len()));
        let style = vec![(
            "insertion".to_owned(),
            Tag::ByteArray(vec![0; MAX_MADE].into()),
        )];
        let styled = Decoration::new("k", &[CONTENT], Compound(style)).unwrap();
        assert_eq!(styled.decorate(&text("A"), &text("m"), None), None);
    }
}
