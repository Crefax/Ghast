//! What a right click does on the 26.x client before the held item's own use on the block:
//! `BlockState.useItemOn` of either hand, then `useWithoutItem` of the main hand
//! (`MultiPlayerGameMode.performUseItemOn`), and the food block items, which are eaten where they
//! cannot be placed (`BlockItem.useOn`). Proven by `tests/golden/<version>/block_use.jsonl.gz`.
//!
//! What the client reads and we may not have: a waxed sign swings the arm (26.1, 26.2; its block
//! entity tells, with [`crate::WorldConfig`] block entities on; else the sign counts as not waxed),
//! a hanging sign with click commands takes a hanging sign item (counts as without any), the
//! items a campfire cooks (the server's recipes: counted as none), the operator blocks (taken in
//! creative mode), light on a crop (counted as enough).

use super::data::{Block, BlockState, Item, Property};
use crate::common::Face;
use ghast_protocol::BlockPos;

/// The answer of the clicked block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockUse {
    /// `SUCCESS`: the click ends, the client swings.
    Swing,
    /// `CONSUME` / `SUCCESS_SERVER`: the click ends without a swing of the client's.
    Silent,
    /// The held item's turn.
    Pass,
}

/// A hand's click on a block.
pub(super) struct Click<'a> {
    /// The clicked block.
    pub state: BlockState,
    /// Its position.
    pub pos: BlockPos,
    /// The clicked face.
    pub face: Face,
    /// The hit relative to `pos`.
    pub hit: [f64; 3],
    /// The clicking hand's stack.
    pub held: Option<&'a ghast_inventory::Stack>,
    /// The off hand clicks.
    pub off_hand: bool,
    /// The off hand's stack.
    pub off_stack: Option<&'a ghast_inventory::Stack>,
    /// `abilities.mayBuild` (not in adventure mode).
    pub may_build: bool,
    /// Creative mode.
    pub creative: bool,
    /// `Player.canEat(false)`.
    pub hungry: bool,
}

fn item_of(s: Option<&ghast_inventory::Stack>) -> Option<Item> {
    Item::from_id(u16::try_from(s?.id()).ok()?)
}

fn on(s: BlockState, p: Property) -> bool {
    s.get(p) == Some("true")
}

fn number(s: BlockState, p: Property) -> u8 {
    s.get(p).and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// The click's answer. `at`: the blocks around; `waxed`: what the sign's block entity says.
pub(super) fn block_use(
    c: &Click<'_>,
    at: &dyn Fn(BlockPos) -> BlockState,
    waxed: &dyn Fn() -> bool,
) -> BlockUse {
    use super::proto::types::SlotComponentType as T;
    use BlockUse::{Pass, Silent, Swing};
    let s = c.state;
    let block = s.block();
    let name = block.name();
    let item = item_of(c.held);
    let held = item.map_or("", Item::name);
    let main = !c.off_hand;
    let swing_if = |yes: bool| if yes { Swing } else { Pass };
    let component = |t: T| c.held.and_then(|h| h.components()).and_then(|p| p.get(t.0));

    if name.ends_with("_sign") {
        // SignBlock.useItemOn. A hanging sign item goes on a hanging sign's free sides.
        let hanging = name.ends_with("_hanging_sign");
        if hanging && held.ends_with("_hanging_sign") {
            let chains = match s.get(Property::Facing) {
                Some(f) => {
                    matches!(f, "east" | "west") != matches!(c.face, Face::East | Face::West)
                        || matches!(c.face, Face::Up | Face::Down)
                }
                None => c.face == Face::Down,
            };
            if chains {
                return Pass;
            }
        }
        let applies =
            held.ends_with("_dye") || matches!(held, "ink_sac" | "glow_ink_sac" | "honeycomb");
        return if (applies && c.may_build) || waxed() {
            Swing
        } else {
            Silent
        };
    }
    if name.ends_with("_bed") {
        return if main { Silent } else { Pass };
    }
    if name.ends_with("_shelf") {
        // ShelfBlock.useItemOn: the main hand on the front
        if !main || item.is_none() || s.get(Property::Facing) != Some(face_name(c.face)) {
            return Pass;
        }
        return if super::SHELF_SWINGS { Swing } else { Silent };
    }
    if name.ends_with("copper_golem_statue") {
        let axe = held.ends_with("_axe");
        return swing_if(if name.starts_with("waxed_") {
            !axe
        } else {
            held != "honeycomb" && !(axe && name != "copper_golem_statue")
        });
    }
    if name.ends_with("candle_cake") {
        if matches!(held, "flint_and_steel" | "fire_charge") {
            return Pass;
        }
        // the upper half is the candle
        let out = item.is_none() && on(s, Property::Lit) && c.hit[1] > 0.5;
        return swing_if(out || (main && c.hungry));
    }
    if name.ends_with("candle") {
        return swing_if(item.is_none() && c.may_build && on(s, Property::Lit));
    }
    if name == "flower_pot" || name.starts_with("potted_") {
        let potted = match held {
            "" => false,
            "azalea" | "flowering_azalea" => true,
            _ => Block::from_name(&format!("potted_{held}")).is_some(),
        };
        let empty = name == "flower_pot";
        return match (potted, empty) {
            (true, true) => Swing,
            (true, false) => Silent,
            (false, _) if !main => Pass,
            (false, true) => Silent,
            (false, false) => Swing,
        };
    }
    if name.ends_with("_button") {
        return match (main, on(s, Property::Powered)) {
            (false, _) => Pass,
            (true, true) => Silent,
            (true, false) => Swing,
        };
    }
    match name {
        "decorated_pot" => Swing,
        // VaultBlock.useItemOn: an active vault takes any item (the server swings)
        "vault" => {
            if item.is_some() && s.get(Property::VaultState) == Some("active") {
                Silent
            } else {
                Pass
            }
        }
        "tnt" => swing_if(matches!(held, "flint_and_steel" | "fire_charge")),
        "pumpkin" => swing_if(held == "shears"),
        "bee_nest" | "beehive" => {
            // (the shears' harvest is the server's)
            swing_if(held == "glass_bottle" && number(s, Property::HoneyLevel) >= 5)
        }
        "redstone_ore" | "deepslate_redstone_ore" => {
            let places =
                item.is_some_and(|i| i.block().is_some()) && replaceable(at(c.face.offset(c.pos)));
            swing_if(!places)
        }
        "cauldron" | "water_cauldron" | "lava_cauldron" | "powder_snow_cauldron" => {
            let under_water = || at(Face::Up.offset(c.pos)).phys().fluid() >> 6 == 1;
            let full = number(s, Property::Level) == 3;
            let water = name == "water_cauldron";
            let water_bottle = || {
                // (an optional potion, the first of its registry)
                held == "potion"
                    && component(T::POTION_CONTENTS).is_some_and(|v| v.starts_with(&[1, 0]))
            };
            match held {
                "water_bucket" => Swing,
                "lava_bucket" | "powder_snow_bucket" if under_water() => Silent,
                "lava_bucket" | "powder_snow_bucket" => Swing,
                "bucket" => swing_if(name == "lava_cauldron" || full),
                "glass_bottle" => swing_if(water),
                "potion" => swing_if((name == "cauldron" || water && !full) && water_bottle()),
                _ if water && held.ends_with("_shulker_box") => Swing,
                _ if water && held.ends_with("_banner") => {
                    // (a list: its count first)
                    let layers = component(T::BANNER_PATTERNS);
                    swing_if(layers.is_some_and(|v| v.first().is_some_and(|&n| n != 0)))
                }
                "leather_helmet"
                | "leather_chestplate"
                | "leather_leggings"
                | "leather_boots"
                | "leather_horse_armor"
                | "wolf_armor" => swing_if(water && component(T::DYED_COLOR).is_some()),
                _ => Pass,
            }
        }
        "campfire" | "soul_campfire" => {
            swing_if(super::SHOVELS_DOUSE && held.ends_with("_shovel") && on(s, Property::Lit))
        }
        "composter" => {
            let level = number(s, Property::Level);
            swing_if((level < 8 && COMPOSTABLE.contains(&held)) || (main && level == 8))
        }
        "jukebox" => swing_if(if on(s, Property::HasRecord) {
            main
        } else {
            held.starts_with("music_disc_")
        }),
        "lectern" => match (on(s, Property::HasBook), held) {
            (true, _) => swing_if(main),
            (false, "writable_book" | "written_book") => Swing,
            (false, "") => Pass,
            (false, _) if main => Silent,
            (false, _) => Pass,
        },
        "respawn_anchor" => {
            let charge = number(s, Property::Charges);
            if held == "glowstone" && charge < 4 {
                Swing
            } else if !main
                || charge == 0
                || (charge < 4 && item_of(c.off_stack).is_some_and(|i| i.name() == "glowstone"))
            {
                Pass
            } else {
                Silent
            }
        }
        "chiseled_bookshelf" => bookshelf(c, held),
        "cake" => {
            if number(s, Property::Bites) == 0 && held.ends_with("candle") {
                Swing
            } else if !main {
                Pass
            } else if c.hungry {
                Swing
            } else if item.is_none() {
                Silent
            } else {
                Pass
            }
        }
        "note_block" => swing_if(
            main && !(c.face == Face::Up
                && matches!(
                    held,
                    "zombie_head"
                        | "skeleton_skull"
                        | "creeper_head"
                        | "dragon_head"
                        | "wither_skeleton_skull"
                        | "piglin_head"
                        | "player_head"
                )),
        ),
        // useWithoutItem alone: the main hand's
        _ if !main => Pass,
        "bell" => swing_if(super::blocks::bell_rings(s, c.face, c.hit[1])),
        "light" => Silent,
        "sweet_berry_bush" => swing_if(
            number(s, Property::Age) > 1 && !(held == "bone_meal" && number(s, Property::Age) < 3),
        ),
        "cave_vines" | "cave_vines_plant" => swing_if(on(s, Property::Berries)),
        "repeater" | "comparator" | "daylight_detector" => swing_if(c.may_build),
        "redstone_wire" => swing_if(c.may_build && wire_toggles(s, c.pos, at)),
        "command_block"
        | "chain_command_block"
        | "repeating_command_block"
        | "structure_block"
        | "jigsaw"
        | "test_block"
        | "test_instance_block" => swing_if(c.creative),
        _ => swing_if(crate::sim::activates_1_16(name)),
    }
}

/// Blocks [`block_use`] takes some click on that `activates_1_16` does not name.
pub(super) fn takes_clicks(s: BlockState) -> bool {
    let name = s.block().name();
    name.ends_with("_shelf")
        || name.ends_with("copper_golem_statue")
        || (name.starts_with("cave_vines") && on(s, Property::Berries))
        || (name == "vault" && s.get(Property::VaultState) == Some("active"))
}

fn face_name(f: Face) -> &'static str {
    match f {
        Face::Down => "down",
        Face::Up => "up",
        Face::North => "north",
        Face::South => "south",
        Face::West => "west",
        Face::East => "east",
    }
}

/// `ChiseledBookShelfBlock`: two rows of three slots on the front.
fn bookshelf(c: &Click<'_>, held: &str) -> BlockUse {
    use BlockUse::{Pass, Silent, Swing};
    const SLOTS: [Property; 6] = [
        Property::Slot0Occupied,
        Property::Slot1Occupied,
        Property::Slot2Occupied,
        Property::Slot3Occupied,
        Property::Slot4Occupied,
        Property::Slot5Occupied,
    ];
    let book = matches!(
        held,
        "book" | "written_book" | "enchanted_book" | "writable_book" | "knowledge_book"
    );
    if c.state.get(Property::Facing) != Some(face_name(c.face)) || (c.off_hand && !book) {
        return Pass;
    }
    let [x, y, z] = c.hit;
    let across = match c.face {
        Face::North => 1.0 - x,
        Face::South => x,
        Face::West => z,
        _ => 1.0 - z,
    } as f32;
    let section = |v: f32, n: u8| {
        let k = (v * 16.0 / (16.0 / f32::from(n))).floor();
        k.clamp(0.0, f32::from(n - 1)) as usize
    };
    let slot = section(across, 3) + 3 * section(1.0 - y as f32, 2);
    match (on(c.state, SLOTS[slot]), book) {
        (false, true) => Swing,
        (true, _) if c.off_hand => Pass,
        (true, _) => Swing,
        (false, false) => Silent,
    }
}

/// `RedstoneWireBlock.useWithoutItem`: a dot becomes a cross, a cross a dot unless the wires
/// around hold it (something to connect to on all four sides).
fn wire_toggles(s: BlockState, pos: BlockPos, at: &dyn Fn(BlockPos) -> BlockState) -> bool {
    let sides = [
        (Property::North, Face::North),
        (Property::South, Face::South),
        (Property::West, Face::West),
        (Property::East, Face::East),
    ];
    let joined = |p: Property| s.get(p) != Some("none");
    if sides.iter().all(|&(p, _)| !joined(p)) {
        return true;
    }
    let wire = |p: BlockPos| at(p).block() == Block::REDSTONE_WIRE;
    sides.iter().all(|&(p, _)| joined(p))
        && !sides.iter().all(|&(_, f)| {
            let p = f.offset(pos);
            signals(at(p).block().name()) || wire(Face::Up.offset(p)) || wire(Face::Down.offset(p))
        })
}

/// Blocks a redstone wire beside them connects to (`isSignalSource`, diodes, observers).
fn signals(name: &str) -> bool {
    name.ends_with("_button")
        || name.ends_with("_pressure_plate")
        || name.ends_with("lightning_rod")
        || name.ends_with("sculk_sensor")
        || name.starts_with("redstone_") && !name.ends_with("ore") && name != "redstone_lamp"
        || matches!(
            name,
            "repeater"
                | "comparator"
                | "observer"
                | "lever"
                | "daylight_detector"
                | "detector_rail"
                | "jukebox"
                | "lectern"
                | "target"
                | "trapped_chest"
                | "tripwire_hook"
        )
}

/// `BlockState.canBeReplaced` for an item that is not the block's own.
pub(super) fn replaceable(s: BlockState) -> bool {
    let name = s.block().name();
    match name {
        "snow" => number(s, Property::Layers) == 1,
        _ => REPLACEABLE.contains(&name),
    }
}

/// `BlockItem.useOn` of an item that can also be eaten (carrots, potatoes, sweet and glow
/// berries): whether it goes on the clicked block; `None` for any other item. Their blocks have no
/// collision shape: nobody stands in the way.
pub(super) fn food_placement(
    c: &Click<'_>,
    at: &dyn Fn(BlockPos) -> BlockState,
    in_height: impl Fn(BlockPos) -> bool,
) -> Option<bool> {
    let item = item_of(c.held)?;
    item.food()?;
    let block = item.block()?;
    let spot = if replaceable(c.state) {
        c.pos
    } else {
        let p = c.face.offset(c.pos);
        if !replaceable(at(p)) {
            return Some(false);
        }
        p
    };
    let below = || at(Face::Down.offset(spot)).block().name();
    let holds = match block.name() {
        "carrots" | "potatoes" => below() == "farmland",
        "sweet_berry_bush" => matches!(
            below(),
            "farmland"
                | "dirt"
                | "grass_block"
                | "podzol"
                | "coarse_dirt"
                | "mycelium"
                | "rooted_dirt"
                | "moss_block"
                | "pale_moss_block"
                | "mud"
                | "muddy_mangrove_roots"
        ),
        "cave_vines" => {
            let above = at(Face::Up.offset(spot));
            above
                .phys()
                .has(ghast_data::modern::state_flags::STURDY_DOWN)
                || above.block().name().starts_with("cave_vines")
        }
        _ => return None,
    };
    Some(holds && in_height(spot))
}

const REPLACEABLE: &[&str] = &[
    "air",
    "void_air",
    "cave_air",
    "water",
    "lava",
    "bubble_column",
    "short_grass",
    "tall_grass",
    "fern",
    "large_fern",
    "dead_bush",
    "bush",
    "red_shrub",
    "short_dry_grass",
    "tall_dry_grass",
    "seagrass",
    "tall_seagrass",
    "fire",
    "soul_fire",
    "vine",
    "glow_lichen",
    "sculk_vein",
    "resin_clump",
    "light",
    "structure_void",
    "warped_roots",
    "crimson_roots",
    "nether_sprouts",
    "leaf_litter",
    "hanging_roots",
];

/// The items a composter takes (26.3 `minecraft:compostable`, before it a table of the
/// composter's).
const COMPOSTABLE: &[&str] = &[
    "acacia_leaves",
    "acacia_sapling",
    "allium",
    "apple",
    "azalea",
    "azalea_leaves",
    "azure_bluet",
    "baked_potato",
    "beetroot",
    "beetroot_seeds",
    "big_dripleaf",
    "birch_leaves",
    "birch_sapling",
    "blue_orchid",
    "bread",
    "brown_mushroom",
    "brown_mushroom_block",
    "bush",
    "cactus",
    "cactus_flower",
    "cake",
    "carrot",
    "carved_pumpkin",
    "cherry_leaves",
    "cherry_sapling",
    "closed_eyeblossom",
    "cocoa_beans",
    "cookie",
    "cornflower",
    "crimson_fungus",
    "crimson_roots",
    "dandelion",
    "dark_oak_leaves",
    "dark_oak_sapling",
    "dried_kelp",
    "dried_kelp_block",
    "fern",
    "firefly_bush",
    "flowering_azalea",
    "flowering_azalea_leaves",
    "glow_berries",
    "glow_lichen",
    "hanging_roots",
    "hay_block",
    "jungle_leaves",
    "jungle_sapling",
    "kelp",
    "large_fern",
    "leaf_litter",
    "lilac",
    "lily_of_the_valley",
    "lily_pad",
    "mangrove_leaves",
    "mangrove_propagule",
    "mangrove_roots",
    "melon",
    "melon_seeds",
    "melon_slice",
    "moss_block",
    "moss_carpet",
    "mushroom_stem",
    "nether_sprouts",
    "nether_wart",
    "nether_wart_block",
    "oak_leaves",
    "oak_sapling",
    "open_eyeblossom",
    "orange_poplar_leaves",
    "orange_tulip",
    "oxeye_daisy",
    "pale_hanging_moss",
    "pale_moss_block",
    "pale_moss_carpet",
    "pale_oak_leaves",
    "pale_oak_sapling",
    "peony",
    "pink_petals",
    "pink_tulip",
    "pitcher_plant",
    "pitcher_pod",
    "poplar_sapling",
    "poppy",
    "potato",
    "pumpkin",
    "pumpkin_pie",
    "pumpkin_seeds",
    "red_mushroom",
    "red_mushroom_block",
    "red_poplar_leaves",
    "red_shrub",
    "red_tulip",
    "rose_bush",
    "sea_pickle",
    "seagrass",
    "shelf_mushroom",
    "short_dry_grass",
    "short_grass",
    "shroomlight",
    "small_dripleaf",
    "spore_blossom",
    "spruce_leaves",
    "spruce_sapling",
    "straw_bed",
    "sugar_cane",
    "sunflower",
    "sweet_berries",
    "tall_dry_grass",
    "tall_grass",
    "torchflower",
    "torchflower_seeds",
    "twisting_vines",
    "vine",
    "warped_fungus",
    "warped_roots",
    "warped_wart_block",
    "weeping_vines",
    "wheat",
    "wheat_seeds",
    "white_tulip",
    "wildflowers",
    "wither_rose",
    "yellow_poplar_leaves",
];
