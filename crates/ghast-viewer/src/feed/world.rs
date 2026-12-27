//! The `WORLD` message: the dimension the bot is in and the biomes its columns name.

use ghast_protocol::nbt::Tag;
use serde_json::{Value, json};

use super::BotView;
use crate::limits;
use crate::tiles2::component as nbt_json;

/// The payload of `WORLD`.
pub(super) fn world_json(v: &dyn BotView) -> Value {
    let info = v.dimension_info();
    let (min_y, height) = (info.as_ref())
        .map(|i| (i.min_y, i.height))
        .or_else(|| v.build_height())
        .unwrap_or((0, 256));
    let mut j = json!({
        "dimension": limits::name(v.dimension()),
        "minY": min_y,
        "height": height,
    });
    // (a type that is not in the registry of its own server: the overworld's look)
    let named = info.as_ref().and_then(|i| i.type_name.as_deref());
    j["type"] = limits::name(named.unwrap_or("minecraft:overworld")).into();
    j["hasSkyLight"] = info.as_ref().is_none_or(|i| i.has_skylight).into();
    j["hasCeiling"] = info.as_ref().is_some_and(|i| i.has_ceiling).into();
    let ambient = info.as_ref().map_or(0.0, |i| i.ambient_light);
    j["ambientLight"] = limits::finite(ambient, 0.0).into();
    j["seaLevel"] = info.as_ref().map_or(63, |i| i.sea_level).into();
    let data = info.as_ref().and_then(|i| i.data.as_ref());
    if let Some(data) = registry_entry(data, limits::TYPE_BYTES) {
        j["typeData"] = data;
    }
    if let Some(seed) = v.biome_zoom_seed() {
        // (more digits than a number has in JavaScript)
        j["zoomSeed"] = seed.to_string().into();
    }
    let mut biomes: Vec<Value> = Vec::new();
    let mut left = limits::Budget::new();
    for b in v.biome_registry() {
        let i = usize::from(b.id);
        if i >= limits::BIOMES {
            continue;
        }
        if biomes.len() <= i {
            biomes.resize(i + 1, Value::Null);
        }
        biomes[i] = json!({ "name": limits::name(&b.name) });
        let data = registry_entry(b.data.as_ref(), limits::BIOME_BYTES);
        if let Some(data) = data.filter(|d| left.fits(d)) {
            biomes[i]["data"] = data;
        }
    }
    j["biomes"] = biomes.into();
    j
}

/// What a server's registry says, unless it is more than `most` bytes.
fn registry_entry(data: Option<&Tag>, most: usize) -> Option<Value> {
    data.map(nbt_json).filter(|d| limits::weight(d) <= most)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_huge_registry_entry_is_left_out() {
        let entry = |chars: usize| {
            Tag::Compound(ghast_protocol::nbt::Compound(vec![
                ("grass_color".into(), Tag::Int(0x123456)),
                ("fog".into(), Tag::String("x".repeat(chars))),
            ]))
        };
        let small = registry_entry(Some(&entry(10)), limits::BIOME_BYTES).expect("small");
        assert_eq!(small["grass_color"], 0x123456);
        assert_eq!(
            registry_entry(Some(&entry(20_000)), limits::BIOME_BYTES),
            None
        );
        assert_eq!(registry_entry(None, limits::BIOME_BYTES), None);
    }
}
