//! A bot screen for bots built on [ghast](https://crates.io/crates/ghast): a live 3D view of
//! the bot's world in the browser, plus recordings and replays.
//!
//! - [`Viewer`]: one per bot. [`Viewer::watch`] wraps the bot's behaviour so each client tick
//!   feeds the viewer (read-only: it never writes to the connection), [`Viewer::start`] serves
//!   the page over HTTP + WebSocket (127.0.0.1 by default). With the feature `plugin`
//!   (experimental) a `Viewer` is also a ghast-ext plugin: `Ext::plugin(viewer.clone())` feeds
//!   it like `watch` does.
//! - Zero cost while nobody watches: no frames are built and no columns copied; the server
//!   stops itself after [`ViewerConfig::idle`] without a page.
//! - Textures and models are taken at run time from the vanilla client jar (downloaded from
//!   Mojang's servers into a local cache, or [`ViewerConfig::client_jar`] and
//!   [`ViewerConfig::client_jar_dir`]); nothing of the game is shipped with this crate.
//! - [`FeedRecorder`] writes what a page would receive to disk; [`DashCam`] keeps the last
//!   minutes in memory and saves them on [`DashCam::clip`]; recordings play back on the same page
//!   (`/?replay=<name>`).
//!
//! ```no_run
//! use ghast_client::{Account, Client, GameVersion, Idle};
//! use ghast_viewer::{Viewer, ViewerConfig};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let viewer = Viewer::new(ViewerConfig::new("Steve").port(8080));
//! let addr = viewer.start().await?;
//! println!("open http://{addr}/");
//! let client = Client::new("127.0.0.1:25565".parse()?, GameVersion::V1_8_9, Account::offline("Steve")?)
//!     .world_config(viewer.world_config());
//! let mut behaviour = viewer.watch(Idle);
//! client.run(&mut behaviour).await?;
//! # Ok(())
//! # }
//! ```
//!
//! Wire protocol: `docs/protocol.md`. 1.8.9, 1.12.2, 1.16.5, 26.1, 26.2, 26.3 and 26.4 / 26.4.1 (features
//! `v26_1`, `v26_2`, `v26_3`, `v26_4`) sessions are drawn, each with the blocks, items and entities out of
//! its own version's jar.

#![forbid(unsafe_code)]
#![warn(rust_2018_idioms)]

// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod assets;
mod dashcam;
#[cfg(feature = "download")]
mod download;
mod draw;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod entities;
mod feed;
mod fireworks;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod hub;
mod items2;
mod legacy_table;
mod limits;
mod meta2;
mod moments;
#[cfg(feature = "plugin")]
mod plugin;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod protocol;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod protocol2;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod record;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod replay;
mod seek;
mod server;
mod skins;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod stream;
mod tiles;
mod tiles2;
mod v1_12;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
pub mod v1_16_5;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
#[cfg(feature = "v26_1")]
pub mod v26_1;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
#[cfg(feature = "v26_2")]
pub mod v26_2;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
#[cfg(feature = "v26_3")]
pub mod v26_3;
// Internal: not public API, open only for this workspace's tests and examples.
#[doc(hidden)]
#[cfg(feature = "v26_4")]
pub mod v26_4;
mod version;
#[cfg(feature = "plugin")]
mod walk;
mod watch;
mod window;

/// The version hooks of the shared modern mapping (`modern_map.rs`) for a 26.x module (`d26`,
/// `ent` in scope): the 26.x data API.
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
macro_rules! hooks_26 {
    () => {
        /// The fluid of a state: 0 none, 1 water, 2 lava.
        fn fluid_kind(s: d26::BlockState) -> u8 {
            s.phys().fluid() >> 6
        }

        /// The top of a state's collision shape (`None`: it has none).
        fn shape_top(s: d26::BlockState) -> Option<f64> {
            let shape = s.voxel_shape();
            (!shape.empty).then(|| shape.boxes.iter().map(|b| b.max_y).fold(0.0, f64::max))
        }

        fn item_name(it: d26::Item) -> &'static str {
            it.name()
        }

        fn item_display_name(it: d26::Item) -> &'static str {
            it.display_name()
        }

        /// A dropped item's `(id, damage, count)` (26.x keeps the damage in a component).
        fn item_entity(e: &ghast_entity::Entity) -> Option<(i32, i16, i32)> {
            ent::item_stack(e).map(|s| (s.id, 0, i32::from(s.count)))
        }

        /// The block whose block entity a packet changes.
        fn tile_at(id: i32, body: &bytes::Bytes) -> Option<ghast_protocol::BlockPos> {
            if id != cb::TILE_ENTITY_DATA {
                return None;
            }
            let mut r = ghast_protocol::Reader::new(body);
            ghast_protocol::BlockPos::read(&mut r, ghast_protocol::types::PositionLayout::Xzy).ok()
        }

        /// Hurts come as `hurt_animation`, not as entity status 2.
        const HURT_BY_STATUS: bool = false;

        use crate::run_tests as modern_tests;
    };
}
#[cfg(any(
    feature = "v26_1",
    feature = "v26_2",
    feature = "v26_3",
    feature = "v26_4"
))]
pub(crate) use hooks_26;

/// Keeps the tests of the shared modern mapping (they read 26.x data).
#[allow(unused_macros)]
macro_rules! run_tests {
    ($($t:tt)*) => { $($t)* };
}
#[allow(unused_imports)]
pub(crate) use run_tests;

/// Drops the tests of the shared modern mapping (a version they were not written for).
macro_rules! skip_tests {
    ($($t:tt)*) => {};
}
pub(crate) use skip_tests;

/// A version's mapping onto the page's 1.8 assets and its entity accessors (one constant per
/// version module other than 1.8.9, chosen once per session).
#[derive(Clone, Copy)]
pub(crate) struct ModernMap {
    pub(crate) block: fn(u32) -> u16,
    pub(crate) item: fn(i32, i16) -> (u16, u16),
    pub(crate) entity_text: fn(&ghast_entity::Entity) -> Option<serde_json::Value>,
    pub(crate) stack_text:
        for<'a> fn(&ghast_inventory::Stack, &dyn Fn(i32) -> Option<&'a str>) -> serde_json::Value,
    pub(crate) entity_name: fn(&str) -> String,
    pub(crate) info: fn(ghast_entity::EntityType) -> Option<&'static ghast_data::EntityInfo>,
    /// A dropped item's `(id, damage, count)` in the version's ids.
    pub(crate) item_entity: fn(&ghast_entity::Entity) -> Option<(i32, i16, i32)>,
    pub(crate) flags: fn(&ghast_entity::Entity) -> u8,
    /// 1.12: the entity types are the legacy mob / object ids (read through this mapping, with
    /// the version's metadata), not registry ids.
    pub(crate) legacy_types: bool,
    /// The build height `(min_y, height)` when the world names none (fixed-height versions).
    pub(crate) height: (i32, i32),
    pub(crate) inventory: ghast_inventory::Version,
    /// The column a packet (id, body) sends whole, or whose drawn block entities it changes.
    pub(crate) column_of: fn(i32, &bytes::Bytes) -> Option<(i32, i32)>,
    /// The block whose block entity a packet (id, body) changes, for versions whose
    /// [`column_of`](Self::column_of) leaves those out: only a head, banner or sign is drawn.
    pub(crate) tile_at: fn(i32, &bytes::Bytes) -> Option<ghast_protocol::BlockPos>,
    /// The head or banner of a block state, for versions that keep its type, colour and
    /// rotation there (`None`: in the block entity, as 1.8).
    pub(crate) tile: Option<fn(u32) -> Option<protocol::TileKind>>,
    /// The page event (`protocol::event`) of one of those packets (id, body): `(entity id, kind)`.
    pub(crate) fx: fn(i32, &bytes::Bytes) -> Option<(i32, u8)>,
}

/// The column of a chunk packet: every version's body begins with its x and z.
pub(crate) fn chunk_column(body: &[u8]) -> Option<(i32, i32)> {
    let int = |at: usize| Some(i32::from_be_bytes(body.get(at..at + 4)?.try_into().ok()?));
    Some((int(0)?, int(4)?))
}

impl std::fmt::Debug for ModernMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModernMap")
            .field("inventory", &self.inventory)
            .finish_non_exhaustive()
    }
}

/// The mapping of a session's version onto the page's 1.8 assets (`None`: 1.8.9, drawn as it
/// is, or a 26.x version whose feature is off).
pub(crate) fn modern_map(v: ghast_client::GameVersion) -> Option<&'static ModernMap> {
    match v {
        ghast_client::GameVersion::V1_12_1 | ghast_client::GameVersion::V1_12_2 => {
            Some(&v1_12::MAP)
        }
        ghast_client::GameVersion::V1_16_2
        | ghast_client::GameVersion::V1_16_3
        | ghast_client::GameVersion::V1_16_5 => Some(&v1_16_5::MAP),
        #[cfg(feature = "v26_1")]
        ghast_client::GameVersion::V26_1 => Some(&v26_1::MAP),
        #[cfg(feature = "v26_2")]
        ghast_client::GameVersion::V26_2 => Some(&v26_2::MAP),
        #[cfg(feature = "v26_3")]
        ghast_client::GameVersion::V26_3 => Some(&v26_3::MAP),
        #[cfg(feature = "v26_4")]
        ghast_client::GameVersion::V26_4 | ghast_client::GameVersion::V26_4_1 => Some(&v26_4::MAP),
        _ => None,
    }
}

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub use dashcam::{DashCam, DashCamOptions};
pub use draw::{Layer, Point};
/// Internal: not public API, open only for this workspace's tests.
#[doc(hidden)]
pub use feed::{BotView, now_ms};
pub use record::{FeedRecorder, ReplayMeta, list_recordings, prune_recordings};
pub use watch::Watched;

use ghast_client::connect::Socks5Proxy;

use crate::feed::FeedConfig;
use crate::hub::Hub;
use crate::skins::SkinStore;

/// Viewer options.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ViewerConfig {
    /// Shown on the page (the bot's name).
    pub account: String,
    /// Listen address (default 127.0.0.1). For remote use, put a proxy in front or bind another
    /// address, and set a [`token`](ViewerConfig::token) either way.
    pub host: IpAddr,
    /// Port (0 = any free port).
    pub port: u16,
    /// Columns sent around the bot: a (2d − 1)² square, 1..=12 (default 8 → 15×15).
    pub view_distance: u8,
    /// Stop the server after this long without a page (default 60 s).
    ///
    /// A page that is closed says so; one that only vanished (a locked phone, a sleeping laptop, a
    /// lost connection) will want to go on when it wakes up. After such a one the server waits for
    /// at least 30 minutes, unless the same browser came back meanwhile. A page counts as open until
    /// its connection breaks or it was silent for 150 s.
    pub idle: Duration,
    /// Required on every request as `Authorization: Bearer <token>`, `?token=<token>` (the page
    /// then keeps it in a cookie) or that cookie. `None` (fine on 127.0.0.1): anyone who reaches
    /// the address may watch, but not other web sites through the user's browser: a request must
    /// name the server by IP address or as `localhost`, and its `Origin`, if any, must be the
    /// server's own. A proxy that serves the viewer under a name therefore needs a token.
    pub token: Option<String>,
    /// Recordings folder (`/replays`, `?replay=`); `None`: no replays.
    pub replay_dir: Option<PathBuf>,
    /// Cache folder for client jars and what is built from them (default `.cache/ghast-viewer`).
    /// Bots of any versions may share one.
    pub cache_dir: PathBuf,
    /// A local vanilla client jar, used for the version it is of. For the others, and with `None`:
    /// [`client_jar_dir`](ViewerConfig::client_jar_dir), or a download from Mojang into the cache
    /// (directly, or see [`Viewer::with_download_proxy`]).
    pub client_jar: Option<PathBuf>,
    /// A folder with local client jars: `<version>.jar`, `client-<version>.jar` or, as in the
    /// launcher's `versions` folder, `<version>/<version>.jar`. The viewer wants the last patch of
    /// each protocol version (`1.8.9`, `1.12.2`, `1.16.5`, `26.1.2`, `26.2`, `26.3`, `26.4.1`);
    /// another patch of the same protocol does as well.
    pub client_jar_dir: Option<PathBuf>,
    /// When to track entities, the tab list and skins for the page (default
    /// [`EntityTracking::Always`]).
    pub entities: EntityTracking,
    /// When to keep teams, scoreboard, boss bars and titles for the page (default
    /// [`PanelTracking::Always`]).
    pub panels: PanelTracking,
    /// When to keep the chat for the page (default [`ChatLog::WhileWatched`]).
    pub chat: ChatLog,
    /// Particles for the page, while somebody watches (default on).
    pub particles: bool,
    /// Biomes for the colours of grass, leaves and water (default on). Off saves their memory; it is
    /// [`Viewer::world_config`] that follows this.
    pub biomes: bool,
    /// Installed as a plugin of a ghast-ext bot (feature `plugin`), show the path the bot walks and its
    /// goal while somebody watches (default on; `Viewer::show_walks` says how it looks). Without the
    /// plugin it changes nothing.
    pub walks: bool,
}

impl ViewerConfig {
    /// Defaults for a bot named `account`.
    #[must_use]
    pub fn new(account: impl Into<String>) -> Self {
        ViewerConfig {
            account: account.into(),
            host: IpAddr::V4(Ipv4Addr::LOCALHOST),
            port: 0,
            view_distance: 8,
            idle: Duration::from_secs(60),
            token: None,
            replay_dir: None,
            cache_dir: PathBuf::from(".cache/ghast-viewer"),
            client_jar: None,
            client_jar_dir: None,
            entities: EntityTracking::Always,
            panels: PanelTracking::Always,
            chat: ChatLog::WhileWatched,
            particles: true,
            biomes: true,
            walks: true,
        }
    }

    /// Sets the port.
    #[must_use]
    pub fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Sets the listen address.
    #[must_use]
    pub fn host(mut self, host: IpAddr) -> Self {
        self.host = host;
        self
    }

    /// Sets the view distance (clamped to 1..=12).
    #[must_use]
    pub fn view_distance(mut self, d: u8) -> Self {
        self.view_distance = d.clamp(1, 12);
        self
    }

    /// Sets the access token.
    #[must_use]
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sets the recordings folder.
    #[must_use]
    pub fn replay_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.replay_dir = Some(dir.into());
        self
    }

    /// Sets the cache folder.
    #[must_use]
    pub fn cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cache_dir = dir.into();
        self
    }

    /// Uses a local client jar for its version.
    #[must_use]
    pub fn client_jar(mut self, jar: impl Into<PathBuf>) -> Self {
        self.client_jar = Some(jar.into());
        self
    }

    /// Looks for client jars in this folder before it downloads one.
    #[must_use]
    pub fn client_jar_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.client_jar_dir = Some(dir.into());
        self
    }

    /// Sets when entities are tracked.
    #[must_use]
    pub fn entities(mut self, e: EntityTracking) -> Self {
        self.entities = e;
        self
    }

    /// Sets when teams, scoreboard, boss bars and titles are kept.
    #[must_use]
    pub fn panels(mut self, p: PanelTracking) -> Self {
        self.panels = p;
        self
    }

    /// Sets when the chat is kept.
    #[must_use]
    pub fn chat(mut self, c: ChatLog) -> Self {
        self.chat = c;
        self
    }

    /// Switches particles on or off.
    #[must_use]
    pub fn particles(mut self, on: bool) -> Self {
        self.particles = on;
        self
    }

    /// Switches the biomes on or off (see [`Viewer::world_config`]).
    #[must_use]
    pub fn biomes(mut self, on: bool) -> Self {
        self.biomes = on;
        self
    }

    /// Switches the bot's walks on or off (see [`ViewerConfig::walks`](field@ViewerConfig::walks)).
    #[must_use]
    pub fn walks(mut self, on: bool) -> Self {
        self.walks = on;
        self
    }

    /// Sets the idle timeout (see [`ViewerConfig::idle`](field@ViewerConfig::idle)).
    #[must_use]
    pub fn idle(mut self, d: Duration) -> Self {
        self.idle = d;
        self
    }

    fn feed(&self) -> FeedConfig {
        FeedConfig {
            account: self.account.clone(),
            view_distance: i32::from(self.view_distance.clamp(1, 12)),
            unbudgeted: false,
            chat: self.chat,
        }
    }
}

/// When the viewer has ghast keep what the panels of the page show of others: teams, the scoreboard
/// (sidebar, scores in the player list and below names), boss bars, titles, the action bar and the
/// player list's header and footer (`Interests::TEAMS`, `SCOREBOARD`, `HUD`). The bot's own numbers,
/// its items, windows and effects are shown in every mode, the player list with
/// [`ViewerConfig::entities`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum PanelTracking {
    /// For the whole session: a page opened later shows them at once. Their packets are read as they
    /// come, watched or not.
    #[default]
    Always,
    /// Only while a page that shows panels, or a recording, is attached. Servers send most of this
    /// once, at the join: a page opened later misses the teams (prefixes, name colours), the sidebar,
    /// boss bars and the header and footer until the server sends them again.
    WhileWatched,
    /// Never: the page shows only what the behaviour asks for itself.
    Off,
}

/// When the viewer has ghast read the chat for the page (`Interests::CHAT`), which shows the last 100
/// lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum ChatLog {
    /// Only while a page that shows panels, or a recording, is attached: the chat begins with the
    /// first line after that. (Where the behaviour reads the chat itself, too.)
    #[default]
    WhileWatched,
    /// For the whole session: a page opened later has the last 100 lines.
    Always,
    /// Never: the page has no chat, also when the behaviour reads it.
    Off,
}

/// When the viewer has ghast track entities (`Interests::ENTITIES`, `PLAYER_LIST`,
/// `PLAYER_SKINS`, `ENTITY_EQUIPMENT`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum EntityTracking {
    /// For the whole session: a page opened later shows every entity at once.
    #[default]
    Always,
    /// Only while a page or recording is attached (no cost otherwise). Tracking starts empty
    /// when the first page opens: entities already around appear once the server sends them
    /// again (when they move into view or respawn).
    ///
    /// Where the behaviour wrapped with [`Viewer::watch`] tracks entities itself, the viewer asks
    /// for its groups for as long as the behaviour does, watched or not: another set of groups
    /// restarts the tracker empty, and a page must not make the behaviour lose its entities. A
    /// viewer installed as a plugin does not see what the rest of the bot asks for: use `Always`
    /// or `Off` in a bot that tracks entities.
    WhileWatched,
    /// Never: the viewer asks for nothing. The page shows only the entities the behaviour tracks
    /// itself, with what it asked for.
    Off,
}

/// World settings for a watched client, whatever the viewer's options: biomes, block entities, and the
/// light the server sends, which only streams of wire revision 1 carry (this crate's page asks for revision 2).
/// [`Viewer::world_config`] leaves the light out and follows the options: prefer it.
#[must_use]
pub fn world_config() -> ghast_world::WorldConfig {
    ghast_world::WorldConfig::default()
        .with_light(true)
        .with_biomes(true)
        .with_block_entities(true)
}

/// Viewer state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[non_exhaustive]
pub struct ViewerStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub viewers: usize,
    #[serde(rename = "inGame")]
    pub in_game: bool,
}

struct Inner {
    cfg: ViewerConfig,
    hub: Arc<Hub>,
    server: server::Control,
    download_proxy: Option<Socks5Proxy>,
    #[cfg(feature = "plugin")]
    walks: std::sync::Mutex<walk::Shown>,
}

/// The bot screen of one bot. Cheap to clone (a handle).
#[derive(Clone)]
pub struct Viewer {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Viewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Viewer")
            .field("account", &self.inner.cfg.account)
            .field("status", &self.status())
            .finish()
    }
}

impl Viewer {
    /// A viewer (no server yet: see [`Viewer::start`]).
    #[must_use]
    pub fn new(cfg: ViewerConfig) -> Self {
        Self::with_options(cfg, false, None)
    }

    /// [`Viewer::new`] for a bot behind a SOCKS5 proxy: what the viewer itself fetches (player
    /// skins and capes while someone watches or records, the client jar when it is neither
    /// configured nor cached) goes through `proxy`, host names included. A proxy that does not
    /// work means no skins and no jar, never a direct connection. Its credentials are not
    /// logged and not part of any error.
    ///
    /// Without it these downloads go out directly from this machine, also when the bot itself
    /// plays through a proxy. The bots of one process share the downloaded files: what several
    /// of them need is fetched once, through the proxy of the first that asks.
    ///
    /// ```
    /// use ghast_client::connect::{Connector, Socks5Proxy};
    /// use ghast_viewer::{Viewer, ViewerConfig};
    ///
    /// let proxy: Socks5Proxy = "socks5h://user:secret@proxy.example:1080".parse()?;
    /// let connector = Connector::new().with_proxy(proxy.clone()); // the bot's connection
    /// let viewer = Viewer::with_download_proxy(ViewerConfig::new("Steve"), proxy);
    /// # let _ = (connector, viewer);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn with_download_proxy(cfg: ViewerConfig, proxy: Socks5Proxy) -> Self {
        Self::with_options(cfg, false, Some(proxy))
    }

    /// Tests: encode columns on the tick thread.
    #[doc(hidden)]
    #[must_use]
    pub fn new_inline(cfg: ViewerConfig) -> Self {
        Self::with_options(cfg, true, None)
    }

    fn with_options(cfg: ViewerConfig, inline: bool, proxy: Option<Socks5Proxy>) -> Self {
        let mut feed = cfg.feed();
        feed.unbudgeted = inline;
        let hub = Hub::new(&feed, SkinStore::global(), proxy.as_ref(), inline);
        Viewer {
            inner: Arc::new(Inner {
                cfg,
                hub,
                server: server::Control::default(),
                download_proxy: proxy,
                #[cfg(feature = "plugin")]
                walks: std::sync::Mutex::default(),
            }),
        }
    }

    pub(crate) fn download_proxy(&self) -> Option<&Socks5Proxy> {
        self.inner.download_proxy.as_ref()
    }

    /// The configuration.
    #[must_use]
    pub fn config(&self) -> &ViewerConfig {
        &self.inner.cfg
    }

    /// The world settings for a client watched with these options:
    /// `Client::new(..).world_config(viewer.world_config())`. Block entities for signs, heads, banners and
    /// what else shows more than its block; biomes with [`ViewerConfig::biomes`], else grass, leaves
    /// and water have the colours of plains. No light: the page computes it.
    ///
    /// ```
    /// use ghast_viewer::{Viewer, ViewerConfig};
    /// let viewer = Viewer::new(ViewerConfig::new("Steve").biomes(false));
    /// # let _ = viewer.world_config();
    /// ```
    #[must_use]
    pub fn world_config(&self) -> ghast_world::WorldConfig {
        ghast_world::WorldConfig::default()
            .with_biomes(self.inner.cfg.biomes)
            .with_block_entities(true)
    }

    /// Internal: the feed and its streams. Not public API, open only for this workspace's tests.
    #[doc(hidden)]
    #[must_use]
    pub fn hub(&self) -> &Arc<Hub> {
        &self.inner.hub
    }

    /// Wraps a behaviour so its ticks feed this viewer. A ghast-ext bot can install the viewer
    /// as a plugin instead (feature `plugin`: `Ext::plugin(viewer.clone())`), or be shown with its
    /// walks here too (`Viewer::show_walks`).
    pub fn watch<B>(&self, behavior: B) -> Watched<B> {
        Watched::new(behavior, self.clone())
    }

    /// Starts the server (idempotent; builds the assets on first use) and returns its address.
    pub async fn start(&self) -> std::io::Result<SocketAddr> {
        server::start(self).await
    }

    /// Stops the server (pages are disconnected; recordings go on).
    pub async fn stop(&self) {
        self.inner.server.stop().await;
    }

    /// The status line under the bot's name on the page, and the message shown while the bot
    /// is not in game (empty: the default).
    pub fn set_status(&self, status: &str, message: &str) {
        self.inner.hub.set_status(status, message);
    }

    /// Shows a layer of lines, boxes and marks in the world, in place of the one of this name: what
    /// the bot plans, for the people who watch it. In recordings, too.
    ///
    /// Call it from the behaviour or from any other thread. A layer that is the same as before costs a
    /// comparison. A changed one reaches the pages within half a second, as a whole: a small one
    /// with the next tick, one of more than 256 points, boxes and marks at most twice a second. A long
    /// path that changes all the time is dear all the same (4096 points are about 100 KB each time,
    /// for every page and in recordings): draw the part that is near, or draw it less often. Without
    /// a page a layer is only kept, for one that comes. At most 16 layers. Names that begin with
    /// `ghast:` are the viewer's own.
    ///
    /// The layers belong to the world the bot is in. In a new one (another dimension or server) and
    /// at the end of the session they are gone; what a behaviour draws in its first tick in the new
    /// world stays, and so does what is drawn before the bot has joined. A death leaves them.
    ///
    /// The walks of a ghast-ext bot (`Bot::goto` …) need none of this: see `Viewer::show_walks` (feature
    /// `plugin`). The path a ghast-pathfinder `Follower` walks, from the behaviour that ticks it:
    ///
    /// ```
    /// use ghast_viewer::{Layer, Viewer, ViewerConfig};
    /// # struct Step([f64; 3]);
    /// # impl Step { fn target(&self) -> [f64; 3] { self.0 } }
    /// # struct Path { steps: Vec<Step> }
    /// # let path = Path { steps: vec![Step([0.5, 64.0, 0.5]), Step([1.5, 64.0, 0.5])] };
    /// # struct Follower;
    /// # impl Follower { fn steps_done(&self) -> usize { 1 } }
    /// # let follower = Follower;
    /// let viewer = Viewer::new(ViewerConfig::new("Steve"));
    /// // let Some(path) = follower.path() …
    /// let line = path.steps.iter().map(|s| s.target());
    /// viewer.draw("path", Layer::new().line(line).done(follower.steps_done()));
    /// viewer.erase("path"); // there
    /// ```
    pub fn draw(&self, name: &str, layer: Layer) {
        self.inner.hub.board.draw(name, layer);
    }

    /// Takes the layer of this name away.
    pub fn erase(&self, name: &str) {
        self.inner.hub.board.erase(Some(name));
    }

    /// Takes all layers away (not the bot's walk, which the viewer draws itself).
    pub fn erase_all(&self) {
        self.inner.hub.board.erase(None);
    }

    /// Running, port, pages watching, in game.
    #[must_use]
    pub fn status(&self) -> ViewerStatus {
        ViewerStatus {
            running: self.inner.server.port().is_some(),
            port: self.inner.server.port(),
            viewers: self
                .inner
                .hub
                .viewers
                .load(std::sync::atomic::Ordering::Relaxed)
                + self.inner.server.replays(),
            in_game: self.inner.hub.in_game(),
        }
    }

    pub(crate) fn control(&self) -> &server::Control {
        &self.inner.server
    }
}
