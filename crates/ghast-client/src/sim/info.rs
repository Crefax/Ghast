//! What the server said about the world as a whole: the dimension and the biome registry
//! ([`WorldView::dimension_info`](super::WorldView::dimension_info),
//! [`WorldView::biome_registry`](super::WorldView::biome_registry)).

use ghast_protocol::nbt::Tag;

/// The dimension the player is in.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DimensionInfo {
    /// The key of its dimension type, e.g. `minecraft:the_nether` (the world's own name is
    /// [`crate::TickView::dimension`]). `None` on 1.16.5 when the type the server sent is not in the
    /// registry it sent.
    pub type_name: Option<String>,
    /// Lowest block y (0 before 26.x).
    pub min_y: i32,
    /// Number of block rows (256 before 26.x).
    pub height: i32,
    /// The dimension has sky light.
    pub has_skylight: bool,
    /// The dimension has a ceiling (the nether).
    pub has_ceiling: bool,
    /// How bright a block without light looks (0 to 1).
    pub ambient_light: f32,
    /// The sea level (`World.getSeaLevel`): sent on 26.x, 63 before.
    pub sea_level: i32,
    /// The dimension type as the server sent it: always on 1.16.5; on 26.x `None` for a type of
    /// a pack the client said it knows (the vanilla ones, from a vanilla server); never on
    /// 1.8.9 and 1.12.2, which send a number.
    pub data: Option<Tag>,
}

impl DimensionInfo {
    /// A dimension made by hand, for tests and for a [`WorldView`](super::WorldView) of one's own:
    /// with sky light, without a ceiling or ambient light, sea level 63 and no data. The fields can
    /// be set afterwards.
    ///
    /// ```
    /// use ghast_client::DimensionInfo;
    /// let mut d = DimensionInfo::new("minecraft:the_nether", 0, 256);
    /// assert!(d.has_skylight && !d.has_ceiling && d.sea_level == 63);
    /// (d.has_skylight, d.has_ceiling, d.ambient_light) = (false, true, 0.1);
    /// ```
    #[must_use]
    pub fn new(type_name: impl Into<String>, min_y: i32, height: i32) -> Self {
        DimensionInfo {
            type_name: Some(type_name.into()),
            min_y,
            height,
            has_skylight: true,
            has_ceiling: false,
            ambient_light: 0.0,
            sea_level: 63,
            data: None,
        }
    }
}

/// A biome of the session's registry.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct BiomeEntry {
    /// The id, as in [`crate::WorldView::biome_at`] and in a column snapshot.
    pub id: u16,
    /// The key, e.g. `minecraft:plains`.
    pub name: String,
    /// The biome's data (climate, colours, sounds) as the server sent it. `None` for a biome of a
    /// pack the client said it knows (26.x; the vanilla ones, from a vanilla server), when the
    /// world did not keep biomes as the registry arrived ([`crate::Client::world_config`]), and on
    /// 1.8.9 and 1.12.2, which send none.
    pub data: Option<Tag>,
}

impl BiomeEntry {
    /// A biome without data, made by hand like [`DimensionInfo::new`].
    ///
    /// ```
    /// let b = ghast_client::BiomeEntry::new(1, "minecraft:plains");
    /// assert_eq!((b.id, &*b.name, b.data), (1, "minecraft:plains", None));
    /// ```
    #[must_use]
    pub fn new(id: u16, name: impl Into<String>) -> Self {
        BiomeEntry {
            id,
            name: name.into(),
            data: None,
        }
    }
}

/// The dimension of 1.8.9 and 1.12.2 by its number (`WorldProvider`, `Dimension`): only the
/// overworld has sky light there. `None` for a number vanilla does not have.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
pub(super) fn numbered_dimension(id: i32) -> Option<DimensionInfo> {
    let (name, ambient_light) = match id {
        -1 => ("minecraft:the_nether", 0.1),
        0 => ("minecraft:overworld", 0.0),
        1 => ("minecraft:the_end", 0.0),
        _ => return None,
    };
    Some(DimensionInfo {
        type_name: Some(name.into()),
        min_y: 0,
        height: 256,
        has_skylight: id == 0,
        has_ceiling: id == -1,
        ambient_light,
        sea_level: 63,
        data: None,
    })
}

/// The biomes of 1.8.9 and 1.12.2, whose ids are bytes, by the version's table of names.
#[cfg(any(feature = "v1_8", feature = "v1_12_2"))]
pub(super) fn vanilla_biomes<'a>(name: impl Fn(u16) -> Option<&'a str>) -> Vec<BiomeEntry> {
    let entry = |id| {
        Some(BiomeEntry {
            id,
            name: format!("minecraft:{}", name(id)?),
            data: None,
        })
    };
    (0..256).filter_map(entry).collect()
}

/// The registries in a 1.16.5 join packet (`dimensionCodec`): each one's entries have a `name`,
/// an `id` and their data, `element`.
#[cfg(feature = "v1_16_5")]
mod codec {
    use super::{BiomeEntry, DimensionInfo, Tag};
    use ghast_protocol::nbt::{Compound, RawNbt};
    use std::collections::HashMap;

    fn compound(nbt: &RawNbt) -> Option<Compound> {
        match nbt.parse().ok()??.tag {
            Tag::Compound(c) => Some(c),
            _ => None,
        }
    }

    /// `(name, id, element)` of each entry of registry `key`.
    fn entries(codec: Compound, key: &str) -> Vec<(String, i32, Tag)> {
        fn take(c: Compound, key: &str) -> Option<Tag> {
            c.0.into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
        }
        let list = take(codec, key).and_then(|r| match r {
            Tag::Compound(r) => take(r, "value"),
            _ => None,
        });
        let Some(Tag::List(list)) = list else {
            return Vec::new();
        };
        let entry = |e: Tag| {
            let Tag::Compound(c) = e else { return None };
            let (Some(Tag::String(name)), Some(&Tag::Int(id))) = (c.get("name"), c.get("id"))
            else {
                return None;
            };
            Some((name.clone(), id, take(c, "element")?))
        };
        list.items.into_iter().filter_map(entry).collect()
    }

    /// The dimension type `dimension` of a join or respawn packet, named by `codec`.
    pub(in crate::sim) fn dimension(codec: &RawNbt, dimension: &RawNbt) -> Option<DimensionInfo> {
        let c = compound(dimension)?;
        let flag = |k: &str| matches!(c.get(k), Some(Tag::Byte(b)) if *b != 0);
        // The server writes both with one codec, but the order of the fields is a hash map's.
        // (A map here as well: the server chooses how many there are.)
        let fields: HashMap<&str, &Tag> = c.0.iter().map(|(k, v)| (&**k, v)).collect();
        let same = |e: &Tag| {
            e.as_compound().is_some_and(|e| {
                e.0.len() == c.0.len() && e.0.iter().all(|(k, v)| fields.get(&**k) == Some(&v))
            })
        };
        let types = compound(codec).map(|c| entries(c, "minecraft:dimension_type"));
        let own = types.into_iter().flatten().find(|(_, _, e)| same(e));
        Some(DimensionInfo {
            type_name: own.map(|(name, _, _)| name),
            min_y: 0,
            height: 256,
            has_skylight: flag("has_skylight"),
            has_ceiling: flag("has_ceiling"),
            ambient_light: match c.get("ambient_light") {
                Some(Tag::Float(v)) => *v,
                _ => 0.0,
            },
            sea_level: 63,
            data: Some(Tag::Compound(c)),
        })
    }

    /// The biomes of `codec`.
    pub(in crate::sim) fn biomes(codec: &RawNbt) -> Vec<BiomeEntry> {
        let all = compound(codec).map(|c| entries(c, "minecraft:worldgen/biome"));
        all.into_iter()
            .flatten()
            .filter_map(|(name, id, data)| {
                Some(BiomeEntry {
                    id: u16::try_from(id).ok()?,
                    name,
                    data: Some(data),
                })
            })
            .collect()
    }

    /// A dimension type with very many fields, in another order than in the registry, is found
    /// without a search for each (which took 13 s here).
    #[test]
    fn a_huge_dimension_type_is_named() {
        use ghast_protocol::nbt::{List, NamedTag};
        let root = |tag: Tag| {
            let name = String::new();
            RawNbt::from_named(&NamedTag { name, tag }).unwrap()
        };
        let compound = |e: Vec<(&str, Tag)>| {
            Tag::Compound(Compound(
                e.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
            ))
        };
        let mut fields: Vec<(String, Tag)> = (0..100_000)
            .map(|i| (format!("{i:06}"), Tag::Byte(1)))
            .collect();
        let element = Tag::Compound(Compound(fields.clone()));
        fields.reverse();
        let entry = compound(vec![
            ("name", Tag::String("x:huge".into())),
            ("id", Tag::Int(0)),
            ("element", element),
        ]);
        let list = Tag::List(List {
            elem_type: entry.type_id(),
            items: vec![entry],
        });
        let types = compound(vec![("value", list)]);
        let codec = root(compound(vec![("minecraft:dimension_type", types)]));
        let own = root(Tag::Compound(Compound(fields)));
        let start = std::time::Instant::now();
        let d = dimension(&codec, &own).unwrap();
        assert!(start.elapsed() < std::time::Duration::from_secs(4));
        assert_eq!(d.type_name.as_deref(), Some("x:huge"));
    }
}
#[cfg(feature = "v1_16_5")]
pub(super) use codec::{biomes as codec_biomes, dimension as codec_dimension};
