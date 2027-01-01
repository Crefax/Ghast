//! The world feed: turns what the bot knows (pose, world, entities, inventory, a few raw packets)
//! into protocol frames, once per client tick, shared by every page and recording.
//!
//! Cost model: nothing runs while nobody watches (the hub does not call the feed). While someone
//! watches, the feed builds ONE frame per tick (pose, entity moves, block changes, spawns …) and
//! hands the same bytes to every stream; chunk columns are encoded once (deflated off the tick
//! thread) and cached until a block in them changes, so a second viewer or a reload costs no
//! encoding.
//!
//! The feed only reads. It keeps a mirror of what the page was told (entities with their last
//! sent position, the last inventory, vitals, …), so a page that connects gets a snapshot without
//! waiting for a tick.

//!
//! A feed speaks one wire revision ([`Feed::revision`]): 2 (`docs/protocol.md`), or 1 for the page
//! of before, which goes once the page reads 2. What only revision 1 needs is behind `rev2`,
//! `map` and in `columns1`.

mod beings;
mod border;
mod columns;
mod columns1;
mod entities;
mod fx;
mod panels;
mod panels2;
mod world;

pub use columns::{ColumnJob, ColumnSlot, Encoded};

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use ghast_client::connect::Socks5Proxy;
use ghast_client::{GameVersion, Health, Pose, RawInbound};
use ghast_entity::{Entities, Entity};
use ghast_inventory::{Inventory, Stack};
use ghast_protocol::BlockPos;
use ghast_protocol::v1_8::play::clientbound as cb;

use self::columns::Cached;
use self::entities::{Known, People, write_move, write_move_zero};
use self::fx::Crack;
use crate::assets::versions::AssetVersion;
use crate::draw::{Board, Layer, Layers};
use crate::entities::{pitch_rad, yaw_rad};
use crate::protocol::{PROTOCOL, Particle, Writer, pose, s, write_particles};
use crate::protocol2::{self as p2, Pos};
use crate::skins::SkinStore;
use crate::tiles::draws_block_entity;
use crate::version::Version;
use crate::window::Window;

/// The clock of everything that goes to a page, in ms: the Unix time at the first call in this process,
/// and from there on evenly, whatever the computer's clock is set to meanwhile. (The page's clock sync
/// goes by it, and drops a pose that is older than the last one: with a clock that is set back the bot
/// would stand still.)
#[must_use]
pub fn now_ms() -> f64 {
    static CLOCK: OnceLock<Clock> = OnceLock::new();
    CLOCK.get_or_init(|| Clock::new(wall_ms())).ms()
}

/// The computer's clock, ms since the Unix epoch: for what people read. It can be set.
pub(crate) fn wall_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

/// Goes evenly from a time on.
struct Clock {
    start: f64,
    since: Instant,
}

impl Clock {
    fn new(start: f64) -> Self {
        Clock {
            start,
            since: Instant::now(),
        }
    }

    fn ms(&self) -> f64 {
        self.start + self.since.elapsed().as_secs_f64() * 1000.0
    }
}

/// What the feed reads from the bot during a tick. Implemented for ghast's `TickContext`; tests
/// implement it with a fake.
pub trait BotView {
    /// Client tick counter.
    fn tick(&self) -> u64;
    /// Protocol version of the session.
    fn version(&self) -> GameVersion;
    /// The bot's pose (feet position, look in degrees, motion per tick, flags).
    fn pose(&self) -> Pose;
    /// The bot's entity id.
    fn entity_id(&self) -> i32;
    /// Health, food, saturation.
    fn health(&self) -> Health;
    /// Selected hotbar slot.
    fn held_slot(&self) -> u8;
    /// Hotbar slot `0..9`.
    fn hotbar(&self, k: usize) -> Option<&Stack>;
    /// Armour: 0 head, 1 chest, 2 legs, 3 feet.
    fn armor(&self, a: usize) -> Option<&Stack>;
    /// The block being broken and its progress `0..=1`.
    fn mining(&self) -> Option<(BlockPos, f32)>;
    /// Blocks broken so far.
    fn broken(&self) -> u64;
    /// Arm swings sent so far, when the client counts them.
    fn swings(&self) -> Option<u64> {
        None
    }
    /// This tick's arm swing was the off hand's.
    fn swung_off_hand(&self) -> bool {
        false
    }
    /// Using the held item.
    fn using_item(&self) -> bool;
    /// Dimension name as the client keeps it.
    fn dimension(&self) -> &str;
    /// The world's time as the client counts it, for the page's daylight (1.8.9 sessions: read
    /// from the packets instead).
    fn world_time(&self) -> Option<ghast_client::WorldTime> {
        None
    }
    /// Whether a column is loaded.
    fn is_column_loaded(&self, cx: i32, cz: i32) -> bool;
    /// The number of loaded columns (`None`: not counted; the feed then looks every tick).
    fn loaded_columns(&self) -> Option<usize> {
        None
    }
    /// A column as it is now, cheap to take and free of the world (wire revision 2).
    fn column_snapshot(&self, cx: i32, cz: i32) -> Option<ghast_world::ColumnSnapshot> {
        let _ = (cx, cz);
        None
    }
    /// Raw block state (1.8 `id << 4 | meta`); `None` when not loaded.
    fn raw_block(&self, x: i32, y: i32, z: i32) -> Option<u32>;
    /// Direct column access, when the client offers it (faster than `raw_block`, with light
    /// and biomes when the world keeps them).
    fn column(&self, cx: i32, cz: i32) -> Option<&ghast_world::Column> {
        let _ = (cx, cz);
        None
    }
    /// The block entity at a block position as the server sent it (a banner's patterns, a player
    /// head's skin, a sign's text), when the client keeps them.
    fn block_entity_at(&self, x: i32, y: i32, z: i32) -> Option<&ghast_world::BlockEntity> {
        self.column(x >> 4, z >> 4)?.block_entity(x, y, z)
    }
    /// Tracked entities (`None` without entity tracking).
    fn entities(&self) -> Option<&Entities>;
    /// Block changes since the last tick.
    fn block_updates(&self) -> &[(BlockPos, u32)];
    /// Raw packets copied for the viewer since the last tick.
    fn raw(&self) -> &[RawInbound];
    /// Some block changes or raw packets since the last tick were dropped (too many at once):
    /// every column is read again.
    fn updates_lost(&self) -> bool {
        false
    }
    /// A join game happened since the last tick.
    fn joined(&self) -> bool;
    /// A respawn happened since the last tick.
    fn respawned(&self) -> bool;
    /// The dimension's build height `(min_y, height)` when it is not the fixed `0..256` (26.1).
    fn build_height(&self) -> Option<(i32, i32)> {
        None
    }
    /// The dimension's type (asked for once per world).
    fn dimension_info(&self) -> Option<ghast_client::DimensionInfo> {
        None
    }
    /// The biomes a column's ids name (asked for once per world).
    fn biome_registry(&self) -> Vec<ghast_client::BiomeEntry> {
        Vec::new()
    }
    /// The seed that blurs the borders of biomes in 4×4×4 cells.
    fn biome_zoom_seed(&self) -> Option<i64> {
        None
    }
    /// The world border as the client has it after this tick.
    fn border(&self) -> Option<&ghast_world::Border> {
        None
    }
    /// 26.1: the name of an enchantment registry id (`minecraft:sharpness`), from the server's
    /// registries.
    fn enchantment_name(&self, id: i32) -> Option<&str> {
        let _ = id;
        None
    }
    /// The bot's items and the window it has open, and the names of the server's registries.
    fn inventory(&self) -> Option<&Inventory> {
        None
    }
    /// The server opened a window since the last tick.
    fn window_opened(&self) -> bool {
        false
    }
    /// The numbers of the bot's HUD.
    fn status(&self) -> Option<p2::Status> {
        None
    }
    /// The bot's status effects.
    fn effects(&self) -> &[ghast_client::common::ActiveEffect] {
        &[]
    }
    /// The items that cool down.
    fn cooldowns(&self) -> Option<&ghast_client::cooldown::ItemCooldowns> {
        None
    }
    /// Boss bars, titles, the tab list's header and footer.
    fn hud(&self) -> Option<&ghast_client::hud::Hud> {
        None
    }
    fn teams(&self) -> Option<&ghast_client::teams::Teams> {
        None
    }
    fn scoreboard(&self) -> Option<&ghast_client::scoreboard::Scoreboard> {
        None
    }
    fn weather(&self) -> Option<ghast_client::common::Weather> {
        None
    }
    /// Chat messages since the last tick.
    fn chat(&self) -> &[ghast_client::ChatMessage] {
        &[]
    }
    /// The bot flies with an elytra.
    fn gliding(&self) -> bool {
        false
    }
    /// The bed the bot sleeps in.
    fn sleeping(&self) -> Option<[i32; 3]> {
        None
    }
}

/// `HELLO.assets`: the data set a page draws with, by its asset version (`26.4.1`).
pub(crate) fn asset_ref(id: &str) -> serde_json::Value {
    serde_json::json!({ "id": id, "manifest": format!("v2/{id}.json") })
}

/// Whether the page can show sessions of this version.
fn drawn(v: GameVersion) -> bool {
    v == GameVersion::V1_8_9 || crate::modern_map(v).is_some()
}

/// 1.8 packet ids read even while nobody watches (rare, small packets with lasting state:
/// weather and experience).
pub const RAW_ALWAYS_1_8: &[i32] = &[cb::id::GAME_STATE_CHANGE, cb::id::EXPERIENCE];

/// Every so many ticks nobody watches the feed notes who the players around are: a server takes the
/// tab entry of an NPC away again, and a page that comes later wants its skin and name.
const LOOK_TICKS: u64 = 5;

/// A large layer is told once in so many ticks at most: it goes out as a whole.
const LAYER_TICKS: u64 = 10;

/// What a page stream must do besides sending the tick frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Notice {
    /// The bot changed or left the game: drop everything, a snapshot follows.
    Reset,
    /// A column was (re)sent or changed under a cached encoding: send it again.
    ColumnChanged(i32, i32),
    /// The server unloaded a column: the page drops it too.
    ColumnUnloaded(i32, i32),
}

/// The output of one tick.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct TickFrames {
    /// Must reach every page (spawns, blocks …).
    pub reliable: Option<Bytes>,
    /// Revision 2: must reach the pages that want the channel ([`p2::channel`]).
    pub hud: Option<Bytes>,
    pub social: Option<Bytes>,
    /// May be dropped by a congested page (pose, moves).
    pub volatile: Option<Bytes>,
    /// Revision 2: particles; a channel, and may be dropped.
    pub fx: Option<Bytes>,
    pub notices: Vec<Notice>,
}

/// Feed options.
#[derive(Debug, Clone)]
pub struct FeedConfig {
    /// Shown on the page.
    pub account: String,
    /// Columns sent around the bot: a (2d − 1)² square.
    pub view_distance: i32,
    /// No time budget for copying columns (tests: the same columns every run).
    pub unbudgeted: bool,
    /// Whether the chat is kept for the page.
    pub chat: crate::ChatLog,
}

/// The feed. See the module docs.
pub struct Feed {
    cfg: FeedConfig,
    /// Wire revision 2 (else 1).
    rev2: bool,
    skins: Arc<SkinStore>,
    /// What skins are downloaded through.
    pub(crate) skin_proxy: Option<Socks5Proxy>,
    in_game: bool,
    /// A session is running (ticks arrive) even when the feed has not bound to it yet.
    live: bool,
    message: String,
    status: String,
    last_state: String,
    self_id: i32,
    dimension: String,
    has_sky: bool,
    /// A modern session: blocks, items and entities are mapped onto 1.8 ones (see
    /// [`crate::v26_1`]).
    modern: bool,
    /// The session version's modern mapping (with `modern`).
    map: Option<&'static crate::ModernMap>,
    /// The session's version (`None`: no session yet).
    game: Option<GameVersion>,
    /// Its names and packets, for revision 2.
    version: Option<&'static Version>,
    /// The lowest world row the page shows (page `y` = world `y − lo`; 0 for 1.8 and in revision
    /// 2, whose `y` is the world's).
    lo: i32,
    center: Option<(i32, i32)>,
    pose: Option<Pose>,
    reliable: Writer,
    // columns
    loaded: HashSet<(i32, i32)>,
    /// Counts up with every change of a column; a column that never changed is at
    /// `first_version`.
    versions: HashMap<(i32, i32), u32>,
    version_count: u32,
    first_version: u32,
    cache: HashMap<(i32, i32), Cached>,
    requests: VecDeque<(i32, i32)>,
    /// By skin URL being downloaded: the heads that show it.
    head_waits: HashMap<String, HashSet<Pos>>,
    /// The same for those that could not be downloaded, until it is time to try again.
    head_fails: HashMap<String, HashSet<Pos>>,
    /// Columns whose content changed since the last tick (pages are told then).
    changed_cols: HashSet<(i32, i32)>,
    /// Look which columns are loaded at the next tick.
    scan: bool,
    /// Where the bot was and how many columns were loaded when the feed last looked.
    scanned: Option<(i32, i32, Option<usize>)>,
    // per tick
    blocks: Vec<(i32, u8, i32, u16)>,
    /// Revision 2: changed blocks, block events, and where the block entity or the column's
    /// biomes changed.
    changes: Vec<(Pos, u16)>,
    block_events: Vec<(Pos, u8, u8)>,
    tiles_dirty: BTreeSet<Pos>,
    biomes_dirty: BTreeSet<(i32, i32)>,
    moved: Vec<i32>,
    known: HashMap<i32, Known>,
    ticks: u64,
    last_pose: Option<(Pose, u8)>,
    last_pose_at: f64,
    pose_msg: Option<Vec<u8>>,
    last_inv: Option<Vec<u8>>,
    /// 26.1: the `ITEMS` text message.
    last_items: Option<Vec<u8>>,
    last_self_looks: Option<Vec<u8>>,
    last_vitals: Option<Vec<u8>>,
    last_cracks: Option<Vec<u8>>,
    /// The cracks the page has.
    shown_cracks: Vec<Crack>,
    last_weather: Option<Vec<u8>>,
    last_weather_key: String,
    time_msg: Option<Vec<u8>>,
    /// Revision 2: the `WORLD` message.
    world_msg: Option<Vec<u8>>,
    /// Revision 2: the border as it was in the last tick (`None`: none worth a word), and what the
    /// pages were told of it.
    border: Option<ghast_world::Border>,
    border_msg: Option<Vec<u8>>,
    swings: Option<u64>,
    broken: u64,
    /// By miner: the block with its stage, and the tick of the packet.
    breaking: HashMap<i32, (Crack, u64)>,
    events: Vec<(u32, u8)>,
    estate_dirty: HashSet<i32>,
    /// Who lies in which bed, where a packet of its own says so (to 1.12.2).
    sleeping: HashMap<i32, [i32; 3]>,
    /// Revision 2: the bot as an entity.
    own: beings::Own,
    /// Skins of heads among the items that are on their way, and that one of them came.
    item_waits: HashSet<String>,
    items_again: bool,
    /// Those of them that could not be downloaded, until it is time to try again.
    item_fails: HashSet<String>,
    /// The same for the faces in the tab list, which are told with its next turn. (Apart from the
    /// items: on a full server faces come all the time, and items are read again all at once.)
    tab_waits: HashSet<String>,
    tab_again: bool,
    /// Revision 2: the panels, and the messages of their channels in this tick.
    panels: panels2::Panels,
    hud: Writer,
    social: Writer,
    /// The channels some stream reads ([`p2::channel`]).
    wanted: u32,
    chests: HashMap<(i32, i32, i32), u8>,
    chest_dirty: Vec<(i32, i32, i32, u8)>,
    particles: Vec<Particle>,
    /// One-offs every page gets (lightning; in revision 1 also explosions).
    fx: Writer,
    /// Revision 2, the channel `FX`.
    sprays: Vec<p2::Particles>,
    world_events: Vec<(Pos, i32, i32)>,
    blasts: Vec<p2::Blast>,
    // lasting state from raw packets
    time: Option<(f64, f64, f64)>,
    raining: bool,
    rain_level: f32,
    thunder_level: f32,
    xp: (i32, f32),
    /// By UUID: the profiles of the players around, and the bot's own (`me`).
    people: People,
    me: Option<u128>,
    /// Counts the looks at who is around.
    looks: u64,
    /// The state of the tab list the players were last compared with.
    tab_seen: Option<u64>,
    skin_sent: HashMap<u32, String>,
    skin_waits: HashSet<String>,
    /// Revision 2: what the bot's program draws, the layers the pages were told, and the board's
    /// counter then (`None`: nothing told in this world).
    pub(crate) board: Arc<Board>,
    drawn: Layers,
    drawn_at: Option<u64>,
    /// The tick a layer was last told in, for [`LAYER_TICKS`], and whether a large one waits.
    layers_told: HashMap<String, u64>,
    layers_wait: bool,
    /// Bytes produced (tick frames once, columns once).
    pub encoded_bytes: u64,
}

impl Feed {
    /// A feed for one bot.
    #[must_use]
    pub fn new(cfg: FeedConfig, skins: Arc<SkinStore>, revision: u32) -> Self {
        Feed {
            cfg,
            rev2: revision >= p2::PROTOCOL,
            skins,
            skin_proxy: None,
            in_game: false,
            live: false,
            message: String::new(),
            status: String::new(),
            last_state: String::new(),
            self_id: i32::MIN,
            dimension: String::new(),
            has_sky: true,
            modern: false,
            map: None,
            game: None,
            version: None,
            lo: 0,
            center: None,
            pose: None,
            reliable: Writer::with_capacity(1024),
            loaded: HashSet::new(),
            versions: HashMap::new(),
            version_count: 0,
            first_version: 0,
            cache: HashMap::new(),
            requests: VecDeque::new(),
            head_waits: HashMap::new(),
            head_fails: HashMap::new(),
            changed_cols: HashSet::new(),
            scan: false,
            scanned: None,
            blocks: Vec::new(),
            changes: Vec::new(),
            block_events: Vec::new(),
            tiles_dirty: BTreeSet::new(),
            biomes_dirty: BTreeSet::new(),
            moved: Vec::new(),
            known: HashMap::new(),
            ticks: 0,
            last_pose: None,
            last_pose_at: 0.0,
            pose_msg: None,
            last_inv: None,
            last_items: None,
            last_self_looks: None,
            last_vitals: None,
            last_cracks: None,
            shown_cracks: Vec::new(),
            last_weather: None,
            last_weather_key: String::new(),
            time_msg: None,
            world_msg: None,
            border: None,
            border_msg: None,
            swings: None,
            broken: 0,
            breaking: HashMap::new(),
            events: Vec::new(),
            estate_dirty: HashSet::new(),
            sleeping: HashMap::new(),
            own: beings::Own::default(),
            item_waits: HashSet::new(),
            items_again: false,
            item_fails: HashSet::new(),
            tab_waits: HashSet::new(),
            tab_again: false,
            panels: panels2::Panels::new(),
            hud: Writer::default(),
            social: Writer::default(),
            wanted: p2::channel::ALL,
            chests: HashMap::new(),
            chest_dirty: Vec::new(),
            particles: Vec::new(),
            fx: Writer::default(),
            sprays: Vec::new(),
            world_events: Vec::new(),
            blasts: Vec::new(),
            time: None,
            raining: false,
            rain_level: 0.0,
            thunder_level: 0.0,
            xp: (0, 0.0),
            people: People::new(),
            me: None,
            looks: 0,
            tab_seen: None,
            skin_sent: HashMap::new(),
            skin_waits: HashSet::new(),
            board: Arc::default(),
            drawn: Layers::new(),
            drawn_at: None,
            layers_told: HashMap::new(),
            layers_wait: false,
            encoded_bytes: 0,
        }
    }

    /// Starts anew: a panic may have left anything half done.
    pub(crate) fn renew(&mut self) {
        let mut new = Feed::new(self.cfg.clone(), Arc::clone(&self.skins), self.revision());
        new.skin_proxy = self.skin_proxy.take();
        new.board = Arc::clone(&self.board);
        new.status = std::mem::take(&mut self.status);
        new.message = std::mem::take(&mut self.message);
        // (an encoding still under way is of no use to it)
        new.version_count = self.version_count.wrapping_add(1);
        new.first_version = new.version_count;
        *self = new;
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &FeedConfig {
        &self.cfg
    }

    /// The wire revision it speaks.
    #[must_use]
    pub fn revision(&self) -> u32 {
        if self.rev2 { p2::PROTOCOL } else { PROTOCOL }
    }

    /// Whether the bot is in a world.
    #[must_use]
    pub fn in_game(&self) -> bool {
        self.in_game
    }

    /// The bot is in a world: bound (somebody watches) or seen in the unwatched ticks.
    #[must_use]
    pub fn session_in_game(&self) -> bool {
        self.in_game || self.live
    }

    /// The bot's chunk, `None` when not in game.
    #[must_use]
    pub fn center(&self) -> Option<(i32, i32)> {
        self.center
    }

    /// Whether a column is loaded (within the view range).
    #[must_use]
    pub fn has_column(&self, cx: i32, cz: i32) -> bool {
        self.loaded.contains(&(cx, cz))
    }

    /// Changes the status line shown on the page (sent with the next tick, or at once when
    /// not in game).
    pub fn set_status(&mut self, status: &str, message: &str) {
        self.status = status.to_string();
        self.message = message.to_string();
        self.write_state_if_changed();
    }

    fn state_json(&self) -> serde_json::Value {
        let message = if self.in_game || self.live {
            String::new()
        } else if self.message.is_empty() {
            "The bot is not in game".to_string()
        } else {
            self.message.clone()
        };
        let mut j = serde_json::json!({
            "inGame": self.in_game || self.live,
            "account": self.cfg.account,
            "message": message,
            "status": self.status,
        });
        // also here: a recording starts before the session, its HELLO names no game
        self.name_game(&mut j);
        j
    }

    /// What the page draws the session with (`HELLO` and `STATE`), once there is a session.
    fn name_game(&self, j: &mut serde_json::Value) {
        let Some(game) = self.game else { return };
        if self.rev2 {
            j["game"] = game.name().into();
            j["assets"] = asset_ref(AssetVersion::for_session(game).id);
        } else if self.modern {
            // The page draws it with the 1.8.9 assets (stand-ins are marked in ITEMS / ENTITY;
            // page y = world y - worldMinY).
            j["game"] = game.name().into();
            j["drawnWith"] = "1.8.9".into();
            j["worldMinY"] = self.lo.into();
        }
    }

    fn write_state_if_changed(&mut self) {
        let j = self.state_json();
        let key = j.to_string();
        if key != self.last_state {
            self.last_state = key;
            self.reliable.json(s::STATE, &j);
        }
    }

    /// The `HELLO` frame for a new page.
    #[must_use]
    pub fn hello(&self, mode: &str) -> Bytes {
        let mut w = Writer::with_capacity(256);
        let mut hello = serde_json::json!({
            "protocol": self.revision(),
            "account": self.cfg.account,
            "mode": mode,
            "viewDistance": self.cfg.view_distance,
            "now": now_ms(),
        });
        if !self.rev2 {
            hello["version"] = "1.8.8".into();
        } else {
            hello["build"] = crate::assets::page_build().into();
        }
        self.name_game(&mut hello);
        w.json(s::HELLO, &hello);
        Bytes::from(w.into_vec())
    }

    /// Takes reliable messages written outside a tick (state changes while not in game).
    pub fn take_reliable(&mut self) -> Option<Bytes> {
        (!self.reliable.is_empty()).then(|| Bytes::from(self.reliable.take()))
    }

    /// Ends the session: the next frames say "not in game".
    pub fn session_ended(&mut self, message: &str) -> TickFrames {
        let mut f = TickFrames::default();
        if self.in_game {
            self.unbind();
            f.notices.push(Notice::Reset);
        }
        self.live = false;
        self.people.clear();
        self.me = None;
        // (its ticks mean nothing in the next session)
        self.panels.chat.clear();
        self.message = message.to_string();
        self.write_state_if_changed();
        f.reliable = self.take_reliable();
        f
    }

    fn unbind(&mut self) {
        self.in_game = false;
        self.center = None;
        self.pose = None;
        self.loaded.clear();
        self.versions.clear();
        // an encoding of the old world still under way must not pass for one of the next
        self.version_count += 1;
        self.first_version = self.version_count;
        self.cache.clear();
        self.requests.clear();
        self.head_waits.clear();
        self.head_fails.clear();
        self.tab_seen = None;
        self.drawn.clear();
        self.drawn_at = None;
        self.layers_told.clear();
        self.layers_wait = false;
        self.changed_cols.clear();
        self.blocks.clear();
        self.changes.clear();
        self.block_events.clear();
        self.tiles_dirty.clear();
        self.biomes_dirty.clear();
        self.moved.clear();
        self.known.clear();
        self.last_pose = None;
        self.pose_msg = None;
        self.world_msg = None;
        self.border = None;
        self.border_msg = None;
        self.last_cracks = None;
        self.shown_cracks.clear();
        self.breaking.clear();
        self.events.clear();
        self.estate_dirty.clear();
        self.sleeping.clear();
        self.chests.clear();
        self.chest_dirty.clear();
        self.particles.clear();
        self.fx = Writer::default();
        self.sprays.clear();
        self.world_events.clear();
        self.blasts.clear();
        self.skin_sent.clear();
        self.skin_waits.clear();
        self.own = beings::Own::default();
        self.item_waits.clear();
        self.items_again = false;
        self.item_fails.clear();
        self.tab_waits.clear();
        self.tab_again = false;
    }

    /// Forgets everything (nobody watches any more).
    pub fn idle(&mut self) {
        let status = std::mem::take(&mut self.status);
        let message = std::mem::take(&mut self.message);
        self.unbind();
        self.last_inv = None;
        self.last_items = None;
        self.last_self_looks = None;
        self.last_vitals = None;
        self.last_weather = None;
        self.last_weather_key.clear();
        self.last_state.clear();
        self.panels.forget(p2::channel::ALL);
        if self.cfg.chat != crate::ChatLog::Always {
            self.panels.chat.clear();
        }
        (self.hud, self.social) = Default::default();
        self.reliable = Writer::with_capacity(1024);
        self.status = status;
        self.message = message;
    }

    // ---- raw packets that hold lasting state, read even while nobody watches -----------------

    /// A tick in which the viewer rests after a panic: the bot plays on all the same.
    pub(crate) fn rest(&mut self, v: &dyn BotView) {
        self.live = drawn(v.version());
    }

    /// Applies the raw packets of a tick while nobody watches (state only, no frames).
    pub fn observe(&mut self, v: &dyn BotView) {
        self.live = drawn(v.version());
        if self.live && !self.in_game {
            // the HELLO of a page that comes now already names the game
            self.set_session(v);
        }
        if self.rev2 && self.cfg.chat == crate::ChatLog::Always {
            self.panels.hear(v);
        }
        if self.rev2 && self.live && v.tick().is_multiple_of(LOOK_TICKS) {
            self.look_around(v);
        }
        if v.version() != GameVersion::V1_8_9 {
            return;
        }
        self.enter_world(v);
        for p in v.raw() {
            self.lasting(p);
        }
        // encodings only matter while someone watches
        self.changed_cols.clear();
        self.versions.clear();
        self.cache.clear();
    }

    /// Before a tick's packets: in a new world the weather starts clear (the server only says
    /// so when it rains).
    fn enter_world(&mut self, v: &dyn BotView) {
        let moved = v.dimension() != self.dimension;
        if moved {
            self.dimension = v.dimension().to_string();
        }
        if moved || v.joined() {
            self.raining = false;
            self.rain_level = 0.0;
            self.thunder_level = 0.0;
        }
    }

    /// The lasting-state part of a raw packet; returns false for packets it does not handle.
    fn lasting(&mut self, p: &RawInbound) -> bool {
        let mut r = ghast_protocol::Reader::new(&p.body);
        use ghast_protocol::Decode as _;
        match p.id {
            cb::id::GAME_STATE_CHANGE => {
                if let Ok(g) = cb::GameStateChange::decode(&mut r) {
                    match g.reason.0 {
                        1 => self.raining = true,
                        2 => self.raining = false,
                        7 => {
                            let was = self.rain_level > 0.0;
                            self.rain_level = g.game_mode;
                            if was != (g.game_mode > 0.0) {
                                self.raining = g.game_mode > 0.0;
                            }
                        }
                        8 => self.thunder_level = g.game_mode,
                        _ => {}
                    }
                }
            }
            cb::id::EXPERIENCE => {
                if let Ok(x) = cb::Experience::decode(&mut r) {
                    self.xp = (x.level, x.experience_bar);
                }
            }
            cb::id::UPDATE_SIGN | cb::id::TILE_ENTITY_DATA => {
                // the column carries its block entities: encode it again
                let at = if p.id == cb::id::UPDATE_SIGN {
                    cb::UpdateSign::decode(&mut r).map(|u| u.location)
                } else {
                    cb::TileEntityData::decode(&mut r).map(|t| t.location)
                };
                if let Ok(l) = at {
                    self.column_dirty(l.x >> 4, l.z >> 4);
                }
            }
            cb::id::MAP_CHUNK => {
                if let Ok(c) = cb::MapChunk::decode(&mut r) {
                    self.column_dirty(c.x, c.z);
                }
            }
            cb::id::MAP_CHUNK_BULK => {
                if let Ok(c) = cb::MapChunkBulk::decode(&mut r) {
                    for m in &c.meta {
                        self.column_dirty(m.x, m.z);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    /// A raw packet of a modern session (the ids are the version's own): a whole column or a
    /// drawn block entity, else an entity event.
    fn modern_packet(&mut self, m: &crate::ModernMap, id: i32, body: &Bytes, v: &dyn BotView) {
        if let Some((cx, cz)) = (m.column_of)(id, body) {
            self.column_dirty(cx, cz);
        } else if let Some(at) = (m.tile_at)(id, body) {
            let state = v.raw_block(at.x, at.y, at.z).unwrap_or(0);
            if draws_block_entity((m.block)(state)) {
                self.column_dirty(at.x >> 4, at.z >> 4);
            }
        } else if let Some((id, ev)) = (m.fx)(id, body) {
            self.event(id, ev);
        }
    }

    // ---- the tick ------------------------------------------------------------------------------

    /// One client tick while somebody watches.
    pub fn tick(&mut self, v: &dyn BotView) -> TickFrames {
        let mut out = TickFrames::default();
        if !drawn(v.version()) {
            // say so instead of showing a wrong world
            self.message =
                "Only 1.8.9, 1.12.2, 1.16.5 and 26.x sessions can be shown (26.x with its viewer feature)".into();
            self.live = false;
            if self.in_game {
                self.unbind();
                out.notices.push(Notice::Reset);
            }
            self.write_state_if_changed();
            out.reliable = self.take_reliable();
            return out;
        }
        if !self.in_game || v.joined() || v.entity_id() != self.self_id {
            if self.in_game {
                self.unbind();
            }
            out.notices.push(Notice::Reset);
            self.bind(v);
        } else if (v.respawned() && v.dimension() != self.dimension) || !self.keeps_window(v) {
            self.unbind();
            out.notices.push(Notice::Reset);
            self.bind(v);
        }
        self.write_state_if_changed();
        self.ticks += 1;
        let p = v.pose();
        self.pose = Some(p);
        // (a server can put the bot anywhere: no sum below may leave the numbers)
        let chunk = |v: f64| ((v.floor() as i64) >> 4).clamp(-1 << 27, 1 << 27) as i32;
        let c = (chunk(p.pos.x), chunk(p.pos.z));
        self.center = Some(c);

        for raw in v.raw() {
            if self.rev2 {
                if !self.world_packet(raw.id, &raw.body, v) {
                    self.moment(raw.id, &raw.body, v);
                }
                continue;
            }
            if let Some(m) = self.map {
                self.modern_packet(m, raw.id, &raw.body, v);
                continue;
            }
            if !self.lasting(raw) {
                self.fx_packet(raw, v);
            }
        }
        for &(pos, state) in v.block_updates() {
            self.block([pos.x, pos.y, pos.z], state);
        }
        if v.updates_lost() {
            self.all_columns_dirty();
        }
        self.scan |= v.respawned();
        self.scan_columns(v, &mut out.notices);
        for k in self.changed_cols.drain() {
            if self.loaded.contains(&k) {
                out.notices.push(Notice::ColumnChanged(k.0, k.1));
            }
        }
        self.poll_skins(v.entities(), &mut out.notices);
        if self.rev2 {
            self.own_being(v);
            self.panels(v);
        }
        self.entities(v);
        self.close_blocks(v);
        self.close_animation(v);
        if self.ticks.is_multiple_of(20) {
            // The client's own limit: nobody tells it that a miner left.
            let now = self.ticks;
            self.breaking.retain(|_, (_, at)| now - *at <= 400);
        }
        self.cracks(v);
        self.world_border(v);
        self.layers();
        if self.ticks.is_multiple_of(10) {
            self.skin_self(v.entities());
            if !self.rev2 {
                self.inventory(v, false);
                self.self_looks(v, false);
                self.vitals(v, false);
            }
        }
        if self.ticks.is_multiple_of(20) || self.time.is_none() {
            self.world_clock(v);
            self.time_message();
        }
        if self.ticks.is_multiple_of(5) {
            if let Some(w) = v.weather().filter(|_| self.rev2) {
                (self.rain_level, self.thunder_level) = (w.rain, w.thunder);
            }
            self.weather(false);
        }
        if self.ticks.is_multiple_of(200) {
            self.prune_far();
        }
        out.volatile = self.volatile_frame(v);
        out.fx = self.fx_frame();
        out.reliable = self.take_reliable();
        for (frame, w) in [
            (&mut out.hud, &mut self.hud),
            (&mut out.social, &mut self.social),
        ] {
            *frame = (!w.is_empty()).then(|| Bytes::from(w.take()));
        }
        let all = [&out.reliable, &out.hud, &out.social, &out.volatile, &out.fx];
        self.encoded_bytes += all
            .into_iter()
            .flatten()
            .map(|b| b.len() as u64)
            .sum::<u64>();
        out
    }

    /// The channels some stream reads from now on; one that is new is told from the beginning.
    pub fn want(&mut self, channels: u32) {
        let new = channels & !self.wanted;
        self.wanted = channels;
        if new != 0 {
            self.panels.forget(new);
        }
    }

    /// What the pages were told so far of these channels (nothing of one that nobody read).
    #[must_use]
    pub fn panels_snapshot(&self, channels: u32) -> Bytes {
        let mut w = Writer::default();
        if self.in_game {
            self.panels.snapshot(channels & self.wanted, &mut w);
        }
        Bytes::from(w.into_vec())
    }

    /// The session's version and, for revision 1, its mapping and the shown 256 rows.
    fn set_session(&mut self, v: &dyn BotView) {
        self.game = Some(v.version());
        self.version = crate::version::of(v.version());
        self.map = crate::modern_map(v.version());
        self.modern = self.map.is_some();
        self.lo = match self.map.filter(|_| !self.rev2) {
            Some(m) => {
                let h = v.build_height().unwrap_or(m.height);
                Window::around(v.pose().pos.y, h).lo
            }
            None => 0,
        };
    }

    /// Whether the bot is still inside the 256 rows revision 1 shows.
    fn keeps_window(&self, v: &dyn BotView) -> bool {
        if let Some(m) = self.map.filter(|_| !self.rev2) {
            let h = v.build_height().unwrap_or(m.height);
            return Window { lo: self.lo }.keeps(v.pose().pos.y, h);
        }
        true
    }

    /// A world height on the page (`None`: outside the shown rows).
    fn page_y(&self, y: i32) -> Option<u8> {
        u8::try_from(y - self.lo).ok()
    }

    /// A block state on the page (1.8 `id << 4 | meta`).
    fn page_state(&self, state: u32) -> u16 {
        if let Some(m) = self.map {
            return (m.block)(state);
        }
        state as u16
    }

    /// An inventory stack on the page (1.8 `id, meta`).
    fn page_item(&self, st: &Stack) -> (u16, u16) {
        if let Some(m) = self.map {
            // 1.12: the damage is the meta (also of blocks, wool …); later versions keep it in
            // NBT / the `damage` component (`Stack::damage` is 0).
            let d = if m.inventory == ghast_inventory::Version::V1_12 {
                i32::from(st.damage())
            } else {
                st.damage_value(m.inventory)
            };
            return (m.item)(st.id(), d.clamp(0, i32::from(i16::MAX)) as i16);
        }
        (st.id() as u16, st.damage() as u16)
    }

    fn bind(&mut self, v: &dyn BotView) {
        self.in_game = true;
        self.live = true;
        self.set_session(v);
        self.write_state_if_changed();
        self.scan = true;
        self.self_id = v.entity_id();
        self.enter_world(v);
        if self.rev2 {
            let mut w = Writer::with_capacity(1024);
            w.json(p2::s::WORLD, &world::world_json(v));
            self.reliable.bytes(w.as_slice());
            self.world_msg = Some(w.into_vec());
        }
        let d = self.dimension.as_str();
        self.has_sky = !(matches!(d, "-1" | "1") || d.contains("nether") || d.contains("the_end"));
        self.last_pose = None;
        self.last_inv = None;
        self.last_items = None;
        self.last_vitals = None;
        self.last_self_looks = None;
        self.swings = v.swings();
        self.broken = v.broken();
        if self.rev2 {
            self.panels.forget(p2::channel::ALL);
        } else {
            self.inventory(v, true);
            self.self_looks(v, true);
            self.vitals(v, true);
        }
        self.look_around(v);
        self.skin_self(v.entities());
    }

    /// Tells the layers the bot's program changed.
    fn layers(&mut self) {
        let changes = self.board.changes();
        if !self.rev2 || changes == 0 || self.drawn_at == Some(changes) && !self.layers_wait {
            return;
        }
        let first = self.drawn_at.replace(changes).is_none();
        let ticks = self.ticks;
        self.layers_told.retain(|_, at| *at + LAYER_TICKS > ticks);
        self.layers_wait = false;
        let now = self.board.layers();
        let mut rows = Vec::new();
        for (name, l) in &now {
            if self.drawn.get(name) == Some(l) {
                continue;
            }
            if l.large() && self.layers_told.contains_key(name) {
                self.layers_wait = true;
                continue;
            }
            self.layers_told.insert(name.clone(), ticks);
            rows.push((name.clone(), Some(Arc::clone(l))));
        }
        let gone = self.drawn.keys().filter(|name| !now.contains_key(*name));
        rows.extend(gone.map(|name| (name.clone(), None)));
        if rows.is_empty() {
            return;
        }
        let told = rows.iter().map(|(name, l)| (name, l.as_ref()));
        write_layers(&mut self.reliable, first, told);
        for (name, l) in rows {
            match l {
                Some(l) => self.drawn.insert(name, l),
                None => self.drawn.remove(&name),
            };
        }
    }

    fn volatile_frame(&mut self, v: &dyn BotView) -> Option<Bytes> {
        let mut w = Writer::with_capacity(256);
        let p = v.pose();
        let swung = match v.swings() {
            Some(n) => {
                let s = self.swings != Some(n);
                self.swings = Some(n);
                s
            }
            None => {
                let b = v.broken();
                let s = v.mining().is_some() || b != self.broken;
                self.broken = b;
                s
            }
        };
        let riding = v
            .entities()
            .and_then(Entities::me)
            .and_then(Entity::vehicle)
            .is_some();
        let flags = (if p.on_ground { pose::GROUND } else { 0 })
            | (if p.flying { pose::FLYING } else { 0 })
            | (if p.sneaking { pose::SNEAK } else { 0 })
            | (if p.sprinting { pose::SPRINT } else { 0 })
            | (if swung { pose::SWING } else { 0 })
            | (if v.using_item() { pose::USE } else { 0 })
            | (if riding { pose::RIDE } else { 0 })
            | (if self.rev2 && swung && v.swung_off_hand() {
                pose::OFF_HAND
            } else {
                0
            });
        let t = now_ms();
        let same = self.last_pose.is_some_and(|(lp, lf)| {
            lf == flags && lp.pos == p.pos && lp.yaw == p.yaw && lp.pitch == p.pitch
        });
        if !same || t - self.last_pose_at > 1000.0 {
            self.last_pose = Some((p, flags));
            self.last_pose_at = t;
            let mut m = Writer::with_capacity(64);
            let at = m.begin(s::POSE);
            m.f64(t)
                .u32(v.tick() as u32)
                .f64(p.pos.x)
                .f64(p.pos.y - f64::from(self.lo))
                .f64(p.pos.z)
                .f32(yaw_rad(p.yaw))
                .f32(pitch_rad(p.pitch))
                .u8(flags)
                .f32(p.motion.x as f32)
                .f32(p.motion.y as f32)
                .f32(p.motion.z as f32);
            m.end(at);
            w.bytes(m.as_slice());
            // the snapshot's pose never carries a one-off swing
            let mut keep = m.into_vec();
            keep[5 + 8 + 4 + 24 + 8] &= !(pose::SWING | pose::OFF_HAND);
            self.pose_msg = Some(keep);
        }
        if !self.particles.is_empty() {
            write_particles(&mut w, &self.particles);
            self.particles.clear();
        }
        if !self.fx.is_empty() {
            w.bytes(self.fx.as_slice());
            self.fx = Writer::default();
        }
        if !self.moved.is_empty() {
            self.moved.sort_unstable();
            self.moved.dedup();
            let ids = std::mem::take(&mut self.moved);
            let at = w.begin(s::MOVES);
            let n = ids.len().min(0xffff);
            w.u16(n as u16);
            for id in &ids[..n] {
                if let Some(k) = self.known.get(id) {
                    write_move(&mut w, *id as u32, k);
                } else {
                    write_move_zero(&mut w, *id as u32);
                }
            }
            w.end(at);
        }
        (!w.is_empty()).then(|| Bytes::from(w.into_vec()))
    }

    /// Everything a new page needs besides the columns: state, entities, inventory, vitals,
    /// time, weather, cracks, the pose.
    #[must_use]
    pub fn snapshot(&mut self) -> Bytes {
        self.snapshot_of(p2::channel::ALL)
    }

    /// The snapshot for a page that wants these channels ([`p2::channel`]).
    #[must_use]
    pub fn snapshot_of(&mut self, channels: u32) -> Bytes {
        // the next tick sends a fresh pose
        self.last_pose = None;
        let mut w = Writer::with_capacity(4096);
        w.json(s::STATE, &self.state_json());
        if self.in_game {
            for m in [&self.world_msg, &self.border_msg].into_iter().flatten() {
                w.bytes(m);
            }
            self.snapshot_entities(&mut w);
            self.panels.snapshot(self.wanted & channels, &mut w);
            self.snapshot_lids(&mut w);
            if !self.drawn.is_empty() {
                let all = self.drawn.iter().map(|(name, l)| (name, Some(l)));
                write_layers(&mut w, true, all);
            }
            for m in [
                &self.last_inv,
                &self.last_items,
                &self.last_self_looks,
                &self.last_vitals,
                &self.time_msg,
                &self.last_cracks,
                &self.pose_msg,
            ]
            .into_iter()
            .flatten()
            {
                w.bytes(m);
            }
            match &self.last_weather {
                Some(m) => w.bytes(m),
                None => {
                    let at = w.begin(s::WEATHER);
                    w.f32(0.0).f32(0.0);
                    w.end(at);
                    &mut w
                }
            };
        }
        Bytes::from(w.into_vec())
    }
}

fn write_layers<'a>(
    w: &mut Writer,
    clear: bool,
    layers: impl Iterator<Item = (&'a String, Option<&'a Arc<Layer>>)>,
) {
    let at = w.begin(p2::s::DRAW);
    w.bytes(&crate::draw::patch(clear, layers));
    w.end(at);
}

#[cfg(test)]
mod tests2;
#[cfg(test)]
mod tests_live;

#[cfg(test)]
mod tests {
    use super::panels::page_time;
    use super::*;
    use ghast_client::Vec3;

    /// A bot in an endless flat world.
    struct Fake {
        game: GameVersion,
        entity_id: i32,
        dimension: &'static str,
        updates_lost: bool,
        joined: bool,
        entities: Option<Entities>,
        /// The state below y 64.
        ground: u32,
    }

    impl Fake {
        fn new(game: GameVersion) -> Self {
            Fake {
                game,
                entity_id: 1,
                dimension: "minecraft:overworld",
                updates_lost: false,
                joined: false,
                entities: None,
                ground: 1 << 4,
            }
        }
    }

    impl BotView for Fake {
        fn tick(&self) -> u64 {
            0
        }
        fn version(&self) -> GameVersion {
            self.game
        }
        fn pose(&self) -> Pose {
            Pose {
                pos: Vec3::new(8.5, 65.0, 8.5),
                ..Pose::default()
            }
        }
        fn entity_id(&self) -> i32 {
            self.entity_id
        }
        fn health(&self) -> Health {
            Health::default()
        }
        fn held_slot(&self) -> u8 {
            0
        }
        fn hotbar(&self, _k: usize) -> Option<&Stack> {
            None
        }
        fn armor(&self, _a: usize) -> Option<&Stack> {
            None
        }
        fn mining(&self) -> Option<(BlockPos, f32)> {
            None
        }
        fn broken(&self) -> u64 {
            0
        }
        fn using_item(&self) -> bool {
            false
        }
        fn dimension(&self) -> &str {
            self.dimension
        }
        fn is_column_loaded(&self, _cx: i32, _cz: i32) -> bool {
            true
        }
        fn raw_block(&self, _x: i32, y: i32, _z: i32) -> Option<u32> {
            Some(if y < 64 { self.ground } else { 0 })
        }
        fn entities(&self) -> Option<&Entities> {
            self.entities.as_ref()
        }
        fn block_updates(&self) -> &[(BlockPos, u32)] {
            &[]
        }
        fn raw(&self) -> &[RawInbound] {
            &[]
        }
        fn updates_lost(&self) -> bool {
            self.updates_lost
        }
        fn joined(&self) -> bool {
            self.joined
        }
        fn respawned(&self) -> bool {
            true
        }
    }

    /// The bodies of the messages of type `ty` in a tick's reliable frame.
    fn sent(f: &TickFrames, ty: u8) -> Vec<Vec<u8>> {
        crate::protocol::messages(f.reliable.as_deref().unwrap_or_default())
            .map(Result::unwrap)
            .filter(|m| m.ty == ty)
            .map(|m| m.body.to_vec())
            .collect()
    }

    /// The clock of the wire starts with the computer's and does not ask it again: that may be set
    /// back while a page is open.
    #[test]
    fn the_wire_has_a_clock_of_its_own() {
        let c = Clock::new(wall_ms() + 30_000.0);
        let (first, wall) = (c.ms(), wall_ms());
        std::thread::sleep(std::time::Duration::from_millis(30));
        let went = c.ms() - first;
        assert!((29.0..5000.0).contains(&went), "{went}");
        assert!(c.ms() - wall > 29_000.0, "it does not follow");
        assert!((now_ms() - wall_ms()).abs() < 60_000.0, "ms since 1970");
        assert!(now_ms() <= now_ms());
    }

    #[test]
    fn a_day_that_stands_still_is_negative() {
        assert_eq!(page_time(Some(1000), 1.0), 1000.0);
        assert_eq!(page_time(Some(1000), 0.0), -1000.0);
        // 0 has no sign; the nether has no day
        assert_eq!(page_time(Some(0), 0.0), -1.0);
        assert_eq!(page_time(None, 0.0), -6000.0);
    }

    fn feed() -> Feed {
        let cfg = FeedConfig {
            account: "Bot".into(),
            view_distance: 2,
            unbudgeted: true,
            chat: crate::ChatLog::default(),
        };
        Feed::new(cfg, Arc::clone(SkinStore::global()), 1)
    }

    /// The raw packets a watched session asks the client for.
    fn asked(game: GameVersion) -> &'static [i32] {
        crate::version::of(game).unwrap().raw
    }

    /// The versions drawn through a mapping.
    fn mapped() -> Vec<GameVersion> {
        [
            GameVersion::V1_12_2,
            GameVersion::V1_16_5,
            GameVersion::V26_1,
            GameVersion::V26_2,
            GameVersion::V26_3,
            GameVersion::V26_4,
            GameVersion::V26_4_1,
        ]
        .into_iter()
        .filter(|&v| crate::modern_map(v).is_some())
        .collect()
    }

    /// The page names the session's own version, also one another version's mapping draws, and
    /// every 26.4.1 session has 26.4's mapping.
    #[test]
    fn the_page_names_the_sessions_version() {
        for game in mapped().into_iter().chain([GameVersion::V1_16_3]) {
            let mut feed = feed();
            feed.tick(&Fake::new(game));
            assert_eq!(feed.state_json()["game"], game.name());
        }
        let map = |v| crate::modern_map(v).map(std::ptr::from_ref);
        assert_eq!(map(GameVersion::V26_4_1), map(GameVersion::V26_4));
    }

    /// A chunk packet for a column the page has (a big change, a plugin's resend, an unload and
    /// a load within one tick) makes the page get that column again, on every version.
    #[test]
    fn a_resent_column_changes() {
        for game in mapped() {
            let (mut feed, bot) = (feed(), Fake::new(game));
            feed.tick(&bot);
            assert_eq!(feed.tick(&bot).notices, [], "{game:?}: nothing new");
            let id = match game {
                GameVersion::V1_12_2 => ghast_protocol::v1_12_2::play::clientbound::id::MAP_CHUNK,
                GameVersion::V1_16_5 => ghast_protocol::v1_16_5::play::clientbound::id::MAP_CHUNK,
                #[cfg(feature = "v26_1")]
                GameVersion::V26_1 => ghast_protocol::v26_1::play::clientbound::id::MAP_CHUNK,
                #[cfg(feature = "v26_2")]
                GameVersion::V26_2 => ghast_protocol::v26_2::play::clientbound::id::MAP_CHUNK,
                #[cfg(feature = "v26_3")]
                GameVersion::V26_3 => ghast_protocol::v26_3::play::clientbound::id::MAP_CHUNK,
                #[cfg(feature = "v26_4")]
                GameVersion::V26_4 | GameVersion::V26_4_1 => {
                    ghast_protocol::v26_4::play::clientbound::id::MAP_CHUNK
                }
                other => panic!("{other:?}"),
            };
            let map = crate::modern_map(game).unwrap();
            assert!(asked(game).contains(&id), "{game:?}: asked for");
            // x 1, z -1, then whatever the version sends
            let body = Bytes::from_static(&[0, 0, 0, 1, 0xff, 0xff, 0xff, 0xff, 1, 2, 3]);
            feed.modern_packet(map, id, &body, &bot);
            // cut off: ignored
            feed.modern_packet(map, id, &body.slice(..7), &bot);
            assert_eq!(
                feed.tick(&bot).notices,
                [Notice::ColumnChanged(1, -1)],
                "{game:?}"
            );
        }
    }

    /// A sign edited after its column was sent.
    #[test]
    fn an_edited_block_entity_changes_its_column() {
        use ghast_protocol::codec::encode_to_bytes;
        let location = BlockPos::new(-3, 70, 20); // column (-1, 1)
        let old = ghast_protocol::v1_12_2::play::clientbound::TileEntityData {
            location,
            action: 9,
            nbt_data: None,
        };
        let new = ghast_protocol::v1_16_5::play::clientbound::TileEntityData {
            location,
            action: 9,
            nbt_data: None,
        };
        for (game, id, body) in [
            (
                GameVersion::V1_12_2,
                ghast_protocol::v1_12_2::play::clientbound::id::TILE_ENTITY_DATA,
                encode_to_bytes(&old).unwrap().freeze(),
            ),
            (
                GameVersion::V1_16_5,
                ghast_protocol::v1_16_5::play::clientbound::id::TILE_ENTITY_DATA,
                encode_to_bytes(&new).unwrap().freeze(),
            ),
        ] {
            let (mut feed, bot) = (feed(), Fake::new(game));
            feed.tick(&bot);
            let map = crate::modern_map(game).unwrap();
            assert!(asked(game).contains(&id), "{game:?}: asked for");
            feed.modern_packet(map, id, &body, &bot);
            assert_eq!(
                feed.tick(&bot).notices,
                [Notice::ColumnChanged(-1, 1)],
                "{game:?}"
            );
        }
    }

    /// 26.x: a banner's, head's or sign's block entity sends its column again; those
    /// the page does not draw (a spawner's, a campfire's) do not.
    #[test]
    fn a_banner_block_entity_changes_its_column() {
        for game in mapped() {
            let map = crate::modern_map(game).unwrap();
            // (block entity packets of 1.12.2 and 1.16.5: the test above)
            let at = BlockPos::new(-3, 60, 20); // column (-1, 1)
            let packed = at.pack(ghast_protocol::types::PositionLayout::Xzy).unwrap();
            let body = Bytes::copy_from_slice(&packed.to_be_bytes());
            let Some(&id) = (asked(game).iter()).find(|&&id| (map.tile_at)(id, &body).is_some())
            else {
                assert!(map.legacy_types || map.height == (0, 256), "{game:?}");
                continue;
            };
            assert_eq!((map.tile_at)(id, &body), Some(at), "{game:?}");
            let state = |drawn: u16| (1..).find(|&s| (map.block)(s) >> 4 == drawn).unwrap();
            for (ground, sent) in [(176, true), (144, true), (63, true), (68, true), (1, false)] {
                let (mut feed, mut bot) = (feed(), Fake::new(game));
                bot.ground = state(ground);
                feed.tick(&bot);
                feed.modern_packet(map, id, &body, &bot);
                let want = sent.then_some(Notice::ColumnChanged(-1, 1));
                assert_eq!(
                    feed.tick(&bot).notices,
                    Vec::from_iter(want),
                    "{game:?} {ground}"
                );
            }
        }
    }

    /// Entity `id`, a 1.8 mob of `ty`, alone in the world.
    fn mob(id: i32, ty: u8) -> Entities {
        use ghast_protocol::v1_8::types::Vec3i16;
        let mut t = ghast_entity::v1_8::Tracker::new(ghast_entity::Config::default());
        let spawn = cb::SpawnEntityLiving {
            entity_id: id,
            r#type: ty,
            x: 0,
            y: 64 * 32,
            z: 0,
            yaw: 0,
            pitch: 0,
            head_pitch: 0,
            velocity: Vec3i16 { x: 0, y: 0, z: 0 },
            metadata: Vec::new(),
        };
        let body = ghast_protocol::codec::encode_to_bytes(&spawn).unwrap();
        t.apply_body(cb::id::SPAWN_ENTITY_LIVING, &body.freeze())
            .unwrap();
        (*t).clone()
    }

    /// An entity removed and another one spawned with its id between two ticks.
    #[test]
    fn a_reused_entity_id_is_a_new_entity() {
        let (mut feed, mut bot) = (feed(), Fake::new(GameVersion::V1_8_9));
        bot.entities = Some(mob(7, 54));
        assert_eq!(sent(&feed.tick(&bot), s::SPAWN).len(), 1);
        let same = feed.tick(&bot);
        assert!(sent(&same, s::SPAWN).is_empty() && sent(&same, s::REMOVE).is_empty());
        feed.sleeping.insert(7, [0; 3]);
        bot.entities = Some(mob(7, 50));
        let f = feed.tick(&bot);
        let order: Vec<u8> = crate::protocol::messages(f.reliable.as_ref().unwrap())
            .map(|m| m.unwrap().ty)
            .filter(|t| [s::SPAWN, s::REMOVE].contains(t))
            .collect();
        assert_eq!(order, [s::REMOVE, s::SPAWN]);
        let spawn = &sent(&f, s::SPAWN)[0];
        assert!(spawn.windows(7).any(|w| w == b"Creeper"), "{spawn:?}");
        assert!(feed.sleeping.is_empty(), "the old one's");
    }

    /// The skins of players that left are not kept (a session can last for weeks).
    #[test]
    fn profiles_go_with_their_players() {
        use ghast_protocol::v1_8::play::clientbound::id;
        let (mut feed, mut bot) = (feed(), Fake::new(GameVersion::V1_8_9));
        let config = ghast_entity::Config::default().with_skins(true);
        let mut t = ghast_entity::v1_8::Tracker::new(config);
        let uuid = 0x1234_u128;
        // add one player: name, one unsigned property, game mode, ping, no display name
        let mut info = vec![0, 1];
        info.extend(uuid.to_be_bytes());
        info.extend(b"\x03Eve\x01\x08textures\x04e30=\x00\x00\x00\x00");
        t.apply_body(id::PLAYER_INFO, &Bytes::from(info)).unwrap();
        let mut spawn = vec![9];
        spawn.extend(uuid.to_be_bytes());
        // position, rotation, held item, no metadata
        spawn.extend([0; 12]);
        spawn.extend([0, 0, 0, 0, 0x7f]);
        t.apply_body(id::NAMED_ENTITY_SPAWN, &Bytes::from(spawn))
            .unwrap();
        bot.entities = Some((*t).clone());
        feed.tick(&bot);
        assert_eq!(feed.people.len(), 1);
        bot.entities = Some(Entities::default());
        feed.tick(&bot);
        assert!(feed.people.is_empty());
    }

    /// A miner that left sends no end: its cracks go after the client's 400 ticks.
    #[test]
    fn cracks_nobody_ends_go_away() {
        let (mut feed, bot) = (feed(), Fake::new(GameVersion::V1_8_9));
        feed.tick(&bot);
        let (left, digs) = (BlockPos::new(1, 63, 2), BlockPos::new(3, 63, 4));
        feed.crack(8, left, 4);
        let count = |f: &TickFrames| sent(f, s::CRACKS).last().map(|m| m[0]);
        assert_eq!(count(&feed.tick(&bot)), Some(1));
        let mut gone = None;
        for t in 1..=500 {
            // (each packet starts its time again)
            if t % 100 == 0 {
                feed.crack(9, digs, 5);
            }
            let shown = count(&feed.tick(&bot));
            if t > 100 && shown == Some(1) {
                gone = Some(t);
                break;
            }
        }
        assert!(gone.is_some_and(|t| (400..=421).contains(&t)), "{gone:?}");
        assert_eq!(feed.breaking.keys().copied().collect::<Vec<_>>(), [9]);
    }

    /// Rain belongs to a world: a server says when it rains, never that it does not.
    #[test]
    fn a_new_world_starts_dry() {
        let rains = |feed: &mut Feed, bot: &Fake| {
            let mut last = None;
            for _ in 0..5 {
                last = sent(&feed.tick(bot), s::WEATHER).pop().or(last);
            }
            last.map(|m| m[..4] != [0; 4])
        };
        for unwatched in [false, true] {
            for reconnect in [false, true] {
                let (mut feed, mut bot) = (feed(), Fake::new(GameVersion::V1_8_9));
                feed.observe(&bot);
                (feed.raining, feed.rain_level) = (true, 1.0);
                assert_eq!(
                    rains(&mut feed, &bot),
                    Some(true),
                    "seen before the page came"
                );
                if reconnect {
                    bot.joined = true;
                } else {
                    bot.dimension = "-1";
                }
                if unwatched {
                    feed.idle();
                    feed.observe(&bot);
                } else {
                    feed.tick(&bot);
                }
                bot.joined = false;
                let now = rains(&mut feed, &bot);
                assert_ne!(now, Some(true), "{unwatched} {reconnect}");
                assert!(!feed.raining && feed.rain_level == 0.0);
            }
        }
    }

    /// Dropped updates: every shown column is read again.
    #[test]
    fn lost_updates_change_every_column() {
        for game in [GameVersion::V1_8_9, GameVersion::V1_12_2] {
            let (mut feed, mut bot) = (feed(), Fake::new(game));
            feed.tick(&bot);
            bot.updates_lost = true;
            let changed = feed.tick(&bot).notices;
            assert_eq!(changed.len(), 9, "{game:?}: {changed:?}");
            bot.updates_lost = false;
            assert_eq!(feed.tick(&bot).notices, [], "{game:?}");
        }
    }
}
