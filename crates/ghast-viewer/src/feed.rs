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

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use ghast_client::connect::Socks5Proxy;
use ghast_client::{GameVersion, Health, Pose, RawInbound};
use ghast_entity::{Entities, Entity, EntityClass, EntityType, Item, Metadata};
use ghast_inventory::Stack;
use ghast_protocol::BlockPos;
use ghast_protocol::v1_8::play::clientbound as cb;

use crate::entities::{
    display_name_in, estate_flags_in, kind_of, leather_color_nbt, looks_of_in, name_of_in,
    object_info, pitch_rad, size_of_entity_in, stack_of_in, variant_of_in, yaw_rad,
};
use crate::protocol::{
    Explosion, FX_EVENT, Looks, NO_COLOR, PROTOCOL, Particle, SELF, SectionIn, SignText, Sky, Tile,
    Writer, event, pose, s, skin_flag, write_explosion, write_looks, write_particles,
};
use crate::skins::{SkinStore, Textures, slim_by_uuid};
use crate::tiles::{
    add_block_entity, column_tiles, draws_block_entity, is_head_or_banner, sign_lines,
};
use crate::window::Window;

/// Wall clock in ms since the Unix epoch (the page's clock sync compares against it).
#[must_use]
pub fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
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
    /// 26.1: the name of an enchantment registry id (`minecraft:sharpness`), from the server's
    /// registries.
    fn enchantment_name(&self, id: i32) -> Option<&str> {
        let _ = id;
        None
    }
}

/// Whether the page can show sessions of this version.
fn drawn(v: GameVersion) -> bool {
    v == GameVersion::V1_8_9 || crate::modern_map(v).is_some()
}

/// 1.8 clientbound packet ids the feed reads while someone watches.
pub const RAW_WATCHED_1_8: &[i32] = &[
    cb::id::MAP_CHUNK,
    cb::id::MAP_CHUNK_BULK,
    cb::id::UPDATE_SIGN,
    cb::id::TILE_ENTITY_DATA,
    cb::id::BLOCK_BREAK_ANIMATION,
    cb::id::ANIMATION,
    cb::id::ENTITY_STATUS,
    cb::id::BLOCK_ACTION,
    cb::id::COLLECT,
    cb::id::WORLD_PARTICLES,
    cb::id::WORLD_EVENT,
    cb::id::EXPLOSION,
    cb::id::SPAWN_ENTITY_WEATHER,
    cb::id::UPDATE_TIME,
    cb::id::GAME_STATE_CHANGE,
    cb::id::BED,
    cb::id::EXPERIENCE,
];

/// 1.8 packet ids read even while nobody watches (rare, small packets with lasting state:
/// weather and experience).
pub const RAW_ALWAYS_1_8: &[i32] = &[cb::id::GAME_STATE_CHANGE, cb::id::EXPERIENCE];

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
    /// Must reach every page (spawns, blocks, inventory …).
    pub reliable: Option<Bytes>,
    /// May be dropped by a congested page (pose, moves, particles).
    pub volatile: Option<Bytes>,
    pub notices: Vec<Notice>,
}

/// Block light and sky light nibbles of a section (`None`: all 0 / no sky).
pub type SectionLight = (Option<Box<[u8; 2048]>>, Option<Box<[u8; 2048]>>);

/// A column whose body is to be encoded and deflated off the tick thread.
pub struct ColumnJob {
    pub cx: i32,
    pub cz: i32,
    pub version: u32,
    pub states: Vec<Option<Box<[u16; 4096]>>>,
    pub light: Vec<Option<SectionLight>>,
    pub biomes: Option<Box<[u8; 256]>>,
    pub has_sky: bool,
    pub signs: Vec<SignText>,
    pub tiles: Vec<crate::protocol::Tile>,
}

impl ColumnJob {
    /// The `CHUNK` message (column body deflated).
    #[must_use]
    pub fn encode(&self) -> Bytes {
        let mut sections: [Option<SectionIn<'_>>; 16] = [None; 16];
        for (y, st) in self.states.iter().enumerate().take(16) {
            let Some(st) = st else { continue };
            let light = self.light.get(y).and_then(Option::as_ref);
            sections[y] = Some(SectionIn {
                states: st,
                block_light: light.and_then(|l| l.0.as_deref()),
                sky: match light {
                    None => Sky::Full,
                    Some((_, None)) => Sky::Dark,
                    Some((_, Some(sky))) => Sky::Data(sky),
                },
            });
        }
        let body = crate::protocol::encode_column(
            &sections,
            self.biomes.as_deref(),
            self.has_sky,
            &self.signs,
            &self.tiles,
        );
        let z = deflate_raw(&body);
        let mut w = Writer::with_capacity(z.len() + 16);
        let at = w.begin(s::CHUNK);
        w.i32(self.cx).i32(self.cz).u8(1).bytes(&z);
        w.end(at);
        Bytes::from(w.into_vec())
    }
}

fn deflate_raw(b: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut e = flate2::write::DeflateEncoder::new(
        Vec::with_capacity(b.len() / 4 + 64),
        flate2::Compression::new(6),
    );
    // writing to a Vec cannot fail
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

/// A column's state in the cache.
#[derive(Debug, Clone)]
pub enum ColumnSlot {
    /// The current encoding.
    Ready(Bytes),
    /// Being encoded (or asked for; it is encoded at the next tick).
    Pending,
    /// Not loaded.
    Missing,
}

#[derive(Debug, Clone)]
enum Cached {
    Requested(u32),
    Encoding(u32),
    Done(u32, Bytes),
}

/// What the page was told about an entity, and what it was derived from.
#[derive(Debug, Clone)]
struct Known {
    seen: u64,
    pos: [f64; 3],
    rot: [f32; 3],
    item: (u16, u16),
    variant: u16,
    looks: Option<Looks>,
    estate: u32,
    meta: Metadata,
    equip: [Option<Item>; 5],
    vehicle: Option<i32>,
    skin: Option<String>,
    /// The SPAWN message (rewritten with the last position for a snapshot).
    kind: u8,
    name: String,
    label: String,
    size: (f32, f32),
    player: bool,
    ty: EntityType,
    uuid: u128,
    /// 26.1: the `ENTITY` text message.
    text: Option<Vec<u8>>,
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
}

/// A block being broken (x, y, z) and its stage (0 to 9).
type Crack = (i32, i32, i32, u8);

/// The feed. See the module docs.
pub struct Feed {
    cfg: FeedConfig,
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
    /// The session's game version name (`HELLO` / `STATE` of a modern session).
    game: &'static str,
    /// The lowest world row the page shows (page `y` = world `y − lo`; 0 for 1.8).
    lo: i32,
    center: Option<(i32, i32)>,
    pose: Option<Pose>,
    reliable: Writer,
    // columns
    loaded: HashSet<(i32, i32)>,
    versions: HashMap<(i32, i32), u32>,
    cache: HashMap<(i32, i32), Cached>,
    requests: VecDeque<(i32, i32)>,
    skull_waits: HashMap<String, Vec<(i32, i32)>>,
    /// Columns whose content changed since the last tick (pages are told then).
    changed_cols: HashSet<(i32, i32)>,
    // per tick
    blocks: Vec<(i32, u8, i32, u16)>,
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
    last_cracks_key: String,
    last_weather: Option<Vec<u8>>,
    last_weather_key: String,
    time_msg: Option<Vec<u8>>,
    swings: Option<u64>,
    broken: u64,
    /// By miner: the block with its stage, and the tick of the packet.
    breaking: HashMap<i32, (Crack, u64)>,
    events: Vec<(u32, u8)>,
    estate_dirty: HashSet<i32>,
    sleeping: HashSet<i32>,
    chests: HashMap<(i32, i32, i32), u8>,
    chest_dirty: Vec<(i32, i32, i32, u8)>,
    particles: Vec<Particle>,
    fx: Writer,
    // lasting state from raw packets
    time: Option<(f64, f64, f64)>,
    raining: bool,
    rain_level: f32,
    thunder_level: f32,
    xp: (i32, f32),
    /// Profile textures by UUID: the raw property (to see changes) and its parse.
    profiles: HashMap<u128, (Box<str>, Textures)>,
    skin_sent: HashMap<u32, String>,
    skin_waits: HashSet<String>,
    /// Bytes produced (tick frames once, columns once).
    pub encoded_bytes: u64,
}

const MAX_ENCODE_PER_TICK: usize = 8;
/// Time a tick may spend copying columns for encoding.
const ENCODE_BUDGET_US: u128 = 4000;

impl Feed {
    /// A feed for one bot.
    #[must_use]
    pub fn new(cfg: FeedConfig, skins: Arc<SkinStore>) -> Self {
        Feed {
            cfg,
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
            game: "1.8.9",
            lo: 0,
            center: None,
            pose: None,
            reliable: Writer::with_capacity(1024),
            loaded: HashSet::new(),
            versions: HashMap::new(),
            cache: HashMap::new(),
            requests: VecDeque::new(),
            skull_waits: HashMap::new(),
            changed_cols: HashSet::new(),
            blocks: Vec::new(),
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
            last_cracks_key: String::new(),
            last_weather: None,
            last_weather_key: String::new(),
            time_msg: None,
            swings: None,
            broken: 0,
            breaking: HashMap::new(),
            events: Vec::new(),
            estate_dirty: HashSet::new(),
            sleeping: HashSet::new(),
            chests: HashMap::new(),
            chest_dirty: Vec::new(),
            particles: Vec::new(),
            fx: Writer::default(),
            time: None,
            raining: false,
            rain_level: 0.0,
            thunder_level: 0.0,
            xp: (0, 0.0),
            profiles: HashMap::new(),
            skin_sent: HashMap::new(),
            skin_waits: HashSet::new(),
            encoded_bytes: 0,
        }
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &FeedConfig {
        &self.cfg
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
        if self.modern {
            // also here: a recording starts before the session, its HELLO names no game
            j["game"] = self.game.into();
            j["drawnWith"] = "1.8.9".into();
            j["worldMinY"] = self.lo.into();
        }
        j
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
            "protocol": PROTOCOL,
            "version": "1.8.8",
            "account": self.cfg.account,
            "mode": mode,
            "viewDistance": self.cfg.view_distance,
            "now": now_ms(),
        });
        if self.modern {
            // The game is 26.x; the page draws it with the 1.8.9 assets (stand-ins are marked
            // in ITEMS / ENTITY; page y = world y - worldMinY).
            hello["game"] = self.game.into();
            hello["drawnWith"] = "1.8.9".into();
            hello["worldMinY"] = self.lo.into();
        }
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
        self.cache.clear();
        self.requests.clear();
        self.skull_waits.clear();
        self.profiles.clear();
        self.changed_cols.clear();
        self.blocks.clear();
        self.moved.clear();
        self.known.clear();
        self.last_pose = None;
        self.pose_msg = None;
        self.last_cracks = None;
        self.last_cracks_key.clear();
        self.breaking.clear();
        self.events.clear();
        self.estate_dirty.clear();
        self.sleeping.clear();
        self.chests.clear();
        self.chest_dirty.clear();
        self.particles.clear();
        self.fx = Writer::default();
        self.skin_sent.clear();
        self.skin_waits.clear();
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
        self.reliable = Writer::with_capacity(1024);
        self.status = status;
        self.message = message;
    }

    // ---- raw packets that hold lasting state, read even while nobody watches -----------------

    /// Applies the raw packets of a tick while nobody watches (state only, no frames).
    pub fn observe(&mut self, v: &dyn BotView) {
        self.live = drawn(v.version());
        if v.version() != GameVersion::V1_8_9 {
            if self.live && !self.in_game {
                // the HELLO of a page that comes now already names the game
                self.set_modern(v);
            }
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

    /// A column's content changed: forget its encoding (pages are told at the next tick).
    fn column_dirty(&mut self, cx: i32, cz: i32) {
        *self.versions.entry((cx, cz)).or_insert(0) += 1;
        self.cache.remove(&(cx, cz));
        self.changed_cols.insert((cx, cz));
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
        let c = (
            (p.pos.x.floor() as i64 >> 4) as i32,
            (p.pos.z.floor() as i64 >> 4) as i32,
        );
        self.center = Some(c);

        for raw in v.raw() {
            if let Some(m) = self.map {
                self.modern_packet(m, raw.id, &raw.body, v);
                continue;
            }
            if !self.lasting(raw) {
                self.fx_packet(raw, v);
            }
        }
        for &(pos, state) in v.block_updates() {
            self.block(pos.x, pos.y, pos.z, state);
        }
        if v.updates_lost() {
            for (cx, cz) in self.loaded.clone() {
                self.column_dirty(cx, cz);
            }
        }
        self.scan_columns(v, &mut out.notices);
        for k in self.changed_cols.drain() {
            if self.loaded.contains(&k) {
                out.notices.push(Notice::ColumnChanged(k.0, k.1));
            }
        }
        self.poll_skins(v.entities(), &mut out.notices);
        self.entities(v);
        self.close_blocks();
        self.close_animation(v);
        if self.ticks.is_multiple_of(20) {
            // The client's own limit: nobody tells it that a miner left.
            let now = self.ticks;
            self.breaking.retain(|_, (_, at)| now - *at <= 400);
        }
        self.cracks(v, false);
        if self.ticks.is_multiple_of(10) {
            self.skin_self(v.entities());
            self.inventory(v, false);
            self.self_looks(v, false);
            self.vitals(v, false);
        }
        if self.ticks.is_multiple_of(20) || self.time.is_none() {
            self.world_clock(v);
            self.time_message();
        }
        if self.ticks.is_multiple_of(5) {
            self.weather(false);
        }
        if self.ticks.is_multiple_of(200) {
            self.prune_far();
        }
        out.volatile = self.volatile_frame(v);
        out.reliable = self.take_reliable();
        self.encoded_bytes += out.reliable.as_ref().map_or(0, |b| b.len() as u64)
            + out.volatile.as_ref().map_or(0, |b| b.len() as u64);
        out
    }

    /// A modern session: the version's mapping, its name and the shown 256 rows.
    fn set_modern(&mut self, v: &dyn BotView) {
        self.map = crate::modern_map(v.version());
        self.modern = self.map.is_some();
        if let Some(m) = self.map {
            self.game = v.version().name();
            let h = v.build_height().unwrap_or(m.height);
            self.lo = Window::around(v.pose().pos.y, h).lo;
        }
    }

    /// Modern: whether the bot is still inside the shown 256 rows.
    fn keeps_window(&self, v: &dyn BotView) -> bool {
        if let Some(m) = self.map {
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
        self.modern = false;
        self.map = None;
        self.lo = 0;
        if v.version() != GameVersion::V1_8_9 {
            self.set_modern(v);
        }
        self.self_id = v.entity_id();
        self.enter_world(v);
        let d = self.dimension.as_str();
        self.has_sky = !(matches!(d, "-1" | "1") || d.contains("nether") || d.contains("the_end"));
        self.last_pose = None;
        self.last_inv = None;
        self.last_items = None;
        self.last_vitals = None;
        self.last_self_looks = None;
        self.swings = v.swings();
        self.broken = v.broken();
        self.inventory(v, true);
        self.self_looks(v, true);
        self.vitals(v, true);
        self.skin_self(v.entities());
    }

    fn scan_columns(&mut self, v: &dyn BotView, notices: &mut Vec<Notice>) {
        let Some((bx, bz)) = self.center else { return };
        let vd = self.cfg.view_distance;
        let mut now = HashSet::with_capacity(self.loaded.len() + 8);
        for dx in -vd + 1..vd {
            for dz in -vd + 1..vd {
                let k = (bx + dx, bz + dz);
                if v.is_column_loaded(k.0, k.1) {
                    now.insert(k);
                    if !self.loaded.contains(&k) {
                        // the encoding of an earlier copy (if any) is stale
                        *self.versions.entry(k).or_insert(0) += 1;
                        self.cache.remove(&k);
                        self.changed_cols.remove(&k);
                        notices.push(Notice::ColumnChanged(k.0, k.1));
                    }
                }
            }
        }
        for &k in &self.loaded {
            if !now.contains(&k) && (k.0 - bx).abs() < vd && (k.1 - bz).abs() < vd {
                self.cache.remove(&k);
                notices.push(Notice::ColumnUnloaded(k.0, k.1));
            }
        }
        self.loaded = now;
    }

    /// The cache slot of a column, asking for an encoding when there is none.
    pub fn column(&mut self, cx: i32, cz: i32) -> ColumnSlot {
        let k = (cx, cz);
        if !self.loaded.contains(&k) {
            return ColumnSlot::Missing;
        }
        let version = self.versions.get(&k).copied().unwrap_or(0);
        match self.cache.get(&k) {
            Some(Cached::Done(v, f)) if *v == version => ColumnSlot::Ready(f.clone()),
            Some(Cached::Requested(v) | Cached::Encoding(v)) if *v == version => {
                ColumnSlot::Pending
            }
            _ => {
                self.cache.insert(k, Cached::Requested(version));
                self.requests.push_back(k);
                ColumnSlot::Pending
            }
        }
    }

    /// Whether `frame` is still the current encoding of the column.
    #[must_use]
    pub fn is_current(&self, cx: i32, cz: i32, frame: &Bytes) -> bool {
        let version = self.versions.get(&(cx, cz)).copied().unwrap_or(0);
        matches!(self.cache.get(&(cx, cz)), Some(Cached::Done(v, f)) if *v == version && f.as_ptr() == frame.as_ptr())
    }

    /// Copies the requested columns out of the world (within the tick's time budget) for
    /// encoding.
    pub fn take_jobs(&mut self, v: &dyn BotView) -> Vec<ColumnJob> {
        let mut jobs = Vec::new();
        let t0 = std::time::Instant::now();
        while let Some(k) = self.requests.pop_front() {
            let version = self.versions.get(&k).copied().unwrap_or(0);
            if !matches!(self.cache.get(&k), Some(Cached::Requested(r)) if *r == version) {
                continue;
            }
            if !self.loaded.contains(&k) {
                self.cache.remove(&k);
                continue;
            }
            jobs.push(self.snapshot_column(v, k.0, k.1, version));
            self.cache.insert(k, Cached::Encoding(version));
            if jobs.len() >= MAX_ENCODE_PER_TICK
                || (!self.cfg.unbudgeted && t0.elapsed().as_micros() > ENCODE_BUDGET_US)
            {
                break;
            }
        }
        jobs
    }

    /// An encoding finished: keeps it when the column did not change meanwhile (else asks again).
    /// Returns whether pages may have something new to send.
    pub fn finish(&mut self, cx: i32, cz: i32, version: u32, frame: Bytes) -> bool {
        let k = (cx, cz);
        let current = self.versions.get(&k).copied().unwrap_or(0);
        match self.cache.get(&k) {
            Some(Cached::Encoding(v)) if *v == version && version == current => {
                self.encoded_bytes += frame.len() as u64;
                self.cache.insert(k, Cached::Done(version, frame));
                true
            }
            Some(Cached::Encoding(v)) if *v == version => {
                // changed while encoding: again at the next tick
                if self.loaded.contains(&k) {
                    self.cache.insert(k, Cached::Requested(current));
                    self.requests.push_back(k);
                } else {
                    self.cache.remove(&k);
                }
                false
            }
            _ => false,
        }
    }

    fn snapshot_column(&mut self, v: &dyn BotView, cx: i32, cz: i32, version: u32) -> ColumnJob {
        let mut states: Vec<Option<Box<[u16; 4096]>>> = vec![None; 16];
        let mut light = vec![None; 16];
        let mut biomes = None;
        // heads, banners and signs (page y, z, x as in a section's index) and their own states
        let mut drawn: Vec<(usize, u32)> = Vec::new();
        if let Some(col) = v.column(cx, cz) {
            // 1.8.9 states are the page's; 1.12.2 / 1.16.5 ones are mapped onto them
            let map = self.map;
            for (y, slot) in states.iter_mut().enumerate() {
                let Some(sec) = col.section(y) else { continue };
                let mut st = Box::new([0u16; 4096]);
                match map {
                    None => sec.for_each(|i, s| st[i] = s),
                    Some(m) => sec.for_each(|i, s| {
                        st[i] = (m.block)(u32::from(s));
                        if draws_block_entity(st[i]) {
                            drawn.push((y << 12 | i, u32::from(s)));
                        }
                    }),
                }
                *slot = Some(st);
            }
            match col.biomes() {
                ghast_world::Biomes::Legacy(b) => biomes = Some(b.clone()),
                // 1.16.5: the cells at sea level (the page has one biome per x, z)
                ghast_world::Biomes::Cells(c) => {
                    let mut b = Box::new([0u8; 256]);
                    for (i, v) in b.iter_mut().enumerate() {
                        let (x, z) = (i & 15, i >> 4);
                        let id = c[(16 << 4) | ((z >> 2) << 2) | (x >> 2)];
                        *v = u8::try_from(id).unwrap_or(1);
                    }
                    biomes = Some(b);
                }
                _ => {}
            }
            let base_y = 0;
            for (y, l) in light.iter_mut().enumerate() {
                if states[y].is_none() {
                    continue;
                }
                let yy = base_y + (y as i32) * 16;
                if col.block_light(0, yy, 0).is_none() {
                    continue;
                }
                let mut block = Box::new([0u8; 2048]);
                let mut sky = self.has_sky.then(|| Box::new([0u8; 2048]));
                for i in 0..4096usize {
                    let (x, yi, z) = ((i & 15) as i32, (i >> 8) as i32, ((i >> 4) & 15) as i32);
                    let b = col.block_light(x, yy + yi, z).unwrap_or(0);
                    block[i >> 1] |= if i & 1 == 0 { b } else { b << 4 };
                    if let Some(sky) = sky.as_mut() {
                        let s = col.sky_light(x, yy + yi, z).unwrap_or(15);
                        sky[i >> 1] |= if i & 1 == 0 { s } else { s << 4 };
                    }
                }
                *l = Some((Some(block), sky));
            }
        } else {
            let (x0, z0) = (cx * 16, cz * 16);
            for (sy, slot) in states.iter_mut().enumerate() {
                let mut st = Box::new([0u16; 4096]);
                let mut any = false;
                for (i, s) in st.iter_mut().enumerate() {
                    let (x, y, z) = (
                        x0 + (i & 15) as i32,
                        (sy * 16 + (i >> 8)) as i32 + self.lo,
                        z0 + ((i >> 4) & 15) as i32,
                    );
                    let own = v.raw_block(x, y, z).unwrap_or(0);
                    let raw = self.page_state(own);
                    any |= raw != 0;
                    *s = raw;
                    if draws_block_entity(raw) {
                        drawn.push((sy << 12 | i, own));
                    }
                }
                if any {
                    *slot = Some(st);
                }
            }
        }
        let skins = Arc::clone(&self.skins);
        let mut waits = Vec::new();
        let block_name = |id: i32| {
            u8::try_from(id)
                .ok()
                .and_then(ghast_data::v1_8::Block::from_id)
                .map(ghast_data::v1_8::Block::name)
        };
        let mut skin = |url: &str| {
            if let Some(p) = skins.ready(url) {
                return p;
            }
            if skins.load_via(url, false, self.skin_proxy.as_ref()) {
                waits.push(url.to_string());
            }
            String::new()
        };
        let column = v.column(cx, cz);
        let (mut signs, mut tiles) = (Vec::new(), Vec::new());
        if let Some(tile) = self.map.and_then(|m| m.tile) {
            // the state says what stands there, the block entity only adds to it
            for (i, own) in drawn {
                let (x, y, z) = (i & 15, i >> 8, (i >> 4) & 15);
                let at = (cx * 16 + x as i32, y as i32 + self.lo, cz * 16 + z as i32);
                let be = v.block_entity_at(at.0, at.1, at.2);
                let (x, y, z) = (x as u8, y as u8, z as u8);
                // before 1.20.2 (the versions with a `column`) the NBT root has a name
                let named = column.is_some();
                if let Some(mut kind) = tile(own) {
                    if let Some(be) = be {
                        add_block_entity(&mut kind, be, named, &mut skin);
                    }
                    tiles.push(Tile { x, y, z, kind });
                } else if let Some(lines) = be.and_then(|be| sign_lines(be, named)) {
                    signs.push(SignText { x, y, z, lines });
                }
            }
        } else if let Some(col) = column {
            (signs, tiles) = column_tiles(col, block_name, &mut skin);
        }
        for u in waits {
            let list = self.skull_waits.entry(u).or_default();
            if !list.contains(&(cx, cz)) {
                list.push((cx, cz));
            }
        }
        ColumnJob {
            cx,
            cz,
            version,
            states,
            light,
            biomes,
            has_sky: self.has_sky,
            signs,
            tiles,
        }
    }

    /// Forgets cached encodings of columns no page can see any more.
    fn prune_far(&mut self) {
        let Some((bx, bz)) = self.center else { return };
        let far = |k: &(i32, i32)| (k.0 - bx).abs().max((k.1 - bz).abs()) > 13;
        self.cache.retain(|k, _| !far(k));
        self.versions.retain(|k, _| !far(k));
    }

    // ---- blocks ---------------------------------------------------------------------------------

    fn block(&mut self, x: i32, y: i32, z: i32, state: u32) {
        // a block that changed is not being broken any more
        self.breaking
            .retain(|_, (c, _)| !(c.0 == x && c.1 == y && c.2 == z));
        let Some(yy) = self.page_y(y) else { return };
        let st = self.page_state(state);
        self.blocks.push((x, yy, z, st));
        let k = (x >> 4, z >> 4);
        if is_head_or_banner(st) && self.map.is_some_and(|m| m.tile.is_some()) {
            // what it is goes with the column (before 1.13 a block entity packet follows)
            self.column_dirty(k.0, k.1);
            return;
        }
        *self.versions.entry(k).or_insert(0) += 1;
        self.cache.remove(&k);
    }

    fn close_blocks(&mut self) {
        if self.blocks.is_empty() {
            return;
        }
        for part in self.blocks.chunks(0xffff) {
            let at = self.reliable.begin(s::BLOCKS);
            self.reliable.u16(part.len() as u16);
            for &(x, y, z, st) in part {
                self.reliable.i32(x).u8(y).i32(z).u16(st);
            }
            self.reliable.end(at);
        }
        self.blocks.clear();
    }

    // ---- entities ------------------------------------------------------------------------------

    fn entities(&mut self, v: &dyn BotView) {
        let Some(ents) = v.entities() else {
            return;
        };
        let stamp = self.ticks;
        let me = v.entity_id();
        let lo = f64::from(self.lo);
        for e in ents.iter() {
            if e.id() == me {
                continue;
            }
            let id = e.id();
            let mut respawn = false;
            match self.known.get_mut(&id) {
                Some(k) if k.ty == e.entity_type() && k.uuid == e.uuid().as_u128() => {
                    k.seen = stamp;
                    let p = e.position();
                    let p = [p[0], p[1] - lo, p[2]];
                    let rot = [e.yaw(), e.pitch(), e.head_yaw()];
                    if p != k.pos || rot != k.rot {
                        k.pos = p;
                        k.rot = rot;
                        self.moved.push(id);
                    }
                    let equip_changed = (0..5).any(|i| e.equipment(i) != k.equip[i].as_ref());
                    if equip_changed || e.metadata() != &k.meta {
                        k.meta = e.metadata().clone();
                        for (i, slot) in k.equip.iter_mut().enumerate() {
                            *slot = e.equipment(i).cloned();
                        }
                        let variant = variant_of_in(e, self.map);
                        if variant != k.variant {
                            // a new variant (slime size, sheared sheep …): spawn it again
                            respawn = true;
                        } else {
                            let looks = looks_of_in(e, self.map);
                            if looks != k.looks {
                                write_looks(
                                    &mut self.reliable,
                                    id as u32,
                                    looks.as_ref().unwrap_or(&Looks::default()),
                                );
                                k.looks = looks;
                            }
                            let st = stack_of_in(e, self.map);
                            if st != k.item {
                                k.item = st;
                                let at = self.reliable.begin(s::EQUIP);
                                self.reliable.u32(id as u32).u16(st.0).u16(st.1);
                                self.reliable.end(at);
                            }
                            if self.modern {
                                let text = self.map.and_then(|m| (m.entity_text)(e)).map(|j| {
                                    let mut w = Writer::with_capacity(128);
                                    w.json(s::ENTITY, &j);
                                    w.into_vec()
                                });
                                if text != k.text {
                                    if let Some(t) = &text {
                                        self.reliable.bytes(t);
                                    }
                                    k.text = text;
                                }
                            }
                        }
                        self.estate_dirty.insert(id);
                    }
                    if e.vehicle() != k.vehicle {
                        k.vehicle = e.vehicle();
                        self.estate_dirty.insert(id);
                    }
                    if k.player {
                        let uuid = k.uuid;
                        self.refresh_profile(uuid, ents.player_info(&e.uuid()));
                        let key = self.skin_key(uuid);
                        let Some(k) = self.known.get_mut(&id) else {
                            continue;
                        };
                        if Some(&key) != k.skin.as_ref() {
                            k.skin = Some(key.clone());
                            self.write_skin(id as u32, &key);
                        }
                    }
                }
                // The id's first entity, or (removed and spawned within the tick) its next one.
                other => {
                    if other.is_some() {
                        self.forget(&[id]);
                    }
                    self.spawn(e, ents, stamp);
                    self.estate_dirty.insert(id);
                }
            }
            if respawn {
                self.spawn(e, ents, stamp);
            }
        }
        let gone: Vec<i32> = self
            .known
            .iter()
            .filter(|(_, k)| k.seen != stamp)
            .map(|(id, _)| *id)
            .collect();
        if !gone.is_empty() {
            self.forget(&gone);
        }
    }

    /// Entities that are gone: tells the page and drops what is known about them.
    fn forget(&mut self, gone: &[i32]) {
        let at = self.reliable.begin(s::REMOVE);
        self.reliable.u16(gone.len().min(0xffff) as u16);
        for id in gone.iter().take(0xffff) {
            self.reliable.u32(*id as u32);
        }
        self.reliable.end(at);
        for id in gone {
            if let Some(k) = self.known.remove(id).filter(|k| k.player) {
                self.profiles.remove(&k.uuid);
            }
            self.moved.retain(|m| m != id);
            self.estate_dirty.remove(id);
            self.sleeping.remove(id);
            self.skin_sent.remove(&(*id as u32));
        }
    }

    fn spawn(&mut self, e: &Entity, ents: &Entities, stamp: u64) {
        let id = e.id();
        let player = e.class() == EntityClass::Player;
        let label = if player {
            ents.player_info(&e.uuid())
                .map(|p| p.name.to_string())
                .unwrap_or_default()
        } else if object_info(e).is_some() {
            String::new()
        } else {
            display_name_in(e, self.map).to_string()
        };
        let looks = looks_of_in(e, self.map);
        let mut k = Known {
            seen: stamp,
            pos: self.page_pos(e.position()),
            rot: [e.yaw(), e.pitch(), e.head_yaw()],
            item: stack_of_in(e, self.map),
            variant: variant_of_in(e, self.map),
            looks,
            estate: self.known.get(&id).map_or(0, |k| k.estate),
            meta: e.metadata().clone(),
            equip: std::array::from_fn(|i| e.equipment(i).cloned()),
            vehicle: e.vehicle(),
            skin: None,
            kind: kind_of(e),
            name: name_of_in(e, self.map),
            label,
            size: size_of_entity_in(e, self.map),
            player,
            ty: e.entity_type(),
            uuid: e.uuid().as_u128(),
            text: self.entity_text(e),
        };
        write_spawn(&mut self.reliable, id as u32, &k);
        if let Some(t) = &k.text {
            self.reliable.bytes(t);
        }
        if player {
            self.refresh_profile(k.uuid, ents.player_info(&e.uuid()));
            let key = self.skin_key(k.uuid);
            self.write_skin(id as u32, &key);
            k.skin = Some(key);
        }
        self.known.insert(id, k);
    }

    /// 26.1: the `ENTITY` text message of an entity.
    fn entity_text(&self, e: &Entity) -> Option<Vec<u8>> {
        if let Some(m) = self.map {
            let j = (m.entity_text)(e)?;
            let mut w = Writer::with_capacity(128);
            w.json(s::ENTITY, &j);
            return Some(w.into_vec());
        }
        let _ = e;
        None
    }

    /// An entity position on the page.
    fn page_pos(&self, p: [f64; 3]) -> [f64; 3] {
        [p[0], p[1] - f64::from(self.lo), p[2]]
    }

    /// `flags|skin|cape` of a profile (the paths '' until downloaded; downloads are started).
    fn skin_key(&mut self, uuid: u128) -> String {
        let (textures, slim_default) = match self.profiles.get(&uuid) {
            Some((_, t)) => (Some(t.clone()), slim_by_uuid(uuid)),
            None => (None, slim_by_uuid(uuid)),
        };
        self.textures_key(textures.as_ref(), slim_default)
    }

    fn textures_key(&mut self, t: Option<&Textures>, slim_default: bool) -> String {
        let slim = match t {
            Some(t) if t.skin.is_some() => t.slim,
            _ => slim_default,
        };
        let mut path = |url: Option<&String>, cape: bool| -> String {
            let Some(url) = url else { return String::new() };
            if let Some(p) = self.skins.ready(url) {
                return p;
            }
            if (self.skins).load_via(url, cape, self.skin_proxy.as_ref()) {
                self.skin_waits.insert(url.clone());
            }
            String::new()
        };
        let skin = path(t.and_then(|t| t.skin.as_ref()), false);
        let cape = path(t.and_then(|t| t.cape.as_ref()), true);
        format!("{}|{skin}|{cape}", if slim { skin_flag::SLIM } else { 0 })
    }

    fn write_skin(&mut self, id: u32, key: &str) {
        self.skin_sent.insert(id, key.to_string());
        write_skin_msg(&mut self.reliable, id, key);
    }

    /// Refreshes the profile textures of `uuid` from the tab list (parsed only on change).
    fn refresh_profile(&mut self, uuid: u128, info: Option<&ghast_entity::PlayerInfo>) {
        let raw = info.and_then(|i| i.textures.as_deref());
        match raw {
            Some(r) => {
                if self.profiles.get(&uuid).is_none_or(|(old, _)| **old != *r) {
                    let t = crate::skins::parse_textures(r).unwrap_or_default();
                    self.profiles.insert(uuid, (r.into(), t));
                }
            }
            None => {
                self.profiles.remove(&uuid);
            }
        }
    }

    fn skin_self(&mut self, ents: Option<&Entities>) {
        let name = self.cfg.account.clone();
        let mine = ents.and_then(|e| {
            e.players()
                .find(|(_, p)| *p.name == *name)
                .map(|(u, p)| (u.as_u128(), p.clone()))
        });
        if let Some((u, p)) = &mine {
            self.refresh_profile(*u, Some(p));
        }
        let key = match mine {
            Some((u, _)) => self.skin_key(u),
            None => self.textures_key(None, false),
        };
        if self.skin_sent.get(&SELF) != Some(&key) {
            self.write_skin(SELF, &key);
        }
    }

    /// Downloads that finished: SKIN again for the players using them, columns with skulls.
    fn poll_skins(&mut self, ents: Option<&Entities>, notices: &mut Vec<Notice>) {
        if !self.skin_waits.is_empty() {
            let done: Vec<String> = self
                .skin_waits
                .iter()
                .filter(|u| !self.skins.loading(u))
                .cloned()
                .collect();
            if !done.is_empty() {
                for u in &done {
                    self.skin_waits.remove(u);
                }
                let players: Vec<(i32, u128)> = self
                    .known
                    .iter()
                    .filter(|(_, k)| k.player)
                    .map(|(id, k)| (*id, k.uuid))
                    .collect();
                for (id, uuid) in players {
                    let key = self.skin_key(uuid);
                    if let Some(k) = self.known.get_mut(&id)
                        && k.skin.as_ref() != Some(&key)
                    {
                        k.skin = Some(key.clone());
                        self.write_skin(id as u32, &key);
                    }
                }
                self.skin_self(ents);
            }
        }
        if !self.skull_waits.is_empty() {
            let done: Vec<String> = self
                .skull_waits
                .keys()
                .filter(|u| !self.skins.loading(u))
                .cloned()
                .collect();
            for u in done {
                let got = self.skins.ready(&u).is_some();
                for (cx, cz) in self.skull_waits.remove(&u).unwrap_or_default() {
                    if got && self.loaded.contains(&(cx, cz)) {
                        *self.versions.entry((cx, cz)).or_insert(0) += 1;
                        self.cache.remove(&(cx, cz));
                        notices.push(Notice::ColumnChanged(cx, cz));
                    }
                }
            }
        }
    }

    // ---- raw packets with effects (only while watched) ---------------------------------------

    fn near(&self, x: f64, y: f64, z: f64) -> bool {
        let Some(p) = self.pose else { return false };
        (x + y + z).is_finite()
            && (x - p.pos.x).abs() < 64.0
            && (y - p.pos.y).abs() < 64.0
            && (z - p.pos.z).abs() < 64.0
    }

    fn push_particle(&mut self, m: Particle) {
        if self.particles.len() < 64 && self.near(m.x, m.y, m.z) {
            self.particles.push(m);
        }
    }

    fn event(&mut self, id: i32, ev: u8) {
        if id == self.self_id {
            self.events.push((SELF, ev));
        } else if self.known.contains_key(&id) {
            self.events.push((id as u32, ev));
        }
    }

    fn fx_packet(&mut self, p: &RawInbound, _v: &dyn BotView) {
        use ghast_protocol::Decode as _;
        let mut r = ghast_protocol::Reader::new(&p.body);
        match p.id {
            cb::id::ANIMATION => {
                if let Ok(a) = cb::Animation::decode(&mut r) {
                    match a.animation {
                        0 => self.event(a.entity_id, event::SWING),
                        1 => self.event(a.entity_id, event::HURT),
                        2 if self.sleeping.remove(&a.entity_id) => {
                            self.estate_dirty.insert(a.entity_id);
                        }
                        _ => {}
                    }
                }
            }
            cb::id::ENTITY_STATUS => {
                if let Ok(st) = cb::EntityStatus::decode(&mut r) {
                    match st.entity_status {
                        2 => self.event(st.entity_id, event::HURT),
                        3 => self.event(st.entity_id, event::DEATH),
                        _ => {}
                    }
                }
            }
            cb::id::BED => {
                if let Ok(b) = cb::Bed::decode(&mut r) {
                    self.sleeping.insert(b.entity_id);
                    self.estate_dirty.insert(b.entity_id);
                    if self.known.contains_key(&b.entity_id) {
                        self.moved.push(b.entity_id);
                    }
                }
            }
            cb::id::COLLECT => {
                if let Ok(c) = cb::Collect::decode(&mut r)
                    && self.known.contains_key(&c.collected_entity_id)
                {
                    let to = if c.collector_entity_id == self.self_id {
                        SELF
                    } else {
                        c.collector_entity_id as u32
                    };
                    let at = self.reliable.begin(s::COLLECT);
                    self.reliable.u32(c.collected_entity_id as u32).u32(to);
                    self.reliable.end(at);
                }
            }
            cb::id::BLOCK_ACTION => {
                if let Ok(b) = cb::BlockAction::decode(&mut r) {
                    // chest, trapped chest, ender chest: action 1 carries the viewer count
                    if b.byte1 == 1 && matches!(b.block_id, 54 | 130 | 146) {
                        let l = b.location;
                        let n = b.byte2;
                        let k = (l.x, l.y, l.z);
                        if self.chests.get(&k).copied().unwrap_or(0) != n {
                            if n > 0 {
                                self.chests.insert(k, n);
                            } else {
                                self.chests.remove(&k);
                            }
                            self.chest_dirty.push((l.x, l.y, l.z, n));
                        }
                    }
                }
            }
            cb::id::BLOCK_BREAK_ANIMATION => {
                if let Ok(b) = cb::BlockBreakAnimation::decode(&mut r) {
                    self.crack(b.entity_id, b.location, b.destroy_stage);
                }
            }
            cb::id::WORLD_PARTICLES => {
                if let Ok(w) = cb::WorldParticles::decode(&mut r) {
                    let d: &[i32] = match &w.data {
                        cb::WorldParticlesData::Case36(d)
                        | cb::WorldParticlesData::Case37(d)
                        | cb::WorldParticlesData::Case38(d) => d,
                        cb::WorldParticlesData::Other => &[],
                    };
                    let d0 = d.first().copied().unwrap_or(0);
                    let data = match w.particle_id {
                        37 | 38 => ((d0 & 4095) << 4) | ((d0 >> 12) & 15),
                        36 => (d0 << 4) | (d.get(1).copied().unwrap_or(0) & 15),
                        _ => 0,
                    };
                    self.push_particle(Particle {
                        id: (w.particle_id & 255) as u8,
                        x: f64::from(w.x),
                        y: f64::from(w.y),
                        z: f64::from(w.z),
                        ox: w.offset_x,
                        oy: w.offset_y,
                        oz: w.offset_z,
                        speed: w.particle_data,
                        count: w.particles.clamp(0, 65535) as u16,
                        data: (data & 0xffff) as u16,
                    });
                }
            }
            cb::id::WORLD_EVENT => {
                if let Ok(e) = cb::WorldEvent::decode(&mut r)
                    && matches!(e.effect_id, 2000 | 2004 | 2005)
                {
                    let l = e.location;
                    self.push_particle(Particle {
                        id: FX_EVENT + (e.effect_id - 2000) as u8,
                        x: f64::from(l.x),
                        y: f64::from(l.y),
                        z: f64::from(l.z),
                        ox: 0.0,
                        oy: 0.0,
                        oz: 0.0,
                        speed: 0.0,
                        count: 1,
                        data: (e.data & 0xffff) as u16,
                    });
                }
            }
            cb::id::EXPLOSION => {
                if let Ok(e) = cb::Explosion::decode(&mut r) {
                    let (x, y, z) = (f64::from(e.x), f64::from(e.y), f64::from(e.z));
                    if self.near(x, y, z) {
                        let blocks = e
                            .affected_block_offsets
                            .iter()
                            .map(|b| [b.x, b.y, b.z])
                            .collect();
                        write_explosion(
                            &mut self.fx,
                            &Explosion {
                                x,
                                y,
                                z,
                                radius: e.radius,
                                blocks,
                            },
                        );
                    }
                }
            }
            cb::id::SPAWN_ENTITY_WEATHER => {
                if let Ok(w) = cb::SpawnEntityWeather::decode(&mut r)
                    && w.r#type == 1
                {
                    let at = self.fx.begin(s::LIGHTNING);
                    self.fx
                        .f64(f64::from(w.x) / 32.0)
                        .f64(f64::from(w.y) / 32.0)
                        .f64(f64::from(w.z) / 32.0);
                    self.fx.end(at);
                }
            }
            cb::id::UPDATE_TIME => {
                if let Ok(t) = cb::UpdateTime::decode(&mut r) {
                    let first = self.time.is_none();
                    self.time = Some((now_ms(), t.age as f64, t.time as f64));
                    if first {
                        self.time_message();
                    }
                }
            }
            _ => {}
        }
    }

    // ---- animation, state, chests --------------------------------------------------------------

    fn estate_of(&self, e: &Entity) -> u32 {
        let flags = estate_flags_in(e, self.map, self.sleeping.contains(&e.id()));
        let vehicle = e.vehicle().map_or(0, |v| v as u32 + 1);
        u32::from(flags) | (vehicle << 8)
    }

    fn close_animation(&mut self, v: &dyn BotView) {
        if !self.estate_dirty.is_empty() {
            let mut list = Vec::new();
            if let Some(ents) = v.entities() {
                let dirty: Vec<i32> = self.estate_dirty.drain().collect();
                for id in dirty {
                    let Some(e) = ents.get(id) else { continue };
                    let value = self.estate_of(e);
                    let Some(k) = self.known.get_mut(&id) else {
                        continue;
                    };
                    if value != k.estate {
                        k.estate = value;
                        list.push((id as u32, value));
                    }
                }
            }
            self.estate_dirty.clear();
            if !list.is_empty() {
                write_states(&mut self.reliable, &list);
            }
        }
        if !self.events.is_empty() {
            let n = self.events.len().min(0xffff);
            let at = self.reliable.begin(s::EVENTS);
            self.reliable.u16(n as u16);
            for &(id, ev) in &self.events[..n] {
                self.reliable.u32(id).u8(ev);
            }
            self.reliable.end(at);
            self.events.clear();
        }
        if !self.chest_dirty.is_empty() {
            let list = std::mem::take(&mut self.chest_dirty);
            write_chests(&mut self.reliable, &list);
        }
    }

    // ---- the bot ----------------------------------------------------------------------------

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
            | (if riding { pose::RIDE } else { 0 });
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
            keep[5 + 8 + 4 + 24 + 8] &= !pose::SWING;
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

    /// `MOVES` of every known entity (for a page that dropped volatile frames).
    #[must_use]
    pub fn all_moves(&self) -> Option<Bytes> {
        if !self.in_game || self.known.is_empty() {
            return None;
        }
        let mut w = Writer::with_capacity(16 + self.known.len() * 40);
        let at = w.begin(s::MOVES);
        let n = self.known.len().min(0xffff);
        w.u16(n as u16);
        for (id, k) in self.known.iter().take(n) {
            write_move(&mut w, *id as u32, k);
        }
        w.end(at);
        Some(Bytes::from(w.into_vec()))
    }

    fn inventory(&mut self, v: &dyn BotView, force: bool) {
        let mut m = Writer::with_capacity(64);
        let at = m.begin(s::INVENTORY);
        m.u8(v.held_slot());
        for k in 0..9 {
            match v.hotbar(k).filter(|s| s.id() > 0 && s.count() > 0) {
                Some(st) => {
                    let (id, meta) = self.page_item(st);
                    m.u16(id).u16(meta).u8(st.count().clamp(0, 255) as u8)
                }
                None => m.u16(0).u16(0).u8(0),
            };
        }
        m.end(at);
        let m = m.into_vec();
        if force || self.last_inv.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_inv = Some(m);
        }
        if let Some(m) = self.map {
            let names = |id| v.enchantment_name(id);
            let text = |s: Option<&Stack>| {
                s.filter(|s| s.id() > 0 && s.count() > 0)
                    .map_or(serde_json::Value::Null, |s| (m.stack_text)(s, &names))
            };
            let j = serde_json::json!({
                "hotbar": (0..9).map(|k| text(v.hotbar(k))).collect::<Vec<_>>(),
                "armour": (0..4).map(|a| text(v.armor(a))).collect::<Vec<_>>(),
            });
            let mut m = Writer::with_capacity(256);
            m.json(s::ITEMS, &j);
            let m = m.into_vec();
            if force || self.last_items.as_ref() != Some(&m) {
                self.reliable.bytes(&m);
                self.last_items = Some(m);
            }
        }
    }

    fn self_looks(&mut self, v: &dyn BotView, force: bool) {
        let mut armour = Vec::new();
        for slot in 1..=4u8 {
            if let Some(st) = v.armor(4 - usize::from(slot)).filter(|s| s.id() > 0) {
                let color = st.nbt().map_or(NO_COLOR, leather_color_nbt);
                let (id, meta) = self.page_item(st);
                armour.push((slot, id, meta, color));
            }
        }
        let mut m = Writer::with_capacity(64);
        write_looks(
            &mut m,
            SELF,
            &Looks {
                flags: 0,
                armour,
                pose: None,
            },
        );
        let m = m.into_vec();
        if force || self.last_self_looks.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_self_looks = Some(m);
        }
    }

    fn vitals(&mut self, v: &dyn BotView, force: bool) {
        let h = v.health();
        let mut m = Writer::with_capacity(32);
        let at = m.begin(s::VITALS);
        m.f32(h.health)
            .u8(h.food.clamp(0, 255) as u8)
            .f32(h.saturation)
            .u8(self.xp.0.clamp(0, 255) as u8)
            .f32(self.xp.1);
        m.end(at);
        let m = m.into_vec();
        if force || self.last_vitals.as_ref() != Some(&m) {
            self.reliable.bytes(&m);
            self.last_vitals = Some(m);
        }
    }

    /// `miner` broke the block at `l` up to `stage` (not 0 to 9: it stopped).
    fn crack(&mut self, miner: i32, l: BlockPos, stage: i8) {
        if (0..=9).contains(&stage) {
            self.breaking
                .insert(miner, ((l.x, l.y, l.z, stage as u8), self.ticks));
        } else {
            self.breaking.remove(&miner);
        }
    }

    fn cracks(&mut self, v: &dyn BotView, force: bool) {
        let mut list: Vec<Crack> = self.breaking.values().map(|c| c.0).collect();
        list.sort_unstable();
        if let Some((pos, progress)) = v.mining() {
            let stage = (progress * 10.0).floor() as i32 - 1;
            if stage >= 0 {
                list.push((pos.x, pos.y, pos.z, stage.min(9) as u8));
            }
        }
        let key: String = list
            .iter()
            .map(|c| format!("{},{},{},{}|", c.0, c.1, c.2, c.3))
            .collect();
        if !force && key == self.last_cracks_key {
            return;
        }
        self.last_cracks_key = key;
        let mut m = Writer::with_capacity(16 + list.len() * 12);
        let at = m.begin(s::CRACKS);
        m.u16(list.len().min(0xffff) as u16);
        for &(x, y, z, stage) in list.iter().take(0xffff) {
            let state = self.page_state(v.raw_block(x, y, z).unwrap_or(0));
            m.i32(x)
                .u8((y - self.lo).clamp(0, 255) as u8)
                .i32(z)
                .u16(state)
                .u8(stage);
        }
        m.end(at);
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.last_cracks = (!list.is_empty()).then_some(m);
    }

    fn weather(&mut self, force: bool) {
        let rain = if self.rain_level > 0.0 {
            self.rain_level
        } else if self.raining {
            1.0
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let thunder = if rain > 0.0 {
            self.thunder_level.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let key = format!("{rain:.2},{thunder:.2}");
        if !force && key == self.last_weather_key {
            return;
        }
        self.last_weather_key = key;
        let mut m = Writer::with_capacity(16);
        let at = m.begin(s::WEATHER);
        m.f32(rain).f32(thunder);
        m.end(at);
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.last_weather = Some(m);
    }

    /// The time of a version whose packets the feed does not read itself.
    fn world_clock(&mut self, v: &dyn BotView) {
        if self.map.is_none() {
            return;
        }
        let Some(t) = v.world_time() else { return };
        let tod = page_time(t.time_of_day(), t.day_rate);
        self.time = Some((now_ms(), t.age as f64, tod));
    }

    fn time_message(&mut self) {
        let Some((at_ms, age, tod)) = self.time else {
            return;
        };
        let mut m = Writer::with_capacity(32);
        let at = m.begin(s::TIME);
        m.f64(at_ms).f64(age).f64(tod);
        m.end(at);
        let m = m.into_vec();
        self.reliable.bytes(&m);
        self.time_msg = Some(m);
    }

    /// Everything a new page needs besides the columns: state, entities, inventory, vitals,
    /// time, weather, cracks, the pose.
    #[must_use]
    pub fn snapshot(&mut self) -> Bytes {
        // the next tick sends a fresh pose
        self.last_pose = None;
        let mut w = Writer::with_capacity(4096);
        w.json(s::STATE, &self.state_json());
        if self.in_game {
            let mut states = Vec::new();
            for (id, k) in &self.known {
                write_spawn(&mut w, *id as u32, k);
                if let Some(t) = &k.text {
                    w.bytes(t);
                }
                if let Some(key) = &k.skin {
                    write_skin_msg(&mut w, *id as u32, key);
                }
                if k.estate != 0 {
                    states.push((*id as u32, k.estate));
                }
            }
            if let Some(key) = self.skin_sent.get(&SELF) {
                write_skin_msg(&mut w, SELF, key);
            }
            if !states.is_empty() {
                write_states(&mut w, &states);
            }
            if !self.chests.is_empty() {
                let list: Vec<_> = self
                    .chests
                    .iter()
                    .map(|(&(x, y, z), &n)| (x, y, z, n))
                    .collect();
                write_chests(&mut w, &list);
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

fn write_spawn(w: &mut Writer, id: u32, k: &Known) {
    let at = w.begin(s::SPAWN);
    w.u32(id).u8(k.kind).str(&k.name).str(&k.label);
    w.f64(k.pos[0]).f64(k.pos[1]).f64(k.pos[2]);
    w.f32(yaw_rad(k.rot[0]))
        .f32(pitch_rad(k.rot[1]))
        .f32(yaw_rad(k.rot[2]));
    w.f32(k.size.0)
        .f32(k.size.1)
        .u16(k.item.0)
        .u16(k.item.1)
        .u16(k.variant);
    w.end(at);
    if let Some(l) = &k.looks {
        write_looks(w, id, l);
    }
}

fn write_move(w: &mut Writer, id: u32, k: &Known) {
    w.u32(id).f64(k.pos[0]).f64(k.pos[1]).f64(k.pos[2]);
    w.f32(yaw_rad(k.rot[0]))
        .f32(pitch_rad(k.rot[1]))
        .f32(yaw_rad(k.rot[2]));
}

fn write_move_zero(w: &mut Writer, id: u32) {
    w.u32(id)
        .f64(0.0)
        .f64(0.0)
        .f64(0.0)
        .f32(0.0)
        .f32(0.0)
        .f32(0.0);
}

fn write_skin_msg(w: &mut Writer, id: u32, key: &str) {
    let mut parts = key.splitn(3, '|');
    let flags: u8 = parts.next().and_then(|f| f.parse().ok()).unwrap_or(0);
    let skin = parts.next().unwrap_or("");
    let cape = parts.next().unwrap_or("");
    let at = w.begin(s::SKIN);
    w.u32(id).u8(flags).str(skin).str(cape);
    w.end(at);
}

fn write_states(w: &mut Writer, list: &[(u32, u32)]) {
    let n = list.len().min(0xffff);
    let at = w.begin(s::ESTATE);
    w.u16(n as u16);
    for &(id, v) in &list[..n] {
        w.u32(id).u8((v & 255) as u8).u32(v >> 8);
    }
    w.end(at);
}

fn write_chests(w: &mut Writer, list: &[(i32, i32, i32, u8)]) {
    let n = list.len().min(0xffff);
    let at = w.begin(s::CHESTS);
    w.u16(n as u16);
    for &(x, y, z, v) in &list[..n] {
        w.i32(x).u8(y.clamp(0, 255) as u8).i32(z).u8(v);
    }
    w.end(at);
}

/// The time of day as the page (and 1.8's packet) has it: negative while the day stands still,
/// noon in a dimension without a day.
fn page_time(day: Option<i64>, rate: f32) -> f64 {
    match day {
        Some(day) if rate != 0.0 => day as f64,
        day => -(day.unwrap_or(6000).max(1) as f64),
    }
}

#[cfg(test)]
mod tests {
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
        };
        Feed::new(cfg, Arc::clone(SkinStore::global()))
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
            assert!(map.raw_packets.contains(&id), "{game:?}: asked for");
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
            assert!(map.raw_packets.contains(&id), "{game:?}: asked for");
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
            let Some(&id) =
                (map.raw_packets.iter()).find(|&&id| (map.tile_at)(id, &body).is_some())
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
        feed.sleeping.insert(7);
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
        assert_eq!(feed.profiles.len(), 1);
        bot.entities = Some(Entities::default());
        feed.tick(&bot);
        assert!(feed.profiles.is_empty());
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
