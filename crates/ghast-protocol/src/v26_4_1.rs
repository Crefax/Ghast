//! Protocol 779 (Minecraft 26.4.1): the one packet whose layout differs from protocol 778.
//!
//! 26.4.1 speaks 26.4's protocol: the same packet ids and, except for the packet here, the same
//! layouts. Its row in [`versions`](crate::versions) therefore names the module
//! [`v26_4`](crate::v26_4): use that module for everything else and write the handshake with
//! 779.
//!
//! The exception is serverbound `set_game_rule` (the in-game rules screen of an operator). 26.4
//! sends each rule by its key; 26.4.1 sends its id in the `minecraft:game_rule` registry, and
//! limits the list and the values. The answer of the server, `game_rule_values`, is 26.4's.
//! [`v26_4`](crate::v26_4)'s `SetGameRule` and its `ServerboundPlayPacket::SetGameRule` are
//! wrong on a 26.4.1 connection; send this [`SetGameRule`] instead.

use bytes::BytesMut;
use bytestring::ByteString;

use crate::codec::{Decode, DecodeResult, Encode, EncodeResult, McWrite, PREALLOC_LIMIT, Reader};
use crate::error::{DecodeError, EncodeError};
use crate::packet::{Direction, Packet, State};
use crate::v26_4::play::serverbound::id;

/// Most entries one [`SetGameRule`] may carry; a vanilla server disconnects on more.
pub const MAX_GAME_RULES: usize = 256;

/// Longest [`GameRule::value`], in UTF-16 units; a vanilla server disconnects on more.
pub const MAX_GAME_RULE_VALUE_LEN: usize = 64;

/// `set_game_rule` (serverbound play) of protocol 779.
///
/// Encoding fails when a limit is exceeded ([`MAX_GAME_RULES`], [`MAX_GAME_RULE_VALUE_LEN`]).
///
/// ```
/// use ghast_protocol::v26_4_1::{GameRule, SetGameRule};
/// use ghast_protocol::{FrameEncoder, Packet};
///
/// // `minecraft:keep_inventory` is entry 18 of the 26.4.1 registry.
/// let rule = GameRule { rule: 18, value: "true".into() };
/// let mut enc = FrameEncoder::new();
/// enc.write_packet(&SetGameRule { entries: vec![rule] }).unwrap();
/// // frame length, packet id, one entry: the registry id, then the value
/// assert_eq!(&enc.take()[..], b"\x08\x3a\x01\x12\x04true");
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetGameRule {
    /// The rules to set.
    pub entries: Vec<GameRule>,
}

/// One entry of [`SetGameRule`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRule {
    /// The rule's id in the built-in registry `minecraft:game_rule` (`protocol_id` in the
    /// `registries.json` report of the vanilla server), written as it is: not shifted by one
    /// like a [`Holder`](crate::types::holder::Holder).
    pub rule: i32,
    /// The value as text: `"true"`, `"3"`.
    pub value: ByteString,
}

/// Length of `s` as vanilla counts it.
fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl Decode for GameRule {
    fn decode(r: &mut Reader<'_>) -> DecodeResult<Self> {
        let rule = r.read_varint()?;
        let value = r.read_string()?;
        let len = utf16_len(&value);
        if len > MAX_GAME_RULE_VALUE_LEN {
            return Err(DecodeError::LengthTooLarge {
                len,
                limit: MAX_GAME_RULE_VALUE_LEN,
            });
        }
        Ok(Self { rule, value })
    }
}

impl Encode for GameRule {
    fn encode(&self, w: &mut BytesMut) -> EncodeResult {
        let len = utf16_len(&self.value);
        if len > MAX_GAME_RULE_VALUE_LEN {
            return Err(EncodeError::LengthOverflow {
                len,
                max: MAX_GAME_RULE_VALUE_LEN,
            });
        }
        w.put_varint(self.rule);
        w.put_string(&self.value)
    }
}

impl Decode for SetGameRule {
    fn decode(r: &mut Reader<'_>) -> DecodeResult<Self> {
        let count = r.read_varint()?;
        let count = r.check_count(i64::from(count), 2)?;
        if count > MAX_GAME_RULES {
            return Err(DecodeError::LengthTooLarge {
                len: count,
                limit: MAX_GAME_RULES,
            });
        }
        let mut entries = Vec::with_capacity(count.min(PREALLOC_LIMIT));
        for _ in 0..count {
            entries.push(GameRule::decode(r)?);
        }
        Ok(Self { entries })
    }
}

impl Encode for SetGameRule {
    fn encode(&self, w: &mut BytesMut) -> EncodeResult {
        if self.entries.len() > MAX_GAME_RULES {
            return Err(EncodeError::LengthOverflow {
                len: self.entries.len(),
                max: MAX_GAME_RULES,
            });
        }
        w.put_len_varint(self.entries.len())?;
        self.entries.iter().try_for_each(|e| e.encode(w))
    }
}

impl Packet for SetGameRule {
    const ID: i32 = id::SET_GAME_RULE;
    const NAME: &'static str = "set_game_rule";
    const STATE: State = State::Play;
    const DIRECTION: Direction = Direction::Serverbound;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode_exact;
    use bytes::Bytes;

    fn rule(rule: i32, value: &str) -> GameRule {
        GameRule {
            rule,
            value: value.into(),
        }
    }

    fn encode(entries: Vec<GameRule>) -> Result<Bytes, EncodeError> {
        let mut w = BytesMut::new();
        SetGameRule { entries }.encode(&mut w)?;
        Ok(w.freeze())
    }

    /// Bytes written by hand from vanilla's codecs: a VarInt count, then per entry the plain
    /// registry id (`ByteBufCodecs.holderRegistry`) and a length-prefixed string.
    #[test]
    fn wire() {
        let entries = vec![rule(0, "false"), rule(40, "3"), rule(300, "")];
        let bytes = encode(entries.clone()).unwrap();
        assert_eq!(&bytes[..], b"\x03\x00\x05false\x28\x013\xac\x02\x00");
        let back: SetGameRule = decode_exact(&bytes).unwrap();
        assert_eq!(back.entries, entries);
        for cut in 0..bytes.len() {
            assert!(
                decode_exact::<SetGameRule>(&bytes.slice(..cut)).is_err(),
                "{cut}"
            );
        }
        // 26.4's own packet names the rule by its key: other bytes for the same id.
        assert_eq!(
            SetGameRule::ID,
            <crate::v26_4::play::serverbound::SetGameRule as Packet>::ID
        );
        assert!(decode_exact::<crate::v26_4::play::serverbound::SetGameRule>(&bytes).is_err());
    }

    #[test]
    fn limits() {
        // UTF-16 units, not bytes: U+1F600 is two units and four bytes.
        let longest = "\u{1F600}".repeat(MAX_GAME_RULE_VALUE_LEN / 2);
        let bytes = encode(vec![rule(1, &longest)]).unwrap();
        assert!(decode_exact::<SetGameRule>(&bytes).is_ok());
        let long = longest + "x";
        assert_eq!(
            encode(vec![rule(1, &long)]),
            Err(EncodeError::LengthOverflow { len: 65, max: 64 })
        );
        let mut w = BytesMut::from(&[1, 1][..]);
        w.put_string(&long).unwrap();
        assert_eq!(
            decode_exact::<SetGameRule>(&w.freeze()),
            Err(DecodeError::LengthTooLarge { len: 65, limit: 64 })
        );

        let bytes = encode(vec![rule(1, "1"); MAX_GAME_RULES]).unwrap();
        assert!(decode_exact::<SetGameRule>(&bytes).is_ok());
        assert_eq!(
            encode(vec![rule(1, "1"); MAX_GAME_RULES + 1]),
            Err(EncodeError::LengthOverflow { len: 257, max: 256 })
        );
        let mut w = BytesMut::new();
        w.put_varint(257);
        for _ in 0..257 {
            rule(1, "1").encode(&mut w).unwrap();
        }
        assert_eq!(
            decode_exact::<SetGameRule>(&w.freeze()),
            Err(DecodeError::LengthTooLarge {
                len: 257,
                limit: 256
            })
        );
    }
}
