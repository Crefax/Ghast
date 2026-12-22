//! 1.16.5 sessions on the page (also 1.16.2 and 1.16.3): 1.16.5 blocks, items and entity types
//! mapped onto the 1.8 assets the page draws with, by the same rules as 26.x (see
//! `ghast_viewer::v26_1` when its feature is on): exact where 1.8 has the block or item
//! (pre-flattening `id:meta` from minecraft-data's legacy table, matched property by property),
//! a look-alike for blocks and items added later (nether woods → old woods, blackstone →
//! cobblestone, concrete → stained clay, any stair / slab / fence / door ... → a 1.8 one of the
//! same shape), else stone, a stone slab, water / lava or air by shape.
//!
//! The world is 256 blocks high (`0..256`), so the page shows it whole (`worldMinY` 0).

use ghast_data::v1_16_5 as d26;
use ghast_entity::v1_16_5 as ent;
use ghast_protocol::codec::decode_exact;

/// The clientbound ids the mapping reads (1.16.5 has no `hurt_animation`: hurts are entity
/// status 2).
mod cb {
    pub(super) use ghast_protocol::v1_16_5::play::clientbound::id::{
        ANIMATION, ENTITY_STATUS, MAP_CHUNK, TILE_ENTITY_DATA,
    };
    /// No such packet in 1.16.5 (an id no packet has).
    pub(super) const HURT_ANIMATION: i32 = i32::MIN;
}

/// No `swing_animation` in 1.16.5.
const SWING_ANIMATION: Option<i32> = None;

/// Hurts come as entity status 2.
const HURT_BY_STATUS: bool = true;

/// The inventory version of this mapping.
const INV: ghast_inventory::Version = ghast_inventory::Version::V1_16_5;

/// The fluid of a state: 0 none, 1 water, 2 lava.
fn fluid_kind(s: d26::BlockState) -> u8 {
    match s.fluid().map(|f| f.kind) {
        Some(ghast_data::FluidKind::Water) => 1,
        Some(ghast_data::FluidKind::Lava) => 2,
        None => 0,
    }
}

/// The top of a state's collision shape (`None`: it has none).
fn shape_top(s: d26::BlockState) -> Option<f64> {
    let boxes = s.shape();
    (!boxes.is_empty()).then(|| boxes.iter().map(|b| b.max_y).fold(0.0, f64::max))
}

fn item_name(it: d26::Item) -> &'static str {
    it.info().name
}

fn item_display_name(it: d26::Item) -> &'static str {
    it.info().display_name
}

/// A dropped item's `(id, damage, count)`.
fn item_entity(e: &ghast_entity::Entity) -> Option<(i32, i16, i32)> {
    e.item().map(|it| (it.id, it.damage, i32::from(it.count)))
}

use crate::skip_tests as modern_tests;

#[allow(clippy::duplicate_mod)]
#[path = "modern_map.rs"]
mod imp;

pub use imp::{
    block, block_is_stand_in, entity_is_stand_in, entity_name, entity_text, item, item_drawn,
    stack_text,
};

/// The column of a chunk packet or of a block entity the page may draw (a sign's text …).
fn column_of(id: i32, body: &bytes::Bytes) -> Option<(i32, i32)> {
    use ghast_protocol::v1_16_5::play::clientbound::TileEntityData;
    match id {
        cb::MAP_CHUNK => crate::chunk_column(body),
        cb::TILE_ENTITY_DATA => {
            let at = decode_exact::<TileEntityData>(body).ok()?.location;
            Some((at.x >> 4, at.z >> 4))
        }
        _ => None,
    }
}

/// This version's mapping, for the session code.
pub(crate) const MAP: crate::ModernMap = crate::ModernMap {
    block: imp::block,
    item: imp::item,
    entity_text: imp::entity_text,
    stack_text: |st, names| imp::stack_text(st, names),
    entity_name: imp::entity_name,
    info: ent::info,
    item_entity,
    flags: ent::flags,
    legacy_types: false,
    height: (0, 256),
    inventory: INV,
    raw_packets: &[
        cb::ANIMATION,
        cb::ENTITY_STATUS,
        cb::MAP_CHUNK,
        cb::TILE_ENTITY_DATA,
    ],
    column_of,
    tile_at: |_, _| None,
    tile: Some(imp::tile),
    fx: imp::fx,
    game: "1.16.5",
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::event;

    fn b(spec: &str) -> u16 {
        let (name, props) = spec.split_once('[').unwrap_or((spec, ""));
        let props: Vec<(d26::Property, &str)> = props
            .trim_end_matches(']')
            .split(',')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (d26::Property::from_name(k).unwrap(), v))
            .collect();
        let s = d26::Block::from_name(name)
            .unwrap_or_else(|| panic!("{name}"))
            .state_with(&props)
            .unwrap_or_else(|| panic!("{spec}"));
        block(u32::from(s.id()))
    }

    #[test]
    fn old_blocks_are_exact() {
        assert_eq!(b("air"), 0);
        assert_eq!(b("stone"), 1 << 4);
        assert_eq!(b("granite"), 1 << 4 | 1);
        assert_eq!(b("grass_block[snowy=false]"), 2 << 4);
        // 1.16.5 still calls it `grass` (26.x: `short_grass`)
        assert_eq!(b("grass"), 31 << 4 | 1);
        assert_eq!(b("grass_path"), 3 << 4);
        assert_eq!(b("spruce_planks"), 5 << 4 | 1);
        assert_eq!(b("water[level=0]"), 9 << 4);
        assert_eq!(
            b("smooth_stone_slab[type=bottom,waterlogged=false]"),
            44 << 4
        );
        assert_eq!(
            b("oak_stairs[facing=west,half=top,shape=straight,waterlogged=false]"),
            53 << 4 | 5
        );
        assert_eq!(b("red_wool"), 35 << 4 | 14);
        assert_eq!(b("oak_log[axis=x]"), 17 << 4 | 4);
        assert!(!block_is_stand_in(u32::from(
            d26::Block::from_name("grass").unwrap().default_state().id()
        )));
    }

    #[test]
    fn new_blocks_look_alike() {
        let stand_in = |n: &str| {
            let st = u32::from(d26::Block::from_name(n).unwrap().default_state().id());
            (block(st), block_is_stand_in(st))
        };
        assert_eq!(stand_in("crimson_planks"), (5 << 4 | 5, true));
        assert_eq!(stand_in("blackstone"), (4 << 4, true));
        assert_eq!(stand_in("white_concrete"), (159 << 4, true));
        assert_eq!(stand_in("netherite_block"), (42 << 4, true));
        // every state is drawn with something unless it is air-like
        for i in 0..d26::STATE_COUNT as u32 {
            let s = d26::BlockState::from_id(i as u16).unwrap();
            if block(i) == 0 {
                assert!(s.is_air() || s.shape().is_empty(), "{s}");
            }
        }
    }

    #[test]
    fn items() {
        let id = |n: &str| i32::from(d26::Item::from_name(n).unwrap().id());
        assert_eq!(item(id("diamond_sword"), 5), (276, 5));
        assert_eq!(item(id("grass"), 0), (31, 1));
        assert_eq!(item(id("netherite_sword"), 0), (276, 0));
        assert_eq!(item_drawn(id("crossbow"), 0), ((261, 0), true));
        let st = ghast_inventory::Stack::new(id("diamond_pickaxe"), 1, 0);
        let j = stack_text(&st, |_| None);
        assert_eq!(j["id"], "minecraft:diamond_pickaxe");
        assert_eq!(j["name"], "Diamond Pickaxe");
        assert_eq!(j["standIn"], false);
    }

    #[test]
    fn entity_events() {
        let f = |id: i32, body: &[u8]| imp::fx(id, &bytes::Bytes::copy_from_slice(body));
        assert_eq!(f(cb::ANIMATION, &[9, 0]), Some((9, event::SWING)));
        assert_eq!(f(cb::ANIMATION, &[9, 3]), Some((9, event::SWING)));
        assert_eq!(f(cb::ANIMATION, &[9, 2]), None);
        assert_eq!(
            f(cb::ENTITY_STATUS, &[0, 0, 0, 7, 2]),
            Some((7, event::HURT))
        );
        assert_eq!(
            f(cb::ENTITY_STATUS, &[0, 0, 1, 0, 3]),
            Some((256, event::DEATH))
        );
        assert_eq!(f(cb::ENTITY_STATUS, &[0, 0, 1, 0, 9]), None);
    }

    #[test]
    fn entities() {
        assert_eq!(entity_name("zombie"), "Zombie");
        assert_eq!(entity_name("zombified_piglin"), "PigZombie");
        assert_eq!(entity_name("potion"), "ThrownPotion");
        assert!(!entity_is_stand_in("potion"));
        assert_eq!(entity_name("piglin"), "");
        assert!(entity_is_stand_in("hoglin"));
    }
}
