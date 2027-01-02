//! The mouse buttons in the world: digging, placing, using items and hitting or using
//! entities, as vanilla's key handling does it (`MinecraftClient.tick`: `doAttack`, `doUse`,
//! `handleBlockBreaking`; `ClientPlayerInteractionManager`: `attackBlock`,
//! `updateBlockBreakingProgress`, `cancelBlockBreaking`, `interactBlock`, `interactItem`,
//! `attackEntity`, `stopUsingItem`). The 1.8.9 rules were checked against recorded lab packet
//! traces; the modern dig timing and the 26.x packets against the oracle and vanilla captures.
//!
//! The hands run once per tick after the behaviour and before the movement step (vanilla's
//! key processing comes after the tick-start event and before the player's update), so their
//! packets precede this tick's movement packet and the server judges them with the previous
//! tick's pose.
//!
//! One state machine serves every version; the version's capability row picks the rules.
//! 1.8: the swing comes before the dig or attack, the right button uses the held stack only.
//! 1.9+ (1.12.2, 1.16.5, 26.x): the dig or attack comes before the swing, the attack strength
//! (cooldown) is tracked, the right button tries the main hand and then the off hand, and item
//! uses count their ticks and are released like vanilla's. Version-specific facts (block
//! hardness, tool groups, selection boxes, the held stack, destroy-progress formulas) come
//! from the [`BlockQuery`] answers and [`HeldItem`].
//!
//! **Entities are seen only with entity tracking**
//! ([`Interests::ENTITIES`](crate::Interests::ENTITIES) or
//! [`Interests::ENTITY_TRACKING`](crate::Interests::ENTITY_TRACKING)). Without it the crosshair is a block pick: a player or mob between the eyes and the
//! block neither stops the dig nor can be attacked or used, and nothing pushes the player.

use ghast_data::DigMaterial;
use ghast_protocol::BlockPos;

use crate::common::{DigStatus, Face, Outbound, Vec3};

/// Survival block reach (`ClientPlayerInteractionManager.getReachDistance`).
pub const REACH: f64 = 4.5;

/// What the hands need to know about one block state.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BlockQuery {
    /// The block is air (`Material.AIR`).
    pub air: bool,
    /// The block is water (eyes in it slow digging).
    pub water: bool,
    /// Version block id (1.8 `id`, 1.16 registry id).
    pub block: u16,
    /// Hardness; negative = unbreakable.
    pub hardness: f32,
    /// Tool group for the speed multiplier.
    pub dig_material: Option<DigMaterial>,
    /// Item ids that harvest the block (empty = any).
    pub harvest_tools: &'static [u16],
    /// Selection (ray) box relative to the block, `None` when rays pass through.
    pub selection: Option<[f64; 6]>,
    /// Stairs (1.8): vanilla's eight-pass half-cube ray test; the passes' block-local boxes
    /// (`None` = skipped pass). When set, `selection` is ignored for rays.
    pub stairs: Option<[Option<[f64; 6]>; 8]>,
    /// Right-clicking the block activates it (containers, doors, levers, …).
    pub activates: bool,
    /// The version's oracle-verified destroy progress (`ghast_data::<version>::dig`); `None`
    /// uses the generic formula over `hardness` / `dig_material` / `harvest_tools`.
    pub(crate) exact: Option<ExactDig>,
}

/// Which jar-derived destroy-progress function digs the block.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ExactDig {
    /// `ghast_data::v1_8::dig` (block id in [`BlockQuery::block`]).
    #[cfg(feature = "v1_8")]
    V1_8,
    /// `ghast_data::v1_12::dig`.
    #[cfg(feature = "v1_12_2")]
    V1_12,
    /// `ghast_data::v1_16_5::dig`.
    #[cfg(feature = "v1_16_5")]
    V1_16_5,
    /// `ghast_data::v26_1::dig` with the player's mining attributes.
    #[cfg(feature = "v26_1")]
    V26_1(ModernDig),
    /// `ghast_data::v26_2::dig` with the player's mining attributes.
    #[cfg(feature = "v26_2")]
    V26_2(ModernDig),
    /// `ghast_data::v26_3::dig` with the player's mining attributes.
    #[cfg(feature = "v26_3")]
    V26_3(ModernDig),
    /// `ghast_data::v26_4::dig` with the player's mining attributes.
    #[cfg(feature = "v26_4")]
    V26_4(ModernDig),
}

/// The player's mining attributes a 26.x block state's destroy progress reads (unused before
/// 26.x): `mining_efficiency`, `block_break_speed`, `submerged_mining_speed`, conduit power.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Mining {
    pub(crate) efficiency: f64,
    pub(crate) break_speed: f64,
    pub(crate) submerged: f64,
    pub(crate) conduit_power: Option<i32>,
}

/// The break speed of block states by raw id, taken from the client at one moment for use
/// away from it (a path search running over several ticks or on another thread): the
/// version's block facts, the player's mining attributes (26.x) and [`DigFactors`]. Cheap to
/// copy; equal snapshots answer alike. See `TickContext::dig_snapshot`.
#[derive(Clone, Copy)]
pub struct DigSnapshot {
    query: fn(u32, &Mining) -> Option<BlockQuery>,
    mining: Mining,
    factors: DigFactors,
}

impl DigSnapshot {
    /// A snapshot answering through `query` (the view's `state_query` as a plain function).
    pub(crate) fn new(
        query: fn(u32, &Mining) -> Option<BlockQuery>,
        mining: Mining,
        factors: DigFactors,
    ) -> Self {
        DigSnapshot {
            query,
            mining,
            factors,
        }
    }

    /// Break progress per tick of a block in the raw state `raw` dug with `held` (`None` = an
    /// empty hand; [`crate::TickContext::item_facts`] gives an item's facts), as
    /// `TickContext::dig_speed_of_state` answers it when the snapshot was taken: 0 for air
    /// and unbreakable blocks, `None` when `raw` is no state of the version.
    ///
    /// ```no_run
    /// # fn f(ctx: &ghast_client::TickContext<'_>, raw: u32) {
    /// let snap = ctx.dig_snapshot().expect("a world view that knows its states");
    /// // Later, without the context: ticks to break `raw` by hand.
    /// let speed = snap.speed(raw, None).unwrap_or(0.0);
    /// # let _ = speed;
    /// # }
    /// ```
    #[must_use]
    pub fn speed(&self, raw: u32, held: Option<&HeldItem>) -> Option<f32> {
        let b = (self.query)(raw, &self.mining)?;
        if b.air {
            return Some(0.0);
        }
        Some(relative_hardness(&b, held, self.factors))
    }

    /// The factors the speeds are for.
    #[must_use]
    pub fn factors(&self) -> DigFactors {
        self.factors
    }
}

impl PartialEq for DigSnapshot {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.query, other.query)
            && self.mining == other.mining
            && self.factors == other.factors
    }
}

impl std::fmt::Debug for DigSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DigSnapshot")
            .field("mining", &self.mining)
            .field("factors", &self.factors)
            .finish_non_exhaustive()
    }
}

/// The facts of the modern destroy-progress formula (attributes replace enchantment levels).
#[cfg(ghast_modern)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ModernDig {
    /// Block state id.
    pub(crate) state: u16,
    /// `minecraft:mining_efficiency`.
    pub(crate) mining_efficiency: f64,
    /// `minecraft:block_break_speed`.
    pub(crate) block_break_speed: f64,
    /// `minecraft:submerged_mining_speed`.
    pub(crate) submerged_mining_speed: f64,
    /// Conduit power amplifier.
    pub(crate) conduit_power: Option<i32>,
}

/// 1.9+ `getAttackCooldownProgress(0.5F)` after `ticks` ticks since the last swing:
/// `clamp((ticks + 0.5) / (float)(1 / attack_speed * 20), 0, 1)`.
pub(crate) fn attack_strength_at(ticks: u32, attack_speed: f64) -> f32 {
    let period = (1.0 / attack_speed * 20.0) as f32;
    ((ticks as f32 + 0.5) / period).clamp(0.0, 1.0)
}

/// The same with an offset of 0 (`getAttackCooldownProgress(0.0F)`): what the HUD draws.
pub(crate) fn attack_charge_at(ticks: u32, attack_speed: f64) -> f32 {
    let period = (1.0 / attack_speed * 20.0) as f32;
    let charge = ticks as f32 / period;
    // (0 / 0 with an attack speed without end)
    if charge.is_nan() {
        0.0
    } else {
        charge.clamp(0.0, 1.0)
    }
}

/// 26.x `Player.cannotAttackWithItem`: the attack strength ticker `ticks` over the attack
/// strength delay is below the stack's `minimum_attack_charge` (`charge`; 0: none).
#[cfg_attr(not(ghast_modern), allow(dead_code))]
pub(crate) fn charge_missing(ticks: u32, attack_speed: f64, charge: f32) -> bool {
    let delay = (1.0 / attack_speed * 20.0) as f32;
    charge > 0.0 && (ticks as f32 / delay) < charge
}

/// The held stack as far as digging and using need it.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct HeldItem {
    /// Item id.
    pub id: u16,
    /// Stack size.
    pub count: u8,
    /// Efficiency enchantment level.
    pub efficiency: u8,
    /// The item places a block (`BlockItem`).
    pub places_block: bool,
    /// The item is used by holding right click (food, potion, bow, sword, milk).
    pub usable: bool,
    /// The item is food (eaten only below a full food bar).
    pub food: bool,
    /// Food that can be eaten at any food level (golden apple).
    pub always_edible: bool,
    /// Tool speed multiplier per dig group, filled by the version (`tool_multiplier`).
    pub tool_speed: Option<fn(DigMaterial, u16) -> f32>,
    /// 1.20.5+: the item id for the exact destroy progress (`ghast_data::v26_1`).
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pub(crate) modern_item: Option<u16>,
    /// 26.x: the stack's own `tool` component, by its place in the version's table
    /// (`sim/modern/tool.rs`); it replaces the item's.
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    pub(crate) own_tool: Option<std::num::NonZeroU16>,
    /// Using the item succeeds on the client and swings the arm (26.1: a firework rocket while
    /// gliding, `FireworkRocketItem.use`).
    pub(crate) swing_on_use: bool,
    /// Using the item puts it on (`ArmorItem.use` and the like: the inventory's
    /// `use_equips`); filled by the engine only for its key handling.
    pub(crate) equips: bool,
    /// That equip swings the arm (1.16.5 / 26.x SUCCESS; 1.8 / 1.12.2 do not).
    pub(crate) equip_swings: bool,
    /// The item breaks no block in creative (1.8 / 1.12 `breakBlock`, 1.16.5 `canMine`:
    /// swords, the trident); the dig packets still go out.
    pub(crate) creative_keeps_blocks: bool,
    /// 1.12: the item's use answers SUCCESS without holding (thrown items, the fishing rod):
    /// the click ends with it (no off hand), without a swing.
    pub(crate) use_succeeds: bool,
}

impl BlockQuery {
    /// A solid, instantly breakable block with no tool group, no ray box and no activation;
    /// set the rest with the `with_*` methods.
    #[must_use]
    pub const fn new(block: u16) -> Self {
        BlockQuery {
            exact: None,
            air: false,
            water: false,
            block,
            hardness: 0.0,
            dig_material: None,
            harvest_tools: &[],
            selection: None,
            stairs: None,
            activates: false,
        }
    }

    /// Air (id 0, no ray box).
    pub const AIR: BlockQuery = BlockQuery::new(0).with_air(true);

    /// The block is air.
    #[must_use]
    pub const fn with_air(mut self, on: bool) -> Self {
        self.air = on;
        self
    }

    /// The block is water.
    #[must_use]
    pub const fn with_water(mut self, on: bool) -> Self {
        self.water = on;
        self
    }

    /// Hardness (negative: unbreakable).
    #[must_use]
    pub const fn with_hardness(mut self, hardness: f32) -> Self {
        self.hardness = hardness;
        self
    }

    /// Tool group.
    #[must_use]
    pub const fn with_dig_material(mut self, m: Option<DigMaterial>) -> Self {
        self.dig_material = m;
        self
    }

    /// Item ids that harvest the block (empty: any).
    #[must_use]
    pub const fn with_harvest_tools(mut self, tools: &'static [u16]) -> Self {
        self.harvest_tools = tools;
        self
    }

    /// Selection (ray) box relative to the block.
    #[must_use]
    pub const fn with_selection(mut self, b: Option<[f64; 6]>) -> Self {
        self.selection = b;
        self
    }

    /// 1.8 stairs ray passes.
    #[must_use]
    pub const fn with_stairs(mut self, passes: Option<[Option<[f64; 6]>; 8]>) -> Self {
        self.stairs = passes;
        self
    }

    /// Right-clicking activates it.
    #[must_use]
    pub const fn with_activates(mut self, on: bool) -> Self {
        self.activates = on;
        self
    }
}

impl HeldItem {
    /// One item of `id` with nothing else known; set the rest with the `with_*` methods.
    #[must_use]
    pub const fn new(id: u16) -> Self {
        HeldItem {
            modern_item: None,
            own_tool: None,
            swing_on_use: false,
            equips: false,
            equip_swings: false,
            creative_keeps_blocks: false,
            use_succeeds: false,
            id,
            count: 1,
            efficiency: 0,
            places_block: false,
            usable: false,
            food: false,
            always_edible: false,
            tool_speed: None,
        }
    }

    /// Stack size.
    #[must_use]
    pub const fn with_count(mut self, count: u8) -> Self {
        self.count = count;
        self
    }

    /// Efficiency level.
    #[must_use]
    pub const fn with_efficiency(mut self, level: u8) -> Self {
        self.efficiency = level;
        self
    }

    /// The item places a block.
    #[must_use]
    pub const fn with_places_block(mut self, on: bool) -> Self {
        self.places_block = on;
        self
    }

    /// The item is used by holding right click.
    #[must_use]
    pub const fn with_usable(mut self, on: bool) -> Self {
        self.usable = on;
        self
    }

    /// Food (and whether it can be eaten at a full food bar).
    #[must_use]
    pub const fn with_food(mut self, food: bool, always_edible: bool) -> Self {
        self.food = food;
        self.always_edible = always_edible;
        self
    }

    /// Tool speed per dig group.
    #[must_use]
    pub const fn with_tool_speed(mut self, f: Option<fn(DigMaterial, u16) -> f32>) -> Self {
        self.tool_speed = f;
        self
    }
}

impl DigFactors {
    /// On ground.
    #[must_use]
    pub const fn with_on_ground(mut self, on: bool) -> Self {
        self.on_ground = on;
        self
    }

    /// Eyes in water.
    #[must_use]
    pub const fn with_in_water(mut self, on: bool) -> Self {
        self.in_water = on;
        self
    }

    /// Aqua affinity on the helmet.
    #[must_use]
    pub const fn with_aqua_affinity(mut self, on: bool) -> Self {
        self.aqua_affinity = on;
        self
    }

    /// Haste level (amplifier + 1), 0 = none.
    #[must_use]
    pub const fn with_haste(mut self, level: u8) -> Self {
        self.haste = level;
        self
    }

    /// Mining fatigue level (amplifier + 1), 0 = none.
    #[must_use]
    pub const fn with_fatigue(mut self, level: u8) -> Self {
        self.fatigue = level;
        self
    }
}

/// Mining speed modifiers of the player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct DigFactors {
    /// On ground.
    pub on_ground: bool,
    /// Eyes in water.
    pub in_water: bool,
    /// Aqua affinity on the helmet.
    pub aqua_affinity: bool,
    /// Haste level (amplifier + 1), 0 = none.
    pub haste: u8,
    /// Mining fatigue level (amplifier + 1), 0 = none.
    pub fatigue: u8,
}

/// The version's destroy progress per tick (oracle-verified functions of `ghast-data`).
fn exact_progress(b: &BlockQuery, e: ExactDig, held: Option<&HeldItem>, f: DigFactors) -> f32 {
    let item = held.map(|h| h.id);
    let efficiency = held.map_or(0, |h| h.efficiency);
    let amp = |level: u8| (level > 0).then(|| i32::from(level) - 1);
    let _ = (item, efficiency, &amp, b);
    match e {
        #[cfg(feature = "v1_8")]
        ExactDig::V1_8 => ghast_data::v1_8::dig::destroy_progress(
            item,
            b.block,
            &ghast_data::v1_8::dig::DigConditions {
                efficiency,
                haste: amp(f.haste),
                mining_fatigue: amp(f.fatigue),
                eye_in_water: f.in_water,
                aqua_affinity: f.aqua_affinity,
                on_ground: f.on_ground,
            },
        ),
        #[cfg(feature = "v1_12_2")]
        ExactDig::V1_12 => ghast_data::v1_12::dig::destroy_progress(
            item,
            b.block,
            &ghast_data::v1_12::dig::DigConditions {
                efficiency,
                haste: amp(f.haste),
                mining_fatigue: amp(f.fatigue),
                eye_in_water: f.in_water,
                aqua_affinity: f.aqua_affinity,
                on_ground: f.on_ground,
            },
        ),
        #[cfg(feature = "v1_16_5")]
        ExactDig::V1_16_5 => ghast_data::v1_16_5::dig::destroy_progress(
            item,
            b.block,
            &ghast_data::v1_16_5::dig::DigConditions {
                efficiency,
                haste: amp(f.haste),
                conduit_power: None,
                mining_fatigue: amp(f.fatigue),
                eye_in_water: f.in_water,
                aqua_affinity: f.aqua_affinity,
                on_ground: f.on_ground,
            },
        ),
        #[cfg(feature = "v26_1")]
        ExactDig::V26_1(m) => crate::sim::v26_1::dig_progress(&m, held, f),
        #[cfg(feature = "v26_2")]
        ExactDig::V26_2(m) => crate::sim::v26_2::dig_progress(&m, held, f),
        #[cfg(feature = "v26_3")]
        ExactDig::V26_3(m) => crate::sim::v26_3::dig_progress(&m, held, f),
        #[cfg(feature = "v26_4")]
        ExactDig::V26_4(m) => crate::sim::v26_4::dig_progress(&m, held, f),
    }
}

/// `Block.calcBlockBreakingData` (float maths): break progress per tick.
#[must_use]
pub fn relative_hardness(b: &BlockQuery, held: Option<&HeldItem>, f: DigFactors) -> f32 {
    if let Some(e) = b.exact {
        return exact_progress(b, e, held, f);
    }
    let h = b.hardness;
    if h < 0.0 {
        return 0.0;
    }
    let can_harvest =
        b.harvest_tools.is_empty() || held.is_some_and(|i| b.harvest_tools.contains(&i.id));
    // PlayerEntity.getMiningSpeed
    let mut speed = match (held, b.dig_material) {
        (Some(i), Some(m)) => i.tool_speed.map_or(1.0, |t| t(m, i.id)),
        _ => 1.0,
    };
    if speed > 1.0
        && let Some(i) = held
        && i.efficiency > 0
    {
        let e = f32::from(i.efficiency);
        speed += e * e + 1.0;
    }
    if f.haste > 0 {
        speed *= 1.0 + f32::from(f.haste) * 0.2;
    }
    if f.fatigue > 0 {
        speed *= match f.fatigue {
            1 => 0.3,
            2 => 0.09,
            3 => 0.0027,
            _ => 8.1e-4,
        };
    }
    if f.in_water && !f.aqua_affinity {
        speed /= 5.0;
    }
    if !f.on_ground {
        speed /= 5.0;
    }
    if can_harvest {
        speed / h / 30.0
    } else {
        speed / h / 100.0
    }
}

/// The hunger points eating `stack` restores in `version` (its nutrition): the version's food
/// table by item id on 1.8.9 – 1.16.5, the stack's `food` component (its patch over the item's
/// defaults) on 26.x. The same number the client adds to its food level when its own use of
/// the stack finishes. `None` for anything that is not food, and for a version this build
/// does not include. [`crate::TickContext::food_points`] answers for the session's version.
///
/// ```
/// use ghast_client::GameVersion;
/// use ghast_client::inventory::Stack;
/// # #[cfg(feature = "v1_8")]
/// assert_eq!(ghast_client::hands::food_points(GameVersion::V1_8_9, &Stack::new(297, 1, 0)), Some(5)); // bread
/// # #[cfg(feature = "v1_8")]
/// assert_eq!(ghast_client::hands::food_points(GameVersion::V1_8_9, &Stack::new(1, 1, 0)), None); // stone
/// ```
#[must_use]
pub fn food_points(version: crate::GameVersion, stack: &ghast_inventory::Stack) -> Option<i32> {
    crate::sim::food_points_of(version.caps().data, stack)
}

/// `Entity.getRotationVector(pitch, yaw)` with vanilla's float sine table.
#[must_use]
pub fn look_vector(yaw: f32, pitch: f32) -> Vec3 {
    use ghast_physics::math::{cos, sin};
    const RAD: f32 = 0.017_453_292;
    let f = cos(-yaw * RAD - std::f32::consts::PI);
    let f1 = sin(-yaw * RAD - std::f32::consts::PI);
    let f2 = -cos(-pitch * RAD);
    let f3 = sin(-pitch * RAD);
    Vec3::new(f64::from(f1 * f2), f64::from(f3), f64::from(f * f2))
}

/// A block the crosshair is on.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct BlockHit {
    /// The block.
    pub pos: BlockPos,
    /// The face hit.
    pub face: Face,
    /// The point hit (absolute).
    pub hit: Vec3,
    /// Distance from the eyes.
    pub distance: f64,
    /// The ray started inside the block's outline (1.14+ `BlockHitResult.isInsideBlock`: the
    /// hit is the ray's first test point, `0.001` of the reach ahead); always `false` before
    /// 1.14.
    pub inside: bool,
}

/// Floor of a coordinate as vanilla's `MathHelper.floor`.
fn floor(v: f64) -> i32 {
    let i = v as i32;
    if v < f64::from(i) {
        i.wrapping_sub(1)
    } else {
        i
    }
}

/// `Vec3d.lerpForX` and friends: the point on the segment `a → b` whose `axis`
/// coordinate is `v`, if it lies within the segment.
fn intermediate(a: Vec3, b: Vec3, axis: usize, v: f64) -> Option<Vec3> {
    let d = [b.x - a.x, b.y - a.y, b.z - a.z];
    let o = [a.x, a.y, a.z];
    if d[axis] * d[axis] < 1.0e-7 {
        return None;
    }
    let t = (v - o[axis]) / d[axis];
    (0.0..=1.0)
        .contains(&t)
        .then(|| Vec3::new(a.x + d[0] * t, a.y + d[1] * t, a.z + d[2] * t))
}

fn sq_dist(a: Vec3, b: Vec3) -> f64 {
    let (x, y, z) = (b.x - a.x, b.y - a.y, b.z - a.z);
    x * x + y * y + z * z
}

/// `Block.rayTrace`: the segment against the block's ray bounds, in
/// block-local coordinates; the nearest of the six plane hits (ties go to the earlier plane:
/// west, east, down, up, north, south).
fn block_ray(pos: BlockPos, b: &[f64; 6], start: Vec3, end: Vec3) -> Option<(Vec3, Face)> {
    let off = Vec3::new(f64::from(pos.x), f64::from(pos.y), f64::from(pos.z));
    let s = Vec3::new(start.x - off.x, start.y - off.y, start.z - off.z);
    let e = Vec3::new(end.x - off.x, end.y - off.y, end.z - off.z);
    let in_yz = |v: &Vec3| v.y >= b[1] && v.y <= b[4] && v.z >= b[2] && v.z <= b[5];
    let in_xz = |v: &Vec3| v.x >= b[0] && v.x <= b[3] && v.z >= b[2] && v.z <= b[5];
    let in_xy = |v: &Vec3| v.x >= b[0] && v.x <= b[3] && v.y >= b[1] && v.y <= b[4];
    let candidates = [
        (intermediate(s, e, 0, b[0]).filter(in_yz), Face::West),
        (intermediate(s, e, 0, b[3]).filter(in_yz), Face::East),
        (intermediate(s, e, 1, b[1]).filter(in_xz), Face::Down),
        (intermediate(s, e, 1, b[4]).filter(in_xz), Face::Up),
        (intermediate(s, e, 2, b[2]).filter(in_xy), Face::North),
        (intermediate(s, e, 2, b[5]).filter(in_xy), Face::South),
    ];
    let mut best: Option<(Vec3, Face)> = None;
    for (v, face) in candidates {
        if let Some(v) = v
            && best.is_none_or(|(bv, _)| sq_dist(s, v) < sq_dist(s, bv))
        {
            best = Some((v, face));
        }
    }
    best.map(|(v, f)| (Vec3::new(v.x + off.x, v.y + off.y, v.z + off.z), f))
}

/// What a ray found.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum RayResult {
    /// A block's ray bounds.
    Block(BlockHit),
    /// Nothing; the last block the ray passed that rays go through (vanilla's "miss" result
    /// of the crosshair pick).
    Miss {
        /// That block.
        pos: BlockPos,
        /// The face the ray entered it through.
        face: Face,
        /// The entry point.
        hit: Vec3,
    },
    /// Nothing at all.
    None,
}

/// 1.8 `World.rayTrace(start, end, false, false, return_last)`: walks the blocks from `start`
/// to `end` exactly like vanilla (at most 200 steps; −1e−4 for a −0 plane fraction) and tests
/// each block whose rays collide (`BlockQuery::selection`). Unloaded blocks read as air like
/// the vanilla client's empty chunks.
pub fn ray_trace(
    blocks: &dyn Fn(i32, i32, i32) -> Option<BlockQuery>,
    start: Vec3,
    end: Vec3,
    return_last: bool,
) -> RayResult {
    let nan = |v: Vec3| v.x.is_nan() || v.y.is_nan() || v.z.is_nan();
    if nan(start) || nan(end) {
        return RayResult::None;
    }
    let dist = |hit: Vec3, eyes: Vec3| sq_dist(eyes, hit).sqrt();
    let eyes = start;
    let (ex, ey, ez) = (floor(end.x), floor(end.y), floor(end.z));
    let (mut x, mut y, mut z) = (floor(start.x), floor(start.y), floor(start.z));
    let test = |p: BlockPos, s: Vec3| -> Option<BlockHit> {
        let b = blocks(p.x, p.y, p.z)?;
        let found = if let Some(passes) = &b.stairs {
            // StairsBlock.rayTrace: the pass hit farthest from the ray's end wins (strictly;
            // ties keep the earlier pass).
            let mut best: Option<(Vec3, Face)> = None;
            let mut best_d = 0.0;
            for bounds in passes.iter().flatten() {
                if let Some((hit, face)) = block_ray(p, bounds, s, end) {
                    let d = sq_dist(hit, end);
                    if d > best_d {
                        best = Some((hit, face));
                        best_d = d;
                    }
                }
            }
            best
        } else {
            block_ray(p, &b.selection?, s, end)
        };
        found.map(|(hit, face)| BlockHit {
            pos: p,
            face,
            hit,
            distance: dist(hit, eyes),
            inside: false,
        })
    };
    let first = BlockPos::new(x, y, z);
    if let Some(h) = test(first, start) {
        return RayResult::Block(h);
    }
    let mut last = RayResult::None;
    let mut cur = start;
    let mut steps = 200;
    while steps >= 0 {
        steps -= 1;
        if nan(cur) {
            return RayResult::None;
        }
        if x == ex && y == ey && z == ez {
            break;
        }
        let plane = |e: i32, c: i32| {
            if e > c {
                Some(f64::from(c) + 1.0)
            } else if e < c {
                Some(f64::from(c))
            } else {
                None
            }
        };
        let (px, py, pz) = (plane(ex, x), plane(ey, y), plane(ez, z));
        let (dx, dy, dz) = (end.x - cur.x, end.y - cur.y, end.z - cur.z);
        let frac = |p: Option<f64>, o: f64, d: f64| {
            let t = p.map_or(999.0, |p| (p - o) / d);
            // Vanilla's `t == -0.0` also matches +0.0: any zero fraction becomes -1e-4.
            if t == 0.0 { -1.0e-4 } else { t }
        };
        let (tx, ty, tz) = (
            frac(px, cur.x, dx),
            frac(py, cur.y, dy),
            frac(pz, cur.z, dz),
        );
        let face;
        if tx < ty && tx < tz {
            face = if ex > x { Face::West } else { Face::East };
            cur = Vec3::new(px.unwrap_or(999.0), cur.y + dy * tx, cur.z + dz * tx);
        } else if ty < tz {
            face = if ey > y { Face::Down } else { Face::Up };
            cur = Vec3::new(cur.x + dx * ty, py.unwrap_or(999.0), cur.z + dz * ty);
        } else {
            face = if ez > z { Face::North } else { Face::South };
            cur = Vec3::new(cur.x + dx * tz, cur.y + dy * tz, pz.unwrap_or(999.0));
        }
        x = floor(cur.x) - i32::from(face == Face::East);
        y = floor(cur.y) - i32::from(face == Face::Up);
        z = floor(cur.z) - i32::from(face == Face::South);
        let p = BlockPos::new(x, y, z);
        match blocks(x, y, z).filter(|b| b.selection.is_some() || b.stairs.is_some()) {
            Some(_) => {
                if let Some(h) = test(p, cur) {
                    return RayResult::Block(h);
                }
            }
            None => {
                last = RayResult::Miss {
                    pos: p,
                    face,
                    hit: cur,
                }
            }
        }
    }
    if return_last { last } else { RayResult::None }
}

/// The crosshair block: `Entity.rayTrace(reach)` from `eyes` along `look`.
#[must_use]
pub fn pick(
    blocks: &dyn Fn(i32, i32, i32) -> Option<BlockQuery>,
    eyes: Vec3,
    look: Vec3,
    reach: f64,
) -> Option<BlockHit> {
    let end = Vec3::new(
        eyes.x + look.x * reach,
        eyes.y + look.y * reach,
        eyes.z + look.z * reach,
    );
    match ray_trace(blocks, eyes, end, true) {
        RayResult::Block(h) => Some(h),
        _ => None,
    }
}

/// An entity the crosshair is on.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct EntityHit {
    /// The entity id.
    pub id: i32,
    /// The point hit (absolute; the eyes when they are inside the box).
    pub hit: Vec3,
    /// The entity's position (for interact-at offsets).
    pub entity_pos: Vec3,
    /// Distance from the eyes.
    pub distance: f64,
    /// What the entity's client-side interact returns for the main and the off hand
    /// (whether the item use follows) and what it does to that hand's stack.
    pub(crate) interact: [(Interact, InteractEffect); 2],
}

/// What a handled (or fallen-through) entity click does to the hand's stack on the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
// Built by the 1.8 / 1.12 / 1.16.5 tables only (Damage by 1.8 / 1.12).
#[cfg_attr(not(any(feature = "v1_8", feature = "v1_12_2")), allow(dead_code))]
pub(crate) enum InteractEffect {
    /// Nothing.
    #[default]
    None,
    /// One item less (a lead, a saddle, a dye, a breeding food, a bone).
    Take,
    /// One point of damage (shears on a sheep).
    Damage,
    /// No stack change; the player's look snaps to the clicked entity's yaw and pitch (1.8 /
    /// 1.12 horses: `putPlayerOnBack` on the client, before the tick's movement packet).
    #[cfg_attr(not(any(feature = "v1_8", feature = "v1_12_2")), allow(dead_code))]
    Mount,
    /// The last item becomes a milk bucket (a bucket on a cow); a stack of more loses one.
    IntoMilk,
    /// 26.x: the last item becomes this item (raw id: a filled bucket, a stew); a stack of more
    /// loses one.
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    Into(u16),
    /// 26.x: the empty hand takes the entity's own item (an allay hands over what it holds,
    /// `Allay.mobInteract`): raw item id and count, without its components (the server's slot
    /// update follows). Narrow fields keep the effect at 4 bytes: it sits twice in every
    /// [`EntityHit`], which the plain tick copies.
    #[cfg_attr(not(ghast_modern), allow(dead_code))]
    Receive {
        /// Raw item id.
        item: u16,
        /// Count (the entity's equipment count, at most 255: over every stack size).
        count: u8,
    },
}

/// The client-side result of a right click on an entity (1.8 `doUse`): which interact
/// packets go out and whether the held item's use follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Interact {
    /// Neither `interactAt` nor `interact` handled it: both packets, then the item's use.
    #[default]
    NotHandled,
    /// `interactAt` handled it (an armor stand): that packet only.
    AtHandled,
    /// `interact` handled it (boats, most minecarts, item frames, leash knots): both
    /// packets, no item use.
    Handled,
    /// 1.16 `interact` answered SUCCESS: both packets and the hand swings, no item use.
    #[cfg_attr(not(feature = "v1_16_5"), allow(dead_code))]
    HandledSwing,
}

/// `Box.method_585` (unnamed in Legacy Yarn): the nearest plane hit of the segment `a → b` on the
/// box (`x` planes, then `y`, then `z`; ties keep the earlier one).
fn box_intercept(b: &[f64; 6], a: Vec3, e: Vec3) -> Option<Vec3> {
    let in_yz = |v: &Vec3| v.y >= b[1] && v.y <= b[4] && v.z >= b[2] && v.z <= b[5];
    let in_xz = |v: &Vec3| v.x >= b[0] && v.x <= b[3] && v.z >= b[2] && v.z <= b[5];
    let in_xy = |v: &Vec3| v.x >= b[0] && v.x <= b[3] && v.y >= b[1] && v.y <= b[4];
    let cands = [
        intermediate(a, e, 0, b[0]).filter(in_yz),
        intermediate(a, e, 0, b[3]).filter(in_yz),
        intermediate(a, e, 1, b[1]).filter(in_xz),
        intermediate(a, e, 1, b[4]).filter(in_xz),
        intermediate(a, e, 2, b[2]).filter(in_xy),
        intermediate(a, e, 2, b[5]).filter(in_xy),
    ];
    let mut best: Option<Vec3> = None;
    for v in cands.into_iter().flatten() {
        if best.is_none_or(|bv| sq_dist(a, v) < sq_dist(a, bv)) {
            best = Some(v);
        }
    }
    best
}

/// Whether the ray from `eyes` along `look` (unit) meets the full cube at `pos` within
/// `reach`, or starts inside it.
#[must_use]
pub(crate) fn ray_hits_cube(eyes: Vec3, look: Vec3, pos: BlockPos, reach: f64) -> bool {
    let (x, y, z) = (f64::from(pos.x), f64::from(pos.y), f64::from(pos.z));
    let b = [x, y, z, x + 1.0, y + 1.0, z + 1.0];
    let inside = eyes.x >= b[0]
        && eyes.x <= b[3]
        && eyes.y >= b[1]
        && eyes.y <= b[4]
        && eyes.z >= b[2]
        && eyes.z <= b[5];
    let end = Vec3::new(
        eyes.x + look.x * reach,
        eyes.y + look.y * reach,
        eyes.z + look.z * reach,
    );
    inside || box_intercept(&b, eyes, end).is_some()
}

/// Mouse buttons held in the world (kept until changed; released by a join or respawn).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Buttons {
    /// Left: mine / attack.
    pub left: bool,
    /// Right: use / place.
    pub right: bool,
}

/// A mouse button ([`crate::TickContext::press_preview`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Button {
    /// Left: attack / mine.
    Left,
    /// Right: interact / use / place.
    Right,
}

/// What a press of a button would act on in this tick's key handling
/// ([`crate::TickContext::press_preview`]).
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum PressOutcome {
    /// The entity under the crosshair: left attacks it; right sends `use_entity` interact-at
    /// and interact for it (anticheats check their reach and hitbox like an attack), then
    /// uses the held item as vanilla does for an entity that does not handle the click.
    Entity(EntityHit),
    /// The block under the crosshair: left starts digging it; right clicks it (activates it,
    /// or the held item goes on it; an item use may still follow).
    Block(BlockHit),
    /// Right only: no entity and no block in reach, the held item is used (1.9+: the main
    /// hand's, else the off hand's).
    Item,
    /// Nothing is acted on: left misses (the miss delay), right has no item to use (or the
    /// player is a spectator, who uses no items).
    Nothing,
}

/// What the hands need from the client each tick.
pub(crate) struct HandsIo<'a> {
    /// Block lookup (version-specific facts).
    pub blocks: &'a dyn Fn(i32, i32, i32) -> Option<BlockQuery>,
    /// The crosshair now.
    pub target: Option<BlockHit>,
    /// The held stack's dig / use facts.
    pub held: Option<HeldItem>,
    /// The held stack itself (sent with 1.8 placement packets).
    pub held_stack: Option<ghast_inventory::Stack>,
    /// The inventory's version (stack identity for block breaking, `breakBlock`'s position).
    pub inv_version: ghast_inventory::Version,
    /// Food level (food is only eaten below 20 unless always edible); -1: no food can be
    /// eaten (1.8 / 1.12 `canConsume` while invulnerable).
    pub food: i32,
    /// The off-hand stack's facts (1.9+).
    pub off_held: Option<HeldItem>,
    /// The off-hand stack itself.
    pub off_stack: Option<ghast_inventory::Stack>,
    /// Mining speed modifiers.
    pub factors: DigFactors,
    /// Sneaking (skips block activation when holding an item).
    pub sneaking: bool,
    /// The entity the crosshair is on (it wins over `target` when set).
    pub entity: Option<EntityHit>,
    /// Packets out (in order).
    pub out: &'a mut Vec<Outbound>,
    /// Blocks to predict as air (broken on the client).
    pub broken: &'a mut Vec<BlockPos>,
    /// The held stack's count went down by one (a block was placed).
    pub placed: &'a mut bool,
    /// Spectator mode: items are never used (vanilla's `useItem` passes without a packet), a
    /// right click on a block sends the block packet and ends the click there.
    pub spectator: bool,
    /// The version's capability row, read only on the paths that need a flag (filling
    /// per-tick bools from it costs the plain tick): 1.9+ rules (`combat_1_9`: swing after
    /// the click, both hands tried on right click), the spectator block click's swing
    /// (`spectator_block_click_swings`: 1.8 – 1.16 swing, 26.x answers CONSUME), 26.3's
    /// `punch` in place of the attack / dig swing and no use swing on the wire
    /// (`sends_punch`), its `CHANGE_DESTROY_DIRECTION` (`dig_change_direction`) and the
    /// 5-tick dig delay after a creative attack (`creative_attack_dig_delay`).
    pub caps: &'static crate::version::Capabilities,
    /// 1.12.2+: the hands paddle a boat ([`crate::sim::Sim::hands_busy`]): presses neither attack
    /// nor use anything (a held left button still digs).
    pub busy: bool,
    /// Creative mode: a missed attack sets no miss delay (`hasLimitedAttackSpeed` /
    /// `hasMissTime` is false).
    pub creative: bool,
    /// Creative digging: a start packet breaks the block at once, repeated every 5 ticks
    /// ([`crate::version::Capabilities::creative_instant_dig`]).
    pub creative_dig: bool,
    /// 1.8.9 / 1.12.2: the client writes no `block_place` for this click with this block item
    /// ([`crate::sim::Sim::place_suppressed`]).
    pub place_blocked: &'a dyn Fn(BlockPos, Face, u16) -> bool,
    /// Whether the client may dig the block, asked only for a dig, and for the entity of a right
    /// click on 26.x ([`DigCheck`]).
    pub may_dig: &'a dyn Fn(BlockPos, DigCheck) -> bool,
    /// The version's oracle-proven rules for a right click on a block (pos, face, the
    /// cursor as sent) and for a hand's item use in the air (1.9+).
    pub rules: &'a dyn RightRules,
}

/// The two checks of a dig, which vanilla does not always ask together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DigCheck {
    /// The game mode and the held stack let the player break the block (`blockActionRestricted`
    /// is false): not a spectator, in adventure mode a stack whose `CanDestroy` / `can_break`
    /// names the block.
    Break,
    /// The block is inside the world border.
    Border,
}

/// The version's oracle-proven rules of a right click, as the hands ask for them.
pub(crate) trait RightRules {
    /// A hand's click on a block (pos, face, the cursor as sent, the hit's `double` height over
    /// `pos`, the off hand?); `None` answers keep the hands' own logic.
    fn place(
        &self,
        pos: BlockPos,
        face: Face,
        cursor: [f32; 3],
        hit_y: f64,
        off_hand: bool,
    ) -> crate::sim::predict::PlaceRules;
    /// A hand's item use in the air (the off hand?), asked after its `use_item` packet;
    /// [`AirAnswer::Flags`](crate::sim::predict::AirAnswer::Flags) keeps the held-item flags.
    fn air(&self, off_hand: bool) -> crate::sim::predict::AirAnswer;
    /// 1.9+: the stack of the hand (the off hand?) cools down ([`crate::cooldown`]): its use
    /// on a block and in the air pass after their packets ([`Self::place`] answers so too).
    fn cooling(&self, off_hand: bool) -> bool {
        let _ = off_hand;
        false
    }
}

/// No rules (no right click this tick, or a version without them).
pub(crate) struct NoRightRules;

impl RightRules for NoRightRules {
    fn place(
        &self,
        _: BlockPos,
        _: Face,
        _: [f32; 3],
        _: f64,
        _: bool,
    ) -> crate::sim::predict::PlaceRules {
        crate::sim::predict::PlaceRules::default()
    }

    fn air(&self, _: bool) -> crate::sim::predict::AirAnswer {
        crate::sim::predict::AirAnswer::Flags
    }
}

impl HandsIo<'_> {
    /// The swing of an attack or a dig click (26.3: `punch`).
    #[inline]
    fn attack_swing(&mut self) {
        self.out.push(if self.caps.sends_punch {
            Outbound::Punch
        } else {
            Outbound::Swing
        });
    }

    /// The swing of a use (26.3: only the hand animation, no packet).
    #[inline]
    fn use_swing(&mut self, off_hand: bool) {
        if !self.caps.sends_punch {
            self.out.push(if off_hand {
                Outbound::SwingOffHand
            } else {
                Outbound::Swing
            });
        }
    }

    /// The non-air block at `pos` (`None`: air or not loaded). A block broken earlier in this
    /// tick (by the behaviour's `dig` or the hands) reads as air, like vanilla, which sets it
    /// to air in the world at once: the held button must not start it again in the same tick.
    fn solid(&self, pos: BlockPos) -> Option<BlockQuery> {
        if self.broken.contains(&pos) {
            return None;
        }
        (self.blocks)(pos.x, pos.y, pos.z).filter(|b| !b.air)
    }
}

/// `ClientPlayerInteractionManager` + the `MinecraftClient` click state.
#[derive(Debug, Clone, Default)]
pub struct Hands {
    hitting: bool,
    current: Option<BlockPos>,
    damage: f32,
    /// The main-hand stack of the last start (`selectedStack`).
    hit_stack: Option<ghast_inventory::Stack>,
    hit_delay: u32,
    /// 26.3 `destroyDirection`: the face of the block being dug the server was told (set by a
    /// start, cleared by a finish; an abort keeps it).
    destroy_face: Option<Face>,
    /// The miss delay (`missTime`): left clicks wait while it runs.
    pub(crate) left_click_counter: u32,
    right_click_delay: u32,
    using: bool,
    /// The hand and item id of the use in progress (`getUsedItemHand`, `useItem`).
    use_hand_off: bool,
    use_item: u16,
    /// Player ticks the current use has lasted (`getTicksUsingItem`).
    use_ticks: u32,
    /// Counts started uses (the engine tells one use from the next).
    pub(crate) use_serial: u32,
    /// Uses the server finished in this session (counted only when one finishes).
    pub(crate) uses_finished: u64,
    /// This tick's key handling released a use: (off hand, item id, ticks it lasted).
    released: Option<(bool, u16, u32)>,
    left_was: bool,
    right_was: bool,
    /// A screen took the buttons of the last key handling: `setScreen` released them and every
    /// tick of a screen sets the miss delay to 10000 (`attackCooldown`), which only a key handling
    /// with the left button up ends. So the first one after the screen hears no left button and
    /// no left click; a dig still on ends there.
    pub(crate) after_screen: bool,
    /// This tick's attacks (entity id, the attack-strength ticks before the attack reset
    /// them); the engine applies their effect on the player before the movement step.
    pub(crate) attacks: Vec<(i32, u32)>,
    /// Blocks broken (finish sent).
    pub broken: u64,
    /// A dig start / abort / finish was written since the engine last looked (it then tells the
    /// sim about this tick's dig packets).
    pub(crate) dug: bool,
    /// The indices (in the tick's outbound list) of the `block_place` packets that used the
    /// held block item since the engine last looked (the placed-block prediction).
    pub(crate) placing: Vec<u32>,
    /// 1.9+: ticks since the last swing / attack (`ticksSinceLastSwing`, attack cooldown).
    pub ticks_since_swing: u32,
    /// 26.x: the player's `attack_speed` attribute as the engine keeps it (a
    /// `minimum_attack_charge` reads the attack strength from it); set by the engine when the
    /// server syncs it and for a new player.
    pub(crate) attack_speed: f64,
    /// The last player tick reset the cooldown after its count (a held item change): the next
    /// key handling reads 0.
    pub(crate) cooldown_reset_pending: bool,
    /// This tick's item use put the stack of this hand (off hand) on: the engine moves it.
    pub(crate) equipped: Option<bool>,
    /// Item use steps since the engine last drained them (at most [`MAX_USE_EVENTS`]).
    pub(crate) use_events: Vec<crate::common::UseEvent>,
    /// This tick's item use in the air the version's rules decided (off hand, index of its
    /// `use_item` packet in the tick's outbound list, the use): the engine applies its blocks and
    /// stack change.
    pub(crate) air_used: Vec<(bool, u32, crate::sim::predict::AirUse)>,
    /// 1.9+: this tick's item uses that ran and succeeded, per hand (the engine starts the
    /// cooldowns they set): bit 0 / 1 the main / off hand's `use`, bit 2 / 3 its `useOn`.
    pub(crate) used_ok: u8,
    /// 1.9+: this tick's key handling wrote a `use_item` for a cooling stack (bit 0 / 1 the
    /// main / off hand): nothing was used, the engine changes no stack for it. Set only after
    /// a `use_item` packet, so the engine's look at the key handling's packets takes it
    /// (`engine::items::predict_use_effects`); a behaviour action's bits are dropped after it.
    pub(crate) cooled: u8,
}

/// Most item use steps kept between two behaviour ticks.
const MAX_USE_EVENTS: usize = 64;

impl Hands {
    /// A new player: nothing held, nothing in progress.
    pub fn reset(&mut self) {
        self.stop_using();
        let (broken, dug, uses_finished) = (self.broken, self.dug, self.uses_finished);
        let placing = std::mem::take(&mut self.placing);
        let use_events = std::mem::take(&mut self.use_events);
        *self = Hands::default();
        self.broken = broken;
        self.uses_finished = uses_finished;
        self.dug = dug;
        self.placing = placing;
        self.use_events = use_events;
    }

    /// Records an item use step for the behaviour.
    #[cold]
    #[inline(never)]
    fn use_event(&mut self, e: crate::common::UseEvent) {
        if self.use_events.len() < MAX_USE_EVENTS {
            self.use_events.push(e);
        }
    }

    /// The use in progress ends: `make` builds its event from (item, off hand, ticks).
    #[cold]
    #[inline(never)]
    fn end_use(&mut self, make: fn(i32, bool, u32) -> crate::common::UseEvent) {
        if self.using {
            self.using = false;
            let e = make(i32::from(self.use_item), self.use_hand_off, self.use_ticks);
            self.use_event(e);
        }
    }

    /// The block being broken and its progress 0..1.
    #[must_use]
    pub fn mining(&self) -> Option<(BlockPos, f32)> {
        match (self.hitting, self.current) {
            (true, Some(p)) => Some((p, self.damage.min(1.0))),
            _ => None,
        }
    }

    /// Ticks a held left button still waits before it digs on (`blockHitDelay` /
    /// `destroyDelay`), see [`crate::TickContext::hit_delay`].
    #[must_use]
    pub fn hit_delay(&self) -> u32 {
        self.hit_delay
    }

    /// Using the held item (eating, blocking, drawing a bow).
    #[must_use]
    pub fn using_item(&self) -> bool {
        self.using
    }

    /// The use in progress: (off hand, item id).
    #[must_use]
    pub fn use_item(&self) -> Option<(bool, u16)> {
        self.using.then_some((self.use_hand_off, self.use_item))
    }

    /// `startUsingItem`: remembers the hand and the item.
    /// Test hook: a use of item `id` in the main hand starts.
    #[cfg(test)]
    #[allow(dead_code)] // used by the all-version prediction tests
    pub(crate) fn test_start_using(&mut self, id: u16) {
        self.start_using(false, id);
    }

    /// The server's living flags started a use of `id` in that hand (1.9+).
    pub(crate) fn server_start_using(&mut self, off_hand: bool, id: u16) {
        if !self.using {
            self.start_using(off_hand, id);
        }
    }

    fn start_using(&mut self, off_hand: bool, id: u16) {
        self.use_ticks = 0;
        self.using = true;
        self.use_serial = self.use_serial.wrapping_add(1);
        self.use_hand_off = off_hand;
        self.use_item = id;
        self.use_event(crate::common::UseEvent::Started {
            item: i32::from(id),
            off_hand,
        });
    }

    /// The use this tick's key handling released, if any: (off hand, item id, player ticks it
    /// lasted).
    #[must_use]
    pub(crate) fn released_use(&self) -> Option<(bool, u16, u32)> {
        self.released
    }

    /// One player tick of the use in progress (`updatingUsingItem`).
    pub(crate) fn count_use_tick(&mut self) {
        if self.using {
            self.use_ticks = self.use_ticks.saturating_add(1);
        }
    }

    /// The use ends without a release or a finish (the held slot changed, the stack left the
    /// hand, a new player entity).
    #[inline]
    pub fn stop_using(&mut self) {
        if self.using {
            self.end_use(
                |item, off_hand, ticks| crate::common::UseEvent::Interrupted {
                    item,
                    off_hand,
                    ticks,
                },
            );
        }
    }

    /// The server finished our item use (entity status 9).
    pub(crate) fn finish_using(&mut self) {
        if self.using {
            self.uses_finished += 1;
            self.end_use(|item, off_hand, ticks| crate::common::UseEvent::Finished {
                item,
                off_hand,
                ticks,
            });
        }
    }

    /// One tick with the buttons as held now.
    /// 1.9+ attack strength: `clamp((ticks_since_swing + 0.5) / (20 / attack_speed), 0, 1)`
    /// (vanilla `getCooledAttackStrength(0.5F)`; attack speed 4.0 with an empty hand).
    #[must_use]
    pub fn attack_strength(&self, attack_speed: f64) -> f32 {
        attack_strength_at(self.ticks_since_swing, attack_speed)
    }

    /// For a queued left press (`TickContext::press_slows`): the clicks this tick's key handling
    /// runs before one more press (the button's press edge, if `left` is newly down, and
    /// `queued`), the attack strength ticks the first of them reads, and whether the presses
    /// are taken at all (no use in progress, no miss delay left after its count, no screen in the
    /// last tick).
    pub(crate) fn press_preview_ticks(&self, left: bool, queued: u8) -> Option<(u32, u32)> {
        if self.using || self.left_click_counter > 1 || self.after_screen {
            return None;
        }
        let ticks = if self.cooldown_reset_pending {
            0
        } else {
            self.ticks_since_swing.saturating_add(1)
        };
        let before = u32::from(queued) + u32::from(left && !self.left_was);
        Some((before, ticks))
    }

    /// `PlayerController.attackEntity`: the attack packet, then `PlayerEntity.attack` (its
    /// effect on the player is the engine's, see [`Hands::attacks`]; 1.9+: then the cooldown
    /// resets).
    pub(crate) fn attack(&mut self, id: i32, io: &mut HandsIo<'_>) {
        io.out.push(Outbound::UseEntity {
            target: id,
            action: crate::common::EntityUse::Attack,
            off_hand: false,
            sneaking: io.sneaking,
        });
        // `attackEntity`: a spectator's attack packet only (no `attack`, no attack strength
        // reset).
        if !io.spectator {
            self.attacks.push((id, self.ticks_since_swing));
            self.ticks_since_swing = 0;
        }
        if io.caps.creative_attack_dig_delay && io.creative {
            self.hit_delay = 5;
        }
    }

    /// Right click on an entity: interact-at then interact.
    fn interact(&mut self, e: EntityHit, off_hand: bool, io: &mut HandsIo<'_>) {
        self.interact_at(e, off_hand, io);
        io.out.push(Outbound::UseEntity {
            target: e.id,
            action: crate::common::EntityUse::Interact,
            off_hand,
            sneaking: io.sneaking,
        });
        // The interaction's stack change on the client (the engine applies it).
        let fx = e.interact[usize::from(off_hand)].1;
        // The engine applies it to the inventory after the key handling; the rest of this click
        // (a fallen-through use) sees the changed stack.
        if fx != InteractEffect::None {
            let stack = if off_hand {
                &mut io.off_stack
            } else {
                &mut io.held_stack
            };
            *stack = match (fx, stack.take()) {
                (InteractEffect::Damage, Some(st)) => {
                    let d = st.damage().saturating_add(1);
                    Some(st.with_damage(d))
                }
                (InteractEffect::Take, Some(st)) => {
                    (st.count() > 1).then(|| st.with_count(st.count() - 1))
                }
                // Handled (no use follows): the inventory change is enough.
                (_, st) => st,
            };
        }
    }

    /// The interact-at packet (the hit point relative to the entity's position).
    fn interact_at(&mut self, e: EntityHit, off_hand: bool, io: &mut HandsIo<'_>) {
        let rel = Vec3::new(
            e.hit.x - e.entity_pos.x,
            e.hit.y - e.entity_pos.y,
            e.hit.z - e.entity_pos.z,
        );
        io.out.push(Outbound::UseEntity {
            target: e.id,
            action: crate::common::EntityUse::InteractAt(rel),
            off_hand,
            sneaking: io.sneaking,
        });
    }

    /// `clicks`: the left presses queued for this tick besides the button's own press edge
    /// (vanilla's `while (attackKey.wasPressed()) doAttack()`, 26.x `consumeClick`): each one
    /// is a whole click with the same crosshair, so a miss's delay holds back the ones after
    /// it. A use in progress drops them.
    pub(crate) fn tick(&mut self, left: bool, right: bool, clicks: u8, io: &mut HandsIo<'_>) {
        self.count_delays();
        // The first key handling after a screen: the button counts as up, which stops a dig.
        let (left, clicks) = if self.after_screen {
            self.after_screen = false;
            (false, 0)
        } else {
            (left, clicks)
        };
        let t = io.target;
        self.released = None;
        if self.using {
            if !right {
                // releaseUsingItem: the item's releaseUsing (a riptide launch) runs on the client,
                // then the packet.
                self.released = Some((self.use_hand_off, self.use_item, self.use_ticks));
                io.out.push(Outbound::Dig {
                    status: DigStatus::ReleaseUseItem,
                    pos: BlockPos::new(0, 0, 0),
                    face: Face::Down,
                });
                self.end_use(|item, off_hand, ticks| crate::common::UseEvent::Released {
                    item,
                    off_hand,
                    ticks,
                });
            }
        } else {
            if left && !self.left_was {
                self.click_mouse(t, io);
            }
            for _ in 0..clicks {
                self.click_mouse(t, io);
            }
            if right && !self.right_was {
                self.right_click_mouse(t, io);
            }
        }
        if right && self.right_click_delay == 0 && !self.using {
            self.right_click_mouse(t, io);
        }
        self.send_click_block_to_controller(left, t, io);
        self.left_was = left;
        self.right_was = right;
        self.check_used_hand(io);
    }

    /// One tick behind a screen the client does not handle keys under
    /// (`Minecraft.tick`: `screen == null`; every screen but the player's own inventory): a use or
    /// a dig in progress is neither released nor aborted and goes on, until the key handling after
    /// the screen finds the buttons up. Only 26.4 aborts the dig as the screen opens
    /// ([`Capabilities::screen_stops_dig`](crate::version::Capabilities::screen_stops_dig)).
    #[cold]
    #[inline(never)]
    pub(crate) fn screen_tick(&mut self, io: &mut HandsIo<'_>) {
        self.count_delays();
        self.left_click_counter = 0;
        self.released = None;
        self.left_was = false;
        self.right_was = false;
        if io.caps.screen_stops_dig {
            self.reset_block_removing(io);
        }
        self.after_screen = true;
        self.check_used_hand(io);
    }

    /// The counters of a client tick: the attack strength, the miss delay and the use delay.
    #[inline(always)]
    fn count_delays(&mut self) {
        if self.cooldown_reset_pending {
            self.cooldown_reset_pending = false;
            self.ticks_since_swing = 0;
        } else {
            self.ticks_since_swing = self.ticks_since_swing.saturating_add(1);
        }
        if self.left_click_counter > 0 {
            self.left_click_counter -= 1;
        }
        if self.right_click_delay > 0 {
            self.right_click_delay -= 1;
        }
    }

    #[inline(always)]
    fn check_used_hand(&mut self, io: &HandsIo<'_>) {
        // The player tick that follows (1.16.5 LivingEntity.tickActiveItemStack, 26.1
        // updatingUsingItem): the use ends silently once the used hand no longer holds that
        // item (a drop, a swap's slot updates). 1.8 / 1.12 compare the stack object, so they
        // end it on every slot update of that hand; a changed item is the part modelled.
        if self.using {
            let hand = if self.use_hand_off {
                io.off_held
            } else {
                io.held
            };
            if hand.is_none_or(|h| h.id != self.use_item) {
                self.stop_using();
            }
        }
    }

    // Out of line: only ticks with a left click run it (the plain tick keeps `tick` small).
    #[inline(never)]
    fn click_mouse(&mut self, t: Option<BlockHit>, io: &mut HandsIo<'_>) {
        if self.left_click_counter > 0 || io.busy {
            return;
        }
        // 26.x: spectator mode, the attack charge and the piercing weapons come before the
        // crosshair's target (`Minecraft.startAttack`).
        // (`modern_click` does nothing for a player who is no spectator and holds nothing: the
        // call is skipped inline then.)
        if io.caps.item_model == crate::version::ItemModel::Components
            && (io.spectator || io.held_stack.is_some())
            && self.modern_click(io)
        {
            return;
        }
        if let Some(e) = io.entity {
            if io.caps.combat_1_9 {
                self.attack(e.id, io);
                io.attack_swing();
            } else {
                io.attack_swing();
                self.attack(e.id, io);
            }
            return;
        }
        if io.caps.combat_1_9 {
            // 1.16 MinecraftClient.doAttack: the action, then the swing; a block hit on air falls
            // through to the miss case.
            match t {
                Some(hit) if io.solid(hit.pos).is_some() => {
                    self.click_block(hit.pos, hit.face, io);
                }
                _ => {
                    // The miss delay (outside creative); resetCooldown on a miss.
                    if !io.creative {
                        self.left_click_counter = 10;
                    }
                    self.ticks_since_swing = 0;
                }
            }
            io.attack_swing();
            return;
        }
        io.attack_swing();
        // 1.8 clickMouse: a block hit on air falls through to the miss (the miss delay outside
        // creative).
        match t {
            Some(hit) if io.solid(hit.pos).is_some() => {
                self.click_block(hit.pos, hit.face, io);
            }
            _ if !io.creative => self.left_click_counter = 10,
            _ => {}
        }
    }

    /// The 26.x part of `Minecraft.startAttack` before the crosshair's target: whether it
    /// ended the click. A spectator watches the entity under the crosshair
    /// (`MultiPlayerGameMode.spectate`, 26.2+: `spectatorNoAction` without one). A main-hand
    /// stack with a `minimum_attack_charge` does nothing until the attack strength
    /// (`attackStrengthTicker / delay`) reaches it (`Player.cannotAttackWithItem`); one with a
    /// `piercing_weapon` stabs whatever the crosshair is on (`piercingAttack`: the `STAB`
    /// action, the strength ticker reset, 26.1 / 26.2 the swing).
    #[cold]
    #[inline(never)]
    fn modern_click(&mut self, io: &mut HandsIo<'_>) -> bool {
        if io.spectator {
            let entity = io.entity.map(|e| e.id);
            io.out.push(Outbound::Spectate(entity));
            return true;
        }
        self.weapon_click(io).is_some()
    }

    /// The main-hand stack's part of 26.x `Minecraft.startAttack` (also the behaviour's
    /// `TickContext::attack`): `Some(false)` when its `minimum_attack_charge` is not reached
    /// (nothing is sent), `Some(true)` when it is a `piercing_weapon` (the stab went out),
    /// `None` when the click goes on to the crosshair's target.
    #[cold]
    #[inline(never)]
    pub(crate) fn weapon_click(&mut self, io: &mut HandsIo<'_>) -> Option<bool> {
        #[cfg(ghast_modern)]
        if let Some(st) = io.held_stack.as_ref() {
            use ghast_inventory::modern::{minimum_attack_charge, piercing_weapon};
            let v = io.inv_version;
            if charge_missing(
                self.ticks_since_swing,
                self.attack_speed,
                minimum_attack_charge(v, st),
            ) {
                return Some(false);
            }
            if piercing_weapon(v, st) {
                io.out.push(Outbound::Dig {
                    status: DigStatus::Stab,
                    pos: BlockPos::new(0, 0, 0),
                    face: Face::Down,
                });
                self.ticks_since_swing = 0;
                if !io.caps.sends_punch {
                    io.out.push(Outbound::Swing);
                }
                return Some(true);
            }
        }
        let _ = io;
        None
    }

    /// 26.x `continueAttack`: a main-hand piercing weapon neither digs nor stops a dig.
    #[cold]
    #[inline(never)]
    fn holds_piercing_weapon(io: &HandsIo<'_>) -> bool {
        #[cfg(ghast_modern)]
        if io.caps.item_model == crate::version::ItemModel::Components
            && let Some(st) = io.held_stack.as_ref()
        {
            return ghast_inventory::modern::piercing_weapon(io.inv_version, st);
        }
        let _ = io;
        false
    }

    fn send_click_block_to_controller(
        &mut self,
        left: bool,
        t: Option<BlockHit>,
        io: &mut HandsIo<'_>,
    ) {
        // 26.x: a main-hand piercing weapon neither continues nor stops a dig.
        if !left {
            // (The released button first: the plain tick's path stays short.)
            self.left_click_counter = 0;
            // (`reset_block_removing` does nothing while no block is hit)
            if !self.using && self.hitting {
                self.stop_hitting(io);
            }
            return;
        }
        if self.left_click_counter > 0 || self.using {
            return;
        }
        match t.filter(|_| io.entity.is_none()) {
            Some(hit) => {
                if Self::holds_piercing_weapon(io) {
                    return;
                }
                let solid = io.solid(hit.pos).is_some();
                if solid && self.damage_block(hit.pos, hit.face, io) {
                    io.attack_swing();
                }
            }
            // (`reset_block_removing` does nothing while no block is hit)
            _ if self.hitting && !Self::holds_piercing_weapon(io) => {
                self.reset_block_removing(io);
            }
            _ => {}
        }
    }

    /// The released button's dig stop (a main-hand piercing weapon keeps the dig). Out of
    /// line but not cold: a cold call here makes the plain tick's no-dig path one jump longer.
    #[inline(never)]
    fn stop_hitting(&mut self, io: &mut HandsIo<'_>) {
        if !Self::holds_piercing_weapon(io) {
            self.reset_block_removing(io);
        }
    }

    fn hitting_position(&self, pos: BlockPos, io: &HandsIo<'_>) -> bool {
        self.hitting && self.breaking_at(pos, io)
    }

    /// `isCurrentlyBreaking(pos)`: the block and the stack of the last start (the same item,
    /// equal tags / components, the same damage unless the item is damageable), whether or not
    /// the breaking was aborted since.
    fn breaking_at(&self, pos: BlockPos, io: &HandsIo<'_>) -> bool {
        if self.current != Some(pos) {
            return false;
        }
        match (&self.hit_stack, &io.held_stack) {
            (None, None) => true,
            (Some(was), Some(now)) => {
                was.id() == now.id()
                    && was.data() == now.data()
                    && (now.is_damageable(io.inv_version) || was.damage() == now.damage())
            }
            _ => false,
        }
    }

    /// Whether a dig start's stack is kept (the drop's in-place change must then follow it).
    #[inline]
    pub(crate) fn dig_follows_held(&self) -> bool {
        self.current.is_some()
    }

    /// The client changed the held stack in place (26.x and 1.16.5 drop prediction shrinks
    /// the stack object): the dig's stack is that object in vanilla (`destroyingItem` /
    /// `selectedStack` is the held stack itself, not a copy), so it follows the change and a
    /// held button goes on with it; a stack the server's slot update puts there is a new
    /// object and does not.
    pub(crate) fn held_changed_in_place(
        &mut self,
        before: Option<&ghast_inventory::Stack>,
        after: Option<&ghast_inventory::Stack>,
    ) {
        if self.hit_stack.as_ref() == before {
            self.hit_stack = after.cloned();
        }
    }

    /// `attackBlock`: START (aborting a previous block), instant break when fast enough;
    /// creative: START and the block breaks (not by a sword), the next one 5 ticks later. Nothing
    /// (no packet, a dig elsewhere goes on) for a block the player may not break ([`DigCheck`]) or
    /// beyond the world border. Whether the click was taken (`attackBlock`'s result).
    pub(crate) fn click_block(&mut self, pos: BlockPos, face: Face, io: &mut HandsIo<'_>) -> bool {
        if !(io.may_dig)(pos, DigCheck::Break) || !(io.may_dig)(pos, DigCheck::Border) {
            return false;
        }
        if io.creative_dig {
            return self.creative_dig(pos, face, io);
        }
        if self.hitting && self.hitting_position(pos, io) {
            return true;
        }
        if self.hitting
            && let Some(cur) = self.current
        {
            io.out.push(Outbound::Dig {
                status: DigStatus::Abort,
                pos: cur,
                face,
            });
        }
        io.out.push(Outbound::Dig {
            status: DigStatus::Start,
            pos,
            face,
        });
        self.dug = true;
        if let Some(b) = io.solid(pos)
            && relative_hardness(&b, io.held.as_ref(), io.factors) >= 1.0
        {
            self.destroyed(pos, io);
            return true;
        }
        self.hitting = true;
        self.current = Some(pos);
        self.hit_stack.clone_from(&io.held_stack);
        self.damage = 0.0;
        self.destroy_face = Some(face);
        true
    }

    /// Creative `attackBlock` / `updateBlockBreakingProgress`: START, `breakBlockOrFire`, a
    /// 5-tick delay before the next.
    #[cold]
    #[inline(never)]
    fn creative_dig(&mut self, pos: BlockPos, face: Face, io: &mut HandsIo<'_>) -> bool {
        io.out.push(Outbound::Dig {
            status: DigStatus::Start,
            pos,
            face,
        });
        self.dug = true;
        if !io.held.is_some_and(|h| h.creative_keeps_blocks) && io.solid(pos).is_some() {
            self.destroyed(pos, io);
        }
        self.hit_delay = 5;
        true
    }

    /// `updateBlockBreakingProgress`.
    fn damage_block(&mut self, pos: BlockPos, face: Face, io: &mut HandsIo<'_>) -> bool {
        if self.hit_delay > 0 {
            self.hit_delay -= 1;
            return true;
        }
        if io.creative_dig && (io.may_dig)(pos, DigCheck::Border) {
            return self.creative_dig(pos, face, io);
        }
        // A held button back on the last start's block goes on silently, even after an abort
        // (and whatever the game mode and the border say now).
        if !self.breaking_at(pos, io) {
            return self.click_block(pos, face, io);
        }
        let Some(b) = io.solid(pos) else {
            self.hitting = false;
            return false;
        };
        self.damage += relative_hardness(&b, io.held.as_ref(), io.factors);
        if self.damage >= 1.0 {
            self.hitting = false;
            io.out.push(Outbound::Dig {
                status: DigStatus::Finish,
                pos,
                face,
            });
            self.dug = true;
            // `breakBlock` asks for the mode again (it may have changed since the start).
            if (io.may_dig)(pos, DigCheck::Break) {
                self.destroyed(pos, io);
            }
            self.destroy_face = None;
            self.damage = 0.0;
            self.hit_delay = 5;
        } else if io.caps.dig_change_direction && self.destroy_face != Some(face) {
            // 26.3 continueDestroyBlock: the crosshair on another face of the same block.
            self.destroy_face = Some(face);
            io.out.push(Outbound::Dig {
                status: DigStatus::ChangeDirection,
                pos,
                face,
            });
        }
        true
    }

    /// `breakBlock`: air on the client; 1.8 / 1.12 move the last start's block to y = −1
    /// (1.16.5 keeps it: a held button on a block set back there goes on silently).
    fn destroyed(&mut self, pos: BlockPos, io: &mut HandsIo<'_>) {
        io.broken.push(pos);
        if matches!(
            io.inv_version,
            ghast_inventory::Version::V1_8 | ghast_inventory::Version::V1_12
        ) && let Some(c) = self.current
        {
            self.current = Some(BlockPos::new(c.x, -1, c.z));
        }
        self.broken += 1;
    }

    /// 26.3 `MultiPlayerGameMode.stopDestroyBlock` outside the key handling (a server
    /// teleport): the abort of the block being dug, the progress gone, the attack strength
    /// reset. Nothing while no block is being dug.
    pub(crate) fn stop_destroy_block(&mut self, out: &mut Vec<Outbound>) {
        if !self.hitting {
            return;
        }
        if let Some(cur) = self.current {
            out.push(Outbound::Dig {
                status: DigStatus::Abort,
                pos: cur,
                face: Face::Down,
            });
            self.dug = true;
        }
        self.hitting = false;
        self.damage = 0.0;
        self.ticks_since_swing = 0;
    }

    /// `cancelBlockBreaking`.
    pub(crate) fn reset_block_removing(&mut self, io: &mut HandsIo<'_>) {
        if !self.hitting {
            return;
        }
        if let Some(cur) = self.current {
            io.out.push(Outbound::Dig {
                status: DigStatus::Abort,
                pos: cur,
                face: Face::Down,
            });
            self.dug = true;
        }
        self.hitting = false;
        self.damage = 0.0;
        // 1.12.2 / 1.16.5 `cancelBlockBreaking` and 26.x `stopDestroyBlock` reset the attack
        // strength ticker (1.8.9 has none).
        if io.caps.combat_1_9 {
            self.ticks_since_swing = 0;
        }
    }

    /// `doUse` (nothing while a block is being hit).
    fn right_click_mouse(&mut self, t: Option<BlockHit>, io: &mut HandsIo<'_>) {
        if self.hitting {
            return;
        }
        self.right_click_delay = 4;
        if io.busy {
            return;
        }
        if io.caps.combat_1_9 {
            self.right_click_modern(t, io);
            return;
        }
        if let Some(e) = io.entity {
            // 1.8: interact-at, interact; not handled -> the item is used.
            if e.interact[0].0 == Interact::AtHandled {
                self.interact_at(e, false, io);
                return;
            }
            self.interact(e, false, io);
            if e.interact[0].0 == Interact::Handled {
                return;
            }
            if let Some(h) = io.held.filter(|_| !io.spectator) {
                io.out.push(Outbound::UseItem {
                    held: io.held_stack.clone(),
                    off_hand: false,
                });
                self.used_legacy(h, io);
            }
            return;
        }
        let mut fall_through = true;
        if let Some(hit) = t
            && let Some(b) = io.solid(hit.pos)
        {
            if self.right_click_block(hit, &b, io) {
                fall_through = false;
                io.use_swing(false);
            }
            if io.held.is_none() {
                return;
            }
        }
        if fall_through
            && !io.spectator
            && let Some(h) = io.held
        {
            // interactItem: the item itself (position -1, face 255).
            io.out.push(Outbound::UseItem {
                held: io.held_stack.clone(),
                off_hand: false,
            });
            self.used_legacy(h, io);
        }
    }

    /// 1.8 `interactItem` after its packet: the item's `onStartUse`, by the version's rules
    /// (`RightRules::air`: the use started, the fishing rod's swing, the blocks and the hand's
    /// stack) or the held-item flags (food only when the player can eat; armor goes on).
    fn used_legacy(&mut self, h: HeldItem, io: &mut HandsIo<'_>) {
        if let crate::sim::predict::AirAnswer::Known(a) = io.rules.air(false) {
            let k = io.out.len() as u32 - 1;
            if a.starts {
                self.start_using(false, h.id);
            }
            if a.result == crate::sim::predict::AirResult::Success {
                io.use_swing(false);
            }
            if !matches!(a.hand, crate::sim::predict::HandChange::Keep)
                || a.blocks.as_ref().is_some_and(|b| !b.is_empty())
            {
                self.air_used.push((false, k, a));
            }
            return;
        }
        if h.usable && (!h.food || (io.food >= 0 && (h.always_edible || io.food < 20))) {
            self.start_using(false, h.id);
        } else if h.equips {
            self.equipped = Some(false);
        }
    }

    /// 1.9+ `doItemUse` (1.16.5 Yarn): main hand, then off hand; per hand the block (activation, then
    /// the item on the block), then the item itself; the first success / consume ends it.
    fn right_click_modern(&mut self, t: Option<BlockHit>, io: &mut HandsIo<'_>) {
        let any_item = io.held.is_some() || io.off_held.is_some();
        // the off hand's turn is predicted only after a main hand the rules decided
        let mut main_decided = true;
        // the clicked block's use passed for the main hand (26.x bell): so it does for the off hand
        let mut main_passes = false;
        // 26.x startUseItem: an entity whose block is beyond the world border ends the key.
        if let Some(e) = io.entity
            && io.caps.item_model == crate::version::ItemModel::Components
        {
            let p = e.entity_pos;
            let at = BlockPos::new(floor(p.x), floor(p.y), floor(p.z));
            if !(io.may_dig)(at, DigCheck::Border) {
                return;
            }
        }
        for off_hand in [false, true] {
            let (held, stack) = if off_hand {
                (io.off_held, io.off_stack.clone())
            } else {
                (io.held, io.held_stack.clone())
            };
            if let Some(e) = io.entity {
                match e.interact[usize::from(off_hand)].0 {
                    Interact::AtHandled => {
                        self.interact_at(e, off_hand, io);
                        return;
                    }
                    Interact::Handled => {
                        self.interact(e, off_hand, io);
                        return;
                    }
                    Interact::HandledSwing => {
                        self.interact(e, off_hand, io);
                        io.use_swing(off_hand);
                        return;
                    }
                    Interact::NotHandled => self.interact(e, off_hand, io),
                }
            } else if let Some(hit) = t
                && let Some(b) = io.solid(hit.pos)
                && let rules = {
                    let r = io.rules.place(
                        hit.pos,
                        hit.face,
                        [
                            (hit.hit.x - f64::from(hit.pos.x)) as f32,
                            (hit.hit.y - f64::from(hit.pos.y)) as f32,
                            (hit.hit.z - f64::from(hit.pos.z)) as f32,
                        ],
                        hit.hit.y - f64::from(hit.pos.y),
                        off_hand,
                    );
                    if off_hand && !main_decided && !r.by_block {
                        crate::sim::predict::PlaceRules {
                            block_passes: main_passes,
                            ..crate::sim::predict::PlaceRules::default()
                        }
                    } else {
                        r
                    }
                }
                && {
                    if !off_hand {
                        main_decided = rules.block_packet.is_some()
                            && rules.used.is_some()
                            && !rules.air_use_unknown;
                        main_passes = rules.block_passes;
                    }
                    // interactBlock / useItemOn fails before its packet (beyond the border):
                    // the key ends, no item use, no off hand.
                    if rules.ends && rules.block_packet == Some(false) {
                        return;
                    }
                    true
                }
                // 1.12 interactBlock: FAIL without a packet when the block item cannot go
                // there (not for spectators or an activated block); the item use follows.
                && rules.block_packet.unwrap_or_else(|| {
                    !(!io.spectator
                        && !(b.activates && !rules.block_passes && !(io.sneaking && any_item))
                        && held.is_some_and(|h| (io.place_blocked)(hit.pos, hit.face, h.id)))
                })
            {
                let cursor = Vec3::new(
                    hit.hit.x - f64::from(hit.pos.x),
                    hit.hit.y - f64::from(hit.pos.y),
                    hit.hit.z - f64::from(hit.pos.z),
                );
                io.out.push(if hit.inside {
                    // the ray started inside the block (1.14+ wire)
                    Outbound::PlaceInside {
                        pos: hit.pos,
                        face: hit.face,
                        cursor,
                        held: stack.clone(),
                        off_hand,
                    }
                } else {
                    Outbound::Place {
                        pos: hit.pos,
                        face: hit.face,
                        cursor,
                        held: stack.clone(),
                        off_hand,
                    }
                });
                // interactBlock / useItemOn of a spectator: the packet, then SUCCESS (1.12, 1.16:
                // swing) or CONSUME (26.x: no swing); the click ends (no off hand, no item use).
                if io.spectator {
                    if io.caps.spectator_block_click_swings {
                        io.use_swing(off_hand);
                    }
                    return;
                }
                // the version's rules: SUCCESS (swing; what the item sets is `Sim::place_sent`)
                // or not (the item use follows)
                if let Some(used) = rules.used {
                    if used {
                        if rules.starts_use
                            && let Some(h) = held
                        {
                            // eaten instead of placed (nothing set on the client)
                            self.start_using(off_hand, h.id);
                            return;
                        }
                        if held.is_some() && !off_hand {
                            *io.placed = true;
                        }
                        // an empty hand too: what the click sets on the client (a cake bite)
                        self.placing.push(io.out.len() as u32 - 1);
                        if !rules.no_swing {
                            io.use_swing(off_hand);
                        }
                        return;
                    }
                    if rules.ends {
                        return;
                    }
                } else if b.activates && !rules.block_passes && !(io.sneaking && any_item) {
                    // Sneaking with something in either hand skips the block's activation.
                    io.use_swing(off_hand);
                    return;
                }
                // useItemOn after the packet: a cooling stack is not used on the block (PASS)
                if rules.used.is_none()
                    && let Some(h) = held
                    && h.places_block
                    && h.count > 0
                    && !io.rules.cooling(off_hand)
                {
                    self.used_ok |= 4 << u8::from(off_hand);
                    if !off_hand {
                        *io.placed = true;
                    }
                    // an off-hand placement after an undecided main hand: not predicted
                    if !off_hand || main_decided {
                        self.placing.push(io.out.len() as u32 - 1);
                    }
                    io.use_swing(off_hand);
                    return;
                }
            }
            if let Some(h) = held.filter(|_| !io.spectator) {
                let k = io.out.len() as u32;
                io.out.push(Outbound::UseItem {
                    held: stack,
                    off_hand,
                });
                // interactItem / useItem after the packet: a cooling stack passes
                let answer = if io.rules.cooling(off_hand) {
                    self.cooled |= 1 << u8::from(off_hand);
                    crate::sim::predict::AirAnswer::Known(crate::sim::predict::AirUse {
                        result: crate::sim::predict::AirResult::Pass,
                        starts: false,
                        blocks: Some(Vec::new()),
                        hand: crate::sim::predict::HandChange::Keep,
                    })
                } else {
                    io.rules.air(off_hand)
                };
                match answer {
                    crate::sim::predict::AirAnswer::Known(a) => {
                        use crate::sim::predict::AirResult;
                        if a.starts {
                            self.start_using(off_hand, h.id);
                        }
                        let result = a.result;
                        if result != AirResult::Pass {
                            self.used_ok |= 1 << u8::from(off_hand);
                        }
                        // (the off hand's changes after an undecided main hand: not predicted)
                        if (!off_hand || main_decided)
                            && (!matches!(a.hand, crate::sim::predict::HandChange::Keep)
                                || a.blocks.as_ref().is_none_or(|b| !b.is_empty()))
                        {
                            self.air_used.push((off_hand, k, a));
                        }
                        if result == AirResult::Pass {
                            continue;
                        }
                        if result == AirResult::Success {
                            io.use_swing(off_hand);
                        }
                        return;
                    }
                    // the off hand's turn after a use not modelled: not predicted
                    crate::sim::predict::AirAnswer::Unknown => {
                        if !off_hand {
                            main_decided = false;
                        }
                    }
                    crate::sim::predict::AirAnswer::Flags => {}
                }
                if h.swing_on_use {
                    // InteractionResult.SUCCESS with a client swing: the use ends here.
                    self.used_ok |= 1 << u8::from(off_hand);
                    io.use_swing(off_hand);
                    return;
                }
                if h.use_succeeds {
                    // 1.12 SUCCESS without a swing (thrown items, the fishing rod).
                    self.used_ok |= 1 << u8::from(off_hand);
                    return;
                }
                if h.usable {
                    if !h.food || (io.food >= 0 && (h.always_edible || io.food < 20)) {
                        self.used_ok |= 1 << u8::from(off_hand);
                        self.start_using(off_hand, h.id);
                        return;
                    }
                } else if h.equips {
                    // ArmorItem / ElytraItem.use, 26.x Equippable.swapWithEquipmentSlot:
                    // SUCCESS (1.16.5 / 26.x swing on the client), the click ends.
                    self.used_ok |= 1 << u8::from(off_hand);
                    self.equipped = Some(off_hand);
                    if h.equip_swings {
                        io.use_swing(off_hand);
                    }
                    return;
                }
            }
        }
    }

    /// `onRightClick`: the placement packet; returns whether something was activated or
    /// placed (the caller swings).
    pub(crate) fn right_click_block(
        &mut self,
        hit: BlockHit,
        b: &BlockQuery,
        io: &mut HandsIo<'_>,
    ) -> bool {
        let cursor = Vec3::new(
            f64::from((hit.hit.x - f64::from(hit.pos.x)) as f32),
            f64::from((hit.hit.y - f64::from(hit.pos.y)) as f32),
            f64::from((hit.hit.z - f64::from(hit.pos.z)) as f32),
        );
        let activated = b.activates && (!io.sneaking || io.held.is_none());
        let rules = io.rules.place(
            hit.pos,
            hit.face,
            [cursor.x as f32, cursor.y as f32, cursor.z as f32],
            hit.hit.y - f64::from(hit.pos.y),
            false,
        );
        // 1.8 onRightClick: no packet when the block item cannot go there (false: the caller
        // uses the item itself).
        let blocked = match rules.block_packet {
            Some(send) => !send,
            None => {
                !io.spectator
                    && !activated
                    && io
                        .held
                        .is_some_and(|h| (io.place_blocked)(hit.pos, hit.face, h.id))
            }
        };
        if blocked {
            return false;
        }
        io.out.push(Outbound::Place {
            pos: hit.pos,
            face: hit.face,
            cursor,
            held: io.held_stack.clone(),
            off_hand: false,
        });
        // 1.8 onRightClick: a spectator's click ends with the packet (true: the caller swings).
        if io.spectator {
            return true;
        }
        if let Some(used) = rules.used {
            // the rules also predict what the item sets on the client (`Sim::place_sent`)
            if used {
                if io.held.is_some() {
                    *io.placed = true;
                }
                // an empty hand too: what the click sets on the client (a cake bite)
                self.placing.push(io.out.len() as u32 - 1);
            }
            return used;
        }
        if activated && !rules.block_passes {
            return true;
        }
        match io.held {
            Some(h) if h.places_block && h.count > 0 => {
                *io.placed = true;
                self.placing.push(io.out.len() as u32 - 1);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {

    /// The 1.8.9 capability row with the 1.9+ rules and the spectator click swing as given.
    fn test_caps(modern: bool, swings: bool) -> &'static crate::version::Capabilities {
        Box::leak(Box::new(crate::version::Capabilities {
            combat_1_9: modern,
            spectator_block_click_swings: swings,
            ..*crate::version::GameVersion::V1_8_9.caps()
        }))
    }
    use super::*;

    /// Java's `int` wraps where the cast has already stopped at its smallest value.
    #[test]
    fn floor_wraps_like_java() {
        assert_eq!([floor(-0.5), floor(-2.0), floor(2.9)], [-1, -2, 2]);
        assert_eq!(floor(-1.0e300), i32::MAX);
    }

    fn stone() -> BlockQuery {
        BlockQuery {
            exact: None,
            air: false,
            water: false,
            block: 1,
            hardness: 1.5,
            dig_material: Some(DigMaterial::Rock),
            harvest_tools: &[270, 274],
            selection: Some([0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            stairs: None,
            activates: false,
        }
    }

    #[test]
    fn hand_stone_time() {
        // Stone by hand, on ground: 1 / 1.5 / 100 per tick; the f32 sum (as vanilla's
        // currentBreakingProgress) reaches 1 on the 151st tick, not the 150th.
        let f = DigFactors {
            on_ground: true,
            ..DigFactors::default()
        };
        let per_tick = relative_hardness(&stone(), None, f);
        let mut d = 0.0_f32;
        let mut n = 0;
        while d < 1.0 {
            d += per_tick;
            n += 1;
        }
        assert_eq!(n, 151);
    }

    #[test]
    fn look_south_hits_block() {
        let look = look_vector(0.0, 0.0);
        assert!(look.z > 0.99 && look.x.abs() < 1e-3);
        let blocks = |x: i32, y: i32, z: i32| {
            Some(if (x, y, z) == (0, 1, 2) {
                stone()
            } else {
                BlockQuery {
                    air: true,
                    selection: None,
                    ..stone()
                }
            })
        };
        let hit = pick(&blocks, Vec3::new(0.5, 1.62, 0.5), look, REACH).unwrap();
        assert_eq!(hit.pos, BlockPos::new(0, 1, 2));
        assert_eq!(hit.face, Face::North);
        assert!((hit.distance - 1.5).abs() < 1e-3);
    }

    fn io_blocks(x: i32, y: i32, z: i32) -> Option<BlockQuery> {
        Some(if (x, y, z) == (0, 0, 0) {
            stone()
        } else {
            BlockQuery {
                air: true,
                selection: None,
                ..stone()
            }
        })
    }

    fn kinds(out: &[Outbound]) -> Vec<&'static str> {
        out.iter()
            .map(|o| match o {
                Outbound::Place {
                    off_hand: false, ..
                }
                | Outbound::PlaceInside {
                    off_hand: false, ..
                } => "place_main",
                Outbound::Place { off_hand: true, .. }
                | Outbound::PlaceInside { off_hand: true, .. } => "place_off",
                Outbound::UseItem {
                    off_hand: false, ..
                } => "use_main",
                Outbound::UseItem { off_hand: true, .. } => "use_off",
                Outbound::Swing => "swing",
                Outbound::SwingOffHand => "swing_off",
                Outbound::Dig { .. } => "dig",
                _ => "other",
            })
            .collect()
    }

    /// The miss delay: a left press on air outside creative (`hasLimitedAttackSpeed`) holds
    /// the button off the block for 10 ticks (the counter counts down at the start of the
    /// tick); creative digs at once. 1.8 and 1.9+ alike; releasing the button clears it.
    #[test]
    fn air_swing_miss_delay_outside_creative() {
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        for modern in [false, true] {
            for creative in [false, true] {
                let mut h = Hands::default();
                let mut first_dig = None;
                for t in 0..20u32 {
                    let (mut out, mut broken, mut placed) = (Vec::new(), Vec::new(), false);
                    let mut io = HandsIo {
                        blocks: &io_blocks,
                        target: if t == 0 { None } else { hit },
                        held: None,
                        held_stack: None,
                        inv_version: ghast_inventory::Version::V1_8,
                        food: 20,
                        off_held: None,
                        off_stack: None,
                        entity: None,
                        factors: DigFactors::default(),
                        sneaking: false,
                        out: &mut out,
                        broken: &mut broken,
                        placed: &mut placed,
                        spectator: false,
                        caps: test_caps(modern, true),
                        busy: false,
                        creative,
                        creative_dig: creative,
                        place_blocked: &|_, _, _| false,
                        may_dig: &|_, _| true,
                        rules: &NoRightRules,
                    };
                    h.tick(true, false, 0, &mut io);
                    if t == 0 {
                        assert_eq!(kinds(&out), ["swing"], "{modern} {creative}");
                    }
                    if first_dig.is_none() && kinds(&out).contains(&"dig") {
                        first_dig = Some(t);
                    }
                }
                let want = if creative { 1 } else { 10 };
                assert_eq!(first_dig, Some(want), "modern {modern} creative {creative}");
            }
        }
    }

    /// 1.16 right click: empty hands try both hands on the block; a block item places with
    /// the main hand and swings.
    #[test]
    fn modern_right_click_hands() {
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        let run = |held: Option<HeldItem>| {
            let mut h = Hands::default();
            let (mut out, mut broken, mut placed) = (Vec::new(), Vec::new(), false);
            let mut io = HandsIo {
                blocks: &io_blocks,
                target: hit,
                held,
                held_stack: None,
                inv_version: ghast_inventory::Version::V1_8,
                food: 20,
                off_held: None,
                off_stack: None,
                entity: None,
                factors: DigFactors::default(),
                sneaking: false,
                out: &mut out,
                broken: &mut broken,
                placed: &mut placed,
                spectator: false,
                caps: test_caps(true, true),
                busy: false,
                creative: false,
                creative_dig: false,
                place_blocked: &|_, _, _| false,
                may_dig: &|_, _| true,
                rules: &NoRightRules,
            };
            h.tick(false, true, 0, &mut io);
            kinds(&out)
        };
        assert_eq!(run(None), ["place_main", "place_off"]);
        let dirt = HeldItem {
            id: 3,
            count: 10,
            places_block: true,
            ..HeldItem::default()
        };
        assert_eq!(run(Some(dirt)), ["place_main", "swing"]);
        // An item that is neither a block nor usable: place on the block, then use it.
        let stick = HeldItem {
            id: 280,
            count: 1,
            ..HeldItem::default()
        };
        assert_eq!(run(Some(stick)), ["place_main", "use_main", "place_off"]);
    }

    /// 1.8.9 / 1.12.2: a block item that cannot go there writes no block packet; the item
    /// itself is used instead (1.8 `doUse` falls through to `interactItem`; 1.12 `FAIL` goes on
    /// to `use_item`, then the off hand).
    #[test]
    fn unplaceable_block_item_sends_no_block_packet() {
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        let dirt = HeldItem {
            id: 3,
            count: 10,
            places_block: true,
            ..HeldItem::default()
        };
        let run = |modern: bool, blocked: bool| {
            let mut h = Hands::default();
            let (mut out, mut broken, mut placed) = (Vec::new(), Vec::new(), false);
            let check = move |_: BlockPos, _: Face, id: u16| blocked && id == 3;
            let mut io = HandsIo {
                blocks: &io_blocks,
                target: hit,
                held: Some(dirt),
                held_stack: None,
                inv_version: ghast_inventory::Version::V1_8,
                food: 20,
                off_held: None,
                off_stack: None,
                entity: None,
                factors: DigFactors::default(),
                sneaking: false,
                out: &mut out,
                broken: &mut broken,
                placed: &mut placed,
                spectator: false,
                caps: test_caps(modern, true),
                busy: false,
                creative: false,
                creative_dig: false,
                place_blocked: &check,
                may_dig: &|_, _| true,
                rules: &NoRightRules,
            };
            h.tick(false, true, 0, &mut io);
            assert_eq!(placed, !blocked);
            assert_eq!(h.placing.is_empty(), blocked);
            kinds(&out)
        };
        assert_eq!(run(false, false), ["place_main", "swing"]);
        assert_eq!(run(false, true), ["use_main"]);
        assert_eq!(run(true, false), ["place_main", "swing"]);
        assert_eq!(run(true, true), ["use_main", "place_off"]);
    }

    /// A spectator's right click on a block: the block packet, then the click ends (no
    /// placement, no off hand, no item use); 1.8 – 1.16 swing, 26.x (CONSUME) does not. The
    /// block item is never recorded for the placed-block prediction.
    #[test]
    fn spectator_block_click_ends_with_the_packet() {
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        let dirt = HeldItem {
            id: 3,
            count: 10,
            places_block: true,
            ..HeldItem::default()
        };
        let run = |modern: bool, swings: bool, held: Option<HeldItem>| {
            let mut h = Hands::default();
            let (mut out, mut broken, mut placed) = (Vec::new(), Vec::new(), false);
            let mut io = HandsIo {
                blocks: &io_blocks,
                target: hit,
                held,
                held_stack: None,
                inv_version: ghast_inventory::Version::V1_8,
                food: 20,
                off_held: None,
                off_stack: None,
                entity: None,
                factors: DigFactors::default(),
                sneaking: false,
                out: &mut out,
                broken: &mut broken,
                placed: &mut placed,
                spectator: true,
                caps: test_caps(modern, swings),
                busy: false,
                creative: false,
                creative_dig: false,
                place_blocked: &|_, _, _| true,
                may_dig: &|_, _| true,
                rules: &NoRightRules,
            };
            h.tick(false, true, 0, &mut io);
            assert!(!placed);
            assert!(h.placing.is_empty());
            kinds(&out)
        };
        for held in [None, Some(dirt)] {
            // 1.8 onRightClick true: swing, no item use.
            assert_eq!(run(false, true, held), ["place_main", "swing"]);
            // 1.12 / 1.16 SUCCESS: main hand only, swing.
            assert_eq!(run(true, true, held), ["place_main", "swing"]);
            // 26.x CONSUME: main hand only, no swing.
            assert_eq!(run(true, false, held), ["place_main"]);
        }
    }

    /// Pressing the left button on an instant-break block sends one START: the held-button
    /// pass of the same tick sees the block as air (vanilla breaks it in the world at once),
    /// for 1.8 and 1.16 alike. Also with a block the behaviour broke earlier in the tick.
    #[test]
    fn instant_break_press_starts_once() {
        fn instant(x: i32, y: i32, z: i32) -> Option<BlockQuery> {
            Some(if (x, y, z) == (0, 0, 0) {
                BlockQuery {
                    hardness: 0.0,
                    ..stone()
                }
            } else {
                BlockQuery {
                    air: true,
                    selection: None,
                    ..stone()
                }
            })
        }
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        for modern in [false, true] {
            for pre_broken in [false, true] {
                let mut h = Hands::default();
                let (mut out, mut placed) = (Vec::new(), false);
                let mut broken = if pre_broken {
                    vec![BlockPos::new(0, 0, 0)]
                } else {
                    Vec::new()
                };
                let mut io = HandsIo {
                    blocks: &instant,
                    target: hit,
                    held: None,
                    held_stack: None,
                    inv_version: ghast_inventory::Version::V1_8,
                    food: 20,
                    off_held: None,
                    off_stack: None,
                    entity: None,
                    factors: DigFactors::default(),
                    sneaking: false,
                    out: &mut out,
                    broken: &mut broken,
                    placed: &mut placed,
                    spectator: false,
                    caps: test_caps(modern, true),
                    busy: false,
                    creative: false,
                    creative_dig: false,
                    place_blocked: &|_, _, _| false,
                    may_dig: &|_, _| true,
                    rules: &NoRightRules,
                };
                h.tick(true, false, 0, &mut io);
                let starts = out
                    .iter()
                    .filter(|o| {
                        matches!(
                            o,
                            Outbound::Dig {
                                status: DigStatus::Start,
                                ..
                            }
                        )
                    })
                    .count();
                let want = usize::from(!pre_broken);
                assert_eq!(
                    starts, want,
                    "modern {modern} pre_broken {pre_broken}: {out:?}"
                );
                assert_eq!(h.broken, want as u64);
            }
        }
    }

    /// 1.16 left click: block_dig start, then the swing (1.8: swing first).
    #[test]
    fn modern_left_click_order() {
        let hit = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        for (modern, want) in [(true, ["dig", "swing"]), (false, ["swing", "dig"])] {
            let mut h = Hands::default();
            let (mut out, mut broken, mut placed) = (Vec::new(), Vec::new(), false);
            let mut io = HandsIo {
                blocks: &io_blocks,
                target: hit,
                held: None,
                held_stack: None,
                inv_version: ghast_inventory::Version::V1_8,
                food: 20,
                off_held: None,
                off_stack: None,
                entity: None,
                factors: DigFactors::default(),
                sneaking: false,
                out: &mut out,
                broken: &mut broken,
                placed: &mut placed,
                spectator: false,
                caps: test_caps(modern, true),
                busy: false,
                creative: false,
                creative_dig: false,
                place_blocked: &|_, _, _| false,
                may_dig: &|_, _| true,
                rules: &NoRightRules,
            };
            h.click_mouse(hit, &mut io);
            assert_eq!(kinds(&out)[..2], want);
        }
    }

    #[test]
    fn dig_sequence() {
        let blocks = |x: i32, y: i32, z: i32| {
            Some(if (x, y, z) == (0, 0, 0) {
                BlockQuery {
                    hardness: 0.6,
                    ..stone()
                }
            } else {
                BlockQuery {
                    air: true,
                    selection: None,
                    ..stone()
                }
            })
        };
        let target = Some(BlockHit {
            pos: BlockPos::new(0, 0, 0),
            face: Face::Up,
            hit: Vec3::new(0.5, 1.0, 0.5),
            distance: 1.6,
            inside: false,
        });
        let mut h = Hands::default();
        let mut out = Vec::new();
        let mut broken = Vec::new();
        let mut placed = false;
        let mut ticks = 0;
        while broken.is_empty() && ticks < 200 {
            let mut io = HandsIo {
                blocks: &blocks,
                target,
                held: None,
                held_stack: None,
                inv_version: ghast_inventory::Version::V1_8,
                food: 20,
                off_held: None,
                off_stack: None,
                entity: None,
                factors: DigFactors {
                    on_ground: true,
                    ..DigFactors::default()
                },
                sneaking: false,
                out: &mut out,
                broken: &mut broken,
                placed: &mut placed,
                spectator: false,
                caps: test_caps(false, true),
                busy: false,
                creative: false,
                creative_dig: false,
                place_blocked: &|_, _, _| false,
                may_dig: &|_, _| true,
                rules: &NoRightRules,
            };
            h.tick(true, false, 0, &mut io);
            ticks += 1;
        }
        // 0.6 hardness, not harvestable by hand: 1/0.6/100 per tick; the f32 sum reaches 1 on
        // the 61st tick (damage is added from the START tick on).
        assert_eq!(broken, [BlockPos::new(0, 0, 0)]);
        let digs: Vec<_> = out
            .iter()
            .filter_map(|o| match o {
                Outbound::Dig { status, .. } => Some(*status),
                _ => None,
            })
            .collect();
        assert_eq!(digs, [DigStatus::Start, DigStatus::Finish]);
        assert_eq!(ticks, 61);
        // The click swings, and every damage tick swings (two on the first tick).
        assert_eq!(
            out.iter().filter(|o| matches!(o, Outbound::Swing)).count(),
            62
        );
    }
}
