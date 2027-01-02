//! What the held item does to the block it is clicked on, on the 26.x client (`Item.useOn` in
//! `MultiPlayerGameMode.performUseItemOn`, after the block itself passed): hoes, shovels and axes,
//! honeycomb, flint and steel, fire charges, bone meal, shears, the brush, the eye of ender, and the
//! items with a plain answer (minecarts, spawn eggs, fireworks, ...). Proven by
//! `tests/golden/<version>/item_use.jsonl.gz`.
//!
//! What the client reads and this does not: light on a pitcher crop (counted as enough), entities in
//! the way of an end crystal other than those that stop a block, a tool's own `block_transformer`
//! component (26.3+; counted as the item's default). Not decided ([`item_on`] gives `None`): armor
//! stands, paintings, item frames and cushions (they test the entity's place), bone meal on glow
//! lichen, and block items.

use super::block_use::{Click, item_of, number, on, replaceable};
use super::data::{Block, BlockState, Property};
use crate::common::Face;
use ghast_data::modern::state_flags as sf;
use ghast_protocol::BlockPos;

/// The result of the item's `useOn` on the client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    /// `SUCCESS`: the click ends with the swing.
    Swing,
    /// `CONSUME`, the hand uses the item from now on (the brush).
    Uses,
    /// `FAIL`: the click ends, no item use in the air.
    Fail,
    /// `PASS`: the item's use in the air follows.
    Pass,
}

/// The item's turn on a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ItemOn {
    pub answer: Answer,
    /// The block the client sets itself (the server's ack settles it).
    pub set: Option<(BlockPos, BlockState)>,
    /// One item of the stack is used up on the client.
    pub uses_one: bool,
}

const PASS: ItemOn = ItemOn {
    answer: Answer::Pass,
    set: None,
    uses_one: false,
};
const FAIL: ItemOn = ItemOn {
    answer: Answer::Fail,
    ..PASS
};
const SWING: ItemOn = ItemOn {
    answer: Answer::Swing,
    ..PASS
};

/// What else an item asks.
pub(super) struct Around<'a> {
    /// The blocks.
    pub at: &'a dyn Fn(BlockPos) -> BlockState,
    /// A position is inside the build height.
    pub in_height: &'a dyn Fn(BlockPos) -> bool,
    /// An entity that stops a block is in that cell.
    pub entity_in: &'a dyn Fn(BlockPos) -> bool,
    /// Sneaking.
    pub sneaking: bool,
    /// Gliding with an elytra.
    pub gliding: bool,
    /// The overworld or the nether: an obsidian frame lights up.
    pub portals: bool,
}

/// `ItemStack.useOn` of the clicking hand's item, `None` where it is not decided here. (Adventure
/// mode is the caller's.)
pub(super) fn item_on(c: &Click<'_>, w: &Around<'_>) -> Option<ItemOn> {
    let Some(item) = item_of(c.held) else {
        return Some(PASS);
    };
    if item.block().is_some() {
        return None;
    }
    let (s, pos, at) = (c.state, c.pos, w.at);
    let name = s.block().name();
    let swing_if = |yes: bool| if yes { SWING } else { PASS };
    let set = |state: BlockState| ItemOn {
        set: Some((pos, state)),
        ..SWING
    };
    Some(match item.name() {
        // a hand that wants to block with the shield beside the tool
        n if (n.ends_with("_axe")
            || super::SHIELD_STOPS_EVERY_TOOL
                && (n.ends_with("_hoe") || n.ends_with("_shovel")))
            && !c.off_hand
            && !w.sneaking
            && blocks_attacks(c.off_stack) =>
        {
            PASS
        }
        n if n.ends_with("_axe") => match stripped(name).or_else(|| scraped(name)) {
            Some(to) if super::AXES_SET => set(like(to, s)?),
            to => swing_if(to.is_some()),
        },
        n if n.ends_with("_hoe") => {
            let to = match name {
                "rooted_dirt" => Some(Block::DIRT),
                _ if c.face == Face::Down || !at(Face::Up.offset(pos)).is_air() => None,
                "grass_block" | "dirt_path" | "dirt" => Some(Block::FARMLAND),
                "coarse_dirt" => Some(Block::DIRT),
                _ => None,
            };
            match to {
                Some(to) if super::HOES_SET => set(to.default_state()),
                to => swing_if(to.is_some()),
            }
        }
        n if n.ends_with("_shovel") => {
            let path = matches!(
                name,
                "grass_block" | "dirt" | "podzol" | "coarse_dirt" | "mycelium" | "rooted_dirt"
            ) && at(Face::Up.offset(pos)).is_air();
            let douses =
                !super::SHOVELS_DOUSE && name.ends_with("campfire") && on(s, Property::Lit);
            if c.face == Face::Down {
                PASS
            } else if path && super::HOES_SET {
                set(Block::DIRT_PATH.default_state())
            } else {
                swing_if(path || douses)
            }
        }
        "honeycomb" => match Block::from_name(&format!("waxed_{name}")) {
            Some(to) => ItemOn {
                uses_one: true,
                ..set(like(to, s)?)
            },
            None => PASS,
        },
        n @ ("flint_and_steel" | "fire_charge") => {
            let lit = ignite(c, w)?;
            ItemOn {
                uses_one: n == "fire_charge" && lit.answer == Answer::Swing,
                ..lit
            }
        }
        "bone_meal" => {
            let side = c.face.offset(pos);
            let water = at(side);
            let grows = grows(s, pos, w)?;
            swing_if(
                grows && super::GROWING_SWINGS
                    || !grows
                        && (sturdy(s, c.face)
                            && water.block() == Block::WATER
                            && matches!(number(water, Property::Level), 0 | 8..)
                            && (w.in_height)(side)),
            )
        }
        "shears" => match name {
            "cave_vines" | "kelp" | "twisting_vines" | "weeping_vines"
                if number(s, Property::Age) != 25 =>
            {
                set(s.with(Property::Age, "25")?)
            }
            _ => PASS,
        },
        "brush" => ItemOn {
            answer: Answer::Uses,
            ..PASS
        },
        "ender_eye" => swing_if(name == "end_portal_frame" && !on(s, Property::Eye)),
        "compass" => swing_if(name == "lodestone"),
        n if n == "filled_map" || n.ends_with("_map") => swing_if(name.ends_with("_banner")),
        "debug_stick" => SWING,
        "firework_rocket" => swing_if(!w.gliding),
        "potion" => {
            let bottle = c.held.and_then(|h| h.components()).is_some_and(|p| {
                // (an optional potion, the first of its registry: water)
                p.get(super::proto::types::SlotComponentType::POTION_CONTENTS.0)
                    .is_some_and(|v| v.starts_with(&[1, 0]))
            });
            let soil = matches!(name, "dirt" | "coarse_dirt" | "rooted_dirt");
            if bottle && soil && c.face != Face::Down {
                set(Block::MUD.default_state())
            } else {
                PASS
            }
        }
        n if n.ends_with("_spawn_egg") => SWING,
        n if n.ends_with("minecart") => {
            if name == "rail" || name.ends_with("_rail") {
                ItemOn {
                    uses_one: true,
                    ..SWING
                }
            } else {
                FAIL
            }
        }
        "end_crystal" => {
            let up = Face::Up.offset(pos);
            let free = matches!(name, "obsidian" | "bedrock")
                && at(up).is_air()
                && !(w.entity_in)(up)
                && !(w.entity_in)(Face::Up.offset(up));
            if free {
                ItemOn {
                    uses_one: true,
                    ..SWING
                }
            } else {
                FAIL
            }
        }
        "armor_stand" | "painting" | "item_frame" | "glow_item_frame" => return None,
        n if n.ends_with("cushion") => return None,
        _ => PASS,
    })
}

/// The stack blocks attacks (a shield, or any with the component).
fn blocks_attacks(s: Option<&ghast_inventory::Stack>) -> bool {
    let ty = super::proto::types::SlotComponentType::BLOCKS_ATTACKS.0;
    item_of(s).is_some_and(|i| i.name() == "shield")
        || s.and_then(|s| s.components())
            .is_some_and(|c| c.get(ty).is_some())
}

/// `Block.withPropertiesOf`: `to` with the values of `s` for the properties it has too.
fn like(to: Block, s: BlockState) -> Option<BlockState> {
    s.properties().try_fold(to.default_state(), |t, (p, v)| {
        if t.get(p).is_some() {
            t.with(p, v)
        } else {
            Some(t)
        }
    })
}

/// `AxeItem.STRIPPABLES`.
fn stripped(name: &str) -> Option<Block> {
    let wood = name == "bamboo_block"
        || ["_log", "_wood", "_stem", "_hyphae"]
            .iter()
            .any(|e| name.ends_with(e));
    wood.then(|| Block::from_name(&format!("stripped_{name}")))
        .flatten()
}

/// What an axe scrapes a copper block to: a stage younger (`WeatheringCopper.getPrevious`), or
/// without its wax (`HoneycombItem.WAX_OFF_BY_BLOCK`).
fn scraped(name: &str) -> Option<Block> {
    if let Some(bare) = name.strip_prefix("waxed_") {
        return Block::from_name(bare);
    }
    for (stage, before) in [
        ("oxidized_", "weathered_"),
        ("weathered_", "exposed_"),
        ("exposed_", ""),
    ] {
        if let Some(kind) = name.strip_prefix(stage) {
            return match (before, kind) {
                ("", "copper") => Some(Block::COPPER_BLOCK),
                _ => Block::from_name(&format!("{before}{kind}")),
            };
        }
    }
    None
}

/// The other half of a door or of a large copper chest takes the clicked half's new block
/// (`DoorBlock.updateShape`, `CopperChestBlock.updateShape`).
pub(super) fn follower(
    pos: BlockPos,
    to: BlockState,
    at: &dyn Fn(BlockPos) -> BlockState,
) -> Option<(BlockPos, BlockState)> {
    let name = to.block().name();
    if name.ends_with("_door") {
        let lower = to.get(Property::Half) == Some("lower");
        let p = if lower { Face::Up } else { Face::Down }.offset(pos);
        let other = at(p);
        let half = other.get(Property::Half)?;
        let pair = other.block().name().ends_with("_door") && Some(half) != to.get(Property::Half);
        return pair
            .then(|| to.with(Property::Half, half))
            .flatten()
            .map(|s| (p, s));
    }
    if name.ends_with("copper_chest") {
        let p = chest_side(to)?.offset(pos);
        let other = at(p);
        let pair = other.block().name().ends_with("copper_chest")
            && chest_side(other).is_some_and(|f| f.offset(p) == pos);
        return pair
            .then(|| like(to.block(), other))
            .flatten()
            .map(|s| (p, s));
    }
    None
}

/// `ChestBlock.getConnectedDirection` of a half of a large chest.
fn chest_side(s: BlockState) -> Option<Face> {
    let left = match s.get(Property::Type)? {
        "left" => true,
        "right" => false,
        _ => return None,
    };
    Some(match (s.get(Property::Facing)?, left) {
        ("north", true) | ("south", false) => Face::East,
        ("north", false) | ("south", true) => Face::West,
        ("east", true) | ("west", false) => Face::South,
        _ => Face::North,
    })
}

// ---------------------------------------------------------------------------------------------
// Fire

/// `FlintAndSteelItem.useOn` / `FireChargeItem.useOn`: lights the campfire, candle or candle cake, or
/// puts fire in the block beside the clicked face.
fn ignite(c: &Click<'_>, w: &Around<'_>) -> Option<ItemOn> {
    let (s, name) = (c.state, c.state.block().name());
    let set = |pos, state| ItemOn {
        set: Some((pos, state)),
        ..SWING
    };
    let lights =
        name.ends_with("campfire") || name.ends_with("candle") || name.ends_with("candle_cake");
    if lights && !on(s, Property::Lit) && !on(s, Property::Waterlogged) {
        return Some(set(c.pos, s.with(Property::Lit, "true")?));
    }
    let pos = c.face.offset(c.pos);
    if !(w.at)(pos).is_air() {
        return Some(FAIL);
    }
    let in_height = !super::USES_26_4 || (w.in_height)(pos);
    let below = (w.at)(Face::Down.offset(pos));
    if matches!(below.block().name(), "soul_sand" | "soul_soil") && in_height {
        return Some(set(pos, Block::SOUL_FIRE.default_state()));
    }
    let mut fire = Block::FIRE.default_state();
    let stands = sturdy(below, Face::Up);
    let mut holds = stands || burns(below);
    if !holds {
        for (p, f) in [
            (Property::North, Face::North),
            (Property::East, Face::East),
            (Property::South, Face::South),
            (Property::West, Face::West),
            (Property::Up, Face::Up),
        ] {
            if burns((w.at)(f.offset(pos))) {
                holds = true;
                fire = fire.with(p, "true")?;
            }
        }
    }
    let lit = holds && in_height || w.portals && in_frame(pos, w);
    Some(if lit { set(pos, fire) } else { FAIL })
}

/// `PortalShape.findEmptyPortalShape`: `pos` is inside an obsidian frame without a portal.
fn in_frame(pos: BlockPos, w: &Around<'_>) -> bool {
    let frame = |p: BlockPos| (w.at)(p).block() == Block::OBSIDIAN;
    // (fire counts as empty, a portal block too: a frame with one is no empty shape)
    let free = |p: BlockPos| {
        let s = (w.at)(p);
        s.is_air() || matches!(s.block().name(), "fire" | "soul_fire")
    };
    let moved = |p: BlockPos, f: Face, n: i32| (0..n).fold(p, |p, _| f.offset(p));
    // the cells from `p` on above a frame, up to one that is the frame's
    let edge = |p: BlockPos, f: Face| {
        for n in 0..=21 {
            let q = moved(p, f, n);
            if !free(q) {
                return if frame(q) { n } else { 0 };
            }
            if !frame(Face::Down.offset(q)) {
                break;
            }
        }
        0
    };
    [(Face::West, Face::East), (Face::South, Face::North)]
        .into_iter()
        .any(|(right, left)| {
            let mut p = pos;
            for _ in 0..21 {
                let below = Face::Down.offset(p);
                if !(w.in_height)(below) || !free(below) {
                    break;
                }
                p = below;
            }
            let Some(back) = edge(p, left).checked_sub(1).filter(|&n| n >= 0) else {
                return false;
            };
            let corner = moved(p, left, back);
            let width = edge(corner, right);
            if !(2..=21).contains(&width) {
                return false;
            }
            let height = (0..21)
                .take_while(|&h| {
                    let row = moved(corner, Face::Up, h);
                    frame(left.offset(row))
                        && frame(moved(row, right, width))
                        && (0..width).all(|i| free(moved(row, right, i)))
                })
                .count() as i32;
            let top = moved(corner, Face::Up, height);
            (3..=21).contains(&height) && (0..width).all(|i| frame(moved(top, right, i)))
        })
}

/// `FireBlock.canBurn`: it catches fire (`FireBlock.bootStrap`), not waterlogged.
fn burns(s: BlockState) -> bool {
    let name = s.block().name();
    !on(s, Property::Waterlogged) && burns_by_name(name)
}

/// Each block `FireBlock.bootStrap` gives ignite odds.
pub(super) fn burns_by_name(name: &str) -> bool {
    const WOODS: [&str; 11] = [
        "acacia", "bamboo", "birch", "cherry", "dark_oak", "jungle", "mangrove", "oak", "pale_oak",
        "poplar", "spruce",
    ];
    let wooden = || {
        let bare = name.strip_prefix("stripped_").unwrap_or(name);
        WOODS
            .iter()
            .filter_map(|w| bare.strip_prefix(w))
            .any(|part| {
                matches!(
                    part,
                    "_fence"
                        | "_fence_gate"
                        | "_log"
                        | "_mosaic"
                        | "_mosaic_slab"
                        | "_mosaic_stairs"
                        | "_planks"
                        | "_shelf"
                        | "_slab"
                        | "_stairs"
                        | "_wood"
                )
            })
    };
    ["_leaves", "_wool", "_wool_slab", "_wool_stairs"]
        .iter()
        .any(|e| name.ends_with(e))
        || name.ends_with("_carpet") && name != "moss_carpet"
        || wooden()
        || BURNS.contains(&name)
}

/// The blocks that burn, without wood, wool, leaves and carpets.
const BURNS: &[&str] = &[
    "allium",
    "azalea",
    "azure_bluet",
    "bamboo",
    "bamboo_block",
    "bee_nest",
    "beehive",
    "big_dripleaf",
    "big_dripleaf_stem",
    "blue_orchid",
    "bookshelf",
    "bush",
    "cactus_flower",
    "cave_vines",
    "cave_vines_plant",
    "closed_eyeblossom",
    "coal_block",
    "composter",
    "cornflower",
    "dandelion",
    "dead_bush",
    "dried_kelp_block",
    "fern",
    "firefly_bush",
    "flowering_azalea",
    "glow_lichen",
    "golden_dandelion",
    "hanging_roots",
    "hay_block",
    "large_fern",
    "leaf_litter",
    "lectern",
    "lilac",
    "lily_of_the_valley",
    "mangrove_roots",
    "open_eyeblossom",
    "orange_tulip",
    "oxeye_daisy",
    "pale_hanging_moss",
    "pale_moss_block",
    "peony",
    "pink_petals",
    "pink_tulip",
    "pitcher_plant",
    "poppy",
    "red_shrub",
    "red_tulip",
    "rose_bush",
    "scaffolding",
    "short_dry_grass",
    "short_grass",
    "small_dripleaf",
    "spore_blossom",
    "straw_bed",
    "stripped_bamboo_block",
    "sunflower",
    "sweet_berry_bush",
    "tall_dry_grass",
    "tall_grass",
    "target",
    "tnt",
    "torchflower",
    "vine",
    "white_tulip",
    "wildflowers",
    "wither_rose",
];

// ---------------------------------------------------------------------------------------------
// Faces

/// `BlockState.isFaceSturdy` (full).
fn sturdy(s: BlockState, f: Face) -> bool {
    match f {
        Face::Up => sturdy_up(s),
        Face::Down => s.phys().has(sf::STURDY_DOWN),
        Face::North => s.phys().has(sf::STURDY_NORTH),
        Face::East => s.phys().has(sf::STURDY_NORTH << 1),
        Face::South => s.phys().has(sf::STURDY_NORTH << 2),
        Face::West => s.phys().has(sf::STURDY_NORTH << 3),
    }
}

/// The top face holds: the collision shape fills it.
pub(super) fn sturdy_up(s: BlockState) -> bool {
    let name = s.block().name();
    if name.ends_with("_leaves") || name == "chorus_flower" {
        return false;
    }
    if s.phys().has(sf::FULL_CUBE)
        || matches!(name, "soul_sand" | "mud")
        || super::USES_26_4 && name == "honey_block"
        || name == "snow" && number(s, Property::Layers) == 8
    {
        return true;
    }
    let shape = s.voxel_shape();
    let [nx, ny, nz] = shape.sizes.map(usize::from);
    let full = |v: &[f64]| v.first() == Some(&0.0) && v.last() == Some(&1.0);
    !shape.empty
        && full(shape.xs)
        && full(shape.zs)
        && shape.ys.last() == Some(&1.0)
        && (0..nx).all(|x| (0..nz).all(|z| shape.filled(x, ny - 1, z)))
}

// ---------------------------------------------------------------------------------------------
// Bone meal

/// `BonemealableBlock.isValidBonemealTarget` on the client; `None`: glow lichen.
fn grows(s: BlockState, pos: BlockPos, w: &Around<'_>) -> Option<bool> {
    use Property as P;
    let (at, in_height) = (w.at, w.in_height);
    let (above, below) = (Face::Up.offset(pos), Face::Down.offset(pos));
    let air = |p: BlockPos| at(p).is_air() && in_height(p);
    let age = || number(s, P::Age);
    // the end of a run of `body` from here on, then what it grows into
    let end = |f: Face, body: &str| {
        let mut p = f.offset(pos);
        while at(p).block().name() == body {
            p = f.offset(p);
        }
        p
    };
    // a plant beside which it can spread: an empty place over ground it lives on
    let spreads = |lives: fn(&str) -> bool| {
        [Face::North, Face::East, Face::South, Face::West]
            .iter()
            .any(|f| {
                let p = f.offset(pos);
                at(p).is_air() && lives(at(Face::Down.offset(p)).block().name())
            })
    };
    // a vine of `body` and `head` growing that way
    let vine = |f: Face, head: &str, body: &str, water: bool| {
        let tip = if s.block().name() == head {
            pos
        } else {
            let p = end(f, body);
            if at(p).block().name() != head {
                return false;
            }
            p
        };
        let p = f.offset(tip);
        let free = if water {
            at(p).block() == Block::WATER
        } else {
            at(p).is_air()
        };
        free && in_height(p)
    };
    // (26.1 asks for air above these)
    let covered = super::GROWING_SWINGS;
    Some(match s.block().name() {
        "glow_lichen" => return None,
        "wheat" | "carrots" | "potatoes" | "pumpkin_stem" | "melon_stem" => age() < 7,
        "beetroots" => age() < 3,
        "torchflower_crop" => true,
        "cocoa" => age() < 2,
        "sweet_berry_bush" => age() < 3 && (covered || air(above)),
        "pink_petals" | "wildflowers" | "sunflower" | "lilac" | "rose_bush" | "peony" => true,
        "cave_vines" | "cave_vines_plant" => !on(s, P::Berries),
        "grass_block" | "crimson_nylium" | "warped_nylium" | "bamboo_sapling" => air(above),
        "moss_block" | "pale_moss_block" => at(above).is_air(),
        "short_grass" | "fern" => air(above) && feeds_plants(at(below).block().name()),
        "bush" | "firefly_bush" | "red_shrub" => spreads(feeds_plants),
        "short_dry_grass" => covered || air(above),
        "tall_dry_grass" => spreads(feeds_dry_plants) && (covered || air(above)),
        "mangrove_propagule" => !on(s, P::Hanging) || age() < 4,
        "mangrove_leaves" => at(below).is_air(),
        "rooted_dirt" => air(below),
        "crimson_fungus" => at(below).block() == Block::CRIMSON_NYLIUM && in_height(above),
        "warped_fungus" => at(below).block() == Block::WARPED_NYLIUM && in_height(above),
        "netherrack" => {
            lets_light_down(at(above))
                && (-1..=1).any(|x| {
                    (-1..=1).any(|y| {
                        (-1..=1).any(|z| {
                            at(BlockPos::new(pos.x + x, pos.y + y, pos.z + z))
                                .block()
                                .name()
                                .ends_with("_nylium")
                        })
                    })
                })
        }
        "sea_pickle" => {
            let n = at(below).block().name();
            on(s, P::Waterlogged) && n.ends_with("_coral_block") && !n.starts_with("dead_")
        }
        "seagrass" => at(above).block() == Block::WATER,
        "small_dripleaf" => {
            let lower = s.get(P::Half) == Some("lower");
            let other = at(if lower { above } else { below });
            !super::USES_26_4 || other.block() == s.block() && other.get(P::Half) != s.get(P::Half)
        }
        "big_dripleaf" => dripleaf_grows(above, w),
        "big_dripleaf_stem" => {
            let p = end(Face::Up, "big_dripleaf_stem");
            at(p).block() == Block::BIG_DRIPLEAF && dripleaf_grows(Face::Up.offset(p), w)
        }
        "bamboo" => {
            let (top, foot) = (end(Face::Up, "bamboo"), end(Face::Down, "bamboo"));
            top.y - foot.y - 1 < 16 && number(at(Face::Down.offset(top)), P::Stage) != 1 && air(top)
        }
        "kelp" | "kelp_plant" => vine(Face::Up, "kelp", "kelp_plant", true),
        "twisting_vines" | "twisting_vines_plant" => {
            vine(Face::Up, "twisting_vines", "twisting_vines_plant", false)
        }
        "weeping_vines" | "weeping_vines_plant" => {
            vine(Face::Down, "weeping_vines", "weeping_vines_plant", false)
        }
        "pale_hanging_moss" => air(end(Face::Down, "pale_hanging_moss")),
        "pale_moss_carpet" => on(s, P::Bottom) && climbs(pos, w),
        "pitcher_crop" => {
            let lower =
                |s: BlockState| s.block() == Block::PITCHER_CROP && s.get(P::Half) == Some("lower");
            let (p, s) = if lower(s) {
                (pos, s)
            } else {
                (below, at(below))
            };
            let up = Face::Up.offset(p);
            lower(s)
                && number(s, P::Age) < 4
                && in_height(up)
                && (number(s, P::Age) < 2
                    || at(up).is_air()
                    || at(up).block() == Block::PITCHER_CROP)
        }
        "shelf_mushroom" => age() < 1,
        _ => false,
    })
}

/// `BigDripleafBlock.canGrowInto`.
fn dripleaf_grows(p: BlockPos, w: &Around<'_>) -> bool {
    let s = (w.at)(p);
    (w.in_height)(p) && (s.is_air() || matches!(s.block().name(), "water" | "small_dripleaf"))
}

/// `MossyCarpetBlock.createTopperWithSideChance`: the carpet can climb a wall one block up.
fn climbs(pos: BlockPos, w: &Around<'_>) -> bool {
    const SIDES: [(Property, Face, Face); 4] = [
        (Property::North, Face::North, Face::South),
        (Property::East, Face::East, Face::West),
        (Property::South, Face::South, Face::North),
        (Property::West, Face::West, Face::East),
    ];
    let (here, up) = ((w.at)(pos), Face::Up.offset(pos));
    let there = (w.at)(up);
    let carpet = there.block() == Block::PALE_MOSS_CARPET;
    if carpet && on(there, Property::Bottom) || !carpet && !replaceable(there) {
        return false;
    }
    let over = (w.at)(Face::Up.offset(up));
    let over_side = |p: Property| {
        over.block() == Block::PALE_MOSS_CARPET
            && !on(over, Property::Bottom)
            && over.get(p) != Some("none")
    };
    let (mut any, mut same) = (false, carpet);
    for (p, f, back) in SIDES {
        let side = if here.get(p) == Some("none") || !sturdy((w.at)(f.offset(up)), back) {
            "none"
        } else if over_side(p) {
            "tall"
        } else {
            "low"
        };
        any |= side != "none";
        same &= there.get(p) == Some(side);
    }
    any && !same
}

/// `#supports_vegetation`.
pub(super) fn feeds_plants(name: &str) -> bool {
    matches!(
        name,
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
    )
}

/// `#supports_dry_vegetation`.
fn feeds_dry_plants(name: &str) -> bool {
    feeds_plants(name)
        || matches!(name, "sand" | "red_sand" | "suspicious_sand" | "terracotta")
        || name.ends_with("_terracotta") && !name.ends_with("glazed_terracotta")
}

/// `BlockState.propagatesSkylightDown`.
fn lets_light_down(s: BlockState) -> bool {
    let name = s.block().name();
    let full = s.outline_shape().boxes == [ghast_data::Aabb::new(0.0, 0.0, 0.0, 1.0, 1.0, 1.0)];
    let wall_cover = matches!(name, "resin_clump" | "sculk_vein");
    let through = !full || s.phys().has(sf::EMPTY) && !wall_cover || name == "barrier";
    through
        && s.phys().fluid() == 0
        && !matches!(
            name,
            "chorus_plant" | "cobweb" | "powder_snow" | "end_gateway"
        )
        || name.ends_with("glass") && name != "tinted_glass"
        || name.ends_with("copper_grate")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The faces that hold, the light that falls through and the blocks that burn are the client's.
    #[test]
    fn block_facts_match_the_oracle() {
        use std::io::BufRead;
        let path = format!(
            "{}/../../tests/golden/{}/item_use.jsonl.gz",
            env!("CARGO_MANIFEST_DIR"),
            super::super::GAME
        );
        let f = std::fs::File::open(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let line = std::io::BufReader::new(flate2::read::GzDecoder::new(f))
            .lines()
            .next()
            .unwrap()
            .unwrap();
        let l: serde_json::Value = serde_json::from_str(&line).unwrap();
        let states = |key: &str, ours: fn(BlockState) -> bool| -> Vec<String> {
            let text = l[key].as_str().unwrap();
            assert_eq!(text.len(), super::super::data::STATE_COUNT, "{key}");
            (text.chars().zip(0..))
                .map(|(c, id)| (c == '1', BlockState::from_id(id).unwrap()))
                .filter(|&(c, s)| ours(s) != c)
                .map(|(c, s)| format!("{key} {c} {s}"))
                .collect()
        };
        let mut bad = states("sturdy_up", sturdy_up);
        bad.extend(states("light_down", lets_light_down));
        for (b, c) in Block::all().zip(l["burns"].as_str().unwrap().chars()) {
            if burns_by_name(b.name()) != (c == '1') {
                bad.push(format!("burns {c} {}", b.name()));
            }
        }
        let mut blocks: Vec<&str> = (bad.iter()).map(|b| b.split('[').next().unwrap()).collect();
        blocks.dedup();
        eprintln!("{blocks:?}");
        assert!(bad.is_empty(), "{} differ", bad.len());
    }
}
