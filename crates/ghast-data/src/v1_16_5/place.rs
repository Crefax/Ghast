//! What the 1.16.5 client does with one hand's right click on a block
//! (`ClientPlayerInteractionManager.interactBlock`: the clicked block's `onUse`, then the stack's
//! `useOnBlock`). In 1.16.5 the `block_place` packet is always written (inside the world border);
//! the answer is the click's [`Use`] result: accepted with a swing, accepted without one, a
//! failure that ends the click, or a pass (the hand's item use in the air follows, then the off
//! hand). `None` where these rules do not decide it. Proven against the real client (oracle
//! `place.jsonl.gz`, `tests/oracle_place_1_16.rs`). Only a part of the rules is ported: the
//! clicked blocks' `onUse`, the items without their own use, plain full-cube block items.
//!
//! Directions are vanilla's ids (0 down, 1 up, 2 north, 3 south, 4 west, 5 east); states are
//! 1.16.5 state ids.

use super::{BlockState, Item};

/// The game mode of the clicking player.
pub use crate::place::Mode;

/// What the rules read besides the click.
pub use crate::place::Extra;

/// A stack in the clicking hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    /// The item id.
    pub id: u16,
    /// The count.
    pub count: i32,
    /// The stack has NBT.
    pub nbt: bool,
}

/// One hand's click.
#[derive(Clone, Copy, Debug)]
pub struct Click {
    /// The clicked block.
    pub pos: [i32; 3],
    /// The clicked face.
    pub face: u8,
    /// The hit point relative to `pos`.
    pub cursor: [f32; 3],
    /// The clicking hand's stack.
    pub held: Option<Held>,
    /// Either hand holds something.
    pub any_item: bool,
    /// Sneaking.
    pub sneaking: bool,
    /// The game mode.
    pub mode: Mode,
    /// The player's box.
    pub player: crate::Aabb,
}

/// An `ActionResult` of the click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    /// `SUCCESS`: accepted, the client swings.
    Success,
    /// `CONSUME`: accepted, no swing.
    Consume,
    /// `FAIL`: the click ends (no item use, no off hand).
    Fail,
    /// `PASS`: the hand's item use follows.
    Pass,
}

/// What the client does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The click's result.
    pub result: Option<Use>,
    /// The blocks the client sets (empty: none), when known.
    pub placed: Option<Vec<([i32; 3], u16)>>,
    /// The hand's count after, when known.
    pub count_after: Option<i32>,
}

fn offset(p: [i32; 3], face: u8) -> [i32; 3] {
    let [x, y, z] = p;
    match face {
        0 => [x, y - 1, z],
        1 => [x, y + 1, z],
        2 => [x, y, z - 1],
        3 => [x, y, z + 1],
        4 => [x - 1, y, z],
        _ => [x + 1, y, z],
    }
}

fn name(s: BlockState) -> &'static str {
    s.block().name()
}

/// The items `ComposterBlock` takes (`registerDefaultCompostableItems`).
const COMPOSTABLE: &[&str] = &[
    "jungle_leaves",
    "oak_leaves",
    "spruce_leaves",
    "dark_oak_leaves",
    "acacia_leaves",
    "birch_leaves",
    "oak_sapling",
    "spruce_sapling",
    "birch_sapling",
    "jungle_sapling",
    "acacia_sapling",
    "dark_oak_sapling",
    "beetroot_seeds",
    "dried_kelp",
    "grass",
    "kelp",
    "melon_seeds",
    "pumpkin_seeds",
    "seagrass",
    "sweet_berries",
    "wheat_seeds",
    "dried_kelp_block",
    "tall_grass",
    "cactus",
    "sugar_cane",
    "vine",
    "nether_sprouts",
    "weeping_vines",
    "twisting_vines",
    "melon_slice",
    "sea_pickle",
    "lily_pad",
    "pumpkin",
    "carved_pumpkin",
    "melon",
    "apple",
    "beetroot",
    "carrot",
    "cocoa_beans",
    "potato",
    "wheat",
    "brown_mushroom",
    "red_mushroom",
    "mushroom_stem",
    "crimson_fungus",
    "warped_fungus",
    "nether_wart",
    "crimson_roots",
    "warped_roots",
    "shroomlight",
    "dandelion",
    "poppy",
    "blue_orchid",
    "allium",
    "azure_bluet",
    "red_tulip",
    "orange_tulip",
    "white_tulip",
    "pink_tulip",
    "oxeye_daisy",
    "cornflower",
    "lily_of_the_valley",
    "wither_rose",
    "fern",
    "sunflower",
    "lilac",
    "rose_bush",
    "peony",
    "large_fern",
    "hay_block",
    "brown_mushroom_block",
    "red_mushroom_block",
    "nether_wart_block",
    "warped_wart_block",
    "bread",
    "baked_potato",
    "cookie",
    "cake",
    "pumpkin_pie",
];

/// Item `item` is a `BlockItem` (of any class).
fn is_block_item(item: u16) -> bool {
    BLOCK_ITEMS.binary_search_by_key(&item, |&(i, _)| i).is_ok()
}

/// The potted block for a flower pot's content item (`FlowerPotBlock.CONTENT_TO_POTTED`; the
/// bamboo item's block is the bamboo sapling, which no pot takes).
fn potted(item: &str) -> Option<BlockState> {
    if item == "bamboo" {
        return None;
    }
    let mut n = String::with_capacity(7 + item.len());
    n.push_str("potted_");
    n.push_str(item);
    super::Block::from_name(&n).map(super::Block::default_state)
}

/// The clicked block's client-side `onUse` with the hand's stack, with what the client sets
/// itself where modelled (`None`: not modelled).
fn on_use(s: BlockState, c: &Click, extra: Extra, at: &dyn Fn([i32; 3]) -> u16) -> Option<Outcome> {
    let known = |r: Use, placed: Vec<([i32; 3], u16)>, count: Option<i32>| Outcome {
        result: Some(r),
        placed: Some(placed),
        count_after: count,
    };
    let held = c.held;
    let keep = held.map(|h| h.count);
    let spend = held.map(|h| {
        if c.mode == Mode::Creative {
            h.count
        } else {
            h.count - 1
        }
    });
    let item = held
        .and_then(|h| Item::from_id(h.id))
        .map(|i| i.info().name);
    let int = |p: &str| {
        super::Property::from_name(p)
            .and_then(|p| s.get(p))
            .and_then(|v| v.parse::<u16>().ok())
    };
    // a state change of the clicked block alone, known when no neighbour reacts to it
    let quiet = (0..6)
        .all(|d| BlockState::from_id(at(offset(c.pos, d))).is_some_and(|s| keeps_still(s, d)));
    let set = |to: BlockState| {
        if quiet {
            Some(vec![(c.pos, to.id())])
        } else {
            None
        }
    };
    let with = |p: &str, v: &str| super::Property::from_name(p).and_then(|p| s.with(p, v));
    Some(match name(s) {
        // `CakeBlock.onUse`: a bite when the player may eat (`canConsume(false)`: invulnerable or
        // hungry), else an empty hand consumes the click and any other passes
        "cake" => {
            let eats = if c.mode == Mode::Creative {
                Some(true)
            } else {
                extra.can_eat()
            };
            match eats {
                Some(true) => {
                    let bites = int("bites")?;
                    let to = if bites < 6 {
                        with("bites", &(bites + 1).to_string())?
                    } else {
                        BlockState::from_id(0)?
                    };
                    Outcome {
                        result: Some(Use::Success),
                        placed: set(to),
                        count_after: keep,
                    }
                }
                Some(false) if held.is_none() => known(Use::Consume, Vec::new(), keep),
                Some(false) => known(Use::Pass, Vec::new(), keep),
                None => return None,
            }
        }
        // `CauldronBlock.onUse`: the client only answers; buckets and bottles succeed, a banner
        // while there is water, any other block item while there is water consumes
        "cauldron" => {
            let level = int("level")?;
            let r = match item {
                None => Use::Pass,
                Some("water_bucket" | "bucket" | "glass_bottle") => Use::Success,
                // a water potion succeeds (its NBT: not modelled), one without NBT passes on
                Some("potion") if held.is_some_and(|h| h.nbt) => return None,
                Some(i) if level > 0 && i.ends_with("_banner") => Use::Success,
                Some(_) if level > 0 && held.is_some_and(|h| is_block_item(h.id)) => Use::Consume,
                Some(_) => Use::Pass,
            };
            known(r, Vec::new(), keep)
        }
        // `BellBlock.onUse`: a side click up to 0.8124F high on the bell's body rings it (the
        // client's own hit height, a double; the click's float cursor when it is not known)
        "bell" => {
            let side = c.face;
            let y = extra.hit_y.unwrap_or(f64::from(c.cursor[1]));
            let facing = super::Property::from_name("facing").and_then(|p| s.get(p))?;
            let attachment = super::Property::from_name("attachment").and_then(|p| s.get(p))?;
            let facing_x = matches!(facing, "east" | "west");
            let side_x = matches!(side, 4 | 5);
            let on = side >= 2
                && y <= f64::from(0.8124f32)
                && match attachment {
                    "floor" => facing_x == side_x,
                    "single_wall" | "double_wall" => facing_x != side_x,
                    "ceiling" => true,
                    _ => false,
                };
            known(if on { Use::Success } else { Use::Pass }, Vec::new(), keep)
        }
        // `SweetBerryBushBlock.onUse`: a ripe bush is picked (back to age 1), bone meal on an
        // unripe one passes
        "sweet_berry_bush" => {
            let age = int("age")?;
            if age != 3 && item == Some("bone_meal") {
                known(Use::Pass, Vec::new(), keep)
            } else if age > 1 {
                Outcome {
                    result: Some(Use::Success),
                    placed: set(with("age", "1")?),
                    count_after: keep,
                }
            } else {
                known(Use::Pass, Vec::new(), keep)
            }
        }
        // `FlowerPotBlock.onUse`: a plant into an empty pot, any other stack takes the plant out
        // (into the hand or the inventory: not modelled); else the click is consumed
        n if n == "flower_pot" || n.starts_with("potted_") => {
            let plant = item.and_then(potted);
            match (n == "flower_pot", plant) {
                (true, Some(to)) => Outcome {
                    result: Some(Use::Success),
                    placed: set(to),
                    count_after: spend,
                },
                (false, None) => Outcome {
                    result: Some(Use::Success),
                    placed: set(super::Block::FLOWER_POT.default_state()),
                    count_after: None,
                },
                _ => known(Use::Consume, Vec::new(), keep),
            }
        }
        // `RedstoneOreBlock.onUse`: a block item that could be placed beside it passes, else the
        // click succeeds (the ore lights up on the server only)
        "redstone_ore" => {
            let Some(h) = held.filter(|h| is_block_item(h.id)) else {
                return Some(known(Use::Success, Vec::new(), keep));
            };
            let iname = item?;
            let t = BlockState::from_id(at(offset(c.pos, c.face)))?;
            let fits = can_replace_any(t, h.id, iname)?;
            known(
                if fits { Use::Pass } else { Use::Success },
                Vec::new(),
                keep,
            )
        }
        // `BeehiveBlock.onUse`: shears or a bottle at honey level 5 take the honey (the stack
        // changes on the client: not modelled); else the click passes
        "beehive" | "bee_nest" => {
            if int("honey_level")? >= 5 && matches!(item, Some("shears" | "glass_bottle")) {
                Outcome {
                    result: Some(Use::Success),
                    ..Outcome::default()
                }
            } else {
                known(Use::Pass, Vec::new(), keep)
            }
        }
        // `LecternBlock.onUse`: with a book the screen (on the server); without one a stack
        // that is no lectern book (the vanilla `lectern_books` tag) consumes
        "lectern" => {
            let r = if super::Property::from_name("has_book").and_then(|p| s.get(p))? == "true" {
                Use::Success
            } else if item.is_some_and(|i| !matches!(i, "writable_book" | "written_book")) {
                Use::Consume
            } else {
                Use::Pass
            };
            known(r, Vec::new(), keep)
        }
        // `RespawnAnchorBlock.onUse`: glowstone charges it; an empty anchor passes; a charged
        // one reads the off hand and the dimension (not modelled)
        "respawn_anchor" => {
            let charges = int("charges")?;
            if item == Some("glowstone") && charges < 4 {
                Outcome {
                    result: Some(Use::Success),
                    placed: set(with("charges", &(charges + 1).to_string())?),
                    count_after: spend,
                }
            } else if charges == 0 {
                known(Use::Pass, Vec::new(), keep)
            } else {
                return None;
            }
        }
        // `ComposterBlock.onUse`: a compostable item while not full, or a full one emptied, both
        // succeed (the client changes nothing for an item; emptying: not modelled)
        "composter" => {
            let level = int("level")?;
            if level < 8 && item.is_some_and(|i| COMPOSTABLE.contains(&i)) {
                known(Use::Success, Vec::new(), keep)
            } else if level == 8 {
                Outcome {
                    result: Some(Use::Success),
                    ..Outcome::default()
                }
            } else {
                known(Use::Pass, Vec::new(), keep)
            }
        }
        // `PumpkinBlock.onUse`: shears carve it (on the server)
        "pumpkin" if item == Some("shears") => known(Use::Success, Vec::new(), keep),
        // `TntBlock.onUse`: flint and steel or a fire charge light it (the client removes it)
        "tnt" if matches!(item, Some("flint_and_steel" | "fire_charge")) => Outcome {
            result: Some(Use::Success),
            ..Outcome::default()
        },
        // wooden trapdoors and fence gates toggle on the client too (a gate opening away from
        // the player turns to face its way)
        n if n.ends_with("_trapdoor") && n != "iron_trapdoor" => {
            let open = with_open(s, false)?;
            let to = if open == s { with_open(s, true)? } else { open };
            Outcome {
                result: Some(Use::Success),
                placed: set(to),
                count_after: keep,
            }
        }
        n if n.ends_with("_fence_gate") => {
            let closed = with_open(s, false)?;
            let to = if closed != s {
                Some(closed)
            } else {
                extra.yaw.and_then(|yaw| {
                    let d = player_facing(yaw);
                    let toward = super::Property::from_name("facing")?;
                    let s = if s.get(toward) == Some(facing_name(d ^ 1)) {
                        s.with(toward, facing_name(d))?
                    } else {
                        s
                    };
                    with_open(s, true)
                })
            };
            Outcome {
                result: Some(Use::Success),
                placed: to.and_then(set),
                count_after: keep,
            }
        }
        // wooden doors toggle; the other half copies the clicked one's facing, open, hinge and
        // power through its neighbour update
        n if n.ends_with("_door") && n != "iron_door" => Outcome {
            result: Some(Use::Success),
            placed: door_toggle(s, c.pos, at),
            count_after: keep,
        },
        // redstone wire toggles its dot only for a player who may modify the world
        "redstone_wire" if c.mode == Mode::Adventure => known(Use::Pass, Vec::new(), keep),
        _ => {
            let r = on_use_result(s, held, c.mode)?;
            return Some(Outcome {
                result: Some(r),
                ..Outcome::default()
            });
        }
    })
}

/// `s` with `open` set to `open`.
fn with_open(s: BlockState, open: bool) -> Option<BlockState> {
    s.with(
        super::Property::from_name("open")?,
        if open { "true" } else { "false" },
    )
}

/// The blocks a wooden door's toggle sets on the client (`DoorBlock.onUse`, then the other
/// half's `getStateForNeighborUpdate`), when every other neighbour of both halves [`keeps_still`].
fn door_toggle(
    s: BlockState,
    pos: [i32; 3],
    at: &dyn Fn([i32; 3]) -> u16,
) -> Option<Vec<([i32; 3], u16)>> {
    let state = |p: [i32; 3]| BlockState::from_id(at(p));
    let prop = |s: BlockState, p: &str| super::Property::from_name(p).and_then(|p| s.get(p));
    let open = prop(s, "open")? == "true";
    let to = with_open(s, !open)?;
    let lower = prop(s, "half")? == "lower";
    let other_pos = offset(pos, if lower { 1 } else { 0 });
    let other = state(other_pos)?;
    let pair = other.block() == s.block() && prop(other, "half") != prop(s, "half");
    let quiet_around = |p: [i32; 3], skip: Option<[i32; 3]>| {
        (0..6).all(|d| {
            let q = offset(p, d);
            Some(q) == skip || state(q).is_some_and(|s| keeps_still(s, d))
        })
    };
    if !pair {
        // the block on the other side gets the update: only an inert one ignores it
        return quiet_around(pos, None).then(|| vec![(pos, to.id())]);
    }
    if !quiet_around(pos, Some(other_pos)) || !quiet_around(other_pos, Some(pos)) {
        return None;
    }
    let mut o = other;
    for p in ["facing", "open", "hinge", "powered"] {
        let k = super::Property::from_name(p)?;
        o = o.with(k, to.get(k)?)?;
    }
    Some(vec![(pos, to.id()), (other_pos, o.id())])
}

/// `canReplace(state, context)` of the block `t` beside a clicked block for a stack of block item
/// `id` (`iname`), `None` where the block or the item has its own merge rules.
fn can_replace_any(t: BlockState, id: u16, iname: &str) -> Option<bool> {
    let n = name(t);
    let merges = n.ends_with("_slab")
        || matches!(
            n,
            "snow" | "sea_pickle" | "turtle_egg" | "scaffolding" | "vine"
        )
        || iname.ends_with("_slab")
        || matches!(
            iname,
            "snow" | "sea_pickle" | "turtle_egg" | "scaffolding" | "vine"
        )
        || block_item(id) & PLAIN_ITEM == 0;
    if merges {
        return None;
    }
    can_replace(t, iname)
}

/// The clicked block's `onUse` answer for the blocks without client-side changes modelled.
fn on_use_result(s: BlockState, held: Option<Held>, mode: Mode) -> Option<Use> {
    let n = name(s);
    let modify = matches!(mode, Mode::Survival | Mode::Creative);
    let item = held
        .and_then(|h| Item::from_id(h.id))
        .map(|i| i.info().name);
    Some(match n {
        // screens and containers answer at once, levers and the dragon egg too
        "anvil" | "chipped_anvil" | "damaged_anvil" | "beacon" | "chest" | "trapped_chest"
        | "hopper" | "lever" | "brewing_stand" | "cartography_table" | "crafting_table"
        | "enchanting_table" | "grindstone" | "loom" | "note_block" | "smithing_table"
        | "stonecutter" | "barrel" | "dispenser" | "dropper" | "furnace" | "blast_furnace"
        | "smoker" | "dragon_egg" | "ender_chest" => Use::Success,
        n if n.ends_with("shulker_box") => Use::Success,
        // wooden doors and trapdoors toggle; iron ones pass
        "iron_door" | "iron_trapdoor" => Use::Pass,
        n if n.ends_with("_door") || n.ends_with("_trapdoor") || n.ends_with("_fence_gate") => {
            Use::Success
        }
        // a pressed button consumes the click, an unpressed one is pressed
        n if n.ends_with("_button") => {
            if s.get(super::Property::from_name("powered")?) == Some("true") {
                Use::Consume
            } else {
                Use::Success
            }
        }
        // beds; signs (a dye from a player who may modify: success)
        n if n.ends_with("_bed") => Use::Consume,
        n if n.ends_with("_sign") => {
            if modify && item.is_some_and(|i| i.ends_with("_dye")) {
                Use::Success
            } else {
                Use::Consume
            }
        }
        // fences take a lead
        n if n.ends_with("_fence") => {
            if item == Some("lead") {
                Use::Success
            } else {
                Use::Pass
            }
        }
        // a jukebox with a record ejects it
        "jukebox" => {
            if s.get(super::Property::from_name("has_record")?) == Some("true") {
                Use::Success
            } else {
                Use::Pass
            }
        }
        // repeaters, comparators, daylight detectors: a player who may modify the world
        "repeater" | "comparator" | "daylight_detector" => {
            if modify {
                Use::Success
            } else {
                Use::Pass
            }
        }
        // redstone wire: the new connections read the neighbours (not modelled); campfires: the
        // cooking recipes the server sent (not modelled)
        "redstone_wire" | "campfire" | "soul_campfire" => return None,
        // command, structure and jigsaw blocks: a creative op (not modelled); else they pass
        "command_block"
        | "chain_command_block"
        | "repeating_command_block"
        | "structure_block"
        | "jigsaw" => {
            if mode == Mode::Creative {
                return None;
            }
            Use::Pass
        }
        _ => Use::Pass,
    })
}

/// The client side of the `useOnBlock` of items with their own, where modelled.
fn item_use(
    c: &Click,
    iname: &str,
    clicked: BlockState,
    state: &dyn Fn([i32; 3]) -> Option<BlockState>,
    h: Held,
    mut out: Outcome,
) -> Outcome {
    let n = name(clicked);
    let up = state(offset(c.pos, 1));
    let done = |mut o: Outcome, r: Use, placed: Vec<([i32; 3], u16)>| {
        o.result = Some(r);
        o.placed = Some(placed);
        o.count_after = Some(h.count);
        o
    };
    let prop = |s: BlockState, p: &str| super::Property::from_name(p).and_then(|p| s.get(p));
    match iname {
        // spawn eggs and fireworks: success on the client (the server spawns)
        i if i.ends_with("_spawn_egg") => done(out, Use::Success, Vec::new()),
        "firework_rocket" => done(out, Use::Success, Vec::new()),
        // records into an empty jukebox, the ender eye into a frame without one
        i if i.starts_with("music_disc_") => {
            if n == "jukebox" && prop(clicked, "has_record") == Some("false") {
                done(out, Use::Success, Vec::new())
            } else {
                done(out, Use::Pass, Vec::new())
            }
        }
        "ender_eye" => {
            if n == "end_portal_frame" && prop(clicked, "eye") == Some("false") {
                // the eye is set on the client too
                out.result = Some(Use::Success);
                out
            } else {
                done(out, Use::Pass, Vec::new())
            }
        }
        // minecarts on rails (else fail)
        "minecart"
        | "chest_minecart"
        | "furnace_minecart"
        | "tnt_minecart"
        | "hopper_minecart"
        | "command_block_minecart" => {
            if n.ends_with("rail") {
                out.result = Some(Use::Success);
                out
            } else {
                done(out, Use::Fail, Vec::new())
            }
        }
        // shovels make paths of grass blocks, hoes till, axes strip logs (the block changes on
        // the server only)
        i if i.ends_with("_shovel") => {
            if c.face != 0 && n == "grass_block" && up.is_some_and(BlockState::is_air) {
                done(out, Use::Success, Vec::new())
            } else if n.ends_with("campfire") {
                out
            } else {
                done(out, Use::Pass, Vec::new())
            }
        }
        i if i.ends_with("_hoe") => {
            let to = match n {
                "grass_block" | "grass_path" | "dirt" => Some("farmland"),
                "coarse_dirt" => Some("dirt"),
                _ => None,
            };
            match to {
                Some(_) if c.face != 0 && up.is_some_and(BlockState::is_air) => {
                    done(out, Use::Success, Vec::new())
                }
                _ => done(out, Use::Pass, Vec::new()),
            }
        }
        i if i.ends_with("_axe") => {
            let strippable = !n.starts_with("stripped_")
                && (n.ends_with("_log")
                    || n.ends_with("_wood")
                    || n.ends_with("_stem")
                    || n.ends_with("_hyphae"));
            if !strippable {
                return done(out, Use::Pass, Vec::new());
            }
            done(out, Use::Success, Vec::new())
        }
        _ => out,
    }
}

/// `AbstractBlock.canReplace(state, context)` of the state `s` for a stack of a plain block
/// item (`item`: the block's name); `None` when not modelled.
fn can_replace(s: BlockState, item: &str) -> Option<bool> {
    let n = name(s);
    Some(match n {
        "snow" => s.get(super::Property::from_name("layers")?) == Some("1"),
        "scaffolding" => false,
        n if n.ends_with("_slab") => false,
        "sunflower" | "lilac" | "rose_bush" | "peony" => false,
        "vine" => return None,
        _ => s.material_replaceable() && n != item,
    })
}

/// Plain full-cube block items: no block-state properties, no own placement rules.
fn plain(block: super::Block) -> bool {
    let s = block.default_state();
    let n = block.name();
    block.states().len() == 1
        && s.full_cube()
        // corals die out of water, concrete powder hardens beside it (`getPlacementState`)
        && !n.ends_with("_coral_block")
        && !n.ends_with("_concrete_powder")
        && !matches!(
            block.name(),
            "tnt"
                | "spawner"
                | "cactus"
                | "slime_block"
                | "honey_block"
                | "soul_sand"
                | "farmland"
                | "grass_path"
                | "sponge"
                | "wet_sponge"
                | "dragon_egg"
                | "beacon"
                | "barrier"
        )
}

/// What the 1.16.5 client does with one hand's click `c`.
#[must_use]
pub fn right_click(c: &Click, at: &dyn Fn([i32; 3]) -> u16) -> Outcome {
    right_click_with(c, Extra::default(), at)
}

/// [`right_click`] with what the rules read besides the click (`extra`: the hunger for cake).
#[must_use]
pub fn right_click_with(c: &Click, extra: Extra, at: &dyn Fn([i32; 3]) -> u16) -> Outcome {
    let state = |p: [i32; 3]| BlockState::from_id(at(p));
    let mut out = Outcome::default();
    if c.mode == Mode::Spectator {
        out.result = Some(Use::Success);
        out.placed = Some(Vec::new());
        out.count_after = c.held.map(|h| h.count);
        return out;
    }
    let Some(clicked) = state(c.pos) else {
        return out;
    };
    if !(c.sneaking && c.any_item) {
        match on_use(clicked, c, extra, at) {
            None => return out,
            Some(o) if o.result == Some(Use::Pass) => {}
            Some(o) => return o,
        }
    }
    let Some(h) = c.held else {
        out.result = Some(Use::Pass);
        out.placed = Some(Vec::new());
        return out;
    };
    let Some(item) = Item::from_id(h.id) else {
        return out;
    };
    // `ItemStack.useOnBlock`: a player who may not modify the world passes unless the stack's
    // CanPlaceOn names the block (NBT: not modelled)
    if c.mode == Mode::Adventure {
        if !h.nbt {
            out.result = Some(Use::Pass);
            out.placed = Some(Vec::new());
            out.count_after = Some(h.count);
        }
        return out;
    }
    let iname = item.info().name;
    // `LilyPadItem.useOnBlock` passes (the pad is placed by its use in the air)
    if iname == "lily_pad" {
        out.result = Some(Use::Pass);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    // the `AliasedBlockItem` plants (seeds, crops, nether wart, sweet berries): their block
    let aliased = match iname {
        "wheat_seeds" => Some("wheat"),
        "carrot" => Some("carrots"),
        "potato" => Some("potatoes"),
        "beetroot_seeds" => Some("beetroots"),
        "melon_seeds" => Some("melon_stem"),
        "pumpkin_seeds" => Some("pumpkin_stem"),
        "nether_wart" => Some("nether_wart"),
        "sweet_berries" => Some("sweet_berry_bush"),
        "redstone" => Some("redstone_wire"),
        _ => None,
    };
    let Some(block) = aliased
        .and_then(super::Block::from_name)
        .or_else(|| super::Block::from_name(iname))
    else {
        // no block item: the items without their own use on a block pass
        if !own_use(h.id) {
            out.result = Some(Use::Pass);
            return out;
        }
        return item_use(c, iname, clicked, &state, h, out);
    };
    let facts = block_item(h.id);
    // command, structure and jigsaw blocks: no placement for a player who is no op (creative:
    // the op rights decide, not modelled)
    if facts & OPERATOR_ITEM != 0 {
        if c.mode != Mode::Creative && !h.nbt {
            out.result = Some(Use::Fail);
            out.placed = Some(Vec::new());
            out.count_after = Some(h.count);
        }
        return out;
    }
    // the block items with their own placement rules modelled for the result (doors, beds,
    // rails, trapdoors, gates, wall-mounted blocks...)
    if let Some(f) = Family::of(iname) {
        return family_place(c, extra, f, block, h, &state);
    }
    // the plain full cubes, else a block item whose block keeps the default `canPlaceAt` and
    // always has a placement state, with one collision shape for all its states
    let is_plain = plain(block);
    // `canPlaceAt` of the classes modelled here (`None`: another one)
    let place_at = |p: [i32; 3]| -> Option<bool> {
        if facts & PLACE_AT_DEFAULT != 0 {
            return Some(true);
        }
        let below = state(offset(p, 0))?;
        let b = name(below);
        let n = block.name();
        Some(match n {
            // `PlantBlock.canPlantOnTop`: grass, dirt, coarse dirt, podzol, farmland
            n if n.ends_with("_sapling")
                || matches!(
                    n,
                    "grass"
                        | "fern"
                        | "dandelion"
                        | "poppy"
                        | "blue_orchid"
                        | "allium"
                        | "azure_bluet"
                        | "red_tulip"
                        | "orange_tulip"
                        | "white_tulip"
                        | "pink_tulip"
                        | "oxeye_daisy"
                        | "cornflower"
                        | "lily_of_the_valley"
                ) =>
            {
                matches!(
                    b,
                    "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "farmland"
                )
            }
            // crops on farmland (with light enough: not modelled), stems on farmland, nether
            // wart on soul sand, sweet berry bushes on the plant soils
            "wheat" | "carrots" | "potatoes" | "beetroots" => {
                if b == "farmland" {
                    return None;
                }
                false
            }
            "melon_stem" | "pumpkin_stem" => b == "farmland",
            "nether_wart" => b == "soul_sand",
            "sweet_berry_bush" => matches!(
                b,
                "grass_block" | "dirt" | "coarse_dirt" | "podzol" | "farmland"
            ),
            // dead bushes: sand, terracotta, dirt
            "dead_bush" => {
                b == "sand"
                    || b == "red_sand"
                    || b == "terracotta"
                    || b.ends_with("_terracotta") && !b.ends_with("glazed_terracotta")
                    || matches!(b, "dirt" | "coarse_dirt" | "podzol")
            }
            // carpet: anything but air below; cake: a solid material below
            n if n.ends_with("_carpet") => !below.is_air(),
            "cake" => below.material_solid(),
            _ => return None,
        })
    };
    let state_known = facts & STATE_NON_NULL != 0 && (facts & PLAIN_ITEM != 0 || aliased.is_some());
    if !(is_plain || state_known) || h.nbt {
        return out;
    }
    if h.count <= 0 {
        return out;
    }
    // the clicked block or the target of the same item has its own merge rules (slabs, snow,
    // pickles, eggs, vines, scaffolding): not modelled. A plain full cube has none (stone on
    // stone is the ordinary placement beside the face).
    if !is_plain
        && (name(clicked) == iname
            || state(offset(c.pos, c.face)).is_some_and(|t| name(t) == iname))
    {
        return out;
    }
    // `ItemPlacementContext`: the clicked block replaced, else the spot beside the face
    let Some(existing) = can_replace(clicked, iname) else {
        return out;
    };
    let p = if existing {
        c.pos
    } else {
        offset(c.pos, c.face)
    };
    if !(0..256).contains(&p[1]) {
        return out;
    }
    let fits = if existing {
        true
    } else {
        let Some(t) = state(p) else { return out };
        let Some(r) = can_replace(t, iname) else {
            return out;
        };
        r
    };
    if !fits {
        out.result = Some(Use::Fail);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    let Some(at) = place_at(p) else {
        return out;
    };
    if !at {
        out.result = Some(Use::Fail);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    // `World.canPlace`: the placement state's collision shape against the player's box (a
    // block's own placement state: decided when every state or none overlaps it)
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    let pl = &c.player;
    let hits = |st: BlockState| {
        st.shape().iter().any(|b| {
            pl.max_x > x + b.min_x
                && pl.min_x < x + b.max_x
                && pl.max_y > y + b.min_y
                && pl.min_y < y + b.max_y
                && pl.max_z > z + b.min_z
                && pl.min_z < z + b.max_z
        })
    };
    let overlap = if is_plain || facts & STATE_DEFAULT != 0 {
        hits(block.default_state())
    } else {
        let any = block.states().any(hits);
        let all = block.states().all(hits);
        if any != all {
            return out;
        }
        any
    };
    if overlap {
        out.result = Some(Use::Fail);
        out.placed = Some(Vec::new());
        out.count_after = Some(h.count);
        return out;
    }
    out.result = Some(Use::Success);
    if !is_plain && facts & STATE_DEFAULT == 0 {
        // the state is the block's own `getPlacementState`: not modelled
        return out;
    }
    // the neighbours' shape updates (fences, panes, walls, stairs, wire, snowy grass...) are
    // not modelled: the blocks are known only beside blocks without states
    let quiet = (0..6).all(|d| state(offset(p, d)).is_some_and(|n| n.block().states().len() == 1));
    if !quiet {
        return out;
    }
    out.placed = Some(vec![(p, block.default_state().id())]);
    out.count_after = Some(if c.mode == Mode::Creative {
        h.count
    } else {
        h.count - 1
    });
    out
}

/// A block whose state no neighbour's change alters on the client (air, water, lava, the plain
/// full cubes without neighbour rules): a block set beside such blocks only changes itself.
#[must_use]
pub fn inert(s: BlockState) -> bool {
    let b = s.block();
    let n = b.name();
    s.is_air()
        || matches!(n, "water" | "lava")
        || (b.states().len() == 1 && s.full_cube() && !n.ends_with("_concrete_powder"))
}

/// Whether a block `s` on side `d` of a changed door, trapdoor, gate or other partial block keeps
/// its state on the client: [`inert`], or its `getStateForNeighborUpdate` does not read that side
/// (doors read their other half alone; logs, slabs, leaves, farmland, ovens nothing; grass only
/// snow above it).
fn keeps_still(s: BlockState, d: u8) -> bool {
    let n = name(s);
    inert(s)
        || (d >= 2 && n.ends_with("_door"))
        || ["_log", "_wood", "_stem", "_hyphae", "_slab", "_leaves"]
            .iter()
            .any(|e| n.ends_with(e))
        || matches!(
            n,
            "farmland"
                | "grass_path"
                | "hay_block"
                | "furnace"
                | "blast_furnace"
                | "smoker"
                | "barrel"
        )
        || (matches!(n, "grass_block" | "podzol" | "mycelium")
            && super::Property::from_name("snowy").and_then(|p| s.get(p)) == Some("false"))
}

/// The client side of `LilyPadItem.use` after its ray (`BlockItem.useOnBlock` with the hit moved
/// to the block above the ray's end, `above`, through `face`): the pad goes into `above` when it
/// is replaceable, else beside it through `face`, on still water or ice with no fluid in its own
/// spot, clear of the player; one item used up outside creative. The blocks set are given only
/// when every neighbour is [`inert`].
#[must_use]
pub fn lily_pad(
    above: [i32; 3],
    face: u8,
    held: Held,
    mode: Mode,
    player: &crate::Aabb,
    at: &dyn Fn([i32; 3]) -> u16,
) -> Outcome {
    let state = |p: [i32; 3]| BlockState::from_id(at(p));
    let fail = || Outcome {
        result: Some(Use::Fail),
        placed: Some(Vec::new()),
        count_after: Some(held.count),
    };
    let mut out = Outcome::default();
    let replace = |p: [i32; 3]| -> Option<bool> {
        // void air outside the build height
        if !(0..256).contains(&p[1]) {
            return Some(true);
        }
        can_replace(state(p)?, "lily_pad")
    };
    let Some(existing) = replace(above) else {
        return out;
    };
    let p = if existing { above } else { offset(above, face) };
    if !existing {
        match replace(p) {
            None => return out,
            Some(false) => return fail(),
            Some(true) => {}
        }
    }
    if !(1..256).contains(&p[1]) {
        // void air below the pad at y 0; `setBlockState` refuses outside the world
        return fail();
    }
    // `LilyPadBlock.canPlantOnTop`: still water or ice below, no fluid in the pad's own spot
    let (Some(below), Some(own)) = (state(offset(p, 0)), state(p)) else {
        return out;
    };
    let water = below
        .fluid()
        .is_some_and(|f| f.kind == crate::FluidKind::Water && f.still());
    if !(water || below.block().material() == super::Material::Ice) || own.fluid().is_some() {
        return fail();
    }
    // `World.canPlace`: the pad's collision box against the player's
    let pad = super::Block::LILY_PAD.default_state();
    let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    if pad.shape().iter().any(|b| {
        player.max_x > x + b.min_x
            && player.min_x < x + b.max_x
            && player.max_y > y + b.min_y
            && player.min_y < y + b.max_y
            && player.max_z > z + b.min_z
            && player.min_z < z + b.max_z
    }) {
        return fail();
    }
    out.result = Some(Use::Success);
    out.count_after = Some(if mode == Mode::Creative {
        held.count
    } else {
        held.count - 1
    });
    if (0..6).all(|d| state(offset(p, d)).is_some_and(inert)) {
        out.placed = Some(vec![(p, pad.id())]);
    }
    out
}

/// Items whose use in the air (after a click that passed) is not oracle-proven: the writable book
/// (its use opens the book screen, which the headless oracle cannot). Nothing after such a use
/// is predicted. Every other item's use in the air is (`tests/golden/1.16.5/air_use.jsonl.gz`).
#[must_use]
pub fn air_use_unknown(item: u16) -> bool {
    Item::from_id(item).is_none_or(|i| i.info().name == "writable_book")
}

/// The items whose class has its own `useOnBlock` (the oracle's `use` facts) other than block
/// items; every other item passes.
#[must_use]
pub fn own_use(item: u16) -> bool {
    OWN_USE.binary_search(&item).is_ok()
}

include!("place_own_use.rs");

include!("place_families.rs");

/// A plain `BlockItem` (no subclass).
const PLAIN_ITEM: u8 = 1;
/// An `OperatorBlockItem` (command, structure, jigsaw blocks).
const OPERATOR_ITEM: u8 = 2;
/// The block keeps `AbstractBlock.canPlaceAt` (always true).
const PLACE_AT_DEFAULT: u8 = 4;
/// The block keeps `Block.getPlacementState` (its default state).
const STATE_DEFAULT: u8 = 8;
/// The block's `getPlacementState` never answers null.
const STATE_NON_NULL: u8 = 16;

include!("place_block_items.rs");

/// The placement facts of block item `item` (bits: plain `BlockItem` 1, `OperatorBlockItem` 2,
/// default `canPlaceAt` 4, default `getPlacementState` 8, a placement state never null 16; 0:
/// no block item), from the oracle (`tests/oracle_place_1_16.rs` checks them).
#[doc(hidden)]
#[must_use]
pub fn block_item(item: u16) -> u8 {
    BLOCK_ITEMS
        .binary_search_by_key(&item, |&(i, _)| i)
        .map_or(0, |k| BLOCK_ITEMS[k].1)
}
