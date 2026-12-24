//! Hand-written parts of the item predicates of 26.x (`can_break`, `can_place_on`).

use super::ByteString;
use crate::codec::{DecodeResult, EncodeResult, McWrite, Reader};
use crate::nbt::AnonNbt;
#[cfg(feature = "testgen")]
use crate::testgen::Gen;
use bytes::BytesMut;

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

/// One predicate on the components of an item or a block entity, as `can_break` and
/// `can_place_on` of 26.x carry them (vanilla `DataComponentPredicate.Single`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ComponentPredicate {
    /// What is asked.
    pub kind: ComponentPredicateKind,
    /// The predicate itself, in the layout of its kind (undecoded). Vanilla writes the empty
    /// compound for [`ComponentPredicateKind::HasComponent`].
    pub value: AnonNbt,
}

/// The kind of a [`ComponentPredicate`]. The ids are those of the version in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ComponentPredicateKind {
    /// An entry of the registry `minecraft:data_component_predicate_type` (damage,
    /// enchantments, ...).
    Predicate(i32),
    /// The component of this type (`minecraft:data_component_type`) must be there, whatever
    /// its value.
    HasComponent(i32),
}

impl ComponentPredicate {
    /// The predicate "the component of this type is there", as vanilla writes it.
    pub fn has_component(component_type: i32) -> Self {
        Self {
            kind: ComponentPredicateKind::HasComponent(component_type),
            value: AnonNbt::EMPTY_COMPOUND,
        }
    }

    /// Reads a bool (`true`: a predicate type, `false`: a component type), the id and the value.
    pub fn read(r: &mut Reader<'_>) -> DecodeResult<Self> {
        let predicate_type = r.read_bool()?;
        let id = r.read_varint()?;
        Ok(Self {
            kind: if predicate_type {
                ComponentPredicateKind::Predicate(id)
            } else {
                ComponentPredicateKind::HasComponent(id)
            },
            value: AnonNbt::read(r)?,
        })
    }

    /// Writes the format of [`read`](Self::read).
    pub fn write(&self, w: &mut BytesMut) {
        let (predicate_type, id) = match self.kind {
            ComponentPredicateKind::Predicate(id) => (true, id),
            ComponentPredicateKind::HasComponent(id) => (false, id),
        };
        w.put_bool(predicate_type);
        w.put_varint(id);
        self.value.write(w);
    }
}

#[cfg(feature = "testgen")]
impl crate::testgen::Generate for ComponentPredicate {
    fn generate(g: &mut Gen) -> Self {
        let id = g.below(120) as i32;
        if g.chance(50) {
            return Self::has_component(id);
        }
        Self {
            kind: ComponentPredicateKind::Predicate(id),
            value: g.anon_nbt(),
        }
    }
}
