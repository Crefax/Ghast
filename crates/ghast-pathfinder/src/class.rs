//! What the planner needs to know about a block state, per protocol version.
//!
//! Every state of a version is reduced once (lazily, on first use) to a small [`Class`]: its
//! collision extent as seen by a player standing at the block centre, fluid and climbing flags,
//! hazards and floor properties. States with the same class share one entry, so the planner's
//! world cache stores a `u16` class index per block.

use std::sync::OnceLock;

use ghast_data::common::{Aabb, NeighbourShape, PhysicsFlags, ShapeDependency};

use crate::Version;

/// Class flag bits.
pub(crate) mod flag {
    /// Has collision boxes (blocks the body unless [`THIN`] and climbable).
    pub(crate) const SOLID: u32 = 1 << 0;
    /// A collision box covers the centre footprint of a standing player (it can carry one).
    pub(crate) const SUPPORT: u32 = 1 << 1;
    /// Collision boxes exist but none reaches the centre footprint (ladders, open trapdoors).
    pub(crate) const THIN: u32 = 1 << 2;
    /// Water (also waterlogged states in 1.16).
    pub(crate) const WATER: u32 = 1 << 3;
    /// Lava: never entered.
    pub(crate) const LAVA: u32 = 1 << 4;
    /// Climbable (ladder, vine; 1.16 also twisting / weeping vines).
    pub(crate) const CLIMB: u32 = 1 << 5;
    /// Never put the body in it (fire, cobweb, berry bush, portals, wither rose, ...).
    pub(crate) const AVOID: u32 = 1 << 6;
    /// Never stand on it (magma, campfire, cactus).
    pub(crate) const AVOID_FLOOR: u32 = 1 << 7;
    /// Slow floor (soul sand, honey): extra cost.
    pub(crate) const SLOW: u32 = 1 << 8;
    /// Slippery floor (ice): extra cost.
    pub(crate) const SLIPPERY: u32 = 1 << 9;
    /// Bouncy floor (slime): extra cost, never landed on from a fall.
    pub(crate) const BOUNCY: u32 = 1 << 10;
    /// Falls when unsupported (sand, gravel, concrete powder, anvils): never dug under.
    pub(crate) const FALLING: u32 = 1 << 11;
    /// Can be dug (has a hardness, diggable, not a fluid).
    pub(crate) const DIGGABLE: u32 = 1 << 12;
    /// Trampled or damaged by landing (farmland, turtle eggs): no falls onto it.
    pub(crate) const FRAGILE: u32 = 1 << 13;
    /// The shape depends on things the planner does not model (doors, scaffolding, moving
    /// pistons, bamboo offsets): treated as a solid obstacle that cannot carry the player.
    pub(crate) const IRREGULAR: u32 = 1 << 14;
    /// Air-like for placing: empty collision, no fluid (a block can be placed into it).
    pub(crate) const REPLACEABLE: u32 = 1 << 15;
    /// A thin full-height slab along the side [`super::Class::wall`] of the cell (doors, open
    /// trapdoors): a player at the centre does not touch it; it blocks only moves across that
    /// side. [`super::Class::blocks_between`] still counts it (standing checks use
    /// [`super::Class::blocks_standing`]).
    pub(crate) const PANEL: u32 = 1 << 16;
    /// Opened and closed by a right click (wooden doors, fence gates, wooden trapdoors).
    pub(crate) const OPENABLE: u32 = 1 << 17;
    /// 1.8.9 / 1.12.2 door half: the shape needs the other half (the grid resolves it to a
    /// [`PANEL`] class, see `crate::door`).
    pub(crate) const DOOR_HALF: u32 = 1 << 18;
    /// A trapdoor (opened like a door, but its slab lies flat when closed).
    pub(crate) const HATCH: u32 = 1 << 19;
    /// Halves the jump of a player standing on it (honey): no jump up a block from it.
    pub(crate) const LOW_JUMP: u32 = 1 << 20;
    /// Bottom stairs and the like: walked onto from the north (-z) side by two half step-ups
    /// (the half next to that side is 0.5 high, the rest 1.0); see [`super::Class::half_steps`].
    pub(crate) const HALF_STEPS_N: u32 = 1 << 21;
    /// Like [`HALF_STEPS_N`], from the south (+z) side.
    pub(crate) const HALF_STEPS_S: u32 = 1 << 22;
    /// Like [`HALF_STEPS_N`], from the west (-x) side.
    pub(crate) const HALF_STEPS_W: u32 = 1 << 23;
    /// Like [`HALF_STEPS_N`], from the east (+x) side.
    pub(crate) const HALF_STEPS_E: u32 = 1 << 24;
    /// A redstone trigger the body sets off (tripwire, pressure plates): harmless itself, but
    /// it may fire a trap, open a door or run a farm. Passable at a cost; never replaced.
    pub(crate) const TRIGGER: u32 = 1 << 25;
    /// A floor nothing can go wrong on: solid up to exactly the cell's top over its whole area,
    /// ordinary friction and speed, no effect on the player ([`super::Class`] of every state).
    pub(crate) const FIRM: u32 = 1 << 26;
    /// Like [`FIRM`], but solid up to exactly half the cell (a bottom slab).
    pub(crate) const FIRM_HALF: u32 = 1 << 28;
    /// A collision box reaches out of the cell sideways or downwards (the arm of a piston head),
    /// or may do so ([`IRREGULAR`] shapes).
    pub(crate) const JUTS: u32 = 1 << 27;
    /// Floor flag of a planned step only: its floor is a block the path places (bridging,
    /// towering, a filled hole), a full cube the grid does not know yet.
    pub(crate) const PLACED: u32 = 1 << 31;
    /// A right click on it opens a window, tunes it, ...: no block is placed against it unless
    /// the player sneaks (of the full cubes only; no others are placed against).
    pub(crate) const ACTIVATES: u32 = 1 << 29;
    /// Broken over a block or a liquid it leaves water behind (ice, frosted ice).
    pub(crate) const MELTS: u32 = 1 << 30;
}

/// The planner's view of one block state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Class {
    /// [`flag`] bits.
    pub(crate) flags: u32,
    /// Lowest collision bound in the block (block-local y), `1.0` when there is no collision.
    pub(crate) bottom: f32,
    /// Highest bound of the boxes covering the centre footprint (block-local y; may exceed 1
    /// for fences and walls); `0.0` without [`flag::SUPPORT`].
    pub(crate) top: f32,
    /// Highest bound of any box (for clearance above fences next to the path).
    pub(crate) top_any: f32,
    /// Dig hardness (vanilla strength); negative when not diggable.
    pub(crate) hardness: f32,
    /// Side a thin climbable box sits on: 0 none, 1 north (-z), 2 south (+z), 3 west (-x),
    /// 4 east (+x).
    pub(crate) wall: u8,
}

impl Class {
    pub(crate) const UNKNOWN: Class = Class {
        flags: flag::SOLID | flag::AVOID,
        bottom: 0.0,
        top: 0.0,
        top_any: 1.0,
        hardness: -1.0,
        wall: 0,
    };

    #[inline]
    pub(crate) fn has(&self, f: u32) -> bool {
        self.flags & f != 0
    }

    /// Nothing in the cell that collides, holds, hurts or flows: a body in it moves as in air.
    #[inline]
    pub(crate) fn is_open(&self) -> bool {
        !self.has(
            flag::SOLID
                | flag::WATER
                | flag::LAVA
                | flag::CLIMB
                | flag::AVOID
                | flag::SLOW
                | flag::SLIPPERY
                | flag::BOUNCY,
        )
    }

    /// Blocks the body of a player passing through the cell between `lo` and `hi` (cell-local
    /// heights). Climbable thin boxes (ladders) do not.
    #[inline]
    pub(crate) fn blocks_between(&self, lo: f32, hi: f32) -> bool {
        if !self.has(flag::SOLID) {
            return false;
        }
        if self.has(flag::THIN) && self.has(flag::CLIMB) {
            return false;
        }
        // Collision occupies [bottom, top_any] of the cell.
        self.top_any > lo + 1e-4 && self.bottom < hi - 1e-4
    }

    /// Like [`Class::blocks_between`] for a body standing at the cell's centre (or passing
    /// it straight along a [`flag::PANEL`]): a door's side slab does not count.
    #[inline]
    pub(crate) fn blocks_standing(&self, lo: f32, hi: f32) -> bool {
        !self.has(flag::PANEL) && self.blocks_between(lo, hi)
    }

    /// A player walking in direction (`dx`, `dz`) (a cardinal) climbs this full-height floor
    /// by two half step-ups (a bottom stair entered from its low side), no jump.
    #[inline]
    pub(crate) fn half_steps(&self, dx: i32, dz: i32) -> bool {
        // Walking toward +x enters across the west side, and so on.
        let side = match (dx, dz) {
            (1, 0) => flag::HALF_STEPS_W,
            (-1, 0) => flag::HALF_STEPS_E,
            (0, 1) => flag::HALF_STEPS_N,
            (0, -1) => flag::HALF_STEPS_S,
            _ => return false,
        };
        self.has(side)
    }
}

/// The [`flag::HALF_STEPS_N`]-style bits of a full-height floor made of `boxes`: per side, the
/// boxes over the half of the cell next to that side (within the footprint band of a player
/// walking in across it) reach exactly half height, and the rest of the cell no more than
/// half a block above that.
fn half_step_sides(boxes: &[Aabb], top: f32) -> u32 {
    if (top - 1.0).abs() > 1e-6 {
        return 0;
    }
    let mut bits = 0;
    for (side, bit) in [
        (1u8, flag::HALF_STEPS_N),
        (2, flag::HALF_STEPS_S),
        (3, flag::HALF_STEPS_W),
        (4, flag::HALF_STEPS_E),
    ] {
        // The entry half: z < 0.5 for the north side, and so on; the band across it.
        let near = |b: &Aabb| match side {
            1 => b.min_z < 0.5 - 1e-3,
            2 => b.max_z > 0.5 + 1e-3,
            3 => b.min_x < 0.5 - 1e-3,
            _ => b.max_x > 0.5 + 1e-3,
        };
        let band = |b: &Aabb| match side {
            1 | 2 => b.min_x < CORE_MAX && b.max_x > CORE_MIN,
            _ => b.min_z < CORE_MAX && b.max_z > CORE_MIN,
        };
        let mut h1 = 0.0f64;
        for b in boxes.iter().filter(|b| near(b) && band(b)) {
            h1 = h1.max(b.max_y);
        }
        if (h1 - 0.5).abs() < 1e-6 {
            bits |= bit;
        }
    }
    bits
}

/// Per-version table: state → class index, plus the distinct classes.
pub(crate) struct Table {
    pub(crate) classes: Vec<Class>,
    pub(crate) map: Vec<u16>,
    /// The door-slab classes a legacy door half resolves to ([`crate::door::panel_classes`]);
    /// unused in the modern tables.
    pub(crate) panels: [u16; 8],
    /// Per class index: the class a player starting inside it sees while it plans its way
    /// out ([`escape_class`]); the class itself when it is no body hazard.
    pub(crate) escape: Vec<u16>,
}

impl Table {
    fn new(mut classes: Vec<Class>, map: Vec<u16>) -> Table {
        let panels = crate::door::panel_classes().map(|c| intern(&mut classes, c));
        let n = classes.len();
        let mut escape = Vec::with_capacity(n);
        for i in 0..n {
            let e = match escape_class(classes[i]) {
                Some(c) => intern(&mut classes, c),
                None => i as u16,
            };
            escape.push(e);
        }
        Table {
            classes,
            map,
            panels,
            escape,
        }
    }
}

/// The class of a body hazard without collision (lava, fire, a cobweb, a berry bush, a portal,
/// a bubble column, ...) as a player already inside it sees it while it plans its way out:
/// passable, lava as water (the jump key lifts the player in both). `None` for every other
/// class.
fn escape_class(c: Class) -> Option<Class> {
    if c.has(flag::SOLID) || !c.has(flag::AVOID | flag::LAVA) {
        return None;
    }
    let mut e = c;
    e.flags &= !(flag::AVOID | flag::LAVA | flag::REPLACEABLE);
    if c.has(flag::LAVA) {
        e.flags |= flag::WATER;
    }
    Some(e)
}

impl Table {
    /// The class index of a raw state (out-of-range values read as air, like vanilla).
    #[inline]
    pub(crate) fn index(&self, raw: u32) -> u16 {
        self.map.get(raw as usize).copied().unwrap_or(0)
    }
}

/// The table of a version (built on first use: ~1 ms).
pub(crate) fn table(version: Version) -> &'static Table {
    #[cfg(feature = "v1_8")]
    static T18: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v1_12_2")]
    static T12: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v1_16_5")]
    static T16: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v26_1")]
    static T26: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v26_2")]
    static T262: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v26_3")]
    static T263: OnceLock<Table> = OnceLock::new();
    #[cfg(feature = "v26_4")]
    static T264: OnceLock<Table> = OnceLock::new();
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => T18.get_or_init(build_1_8),
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => T12.get_or_init(build_1_12),
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => T16.get_or_init(build_1_16_5),
        #[cfg(feature = "v26_1")]
        Version::V26_1 => T26.get_or_init(m26_1::build),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => T262.get_or_init(m26_2::build),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => T263.get_or_init(m26_3::build),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => T264.get_or_init(m26_4::build),
    }
}

/// Footprint of a player standing at the block centre (0.3 either side), slightly shrunk so a
/// box that only touches it does not count.
const CORE_MIN: f64 = 0.2 + 1e-3;
const CORE_MAX: f64 = 0.8 - 1e-3;

struct Facts<'a> {
    name: &'a str,
    boxes: &'a [Aabb],
    dependency: ShapeDependency,
    physics: PhysicsFlags,
    slipperiness: f32,
    speed_factor: f64,
    fluid_water: bool,
    fluid_lava: bool,
    hardness: Option<f32>,
    diggable: bool,
    /// A block item placed into it replaces it (vanilla's rule of the version: 1.8.9 / 1.12.2 /
    /// 1.16.5 the material's `isReplaceable`, 26.x the block's `replaceable` property).
    replaceable: bool,
}

fn classify(f: &Facts<'_>) -> Class {
    use flag::*;
    let mut flags = 0u32;
    let mut bottom = 1.0f32;
    let mut top = 0.0f32;
    let mut top_any = 0.0f32;
    let mut core = false;
    for b in f.boxes {
        bottom = bottom.min(b.min_y as f32);
        top_any = top_any.max(b.max_y as f32);
        if b.min_x < CORE_MAX && b.max_x > CORE_MIN && b.min_z < CORE_MAX && b.max_z > CORE_MIN {
            core = true;
            top = top.max(b.max_y as f32);
        }
    }
    let mut wall = 0u8;
    if !f.boxes.is_empty() {
        flags |= SOLID;
        if core {
            flags |= SUPPORT;
        } else {
            flags |= THIN;
            // Which side the thin shape hugs (ladders).
            let b = f.boxes[0];
            wall = if b.max_z <= 0.25 {
                1
            } else if b.min_z >= 0.75 {
                2
            } else if b.max_x <= 0.25 {
                3
            } else if b.min_x >= 0.75 {
                4
            } else {
                0
            };
        }
    } else {
        bottom = 1.0;
    }
    let mut irregular_solid = false;
    match f.dependency {
        ShapeDependency::None | ShapeDependency::Neighbours(NeighbourShape::Chest) => {}
        ShapeDependency::Neighbours(NeighbourShape::Fence | NeighbourShape::Wall) => {
            // Isolated post; arms only grow inside the cell. Height 1.5 either way.
        }
        ShapeDependency::Neighbours(NeighbourShape::Pane | NeighbourShape::Stairs) => {
            // Panes: thin arms; stairs: corner shapes. Both still cover part of the core in
            // every configuration except a pane's single arm, which the planner never stands on.
            if f.dependency == ShapeDependency::Neighbours(NeighbourShape::Pane) {
                flags &= !SUPPORT;
                flags |= IRREGULAR;
            }
        }
        ShapeDependency::Neighbours(NeighbourShape::Door | NeighbourShape::ChorusPlant)
        | ShapeDependency::EntityContext
        | ShapeDependency::BlockEntity
        | ShapeDependency::PositionOffset => irregular_solid = true,
        // A shape kind added for a newer version: an irregular solid until classified here.
        _ => irregular_solid = true,
    }
    if f.dependency == ShapeDependency::Neighbours(NeighbourShape::Door) {
        flags |= DOOR_HALF;
    }
    if irregular_solid {
        flags |= SOLID | IRREGULAR;
        flags &= !(SUPPORT | THIN);
        bottom = 0.0;
        top_any = top_any.max(1.0);
    }
    if flags & IRREGULAR != 0 {
        bottom = 0.0;
        top_any = top_any.max(1.0);
    }
    if f.fluid_water {
        flags |= WATER;
    }
    if f.fluid_lava {
        flags |= LAVA;
    }
    if f.physics.contains(PhysicsFlags::CLIMBABLE) {
        flags |= CLIMB;
    }
    if f.physics.contains(PhysicsFlags::STUCK)
        || f.physics.contains(PhysicsFlags::FIRE)
        || f.physics.contains(PhysicsFlags::BUBBLE_COLUMN)
    {
        flags |= AVOID;
    }
    if f.physics.contains(PhysicsFlags::SLIME) {
        flags |= BOUNCY;
    }
    if f.physics.contains(PhysicsFlags::COLLIDE_SLOWDOWN)
        || f.physics.contains(PhysicsFlags::HONEY)
        || f.speed_factor < 0.99
    {
        flags |= SLOW;
    }
    if f.physics.contains(PhysicsFlags::HONEY) {
        flags |= LOW_JUMP;
    }
    if f.slipperiness > 0.7 {
        flags |= SLIPPERY;
    }
    match f.name {
        "fire" | "soul_fire" | "web" | "cobweb" | "sweet_berry_bush" | "wither_rose" | "portal"
        | "nether_portal" | "end_portal" | "end_gateway" | "scaffolding" | "powder_snow"
        | "bubble_column" => flags |= AVOID,
        "tripwire" => flags |= TRIGGER,
        n if n.ends_with("pressure_plate") => flags |= TRIGGER,
        "magma_block" | "magma" | "campfire" | "soul_campfire" | "cactus" => {
            flags |= AVOID_FLOOR | AVOID;
        }
        // 1.17+: pointed dripstone hurts on landing (and has an offset shape anyway), a lava
        // cauldron burns, a big dripleaf tilts away under the player, sculk sensors and
        // shriekers react to steps (a shrieker can summon a warden).
        // 26.4: an icicle hurts on landing like pointed dripstone; brittle ice cracks under a
        // standing player and breaks (the server sends the block change).
        "pointed_dripstone" | "lava_cauldron" | "icicle" => flags |= AVOID_FLOOR | AVOID,
        "big_dripleaf"
        | "sculk_sensor"
        | "calibrated_sculk_sensor"
        | "sculk_shrieker"
        | "brittle_ice" => {
            flags |= AVOID_FLOOR;
        }
        "farmland" | "turtle_egg" => flags |= FRAGILE,
        "ice" | "frosted_ice" => flags |= MELTS,
        "sand" | "red_sand" | "gravel" | "anvil" | "chipped_anvil" | "damaged_anvil"
        | "dragon_egg" | "suspicious_sand" | "suspicious_gravel" => flags |= FALLING,
        n if n.ends_with("concrete_powder") => flags |= FALLING,
        // `onUse` / `useItemOn` and `useWithoutItem` answer a click with a block in the hand (some
        // only in one state, or for an operator). Redstone ore, a pumpkin or a bookshelf's top let
        // the block be placed.
        "crafting_table"
        | "crafter"
        | "furnace"
        | "lit_furnace"
        | "blast_furnace"
        | "smoker"
        | "barrel"
        | "dispenser"
        | "dropper"
        | "noteblock"
        | "note_block"
        | "jukebox"
        | "beacon"
        | "loom"
        | "cartography_table"
        | "smithing_table"
        | "respawn_anchor"
        | "vault"
        | "command_block"
        | "chain_command_block"
        | "repeating_command_block"
        | "structure_block"
        | "jigsaw"
        | "test_block"
        | "test_instance_block" => flags |= ACTIVATES,
        _ => {}
    }
    // A slab hugging one side over the full height (doors, open trapdoors).
    if flags & (THIN | CLIMB | IRREGULAR) == THIN
        && wall != 0
        && bottom <= 1e-6
        && top_any >= 1.0 - 1e-6
        && f.boxes.iter().all(|b| match wall {
            1 => b.max_z <= 0.25,
            2 => b.min_z >= 0.75,
            3 => b.max_x <= 0.25,
            _ => b.min_x >= 0.75,
        })
    {
        flags |= PANEL;
    }
    let door = f.name.ends_with("_door") && f.name != "iron_door";
    let hatch = f.name.ends_with("trapdoor");
    if hatch {
        flags |= HATCH;
    }
    if door || f.name.ends_with("fence_gate") || (hatch && f.name != "iron_trapdoor") {
        flags |= OPENABLE;
    }
    if f.diggable
        && !f.fluid_water
        && !f.fluid_lava
        && f.hardness.is_some_and(|h| h >= 0.0)
        && flags & (IRREGULAR | AVOID) == 0
    {
        flags |= DIGGABLE;
    }
    if f.replaceable
        && f.boxes.is_empty()
        && !f.fluid_water
        && !f.fluid_lava
        && flags & (AVOID | CLIMB | OPENABLE | TRIGGER) == 0
    {
        flags |= REPLACEABLE;
    }
    if flags & IRREGULAR != 0
        || f.boxes.iter().any(|b| {
            b.min_x < 0.0 || b.max_x > 1.0 || b.min_z < 0.0 || b.max_z > 1.0 || b.min_y < 0.0
        })
    {
        flags |= JUTS;
    }
    // One box over the whole cell area up to the top (a full cube, a top slab), or to half of it.
    let cover = f.boxes.iter().find(|b| {
        let whole = b.min_x <= 0.0 && b.max_x >= 1.0 && b.min_z <= 0.0 && b.max_z >= 1.0;
        whole && (b.max_y == 1.0 || b.max_y == 0.5) && f.boxes.iter().all(|c| c.max_y <= b.max_y)
    });
    if let Some(cover) = cover
        && f.dependency == ShapeDependency::None
        && (f.slipperiness - 0.6).abs() < 1e-6
        && f.speed_factor == 1.0
        && flags
            & (WATER | LAVA | CLIMB | AVOID | AVOID_FLOOR | SLOW | SLIPPERY | BOUNCY | IRREGULAR)
            == 0
    {
        flags |= if cover.max_y == 1.0 { FIRM } else { FIRM_HALF };
    }
    if flags & SUPPORT == 0 {
        top = 0.0;
    } else if flags & IRREGULAR == 0 && bottom <= 1e-6 && top_any <= top + 1e-6 {
        flags |= half_step_sides(f.boxes, top);
    }
    Class {
        flags,
        bottom,
        top,
        top_any,
        hardness: if flags & DIGGABLE != 0 {
            f.hardness.unwrap_or(-1.0)
        } else {
            -1.0
        },
        wall,
    }
}

fn intern(classes: &mut Vec<Class>, c: Class) -> u16 {
    if let Some(i) = classes.iter().position(|e| *e == c) {
        return i as u16;
    }
    classes.push(c);
    (classes.len() - 1) as u16
}

#[cfg(feature = "v1_8")]
fn build_1_8() -> Table {
    use ghast_data::v1_8::BlockState;
    let mut classes = Vec::new();
    let mut map = vec![0u16; 1 << 12];
    // Index 0 must be air.
    let air = classify_1_8(BlockState::AIR);
    intern(&mut classes, air);
    for (raw, slot) in map.iter_mut().enumerate() {
        let s = BlockState::from_raw_vanilla(raw as u16);
        *slot = intern(&mut classes, classify_1_8(s));
    }
    Table::new(classes, map)
}

#[cfg(feature = "v1_8")]
fn classify_1_8(s: ghast_data::v1_8::BlockState) -> Class {
    let block = s.block();
    let info = block.info();
    let physics = block.physics();
    let collision = s.collision();
    let fluid = s.fluid();
    classify(&Facts {
        name: info.name,
        boxes: collision.boxes,
        dependency: collision.dependency,
        physics: physics.flags,
        slipperiness: physics.slipperiness,
        speed_factor: physics.speed_factor,
        fluid_water: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Water),
        fluid_lava: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Lava),
        hardness: info.hardness,
        diggable: info.diggable,
        // `World.canBlockBePlaced`: the material of the target.
        replaceable: block.material().replaceable,
    })
}

#[cfg(feature = "v1_12_2")]
fn build_1_12() -> Table {
    use ghast_data::v1_12::BlockState;
    let mut classes = Vec::new();
    let mut map = vec![0u16; 1 << 12];
    intern(&mut classes, classify_1_12(BlockState::AIR));
    for (raw, slot) in map.iter_mut().enumerate() {
        let s = BlockState::from_raw_vanilla(raw as u16);
        *slot = intern(&mut classes, classify_1_12(s));
    }
    Table::new(classes, map)
}

#[cfg(feature = "v1_12_2")]
fn classify_1_12(s: ghast_data::v1_12::BlockState) -> Class {
    let block = s.block();
    let info = block.info();
    let physics = block.physics();
    let collision = s.collision();
    let fluid = s.fluid();
    classify(&Facts {
        name: info.name,
        boxes: collision.boxes,
        dependency: collision.dependency,
        physics: physics.flags,
        slipperiness: physics.slipperiness,
        speed_factor: physics.speed_factor,
        fluid_water: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Water),
        fluid_lava: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Lava),
        hardness: info.hardness,
        diggable: info.diggable,
        // `World.mayPlace` -> `Block.isReplaceable`: the material (a snow layer only when one
        // layer high, which is also the only height without a collision box).
        replaceable: block.material().replaceable,
    })
}

#[cfg(feature = "v1_16_5")]
fn build_1_16_5() -> Table {
    use ghast_data::v1_16_5::{BlockState, STATE_COUNT};
    let mut classes = Vec::new();
    let mut map = vec![0u16; STATE_COUNT];
    intern(&mut classes, classify_1_16_5(BlockState::AIR));
    for (id, slot) in map.iter_mut().enumerate() {
        let s = BlockState::from_id(id as u16).unwrap_or(BlockState::AIR);
        *slot = intern(&mut classes, classify_1_16_5(s));
    }
    Table::new(classes, map)
}

#[cfg(feature = "v1_16_5")]
fn classify_1_16_5(s: ghast_data::v1_16_5::BlockState) -> Class {
    let block = s.block();
    let info = block.info();
    let physics = block.physics();
    let collision = s.collision();
    let fluid = s.fluid();
    classify(&Facts {
        name: info.name,
        boxes: collision.boxes,
        dependency: collision.dependency,
        physics: physics.flags,
        slipperiness: physics.slipperiness,
        speed_factor: physics.speed_factor,
        fluid_water: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Water),
        fluid_lava: fluid.is_some_and(|f| f.kind == ghast_data::common::FluidKind::Lava),
        hardness: info.hardness,
        diggable: info.diggable,
        // `BlockItemUseContext.canPlace` -> `isReplaceable`: the material (a snow layer only
        // when one layer high, the only height without a collision box).
        replaceable: s.material_replaceable(),
    })
}

/// 26.x: blocks built with the `replaceable` property (`BlockBehaviour.canBeReplaced` lets a
/// placed block take their place; a snow layer only when one layer high, the only height
/// without a collision box). Every other block without collision (torches, flowers, crops,
/// rails, signs, buttons, ...) refuses a place into it.
#[cfg(ghast_modern)]
fn replaceable_26(name: &str) -> bool {
    matches!(
        name,
        "air"
            | "cave_air"
            | "void_air"
            | "water"
            | "lava"
            | "bubble_column"
            | "short_grass"
            | "tall_grass"
            | "fern"
            | "large_fern"
            | "dead_bush"
            | "bush"
            | "red_shrub"
            | "short_dry_grass"
            | "tall_dry_grass"
            | "seagrass"
            | "tall_seagrass"
            | "fire"
            | "soul_fire"
            | "snow"
            | "vine"
            | "glow_lichen"
            | "resin_clump"
            | "light"
            | "structure_void"
            | "warped_roots"
            | "crimson_roots"
            | "nether_sprouts"
            | "hanging_roots"
            | "leaf_litter"
    )
}

/// The class table of a modern version (one row per version: its `ghast-data` module).
#[cfg(ghast_modern)]
macro_rules! modern_classes {
    ($m:ident, $($data:ident)::+) => {
        mod $m {
            use super::*;
            use $($data)::+ as d;

            pub(crate) fn build() -> Table {
                use d::{BlockState, STATE_COUNT};
                let mut classes = Vec::new();
                let mut map = vec![0u16; STATE_COUNT];
                intern(&mut classes, classify_modern(BlockState::AIR));
                for (id, slot) in map.iter_mut().enumerate() {
                    let s = BlockState::from_id(id as u16).unwrap_or(BlockState::AIR);
                    *slot = intern(&mut classes, classify_modern(s));
                }
                Table::new(classes, map)
            }

            /// The jar's movement records (the version's `ghast-data` module) in the planner's terms.
            pub(crate) fn classify_modern(s: d::BlockState) -> Class {
                use d::{BlockKind, block_flags, state_flags};
                let block = s.block();
                let d = block.data();
                let phys = s.phys();
                let kind = d.kind;
                let dependency = if phys.has(state_flags::CONTEXT) {
                    // Scaffolding, powder snow: the shape depends on the player.
                    ShapeDependency::EntityContext
                } else if phys.has(state_flags::OFFSET) {
                    // Bamboo, pointed dripstone: shifted per position.
                    ShapeDependency::PositionOffset
                } else if phys.has(state_flags::MOVING_PISTON) || block.name().ends_with("shulker_box") {
                    // The shape follows a block entity (moving piston, opening shulker lid).
                    ShapeDependency::BlockEntity
                } else {
                    ShapeDependency::None
                };
                let mut physics = 0u16;
                if d.flags & block_flags::CLIMBABLE != 0 {
                    physics |= PhysicsFlags::CLIMBABLE.0;
                }
                if d.flags & block_flags::FIRE != 0 {
                    physics |= PhysicsFlags::FIRE.0;
                }
                match kind {
                    BlockKind::Cobweb | BlockKind::SweetBerryBush | BlockKind::PowderSnow => {
                        physics |= PhysicsFlags::STUCK.0;
                    }
                    BlockKind::BubbleColumn => physics |= PhysicsFlags::BUBBLE_COLUMN.0,
                    BlockKind::SlimeBlock => physics |= PhysicsFlags::SLIME.0,
                    BlockKind::HoneyBlock => physics |= PhysicsFlags::HONEY.0,
                    _ => {}
                }
                let fluid = phys.fluid() >> 6;
                classify(&Facts {
                    name: block.name(),
                    boxes: s.voxel_shape().boxes,
                    dependency,
                    physics: PhysicsFlags(physics),
                    slipperiness: d.friction,
                    speed_factor: f64::from(d.speed_factor),
                    fluid_water: fluid == 1,
                    fluid_lava: fluid == 2,
                    hardness: d.hardness,
                    diggable: d.diggable,
                    replaceable: replaceable_26(block.name()),
                })
            }

            /// See [`super::item_name`].
            pub(crate) fn item_name(id: u16) -> Option<&'static str> {
                d::Item::from_id(id).map(|i| i.name())
            }

            /// See [`super::block_named`].
            pub(crate) fn block_named(name: &str) -> Option<u32> {
                d::Block::from_name(name).map(|b| u32::from(b.default_state().id()))
            }
        }
    };
}

#[cfg(feature = "v26_1")]
modern_classes!(m26_1, ghast_data::v26_1);
#[cfg(feature = "v26_2")]
modern_classes!(m26_2, ghast_data::v26_2);
#[cfg(feature = "v26_3")]
modern_classes!(m26_3, ghast_data::v26_3);
#[cfg(feature = "v26_4")]
modern_classes!(m26_4, ghast_data::v26_4);

/// Number of raw block states of a version (raw ids are `0..state_count`).
#[cfg_attr(not(feature = "client"), allow(dead_code))]
pub(crate) fn state_count(version: Version) -> usize {
    table(version).map.len()
}

/// The registry name of an item id.
#[cfg_attr(not(feature = "client"), allow(dead_code))]
pub(crate) fn item_name(version: Version, id: u16) -> Option<&'static str> {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => ghast_data::v1_8::Item::from_id(id).map(|i| i.info().name),
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => ghast_data::v1_12::Item::from_id(id).map(|i| i.info().name),
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => ghast_data::v1_16_5::Item::from_id(id).map(|i| i.info().name),
        #[cfg(feature = "v26_1")]
        Version::V26_1 => m26_1::item_name(id),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => m26_2::item_name(id),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => m26_3::item_name(id),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => m26_4::item_name(id),
    }
}

/// The raw default state of the block named `name` (a block item has its block's name).
pub(crate) fn block_named(version: Version, name: &str) -> Option<u32> {
    match version {
        #[cfg(feature = "v1_8")]
        Version::V1_8 => ghast_data::v1_8::Block::from_name(name).map(|b| u32::from(b.id()) << 4),
        #[cfg(feature = "v1_12_2")]
        Version::V1_12 => ghast_data::v1_12::Block::from_name(name).map(|b| u32::from(b.id()) << 4),
        #[cfg(feature = "v1_16_5")]
        Version::V1_16_5 => {
            ghast_data::v1_16_5::Block::from_name(name).map(|b| u32::from(b.default_state().id()))
        }
        #[cfg(feature = "v26_1")]
        Version::V26_1 => m26_1::block_named(name),
        #[cfg(feature = "v26_2")]
        Version::V26_2 => m26_2::block_named(name),
        #[cfg(feature = "v26_3")]
        Version::V26_3 => m26_3::block_named(name),
        #[cfg(feature = "v26_4")]
        Version::V26_4 => m26_4::block_named(name),
    }
}

/// Whether a block state is a plain full cube to build with: a full collision cube that
/// carries the player, does not fall, is no hazard and is not opened by a click.
#[cfg_attr(not(feature = "client"), allow(dead_code))]
pub(crate) fn building_cube(version: Version, raw: u32) -> bool {
    let t = table(version);
    let c = t.classes[t.index(raw) as usize];
    c.flags & (flag::SOLID | flag::SUPPORT) == flag::SOLID | flag::SUPPORT
        && c.bottom <= 1e-6
        && (c.top - 1.0).abs() < 1e-6
        && (c.top_any - 1.0).abs() < 1e-6
        && !c.has(
            flag::FALLING
                | flag::IRREGULAR
                | flag::AVOID
                | flag::AVOID_FLOOR
                | flag::OPENABLE
                | flag::PANEL
                | flag::SLOW
                | flag::BOUNCY
                | flag::SLIPPERY
                | flag::FRAGILE
                | flag::TRIGGER,
        )
}

#[cfg(all(test, feature = "v26_1"))]
mod tests_26_1 {
    use super::*;
    use ghast_data::v26_1::BlockState;

    fn c(spec: &str) -> Class {
        let t = table(Version::V26_1);
        let s = BlockState::parse(spec).unwrap_or_else(|| panic!("{spec}"));
        t.classes[t.index(u32::from(s.id())) as usize]
    }

    #[test]
    fn basic_26_1() {
        assert_eq!(c("air").flags & flag::SOLID, 0);
        assert!(c("air").has(flag::REPLACEABLE));
        assert!(c("cave_air").has(flag::REPLACEABLE));
        let stone = c("stone");
        assert!(stone.has(flag::SOLID | flag::SUPPORT | flag::DIGGABLE));
        assert_eq!(stone.top, 1.0);
        assert!(!c("bedrock").has(flag::DIGGABLE));
        assert_eq!(c("oak_slab[type=bottom]").top, 0.5);
        assert_eq!(c("oak_slab[type=top]").bottom, 0.5);
        assert_eq!(c("soul_sand").top, 0.875);
        assert!(c("soul_sand").has(flag::SLOW));
        assert!(c("honey_block").has(flag::SLOW));
        assert!(c("honey_block").has(flag::LOW_JUMP));
        assert!(!c("soul_sand").has(flag::LOW_JUMP));
        assert_eq!(c("mud").top, 0.875);
        assert!(!c("mud").has(flag::SLOW | flag::AVOID | flag::AVOID_FLOOR));
        assert!(c("oak_fence").top >= 1.5);
        let ladder = c("ladder[facing=north]");
        assert!(ladder.has(flag::THIN | flag::CLIMB));
        assert!(!ladder.blocks_between(0.0, 1.0));
        assert!(c("vine").has(flag::CLIMB));
        assert!(c("cave_vines").has(flag::CLIMB));
        assert!(c("water").has(flag::WATER));
        assert!(c("oak_slab[type=bottom,waterlogged=true]").has(flag::WATER));
        assert!(c("lava").has(flag::LAVA));
        assert!(c("cobweb").has(flag::AVOID));
        assert!(c("sweet_berry_bush").has(flag::AVOID));
        assert!(c("fire").has(flag::AVOID));
        assert!(c("powder_snow").has(flag::AVOID | flag::IRREGULAR));
        assert!(c("scaffolding").has(flag::AVOID));
        assert!(c("magma_block").has(flag::AVOID_FLOOR));
        assert!(c("campfire").has(flag::AVOID_FLOOR));
        assert!(c("pointed_dripstone").has(flag::AVOID_FLOOR | flag::AVOID));
        assert!(c("big_dripleaf").has(flag::AVOID_FLOOR));
        assert!(c("sculk_shrieker").has(flag::AVOID_FLOOR));
        assert!(c("slime_block").has(flag::BOUNCY));
        assert!(c("ice").has(flag::SLIPPERY));
        assert!(c("blue_ice").has(flag::SLIPPERY));
        assert!(c("sand").has(flag::FALLING));
        assert!(c("suspicious_gravel").has(flag::FALLING));
        assert!(c("white_concrete_powder").has(flag::FALLING));
        assert!(c("farmland").has(flag::FRAGILE));
        assert!(c("bamboo").has(flag::IRREGULAR));
        assert!(c("shulker_box").has(flag::IRREGULAR));
        // Copper grates and sculk are ordinary floors.
        for name in ["copper_grate", "sculk", "deepslate", "tuff", "moss_block"] {
            let k = c(name);
            assert!(k.has(flag::SUPPORT), "{name}");
            assert_eq!(k.top, 1.0, "{name}");
            assert!(
                !k.has(flag::AVOID | flag::AVOID_FLOOR | flag::IRREGULAR),
                "{name}"
            );
        }
        assert!(c("moss_carpet").has(flag::SUPPORT));
        assert!(!c("short_grass").has(flag::SOLID));
        assert!(table(Version::V26_1).classes.len() < u16::MAX as usize);
    }

    #[test]
    fn stairs_by_half_steps_26_1() {
        let st = |facing: &str, half: &str, shape: &str| {
            c(&format!(
                "oak_stairs[facing={facing},half={half},shape={shape}]"
            ))
        };
        // Up toward the facing side, entered across the opposite side only.
        let east = st("east", "bottom", "straight");
        assert!(east.half_steps(1, 0));
        assert!(!east.half_steps(-1, 0) && !east.half_steps(0, 1) && !east.half_steps(0, -1));
        assert!(st("north", "bottom", "straight").half_steps(0, -1));
        // An outer corner (one high quarter) is low on two sides, an inner corner on none
        // that a centred walk would cross; a top stair never.
        let outer = st("east", "bottom", "outer_left");
        assert!(outer.half_steps(1, 0));
        assert!(!st("east", "bottom", "inner_left").half_steps(1, 0));
        assert!(!st("east", "top", "straight").half_steps(1, 0));
        assert!(!c("stone").half_steps(1, 0) && !c("oak_slab[type=bottom]").half_steps(1, 0));
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v1_12_2", feature = "v1_16_5"))]
mod tests {
    use super::*;

    fn class_1_8(id: u8, meta: u8) -> Class {
        let t = table(Version::V1_8);
        t.classes[t.index(u32::from(id) << 4 | u32::from(meta)) as usize]
    }

    #[test]
    fn stairs_by_half_steps_1_8() {
        // Oak stairs: meta 0..3 = up toward east, west, south, north; 4.. = upside down.
        for (meta, (dx, dz)) in [(0u8, (1, 0)), (1, (-1, 0)), (2, (0, 1)), (3, (0, -1))] {
            let s = class_1_8(53, meta);
            assert!(s.half_steps(dx, dz), "meta {meta}");
            assert!(!s.half_steps(-dx, -dz), "meta {meta}");
            assert!(
                !class_1_8(53, meta | 4).half_steps(dx, dz),
                "meta {meta} top"
            );
        }
    }

    #[test]
    fn basic_1_8() {
        let air = class_1_8(0, 0);
        assert_eq!(air.flags & flag::SOLID, 0);
        assert!(air.has(flag::REPLACEABLE));
        let stone = class_1_8(1, 0);
        assert!(stone.has(flag::SOLID | flag::SUPPORT));
        assert!(stone.has(flag::DIGGABLE));
        assert_eq!(stone.top, 1.0);
        let slab = class_1_8(44, 0);
        assert_eq!(slab.top, 0.5);
        let top_slab = class_1_8(44, 8);
        assert_eq!(top_slab.bottom, 0.5);
        let soul = class_1_8(88, 0);
        assert_eq!(soul.top, 0.875);
        assert!(soul.has(flag::SLOW));
        let fence = class_1_8(85, 0);
        assert_eq!(fence.top, 1.5);
        let ladder = class_1_8(65, 2);
        assert!(ladder.has(flag::THIN | flag::CLIMB));
        assert_eq!(ladder.wall, 2);
        assert!(!ladder.blocks_between(0.0, 1.0));
        let water = class_1_8(9, 0);
        assert!(water.has(flag::WATER));
        let lava = class_1_8(11, 0);
        assert!(lava.has(flag::LAVA));
        assert!(class_1_8(30, 0).has(flag::AVOID)); // web
        assert!(class_1_8(81, 0).has(flag::AVOID_FLOOR)); // cactus
        assert!(class_1_8(12, 0).has(flag::FALLING)); // sand
        assert!(class_1_8(64, 0).has(flag::IRREGULAR)); // door
        assert!(!class_1_8(7, 0).has(flag::DIGGABLE)); // bedrock
    }

    #[test]
    fn basic_1_12() {
        let t = table(Version::V1_12);
        let c = |id: u32, meta: u32| t.classes[t.index(id << 4 | meta) as usize];
        assert_eq!(c(0, 0).flags & flag::SOLID, 0);
        assert!(c(1, 0).has(flag::SOLID | flag::SUPPORT | flag::DIGGABLE));
        assert_eq!(c(44, 0).top, 0.5);
        assert_eq!(c(44, 8).bottom, 0.5);
        assert_eq!(c(88, 0).top, 0.875);
        assert!(c(88, 0).has(flag::SLOW));
        assert_eq!(c(85, 0).top, 1.5);
        let ladder = c(65, 2);
        assert!(ladder.has(flag::THIN | flag::CLIMB));
        assert_eq!(ladder.wall, 2);
        assert!(c(9, 0).has(flag::WATER));
        assert!(c(11, 0).has(flag::LAVA));
        assert!(c(30, 0).has(flag::AVOID)); // web
        assert!(c(213, 0).has(flag::AVOID_FLOOR)); // magma
        assert!(c(165, 0).has(flag::BOUNCY)); // slime
        assert!(c(79, 0).has(flag::SLIPPERY)); // ice
        assert!(c(64, 0).has(flag::IRREGULAR)); // door
        assert!(c(252, 0).has(flag::FALLING)); // concrete powder
        assert!(!c(7, 0).has(flag::DIGGABLE)); // bedrock
    }

    #[test]
    fn basic_1_16_5() {
        use ghast_data::v1_16_5::Block;
        let t = table(Version::V1_16_5);
        let c = |b: Block| t.classes[t.index(u32::from(b.default_state().id())) as usize];
        assert!(c(Block::STONE).has(flag::SUPPORT));
        assert!(c(Block::WATER).has(flag::WATER));
        assert!(c(Block::LADDER).has(flag::CLIMB));
        assert!(c(Block::MAGMA_BLOCK).has(flag::AVOID_FLOOR));
        assert!(c(Block::COBWEB).has(flag::AVOID));
        assert!(c(Block::SOUL_SAND).has(flag::SLOW));
        assert!(c(Block::OAK_FENCE).top >= 1.5);
        assert_eq!(c(Block::AIR).flags & flag::SOLID, 0);
        assert!(t.classes.len() < u16::MAX as usize);
    }
}

#[cfg(all(test, feature = "v26_3"))]
mod tests_26_3 {
    use super::*;
    use ghast_data::v26_3::{BlockState, STATE_COUNT};

    fn class_of(s: BlockState) -> Class {
        let t = table(Version::V26_3);
        t.classes[t.index(u32::from(s.id())) as usize]
    }

    fn c(spec: &str) -> Class {
        class_of(BlockState::parse(spec).unwrap_or_else(|| panic!("{spec}")))
    }

    /// Everything but the dig hardness (wool and concrete are softer / harder than oak).
    fn shape(c: Class) -> (u32, f32, f32, f32, u8) {
        (c.flags, c.bottom, c.top, c.top_any, c.wall)
    }

    fn states() -> impl Iterator<Item = BlockState> {
        (0..STATE_COUNT).filter_map(|id| BlockState::from_id(id as u16))
    }

    /// The blocks new in 26.3 are classified like their existing analogues, state by state:
    /// poplar like oak, concrete and wool slabs / stairs like oak slabs / stairs.
    #[test]
    fn new_blocks_match_their_analogues() {
        let mut checked = 0;
        for s in states() {
            let name = s.block().name();
            let analogue = if let Some(rest) = name.strip_prefix("poplar_") {
                format!("oak_{rest}")
            } else if name.ends_with("_concrete_slab") || name.ends_with("_wool_slab") {
                "oak_slab".into()
            } else if name.ends_with("_concrete_stairs") || name.ends_with("_wool_stairs") {
                "oak_stairs".into()
            } else {
                continue;
            };
            let spec = s.to_string();
            let spec = spec.strip_prefix("minecraft:").unwrap_or(&spec);
            let spec = format!("{analogue}{}", &spec[name.len()..]);
            let a = BlockState::parse(&spec).unwrap_or_else(|| panic!("{s} -> {spec}"));
            let (cs, ca) = (class_of(s), class_of(a));
            // Leaves: poplar leaves fall like oak's; saplings: no collision either way.
            assert_eq!(shape(cs), shape(ca), "{s} vs {a}");
            assert_eq!(cs.has(flag::DIGGABLE), ca.has(flag::DIGGABLE), "{s} vs {a}");
            checked += 1;
        }
        assert!(checked > 1000, "only {checked} states checked");
        // The openables the planner clicks through.
        assert!(c("poplar_door[facing=east,half=lower,hinge=left,open=false]").has(flag::OPENABLE));
        assert!(c("poplar_fence_gate[facing=east,in_wall=false,open=false]").has(flag::OPENABLE));
        assert!(c("poplar_trapdoor[facing=north,half=bottom,open=false]").has(flag::OPENABLE));
        assert!(c("white_concrete_slab[type=bottom]").has(flag::SUPPORT));
    }

    /// No 26.3 state falls into the planner's fallback class, and every state 26.2 has is
    /// classified the same in 26.3 except the signs (no longer blocking motion, not solid
    /// either way) — printed for the record.
    #[test]
    fn nothing_unknown_and_old_states_unchanged() {
        for s in states() {
            assert_ne!(class_of(s), Class::UNKNOWN, "{s}");
        }
        #[cfg(feature = "v26_2")]
        {
            let t2 = table(Version::V26_2);
            let mut diffs = Vec::new();
            for id in 0..ghast_data::v26_2::STATE_COUNT {
                let Some(s2) = ghast_data::v26_2::BlockState::from_id(id as u16) else {
                    continue;
                };
                let s3 = BlockState::parse(&s2.to_string()).unwrap_or_else(|| panic!("{s2}"));
                let c2 = t2.classes[t2.index(u32::from(s2.id())) as usize];
                if c2 != class_of(s3) {
                    diffs.push(s2.to_string());
                }
            }
            eprintln!("26.2 -> 26.3 class differences: {}", diffs.len());
            for d in diffs.iter().take(20) {
                eprintln!("  {d}");
            }
            assert!(diffs.is_empty(), "{diffs:?}");
        }
    }

    /// The new non-full blocks: straw bed (0.25 high, no bounce), shelf mushroom (ledges),
    /// red shrub (no collision).
    #[test]
    fn straw_bed_shelf_mushroom_red_shrub() {
        for s in states() {
            let n = s.block().name();
            if matches!(n, "straw_bed" | "shelf_mushroom" | "red_shrub") {
                let k = class_of(s);
                eprintln!("{s}: {k:?}");
                assert!(!k.has(flag::BOUNCY), "{s}");
            }
        }
        let foot = c("straw_bed[facing=north,occupied=false,part=foot]");
        assert!(foot.has(flag::SUPPORT), "{foot:?}");
        assert!((foot.top - 0.25).abs() < 1e-6, "{foot:?}");
        assert!(c("red_shrub").has(flag::REPLACEABLE));
    }
}

#[cfg(all(test, feature = "v26_4"))]
mod tests_26_4 {
    use super::*;
    use ghast_data::v26_4::{BlockState, STATE_COUNT};

    fn class_of(s: BlockState) -> Class {
        let t = table(Version::V26_4);
        t.classes[t.index(u32::from(s.id())) as usize]
    }

    fn c(spec: &str) -> Class {
        class_of(BlockState::parse(spec).unwrap_or_else(|| panic!("{spec}")))
    }

    fn states() -> impl Iterator<Item = BlockState> {
        (0..STATE_COUNT).filter_map(|id| BlockState::from_id(id as u16))
    }

    /// No 26.4 state falls into the planner's fallback class, and every state 26.3 has is
    /// classified the same in 26.4 (the state ids shift, the classes do not).
    #[test]
    fn nothing_unknown_and_old_states_unchanged() {
        for s in states() {
            assert_ne!(class_of(s), Class::UNKNOWN, "{s}");
        }
        #[cfg(feature = "v26_3")]
        {
            let t3 = table(Version::V26_3);
            let mut diffs = Vec::new();
            let mut new = std::collections::BTreeSet::new();
            for id in 0..ghast_data::v26_3::STATE_COUNT {
                let Some(s3) = ghast_data::v26_3::BlockState::from_id(id as u16) else {
                    continue;
                };
                let s4 = BlockState::parse(&s3.to_string()).unwrap_or_else(|| panic!("{s3}"));
                let c3 = t3.classes[t3.index(u32::from(s3.id())) as usize];
                if c3 != class_of(s4) {
                    diffs.push(format!("{s3}: {c3:?} -> {:?}", class_of(s4)));
                }
            }
            for s in states() {
                if ghast_data::v26_3::BlockState::parse(&s.to_string()).is_none() {
                    new.insert(s.block().name());
                }
            }
            eprintln!("blocks new in 26.4: {new:?}");
            eprintln!("26.3 -> 26.4 class differences: {}", diffs.len());
            for d in diffs.iter().take(20) {
                eprintln!("  {d}");
            }
            assert!(diffs.is_empty(), "{diffs:?}");
        }
    }

    /// The new ice blocks: brittle ice is slippery and breaks under a player (never a floor),
    /// an icicle hurts like pointed dripstone, packed ice bricks are not slippery.
    #[test]
    fn new_ice_blocks() {
        let brittle = c("brittle_ice");
        assert!(brittle.has(flag::SLIPPERY), "{brittle:?}");
        assert!(brittle.has(flag::AVOID_FLOOR), "{brittle:?}");
        for s in states().filter(|s| s.block().name() == "icicle") {
            assert!(class_of(s).has(flag::AVOID_FLOOR | flag::AVOID), "{s}");
        }
        let bricks = c("packed_ice_bricks");
        assert!(bricks.has(flag::SUPPORT), "{bricks:?}");
        assert!(!bricks.has(flag::SLIPPERY), "{bricks:?}");
        assert!(c("packed_ice").has(flag::SLIPPERY));
        assert!(c("snow_bricks").has(flag::SUPPORT));
    }
}

#[cfg(all(test, feature = "v1_8", feature = "v26_4"))]
mod tests_items {
    use super::*;

    /// Item names, their blocks and which of them are plain cubes to build with.
    #[test]
    fn building_blocks_by_item() {
        for v in [Version::V1_8, Version::V26_4] {
            let cube = |name: &str| block_named(v, name).is_some_and(|raw| building_cube(v, raw));
            for name in ["cobblestone", "dirt", "netherrack", "stone", "gold_block"] {
                assert!(cube(name), "{v:?} {name}");
            }
            for name in [
                "sand",
                "gravel",
                "chest",
                "soul_sand",
                "ice",
                "slime",
                "slime_block",
                "oak_door",
                "oak_slab",
            ] {
                assert!(!cube(name), "{v:?} {name}");
            }
            assert!(block_named(v, "no_such_block").is_none());
        }
        // 1.8 item ids: 4 cobblestone, 5 planks; 26.4 by name.
        assert_eq!(item_name(Version::V1_8, 4), Some("cobblestone"));
        assert_eq!(item_name(Version::V1_8, 5), Some("planks"));
        assert!(
            block_named(Version::V1_8, "planks").is_some_and(|r| building_cube(Version::V1_8, r))
        );
        let dirt = ghast_data::v26_4::Item::from_name("dirt").unwrap().id();
        assert_eq!(item_name(Version::V26_4, dirt), Some("dirt"));
        assert!(
            block_named(Version::V26_4, "oak_planks")
                .is_some_and(|r| building_cube(Version::V26_4, r))
        );
        assert!(
            block_named(Version::V26_4, "cobbled_deepslate")
                .is_some_and(|r| building_cube(Version::V26_4, r))
        );
        assert_eq!(state_count(Version::V1_8), 4096);
    }
}

#[cfg(all(
    test,
    feature = "v1_8",
    feature = "v1_12_2",
    feature = "v1_16_5",
    feature = "v26_4"
))]
mod tests_replaceable {
    use super::*;

    fn class(v: Version, raw: u32) -> Class {
        let t = table(v);
        t.classes[t.index(raw) as usize]
    }

    /// Only what vanilla replaces: air, grass, dead bushes, one snow layer; not torches,
    /// flowers, crops, rails or signs (the server refuses a place into them).
    #[test]
    fn replaceable_follows_vanilla() {
        // 1.8.9 / 1.12.2 `id << 4 | meta`.
        for v in [Version::V1_8, Version::V1_12] {
            let r = |id: u32, meta: u32| class(v, id << 4 | meta).has(flag::REPLACEABLE);
            assert!(r(0, 0), "{v:?} air");
            assert!(r(31, 1), "{v:?} tall grass");
            assert!(r(32, 0), "{v:?} dead bush");
            // A snow layer: its box (even one layer's, of zero height) makes it no place to
            // put a block into for the planner.
            assert!(!r(78, 1), "{v:?} two snow layers");
            // (A torch's metas are 1-5: 0 reads as air.)
            assert!(!r(50, 5), "{v:?} torch");
            for (id, what) in [(38, "poppy"), (59, "wheat"), (66, "rail")] {
                assert!(!r(id, 0), "{v:?} {what}");
            }
            assert!(!r(63, 0), "{v:?} sign");
            assert!(!r(55, 0), "{v:?} redstone wire");
        }
        // 1.16.5 by name (default states).
        let r16 = |n: &str| {
            let s = ghast_data::v1_16_5::Block::from_name(n)
                .unwrap()
                .default_state();
            class(Version::V1_16_5, u32::from(s.id())).has(flag::REPLACEABLE)
        };
        for n in [
            "air",
            "cave_air",
            "grass",
            "fern",
            "dead_bush",
            "snow",
            "nether_sprouts",
        ] {
            assert!(r16(n), "1.16.5 {n}");
        }
        for n in [
            "torch",
            "poppy",
            "wheat",
            "rail",
            "oak_sign",
            "redstone_wire",
            "carrots",
        ] {
            assert!(!r16(n), "1.16.5 {n}");
        }
        // 26.4.
        let r26 = |s: &str| {
            let s = ghast_data::v26_4::BlockState::parse(s).unwrap();
            class(Version::V26_4, u32::from(s.id())).has(flag::REPLACEABLE)
        };
        for s in [
            "air",
            "short_grass",
            "tall_grass[half=upper]",
            "dead_bush",
            "snow[layers=1]",
            "leaf_litter",
            "hanging_roots",
        ] {
            assert!(r26(s), "26.4 {s}");
        }
        for s in [
            "snow[layers=2]",
            "torch",
            "poppy",
            "wheat",
            "rail",
            "oak_sign",
            "redstone_wire",
            "pink_petals",
            "oak_sapling",
        ] {
            assert!(!r26(s), "26.4 {s}");
        }
    }
}
