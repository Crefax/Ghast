//! Blocks and entities: naming raw states, searching the loaded world, entity snapshots.

use ghast_client::entity::{EntityClass, EntityType};
use ghast_client::version::DataSet;
use ghast_client::{BlockPos, GameVersion, TickContext, Vec3, WorldView};

use crate::{Bot, Error};

/// A block state of the session's version, named with ghast-data.
///
/// ```
/// use ghast_client::GameVersion;
/// use ghast_ext::Block;
///
/// # #[cfg(feature = "v1_8")] {
/// let ore = Block::new(GameVersion::V1_8_9, 56 << 4); // 1.8 diamond ore
/// assert_eq!(ore.name(), "diamond_ore");
/// # }
/// // every version of the build: the same block by name, and air
/// for &v in ghast_ext::VERSIONS {
///     let ore = Block::from_name(v, "diamond_ore").unwrap();
///     assert!(ore.is_ore());
///     assert!(Block::new(v, 0).is_air());
/// }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Block {
    version: GameVersion,
    raw: u32,
}

impl Block {
    /// The block for a raw state of `version` (1.8 `id << 4 | meta`, 1.16 the global
    /// palette id), as [`ghast_client::WorldView::raw_block`] returns it.
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// # #[cfg(feature = "v1_8")] {
    /// let b = ghast_ext::Block::new(GameVersion::V1_8_9, 1 << 4);
    /// assert_eq!(b.name(), "stone");
    /// # }
    /// for &v in ghast_ext::VERSIONS {
    ///     let stone = ghast_ext::Block::from_name(v, "stone").unwrap();
    ///     assert_eq!(ghast_ext::Block::new(v, stone.raw()), stone);
    /// }
    /// ```
    #[must_use]
    pub const fn new(version: GameVersion, raw: u32) -> Self {
        Block { version, raw }
    }

    /// The default state of the block with the registry name `name` in `version` (an optional
    /// `minecraft:` prefix; 1.8.9 / 1.12.2 use their own names, e.g. `"web"`, metadata 0), or
    /// `None` for a name the version does not know (or a version whose feature is off).
    ///
    /// ```
    /// use ghast_ext::Block;
    ///
    /// for &v in ghast_ext::VERSIONS {
    ///     let ore = Block::from_name(v, "diamond_ore").unwrap();
    ///     assert_eq!(ore.name(), "diamond_ore");
    ///     assert!(ore.is_ore());
    ///     assert!(Block::from_name(v, "minecraft:air").unwrap().is_air());
    ///     assert_eq!(Block::from_name(v, "no_such_block"), None);
    /// }
    /// ```
    #[must_use]
    pub fn from_name(version: GameVersion, name: &str) -> Option<Self> {
        let n = strip(name);
        let raw =
            match version.caps().data {
                #[cfg(feature = "v1_8")]
                DataSet::V1_8 => {
                    ghast_data::v1_8::Block::from_name(n).map(|b| u32::from(b.id()) << 4)
                }
                #[cfg(feature = "v1_12_2")]
                DataSet::V1_12 => {
                    ghast_data::v1_12::Block::from_name(n).map(|b| u32::from(b.id()) << 4)
                }
                #[cfg(feature = "v1_16_5")]
                DataSet::V1_16_5 => ghast_data::v1_16_5::Block::from_name(n)
                    .map(|b| u32::from(b.default_state().id())),
                #[cfg(feature = "v26_1")]
                DataSet::V26_1 => ghast_data::v26_1::Block::from_name(n)
                    .map(|b| u32::from(b.default_state().id())),
                #[cfg(feature = "v26_2")]
                DataSet::V26_2 => ghast_data::v26_2::Block::from_name(n)
                    .map(|b| u32::from(b.default_state().id())),
                #[cfg(feature = "v26_3")]
                DataSet::V26_3 => ghast_data::v26_3::Block::from_name(n)
                    .map(|b| u32::from(b.default_state().id())),
                #[cfg(feature = "v26_4")]
                DataSet::V26_4 => ghast_data::v26_4::Block::from_name(n)
                    .map(|b| u32::from(b.default_state().id())),
                _ => {
                    let _ = n;
                    None
                }
            };
        raw.map(|raw| Block { version, raw })
    }

    /// The raw state.
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// assert_eq!(ghast_ext::Block::new(GameVersion::V1_8_9, 17).raw(), 17);
    /// ```
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.raw
    }

    /// The registry name without namespace (`"stone"`, `"oak_log"`; 1.8: `"log"`), or `""`
    /// for an id this version does not know.
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// # #[cfg(feature = "v1_8")]
    /// assert_eq!(ghast_ext::Block::new(GameVersion::V1_8_9, 17 << 4).name(), "log");
    /// for &v in ghast_ext::VERSIONS {
    ///     assert_eq!(ghast_ext::Block::new(v, 0).name(), "air");
    /// }
    /// ```
    #[must_use]
    pub fn name(self) -> &'static str {
        // By data set: sub-versions (1.12.1, 1.16.2, ...) share their row's tables.
        match self.version.caps().data {
            #[cfg(feature = "v1_8")]
            DataSet::V1_8 => u8::try_from(self.raw >> 4)
                .ok()
                .and_then(ghast_data::v1_8::Block::from_id)
                .map_or("", ghast_data::v1_8::Block::name),
            #[cfg(feature = "v1_12_2")]
            DataSet::V1_12 => u8::try_from(self.raw >> 4)
                .ok()
                .and_then(ghast_data::v1_12::Block::from_id)
                .map_or("", ghast_data::v1_12::Block::name),
            #[cfg(feature = "v1_16_5")]
            DataSet::V1_16_5 => u16::try_from(self.raw)
                .ok()
                .and_then(ghast_data::v1_16_5::BlockState::from_id)
                .map_or("", |s| s.block().name()),
            #[cfg(feature = "v26_1")]
            DataSet::V26_1 => u16::try_from(self.raw)
                .ok()
                .and_then(ghast_data::v26_1::BlockState::from_id)
                .map_or("", |s| s.block().name()),
            #[cfg(feature = "v26_2")]
            DataSet::V26_2 => u16::try_from(self.raw)
                .ok()
                .and_then(ghast_data::v26_2::BlockState::from_id)
                .map_or("", |s| s.block().name()),
            #[cfg(feature = "v26_3")]
            DataSet::V26_3 => u16::try_from(self.raw)
                .ok()
                .and_then(ghast_data::v26_3::BlockState::from_id)
                .map_or("", |s| s.block().name()),
            #[cfg(feature = "v26_4")]
            DataSet::V26_4 => u16::try_from(self.raw)
                .ok()
                .and_then(ghast_data::v26_4::BlockState::from_id)
                .map_or("", |s| s.block().name()),
            _ => "",
        }
    }

    /// The 1.8 / 1.12 metadata (`raw & 15`); 0 on 1.16 (use ghast-data's properties there).
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// assert_eq!(ghast_ext::Block::new(GameVersion::V1_8_9, 59 << 4 | 7).meta(), 7); // ripe wheat
    /// ```
    #[must_use]
    pub fn meta(self) -> u8 {
        match self.version.caps().data {
            DataSet::V1_8 | DataSet::V1_12 => (self.raw & 15) as u8,
            _ => 0,
        }
    }

    /// Air (also cave / void air on 1.16).
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// for &v in ghast_ext::VERSIONS {
    ///     assert!(ghast_ext::Block::new(v, 0).is_air());
    /// }
    /// ```
    #[must_use]
    pub fn is_air(self) -> bool {
        matches!(self.name(), "air" | "cave_air" | "void_air")
    }

    /// An ore (`*_ore`, nether quartz / gold ore, ancient debris; not the lit redstone ore
    /// variant's name difference on 1.8: `lit_redstone_ore` counts too).
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// # use ghast_ext::Block;
    /// # #[cfg(feature = "v1_8")]
    /// assert!(Block::new(GameVersion::V1_8_9, 15 << 4).is_ore()); // iron ore
    /// for &v in ghast_ext::VERSIONS {
    ///     assert!(Block::from_name(v, "iron_ore").unwrap().is_ore());
    ///     assert!(!Block::from_name(v, "stone").unwrap().is_ore());
    /// }
    /// ```
    #[must_use]
    pub fn is_ore(self) -> bool {
        let n = self.name();
        n.ends_with("_ore") || n == "ancient_debris"
    }

    /// A log / stem / hyphae block (tree trunks).
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// # use ghast_ext::Block;
    /// # #[cfg(feature = "v1_8")]
    /// assert!(Block::new(GameVersion::V1_8_9, 17 << 4).is_log());
    /// for &v in ghast_ext::VERSIONS {
    ///     // 1.8.9 / 1.12.2 name every oak / spruce / birch / jungle log "log"
    ///     let log = Block::from_name(v, "oak_log").or_else(|| Block::from_name(v, "log"));
    ///     assert!(log.unwrap().is_log());
    /// }
    /// ```
    #[must_use]
    pub fn is_log(self) -> bool {
        let n = self.name();
        n == "log"
            || n == "log2"
            || n.ends_with("_log")
            || n.ends_with("_stem")
            || n.ends_with("_hyphae")
            || n.ends_with("_wood")
    }

    /// Water or lava.
    ///
    /// ```
    /// # use ghast_client::GameVersion;
    /// # use ghast_ext::Block;
    /// # #[cfg(feature = "v1_8")]
    /// assert!(Block::new(GameVersion::V1_8_9, 9 << 4).is_liquid());
    /// for &v in ghast_ext::VERSIONS {
    ///     assert!(Block::from_name(v, "water").unwrap().is_liquid());
    ///     assert!(Block::from_name(v, "lava").unwrap().is_liquid());
    /// }
    /// ```
    #[must_use]
    pub fn is_liquid(self) -> bool {
        matches!(
            self.name(),
            "water" | "flowing_water" | "lava" | "flowing_lava"
        )
    }
}

/// What [`Bot::find_blocks`] looks for: a name, several names, or a predicate.
#[non_exhaustive]
pub enum BlockMatch {
    /// One registry name (`"diamond_ore"`, `"minecraft:chest"`).
    Name(String),
    /// Any of these names.
    Names(Vec<String>),
    /// A predicate on the block.
    Pred(Box<dyn Fn(Block) -> bool + Send + Sync>),
}

impl std::fmt::Debug for BlockMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BlockMatch::Name(n) => f.debug_tuple("Name").field(n).finish(),
            BlockMatch::Names(n) => f.debug_tuple("Names").field(n).finish(),
            BlockMatch::Pred(_) => f.write_str("Pred(..)"),
        }
    }
}

impl BlockMatch {
    fn matches(&self, b: Block) -> bool {
        match self {
            BlockMatch::Name(n) => strip(n) == b.name(),
            BlockMatch::Names(ns) => ns.iter().any(|n| strip(n) == b.name()),
            BlockMatch::Pred(p) => p(b),
        }
    }
}

fn strip(n: &str) -> &str {
    n.strip_prefix("minecraft:").unwrap_or(n)
}

impl From<&str> for BlockMatch {
    fn from(n: &str) -> Self {
        BlockMatch::Name(n.to_owned())
    }
}

impl From<String> for BlockMatch {
    fn from(n: String) -> Self {
        BlockMatch::Name(n)
    }
}

impl From<&[&str]> for BlockMatch {
    fn from(ns: &[&str]) -> Self {
        BlockMatch::Names(ns.iter().map(|s| (*s).to_owned()).collect())
    }
}

impl<const N: usize> From<[&str; N]> for BlockMatch {
    fn from(ns: [&str; N]) -> Self {
        BlockMatch::Names(ns.iter().map(|s| (*s).to_owned()).collect())
    }
}

impl<F: Fn(Block) -> bool + Send + Sync + 'static> From<F> for BlockMatch {
    fn from(f: F) -> Self {
        BlockMatch::Pred(Box::new(f))
    }
}

/// The loaded columns of a square (first and last column per axis), by x, then z. Looked for
/// from its middle `(mx, mz)` outwards until every loaded column was met, so a huge square costs no more
/// than the loaded world.
fn loaded_columns(
    w: &dyn WorldView,
    (mx, mz): (i32, i32),
    x: (i32, i32),
    z: (i32, i32),
) -> Vec<(i32, i32)> {
    let far = |m: i32, (a, b): (i32, i32)| (m - a).max(b - m);
    let rings = far(mx, x).max(far(mz, z));
    let mut left = w.loaded_columns();
    let mut found = Vec::new();
    for k in 0..=rings {
        if left == 0 {
            break;
        }
        for cx in mx - k..=mx + k {
            // the ring's sides at its first and last x, else only its two ends
            let step = if (cx - mx).abs() == k { 1 } else { 2 * k };
            for cz in (mz - k..=mz + k).step_by(step.max(1) as usize) {
                if w.is_column_loaded(cx, cz) {
                    left = left.saturating_sub(1);
                    if (x.0..=x.1).contains(&cx) && (z.0..=z.1).contains(&cz) {
                        found.push((cx, cz));
                    }
                }
            }
        }
    }
    found.sort_unstable();
    found
}

/// Matching blocks within `max_distance` of `center` (block centres, Euclidean), nearest
/// first, at most `count`. Unloaded columns are skipped; all-air sections are skipped
/// unless air matches. The predicate runs once per distinct state.
pub(crate) fn find_blocks(
    ctx: &TickContext<'_>,
    m: &BlockMatch,
    center: Vec3,
    max_distance: f64,
    count: usize,
) -> Vec<BlockPos> {
    let v = ctx.version();
    let w = ctx.world();
    let r = max_distance.max(0.0);
    let r2 = r * r;
    // Per raw state: 0 unknown, 1 no, 2 yes.
    let mut memo = vec![0u8; 1 << 16];
    let mut test = |raw: u32| -> bool {
        let i = (raw as usize) & 0xffff;
        if memo[i] == 0 {
            memo[i] = if m.matches(Block::new(v, raw)) { 2 } else { 1 };
        }
        memo[i] == 2
    };
    let air_matches = test(0);
    // The dimension's build height (26.x: the overworld is -64..320), 0..256 before 1.18.
    let (floor, height) = w.build_height().unwrap_or((0, 256));
    let (min_y, max_y) = (
        ((center.y - r).floor() as i32).max(floor),
        ((center.y + r).floor() as i32).min(floor + height - 1),
    );
    let (x0, x1) = ((center.x - r).floor() as i32, (center.x + r).floor() as i32);
    let (z0, z1) = ((center.z - r).floor() as i32, (center.z + r).floor() as i32);
    let mid = (center.x.floor() as i32 >> 4, center.z.floor() as i32 >> 4);
    let mut found: Vec<(f64, BlockPos)> = Vec::new();
    for (cx, cz) in loaded_columns(w, mid, (x0 >> 4, x1 >> 4), (z0 >> 4, z1 >> 4)) {
        let col = w.column(cx, cz);
        for sy in (min_y >> 4)..=(max_y >> 4) {
            let section = col.map(|c| c.section(sy as usize));
            if matches!(section, Some(None)) && !air_matches {
                continue; // all air
            }
            for y in (sy << 4).max(min_y)..=((sy << 4) + 15).min(max_y) {
                let dy = f64::from(y) + 0.5 - center.y;
                for z in ((cz << 4).max(z0))..=(((cz << 4) + 15).min(z1)) {
                    let dz = f64::from(z) + 0.5 - center.z;
                    for x in ((cx << 4).max(x0))..=(((cx << 4) + 15).min(x1)) {
                        let dx = f64::from(x) + 0.5 - center.x;
                        let d2 = dx * dx + dy * dy + dz * dz;
                        if d2 > r2 {
                            continue;
                        }
                        let raw = match col {
                            Some(c) => u32::from(c.raw(x, y, z)),
                            None => match w.raw_block(x, y, z) {
                                Some(r) => r,
                                None => continue,
                            },
                        };
                        if test(raw) {
                            found.push((d2, BlockPos::new(x, y, z)));
                        }
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate(count);
    found.into_iter().map(|(_, p)| p).collect()
}

/// A snapshot of a tracked entity.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EntityInfo {
    /// Entity id.
    pub id: i32,
    /// Registry / minecraft-data name (`"player"`, `"zombie"`, `"item"`, `"arrow"`, ...;
    /// 1.8 names as minecraft-data has them), `""` when unknown.
    pub name: &'static str,
    /// Broad class.
    pub class: EntityClass,
    /// Position (the server's, feet).
    pub pos: Vec3,
    /// A player's tab-list name ([`ghast_client::Interests::PLAYER_LIST`]).
    pub player_name: Option<String>,
    /// An item entity's stack: item id and count.
    pub item: Option<(i32, i32)>,
    /// `false` once a living entity died: it stays (and is listed) during its death animation,
    /// about 20 ticks, until the server removes it ([`ghast_client::entity::Entity::is_alive`]).
    pub alive: bool,
}

/// The name of an entity type (1.8 and 1.12 share the legacy mob / object id spaces but not
/// the names).
fn entity_name(version: GameVersion, ty: EntityType) -> &'static str {
    let info: Option<&'static ghast_data::EntityInfo> = match (ty, version.caps().data) {
        (EntityType::Player, _) => return "player",
        #[cfg(feature = "v26_1")]
        (EntityType::Registry(_), DataSet::V26_1) => ghast_client::entity::v26_1::info(ty),
        #[cfg(feature = "v26_2")]
        (EntityType::Registry(_), DataSet::V26_2) => ghast_client::entity::v26_2::info(ty),
        #[cfg(feature = "v26_3")]
        (EntityType::Registry(_), DataSet::V26_3) => ghast_client::entity::v26_3::info(ty),
        #[cfg(feature = "v26_4")]
        (EntityType::Registry(_), DataSet::V26_4) => ghast_client::entity::v26_4::info(ty),
        #[cfg(feature = "v1_16_5")]
        (EntityType::Registry(_), _) => ghast_client::entity::v1_16_5::info(ty),
        #[cfg(feature = "v1_12_2")]
        (_, DataSet::V1_12) => ghast_client::entity::v1_12::info(ty),
        #[cfg(feature = "v1_8")]
        (_, DataSet::V1_8) => ghast_client::entity::v1_8::info(ty),
        _ => None,
    };
    info.map_or("", |i| i.name)
}

pub(crate) fn entity_info(ctx: &TickContext<'_>, id: i32) -> Option<EntityInfo> {
    let es = ctx.entities()?;
    let e = es.get(id)?;
    let [x, y, z] = e.position();
    Some(EntityInfo {
        id,
        name: entity_name(ctx.version(), e.entity_type()),
        class: e.class(),
        pos: Vec3::new(x, y, z),
        player_name: es.player_name(id).map(str::to_owned),
        item: item_of(ctx.version(), e),
        alive: e.is_alive(),
    })
}

/// An item entity's stack (id, count); 26.x stacks carry data components and come from the
/// version's own accessor.
fn item_of(version: GameVersion, e: &ghast_client::entity::Entity) -> Option<(i32, i32)> {
    if let Some(i) = e.item() {
        return Some((i.id, i.count));
    }
    // Only 26.x builds have component stacks; without a 26.x version there is nothing to ask.
    #[cfg(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    ))]
    {
        let stack = match version.caps().data {
            #[cfg(feature = "v26_1")]
            DataSet::V26_1 => ghast_client::entity::v26_1::item_stack(e),
            #[cfg(feature = "v26_2")]
            DataSet::V26_2 => ghast_client::entity::v26_2::item_stack(e),
            #[cfg(feature = "v26_3")]
            DataSet::V26_3 => ghast_client::entity::v26_3::item_stack(e),
            #[cfg(feature = "v26_4")]
            DataSet::V26_4 => ghast_client::entity::v26_4::item_stack(e),
            _ => None,
        };
        stack.map(|s| (s.id, s.count))
    }
    #[cfg(not(any(
        feature = "v26_1",
        feature = "v26_2",
        feature = "v26_3",
        feature = "v26_4"
    )))]
    {
        let _ = version;
        None
    }
}

impl Bot {
    /// The block at `pos`; `None` when its column is not loaded (never air by guess).
    ///
    /// ```no_run
    /// use ghast_client::BlockPos;
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(b) = bot.block_at(BlockPos::new(0, 63, 0)).await? {
    ///     println!("{}", b.name());
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn block_at(&self, pos: BlockPos) -> Result<Option<Block>, Error> {
        self.with(move |ctx| {
            let v = ctx.version();
            ctx.world()
                .raw_block(pos.x, pos.y, pos.z)
                .map(|raw| Block::new(v, raw))
        })
        .await
    }

    /// The world border as the client has it now: its centre, its size (diameter; between the
    /// old and the new one while it moves) and the size it moves to. A copy taken when asked
    /// (a tick without a question does nothing for it), so ask again to follow a moving one.
    /// `None` only for a session that keeps no world.
    ///
    /// The versions differ in which blocks of the edge count as inside (26.x: those whose lower
    /// corner is; before: those any part of which is).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(b) = bot.border().await? {
    ///     let ((x, z), half) = (b.center(), b.size() / 2.0);
    ///     let p = bot.pose().pos;
    ///     let left = half - (p.x - x).abs().max((p.z - z).abs());
    ///     println!("{left:.1} blocks to the border");
    ///     if b.target_size() < b.size() {
    ///         println!("it shrinks to {}", b.target_size());
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn border(&self) -> Result<Option<ghast_client::world::Border>, Error> {
        self.with(|ctx| ctx.world().border().copied()).await
    }

    /// Whether the block at `pos` is inside the world border as the client has it now, by the
    /// version's own rule for the blocks of the edge (see [`Bot::border`]): outside it the
    /// client digs and places nothing. `true` for a session that keeps no world.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// for ore in bot.find_blocks("diamond_ore", 32.0, 10).await? {
    ///     if bot.in_border(ore).await? {
    ///         println!("{ore:?} can be dug");
    ///     }
    /// }
    /// # Ok(()) }
    /// ```
    pub async fn in_border(&self, pos: BlockPos) -> Result<bool, Error> {
        self.with(move |ctx| ctx.world().in_border(pos)).await
    }

    /// Up to `count` blocks matching `what` within `max_distance` of the eyes, nearest first
    /// (loaded columns only, over the dimension's whole build height). `what` is a name, an array of names or a predicate on
    /// [`Block`]. The search runs inside one tick: keep `max_distance` modest (32 blocks is
    /// ~270k positions; all-air sections are skipped).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let ores = bot.find_blocks(|b: ghast_ext::Block| b.is_ore(), 32.0, 10).await?;
    /// let chests = bot.find_blocks("chest", 16.0, 1).await?;
    /// let logs = bot.find_blocks(["log", "log2"], 24.0, 64).await?;
    /// # Ok(()) }
    /// ```
    pub async fn find_blocks(
        &self,
        what: impl Into<BlockMatch>,
        max_distance: f64,
        count: usize,
    ) -> Result<Vec<BlockPos>, Error> {
        let m = what.into();
        self.with(move |ctx| {
            let eyes = ctx.eyes(ctx.pose());
            find_blocks(ctx, &m, eyes, max_distance, count)
        })
        .await
    }

    /// The nearest block matching `what` within `max_distance` (see [`Bot::find_blocks`]).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(chest) = bot.find_block("chest", 16.0).await? { /* ... */ }
    /// # Ok(()) }
    /// ```
    pub async fn find_block(
        &self,
        what: impl Into<BlockMatch>,
        max_distance: f64,
    ) -> Result<Option<BlockPos>, Error> {
        Ok(self
            .find_blocks(what, max_distance, 1)
            .await?
            .into_iter()
            .next())
    }

    /// Tracked entities (not the bot) within `radius` of the bot matching `pred`, nearest
    /// first. Needs [`ghast_client::Interests::ENTITIES`] ([`crate::Ext::interests`]);
    /// empty without it.
    ///
    /// A killed mob stays in the list until the server removes it: its body lies there for
    /// the 20-tick death animation (longer on a lagging server), as in vanilla, with
    /// [`EntityInfo::alive`] `false`. Filter on it when looking for something to fight.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let zombies = bot.find_entities(|e| e.name == "zombie" && e.alive, 16.0).await?;
    /// # Ok(()) }
    /// ```
    pub async fn find_entities<F>(&self, pred: F, radius: f64) -> Result<Vec<EntityInfo>, Error>
    where
        F: Fn(&EntityInfo) -> bool + Send + 'static,
    {
        self.with(move |ctx| {
            let me = ctx.pose().pos;
            let Some(es) = ctx.entities() else {
                return Vec::new();
            };
            let self_id = es.self_id();
            let ids: Vec<i32> = es
                .within([me.x, me.y, me.z], radius)
                .map(|e| e.id())
                .filter(|id| Some(*id) != self_id)
                .collect();
            let mut v: Vec<(f64, EntityInfo)> = ids
                .into_iter()
                .filter_map(|id| entity_info(ctx, id))
                .filter(|e| pred(e))
                .map(|e| {
                    let d = (e.pos.x - me.x).powi(2)
                        + (e.pos.y - me.y).powi(2)
                        + (e.pos.z - me.z).powi(2);
                    (d, e)
                })
                .collect();
            v.sort_by(|a, b| a.0.total_cmp(&b.0));
            v.into_iter().map(|(_, e)| e).collect()
        })
        .await
    }

    /// The nearest tracked entity within `radius` matching `pred` (see
    /// [`Bot::find_entities`]; dying bodies included unless `pred` checks
    /// [`EntityInfo::alive`]).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// let player = bot.nearest_entity(|e| e.name == "player", 32.0).await?;
    /// let target = bot.nearest_entity(|e| e.name == "zombie" && e.alive, 4.0).await?;
    /// # Ok(()) }
    /// ```
    pub async fn nearest_entity<F>(&self, pred: F, radius: f64) -> Result<Option<EntityInfo>, Error>
    where
        F: Fn(&EntityInfo) -> bool + Send + 'static,
    {
        Ok(self.find_entities(pred, radius).await?.into_iter().next())
    }

    /// A tracked entity by id.
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot, id: i32) -> Result<(), ghast_ext::Error> {
    /// if let Some(e) = bot.entity(id).await? { println!("{:?}", e.pos); }
    /// # Ok(()) }
    /// ```
    pub async fn entity(&self, id: i32) -> Result<Option<EntityInfo>, Error> {
        self.with(move |ctx| entity_info(ctx, id)).await
    }

    /// The player entity with this tab-list name (needs [`ghast_client::Interests::ENTITIES`]
    /// and [`ghast_client::Interests::PLAYER_LIST`]).
    ///
    /// ```no_run
    /// # async fn f(bot: ghast_ext::Bot) -> Result<(), ghast_ext::Error> {
    /// if let Some(p) = bot.player("Steve").await? { println!("Steve at {:?}", p.pos); }
    /// # Ok(()) }
    /// ```
    pub async fn player(&self, name: &str) -> Result<Option<EntityInfo>, Error> {
        let name = name.to_owned();
        self.with(move |ctx| {
            let es = ctx.entities()?;
            let id = es
                .iter()
                .filter(|e| e.is_player())
                .find(|e| {
                    es.player_name(e.id())
                        .is_some_and(|n| n.eq_ignore_ascii_case(&name))
                })?
                .id();
            entity_info(ctx, id)
        })
        .await
    }
}
