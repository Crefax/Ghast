//! Parts of the item predicates of 26.x (`can_break`, `can_place_on`) whose wire format is
//! richer than the public field that holds them.

use super::ByteString;
use crate::EncodeError;
use crate::codec::{DecodeResult, EncodeResult, McWrite, Reader};
use crate::nbt::{AnonNbt, tag};
#[cfg(feature = "testgen")]
use crate::testgen::Gen;
use bytes::{BufMut, BytesMut};

/// A bool, then the string if it is `true`; an absent string is the empty one.
pub(crate) fn read_string_or_empty(r: &mut Reader<'_>) -> DecodeResult<ByteString> {
    if r.read_bool()? {
        r.read_string()
    } else {
        Ok(ByteString::new())
    }
}

/// Writes the format of [`read_string_or_empty`].
pub(crate) fn write_string_or_empty(v: &ByteString, w: &mut BytesMut) -> EncodeResult {
    w.put_bool(!v.is_empty());
    if v.is_empty() {
        return Ok(());
    }
    w.put_string(v)
}

/// A string that is empty 30% of the time.
#[cfg(feature = "testgen")]
pub(crate) fn generate_string_or_empty(g: &mut Gen) -> ByteString {
    if g.chance(30) {
        return ByteString::new();
    }
    g.string()
}

/// Partial component matchers (`DataComponentPredicate`): per entry a bool, a registry id and
/// the predicate as NBT. `true` is a predicate type; `false` a component type the item must
/// have, kept as `-1 - id`. The predicates themselves are not kept.
pub(crate) fn read_partial_matchers(r: &mut Reader<'_>) -> DecodeResult<Vec<i32>> {
    let n = partial_matcher_count(r)?;
    let mut ids = Vec::with_capacity(n);
    for _ in 0..n {
        let predicate_type = r.read_bool()?;
        let id = r.read_varint()?;
        AnonNbt::read(r)?;
        ids.push(if predicate_type { id } else { !id });
    }
    Ok(ids)
}

/// Reads past the format of [`read_partial_matchers`].
pub(crate) fn skip_partial_matchers(r: &mut Reader<'_>) -> DecodeResult<()> {
    for _ in 0..partial_matcher_count(r)? {
        r.read_bool()?;
        r.read_varint()?;
        AnonNbt::read(r)?;
    }
    Ok(())
}

fn partial_matcher_count(r: &mut Reader<'_>) -> DecodeResult<usize> {
    let n = r.read_varint()?;
    // (a bool, an id of one byte and a one-byte tag at least)
    r.check_count(i64::from(n), 3)
}

/// Writes the format of [`read_partial_matchers`]. A component type's predicate is always the
/// empty compound; a predicate type's is not known any more, so it is refused.
pub(crate) fn write_partial_matchers(ids: &[i32], w: &mut BytesMut) -> EncodeResult {
    if ids.iter().any(|id| *id >= 0) {
        return Err(EncodeError::OutOfRange("partialMatchers"));
    }
    w.put_len_varint(ids.len())?;
    for id in ids {
        w.put_bool(false);
        w.put_varint(!id);
        w.put_slice(&[tag::COMPOUND, tag::END]);
    }
    Ok(())
}

/// Component types only: the ones that can be written.
#[cfg(feature = "testgen")]
pub(crate) fn generate_partial_matchers(g: &mut Gen) -> Vec<i32> {
    (0..g.count()).map(|_| !(g.below(120) as i32)).collect()
}
